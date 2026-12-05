#!/usr/bin/env python3
"""PROTOTYPE, throwaway. The lane graph of a spec, drawn from what is true now.

  serve.py            serve the page on 127.0.0.1, port from lanes.json or LANES_PORT

Each load asks GitHub for the spec's tickets (state, blockers, pull requests),
and for the follow-ups (issues labelled origin:review or origin:retro, which are
not sub-issues of the spec), and T3 Code for the lane workflow's runs, and draws
the lanes from lanes.json with that. The page asks again every 30 seconds.

A lane of `"kind": "follow-ups"` is built one ticket at a time, one pull request
each, in its order (the workflow runs foresight:implement on each). Only its
triaged tickets (labelled triage:ready-for-agent or triage:ready-for-human) are
built; the others wait for triage, which the lane's "Triage" button starts: a
thread with foresight:triage on them, for the owner to answer. A lane's
`"after"` names lanes it waits for although no ticket blocks it.

  GET  /        the page
  GET  /board   the graph alone, which the page swaps in
  POST /start   {"lane": id, "dryRun": bool}: start that lane's coordinator
  POST /triage  {"lane": id}: start a triage thread on that lane's untriaged tickets

/start forwards to the hook of the T3 workflow zae-tunnel-lane, so the hook's
secret stays on this side and never reaches the page. It refuses a lane that is
not ready, and a request another site's page sent.

Only the standard library, `gh` and `t3`.
"""

from __future__ import annotations

import html
import json
import os
import re
import subprocess
import sys
import threading
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
# The page reloads itself when this differs from the one it was served with, so an
# open tab never runs an older script against a newer board (2026-12-05: a new
# button did nothing in a tab opened before install.sh).
import hashlib
PAGE_VERSION = hashlib.sha256(Path(__file__).read_bytes() + (HERE / "lanes.json").read_bytes()).hexdigest()[:12]
CONFIG = json.loads((HERE / "lanes.json").read_text())
SPEC = CONFIG["spec"]
OWNER, NAME = CONFIG["repository"].split("/")
PORT = int(os.environ.get("LANES_PORT") or CONFIG["port"])
T3 = os.environ.get("T3_BIN", "t3")
GH = os.environ.get("GH_BIN", "gh")
T3_HOME = Path(os.environ.get("T3CODE_HOME", Path.home() / ".t3"))
WORKFLOW = "zae-tunnel-lane"
LANES = [lane for step in CONFIG["steps"] for lane in step["lanes"]]

TICKETS_EVERY = 30  # seconds between reads of GitHub
RUNS_EVERY = 10  # seconds between reads of T3's runs
UNFINISHED = {"running", "waiting", "paused"}
LIVE = re.compile(r"test deployment|real service|real deployment|against the real", re.I)
OWNER_STEP = re.compile(r"^Live step at merge:\s*(?!none\b)\S", re.M)

QUERY = """
fragment ticket on Issue {
  number title state body url
  labels(first: 20) { nodes { name } }
  blockedBy(first: 50) { nodes { number state } }
  closedByPullRequestsReferences(first: 5, includeClosedPrs: true) {
    nodes { number state url isDraft }
  }
}
query($owner: String!, $name: String!, $spec: Int!, $followups: String!) {
  repository(owner: $owner, name: $name) {
    issue(number: $spec) {
      title
      subIssues(first: 100) { nodes { ...ticket } }
    }
  }
  search(query: $followups, type: ISSUE, first: 100) { nodes { ...ticket } }
}
"""


def run(*cmd: str, input: str | None = None) -> str:
    return subprocess.run(cmd, check=True, capture_output=True, text=True, timeout=30, input=input).stdout


class Kept:
    """The last good answer of a slow question, asked again once it is older than `every`."""

    def __init__(self, ask, every: float):
        self.ask, self.every = ask, every
        self.value, self.at, self.problem = None, 0.0, ""
        self.lock = threading.Lock()

    def get(self):
        with self.lock:
            if time.time() - self.at >= self.every:
                try:
                    self.value, self.problem = self.ask(), ""
                except Exception as error:  # the page says so, and shows the last good answer
                    detail = getattr(error, "stderr", "") or str(error)
                    self.problem = f"{time.strftime('%H:%M:%S')}: {detail.strip()[:300]}"
                self.at = time.time()
            return self.value, self.problem


FOLLOW_UPS = f'repo:{OWNER}/{NAME} is:issue label:"origin:review","origin:retro"'


def ask_tickets() -> dict:
    out = run(GH, "api", "graphql", "-f", f"query={QUERY}", "-F", f"owner={OWNER}", "-F", f"name={NAME}", "-F", f"spec={SPEC}",
              "-f", f"followups={FOLLOW_UPS}")
    data = json.loads(out)["data"]
    issue = data["repository"]["issue"]
    tickets = {}
    spec_nodes = issue["subIssues"]["nodes"]
    for node in spec_nodes + [n for n in data["search"]["nodes"] if n and n["number"] not in {s["number"] for s in spec_nodes}]:
        body = node["body"] or ""
        tickets[node["number"]] = {
            "follow_up": node not in spec_nodes,
            "number": node["number"],
            "title": node["title"],
            "url": node["url"],
            "open": node["state"] == "OPEN",
            "blockers": [b["number"] for b in node["blockedBy"]["nodes"]],
            "open_blockers": [b["number"] for b in node["blockedBy"]["nodes"] if b["state"] == "OPEN"],
            "pulls": node["closedByPullRequestsReferences"]["nodes"],
            "labels": [l["name"] for l in node["labels"]["nodes"]],
            "live": bool(LIVE.search(body)),
            "owner_step": bool(OWNER_STEP.search(body)),
        }
    return {"title": issue["title"], "tickets": tickets, "read_at": time.time()}


def ask_runs() -> list[dict]:
    listed = json.loads(run(T3, "workflow", "list", "--json"))
    listed = listed if isinstance(listed, list) else listed.get("runs", [])
    return [r for r in listed if r.get("workflow", WORKFLOW) == WORKFLOW]


TICKETS = Kept(ask_tickets, TICKETS_EVERY)
RUNS = Kept(ask_runs, RUNS_EVERY)


def run_title(lane: dict) -> str:
    """The title the workflow gives a lane's run. The page finds a lane's runs by it."""
    return f"{lane['title']} lane of spec #{SPEC}"


def longest_chain(tickets: dict) -> list[int]:
    """The longest chain of open tickets, each waiting on the one before."""
    depth: dict[int, int] = {}

    def of(n: int) -> int:
        if n not in depth:
            depth[n] = 0  # a cycle ends here instead of looping
            depth[n] = 1 + max((of(b) for b in tickets[n]["open_blockers"] if b in tickets), default=0)
        return depth[n]

    still = [n for n, t in tickets.items() if t["open"]]
    if not still:
        return []
    chain, at = [], max(still, key=of)
    while True:
        chain.append(at)
        before = [b for b in tickets[at]["open_blockers"] if b in tickets]
        if not before:
            return chain[::-1]
        at = max(before, key=of)


TRIAGED = {"triage:ready-for-agent", "triage:ready-for-human"}


def untriaged(t: dict) -> bool:
    """Open, and not yet given a state a builder may take (wontfix is left alone)."""
    return t["open"] and not TRIAGED & set(t["labels"]) and "triage:wontfix" not in t["labels"]


def buildable(lane: dict, tickets: dict) -> list[int]:
    """The tickets a run of the lane would take, in its order."""
    open_ = [n for n in lane["tickets"] if n in tickets and tickets[n]["open"]]
    if lane.get("kind") != "follow-ups":
        return open_
    return [n for n in open_ if TRIAGED & set(tickets[n]["labels"])]


def lane_done(lane: dict, tickets: dict) -> bool:
    mine = [tickets[n] for n in lane["tickets"] if n in tickets]
    return bool(mine) and not any(t["open"] for t in mine)


def lane_state(lane: dict, tickets: dict, runs: list[dict]) -> dict:
    mine = [tickets[n] for n in lane["tickets"] if n in tickets]
    missing = [n for n in lane["tickets"] if n not in tickets]
    inside = set(lane["tickets"])
    waits = sorted({b for t in mine if t["open"] for b in t["open_blockers"] if b not in inside})
    after = [l for l in LANES if l["id"] in lane.get("after", []) and not lane_done(l, tickets)]
    lane_runs = [r for r in runs if r.get("title") == run_title(lane)]
    lane_runs.sort(key=lambda r: r.get("startedAt") or "", reverse=True)
    last = lane_runs[0] if lane_runs else None
    if mine and not any(t["open"] for t in mine):
        status = "done"
    elif last is not None and last.get("status") in UNFINISHED:
        status = "running"
    elif last is not None and lane.get("kind") != "follow-ups":
        # The run ended and the lane did not: its thread is where the work is. The
        # same lane is the same run, so a second start would do nothing.
        status = "stopped"
    elif waits or after:
        status = "waiting"
    elif lane.get("kind") == "follow-ups" and not buildable(lane, tickets):
        status = "triage"
    else:
        # A follow-up lane whose run ended early starts again from its first open ticket.
        status = "ready"
    to_triage = [n for n in lane["tickets"] if n in tickets and untriaged(tickets[n])] if lane.get("kind") == "follow-ups" else []
    return {"status": status, "waits": waits, "after": after, "run": last, "missing": missing, "runs": len(lane_runs),
            "to_triage": to_triage}


def ranks(lane: dict, tickets: dict) -> list[list[int]]:
    """The lane's tickets in rows: each row waits only on rows above it, inside the lane."""
    inside = [n for n in lane["tickets"] if n in tickets]
    rank: dict[int, int] = {}

    def of(n: int) -> int:
        if n not in rank:
            rank[n] = 0
            rank[n] = 1 + max((of(b) for b in tickets[n]["blockers"] if b in inside), default=-1)
        return rank[n]

    rows: dict[int, list[int]] = {}
    for n in inside:
        rows.setdefault(of(n), []).append(n)
    return [sorted(rows[r]) for r in sorted(rows)]


def esc(text: object) -> str:
    return html.escape(str(text), quote=True)


def chip(t: dict, chain: set[int]) -> str:
    classes = (["chip"] + (["crit"] if t["number"] in chain else []) + ([] if t["open"] else ["closed"])
               + (["untriaged"] if t.get("follow_up") and untriaged(t) else []))
    marks = ('<span class="dot"></span>' if t["live"] else "") + ('<span class="own"></span>' if t["owner_step"] else "")
    pulls = "".join(
        f'<a class="pull {esc(p["state"].lower())}" href="{esc(p["url"])}" target="_blank" rel="noreferrer" '
        f'title="pull request #{p["number"]}, {esc(p["state"].lower())}{", draft" if p.get("isDraft") else ""}">PR</a>'
        for p in t["pulls"]
    )
    return (f'<span class="{" ".join(classes)}">{marks}<a href="{esc(t["url"])}" target="_blank" rel="noreferrer" '
            f'title="{esc(t["title"])}">#{t["number"]}</a>{pulls}</span>')


BADGE = {"done": "Done", "running": "Running", "ready": "Ready", "waiting": "Waits", "stopped": "Stopped", "triage": "Needs triage"}
TRIAGE_THREADS: dict[str, float] = {}  # lane id -> when its triage thread was started, while this server runs


def lane_card(lane: dict, tickets: dict, runs: list[dict], chain: set[int]) -> str:
    state = lane_state(lane, tickets, runs)
    rows = "".join(
        '<div class="row">' + ('<span class="arrow">→</span>' if i else "") + "".join(chip(tickets[n], chain) for n in row) + "</div>"
        for i, row in enumerate(ranks(lane, tickets))
    )
    left = sum(1 for n in lane["tickets"] if n in tickets and tickets[n]["open"])
    count = f'{len(lane["tickets"]) - left} of {len(lane["tickets"])} closed'
    lines = []
    if state["status"] == "waiting":
        lines.append("Waits on " + ", ".join([f"#{n}" for n in state["waits"]] + [l["title"] for l in state["after"]]) + ".")
    if state["missing"]:
        lines.append(("Not found among the follow-ups: " if lane.get("kind") == "follow-ups" else "Not under the spec any more: ") + ", ".join(f"#{n}" for n in state["missing"]) + ".")
    last = state["run"]
    if last is not None:
        detail = f': {esc(last["detail"])}' if last.get("detail") else ""
        lines.append(f'Run <code>{esc(last["runId"][:8])}</code> {esc(last["status"])}{detail}')
    buttons = ""
    takes = buildable(lane, tickets)
    if state["status"] == "ready" and lane.get("kind") == "follow-ups":
        again = "Its last run ended with tickets open. " if last is not None else ""
        lines.append(f"{again}Start takes " + ", ".join(f"#{n}" for n in takes) + ", one at a time.")
    if state["to_triage"]:
        lines.append("Needs triage before it is built: " + ", ".join(f"#{n}" for n in state["to_triage"]) + ".")
        if lane["id"] in TRIAGE_THREADS:
            lines.append(f'A triage thread was started at {time.strftime("%H:%M", time.localtime(TRIAGE_THREADS[lane["id"]]))}: '
                         f'answer it in "{esc(triage_title(lane))}".')
    act = []
    if state["status"] == "ready":
        act += [f'<button class="go" data-start="{esc(lane["id"])}">Start this lane</button>',
                f'<button data-dry="{esc(lane["id"])}">Dry run</button>']
    if state["to_triage"] and lane["id"] not in TRIAGE_THREADS:
        act.append(f'<button data-triage="{esc(lane["id"])}">Triage ' + ", ".join(f"#{n}" for n in state["to_triage"]) + "</button>")
    if act:
        buttons = '<div class="act">' + "".join(act) + "</div>"
    if state["status"] == "stopped":
        lines.append(f"Its run ended with tickets still open. Go on in its thread, {esc(run_title(lane))}.")
    note = f'<p>{esc(lane["note"])}</p>' if lane["note"] else ""
    return (f'<div class="lane {state["status"]}"><div class="top"><h4>{esc(lane["title"])}</h4>'
            f'<span class="badge {state["status"]}">{BADGE[state["status"]]}</span></div>{note}'
            f'<p class="count">{count}</p>{rows}'
            + "".join(f'<p class="needs">{line}</p>' for line in lines) + buttons + "</div>")


def board() -> str:
    spec, tickets_problem = TICKETS.get()
    runs, runs_problem = RUNS.get()
    problems = "".join(
        f'<div class="problem">{esc(what)} could not be read at {esc(problem)}. What is below is the last good read.</div>'
        for what, problem in (("GitHub", tickets_problem), ("T3's runs", runs_problem)) if problem
    )
    if spec is None:
        return problems + '<div class="problem">Nothing has been read from GitHub yet.</div>'
    tickets, runs = spec["tickets"], runs or []
    chain = longest_chain(tickets)
    placed = {n for lane in LANES for n in lane["tickets"]}
    unplaced = sorted(n for n, t in tickets.items() if n not in placed and (t["open"] or not t["follow_up"]))
    of_spec = [t for t in tickets.values() if not t["follow_up"]]
    closed = sum(1 for t in of_spec if not t["open"])
    follow = [t for t in tickets.values() if t["follow_up"]]
    out = [problems, f'<div class="summary"><b>{esc(spec["title"])}</b> <span>spec #{SPEC}</span><br>'
           f'{closed} of {len(of_spec)} tickets closed · '
           f'{sum(1 for t in follow if not t["open"])} of {len(follow)} follow-ups closed · '
           f'longest chain left: {len(chain)} tickets · '
           f'GitHub read at {time.strftime("%H:%M:%S", time.localtime(spec["read_at"]))}</div>']
    for i, step in enumerate(CONFIG["steps"], 1):
        last = i == len(CONFIG["steps"]) and not unplaced
        cards = "".join(lane_card(lane, tickets, runs, set(chain)) for lane in step["lanes"])
        note = f' <small>{esc(step["note"])}</small>' if step["note"] else ""
        out.append(f'<div class="step"><div class="rail"><div class="num">{i}</div>{"" if last else "<div class=line></div>"}</div>'
                   f'<div class="body"><div class="head">{esc(step["title"])}{note}</div><div class="lanes">{cards}</div></div></div>')
    if unplaced:
        chips = "".join(chip(tickets[n], set(chain)) for n in unplaced)
        out.append(f'<div class="step"><div class="rail"><div class="num">?</div></div><div class="body">'
                   f'<div class="head">In no lane <small>add them to lanes.json</small></div>'
                   f'<div class="lanes"><div class="lane waiting"><div class="row">{chips}</div></div></div></div></div>')
    return "".join(out)


def triage_title(lane: dict) -> str:
    return f"Triage: {lane['title']} lane of spec #{SPEC}"


def triage(lane_id: str) -> tuple[int, dict]:
    with STARTING:
        lane = next((l for l in LANES if l["id"] == lane_id), None)
        if lane is None or lane.get("kind") != "follow-ups":
            return 404, {"problem": f"No follow-up lane named {lane_id}."}
        if lane_id in TRIAGE_THREADS:
            return 409, {"problem": f'A triage thread for {lane["title"]} was already started: "{triage_title(lane)}".'}
        TICKETS.at = 0.0
        spec, problem = TICKETS.get()
        if spec is None or problem:
            return 503, {"problem": f"GitHub could not be read, so nothing was started: {problem}"}
        numbers = [n for n in lane["tickets"] if n in spec["tickets"] and untriaged(spec["tickets"][n])]
        if not numbers:
            return 409, {"problem": f"{lane['title']} has no ticket waiting for triage."}
        listed = ", ".join(f"#{n}" for n in numbers)
        message = "\n".join([
            f"/foresight:triage Let's look at {listed}.",
            "",
            f'They are follow-ups from reviews, in the lane "{lane["title"]}" of the lane graph of spec #{SPEC}. '
            "That lane builds only tickets labelled triage:ready-for-agent or triage:ready-for-human, so each needs a state "
            "before it is built. Take them one at a time with the owner. Do not build any of them here.",
        ])
        said = run(T3, "thread", "start", CONFIG["project"], "-", "--json", "--title", triage_title(lane),
                   "--provider", "personal", "--model", "claude-opus-5-5", "--option", "effort=high", input=message)
        TRIAGE_THREADS[lane_id] = time.time()
        return 202, {"lane": lane_id, "triage": numbers, **json.loads(said or "{}")}


def hook_url() -> str:
    origin = json.loads((T3_HOME / "userdata" / "server-runtime.json").read_text())["origin"]
    hooks = json.loads(run(T3, "workflow", "hooks", "--json"))
    hooks = hooks if isinstance(hooks, list) else hooks.get("hooks", [])
    path = next((h["path"] for h in hooks if h["workflow"] == WORKFLOW), None)
    if path is None:
        raise RuntimeError(f"T3 has no workflow named {WORKFLOW}. Run install.sh, and check Settings > Labs > Workflows.")
    return origin + path


STARTING = threading.RLock()  # two clicks at once must not both find a follow-up lane ready


def start(lane_id: str, dry: bool) -> tuple[int, dict]:
    with STARTING:
        return start_locked(lane_id, dry)


def start_locked(lane_id: str, dry: bool) -> tuple[int, dict]:
    lane = next((l for l in LANES if l["id"] == lane_id), None)
    if lane is None:
        return 404, {"problem": f"No lane named {lane_id}."}
    TICKETS.at = RUNS.at = 0.0  # decide on a fresh read
    spec, problem = TICKETS.get()
    runs, _ = RUNS.get()
    if spec is None or problem:
        return 503, {"problem": f"GitHub could not be read, so nothing was started: {problem}"}
    state = lane_state(lane, spec["tickets"], runs or [])
    if state["status"] != "ready":
        return 409, {"problem": f"{lane['title']} is not ready (its state: {state['status']}). Nothing was started."}
    takes = buildable(lane, spec["tickets"])
    every = spec["tickets"]
    if lane.get("kind") == "follow-ups":
        # In the lane's order, open ones only. A run of the lane is keyed by how many came
        # before it, so a lane whose run ended early can start again.
        tickets = takes  # triaged and open, in the lane's order
        others = []
        branch = f"e{CONFIG['epic']}/{lane['id']}"
        key = f"followups:{SPEC}:{lane['id']}:{state['runs']}"
    else:
        tickets = [n for n in lane["tickets"] if n in every]
        others = sorted(n for n, t in every.items() if not t["follow_up"] and n not in tickets)
        branch = f"e{CONFIG['epic']}/{SPEC}-{lane['id']}"
        key = f"lane:{SPEC}:{lane['id']}"
    ask = {"lane": lane["id"], "title": run_title(lane), "kind": lane.get("kind", "spec"), "tickets": tickets, "others": others,
           "spec": SPEC, "project": CONFIG["project"], "branch": branch, "key": key, "dryRun": dry, "nonce": str(time.time_ns())}
    request = urllib.request.Request(hook_url(), data=json.dumps(ask).encode(), method="POST",
                                     headers={"content-type": "text/plain"})
    with urllib.request.urlopen(request, timeout=20) as answer:
        said = json.loads(answer.read() or b"{}")
    RUNS.at = 0.0
    return 202, {"lane": lane["id"], "dryRun": dry, **said}


PAGE = """<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Lanes of spec #__SPEC__</title>
<style>
  /* Dark only, in the colours of the first graph: the owner preferred them (2026-12-02). */
  :root { color-scheme: dark; --bg:#0b0b0c; --fg:#ededed; --muted:#9a9a9f; --card:#141416; --border:#2a2a2e; --primary:#3b6ef5;
    --ok:#4ade80; --warn:#f59e0b; --info:#3b82f6; --bad:#dc2626; --code:#101012; --radius:10px; }
  html { background: var(--bg); } body { margin: 16px auto; padding: 0 16px; max-width: 780px; color: var(--fg);
    font: 13px/1.4 system-ui, sans-serif; }
  a { color: inherit; text-decoration: none; } a:hover { text-decoration: underline; }
  .proto, .problem { font-size: 12px; border: 1px solid var(--warn); border-radius: var(--radius); padding: 6px 10px; margin-bottom: 10px; }
  .proto { background: #2a1d05; color: #fbbf24; }
  .problem { border-color: var(--bad); }
  .summary { margin-bottom: 10px; color: var(--muted); } .summary b { color: var(--fg); font-size: 14px; }
  .legend { display: flex; flex-wrap: wrap; gap: 6px 16px; margin-bottom: 14px; color: var(--muted); font-size: 12px; align-items: center; }
  .legend span { display: inline-flex; align-items: center; gap: 6px; }
  .step { display: grid; grid-template-columns: 22px 1fr; gap: 0 10px; }
  .rail { display: flex; flex-direction: column; align-items: center; }
  .num { width: 22px; height: 22px; border-radius: 50%; border: 1px solid var(--border); display: flex; align-items: center;
    justify-content: center; font-size: 11px; color: var(--muted); flex: none; }
  .line { width: 1px; flex: 1; background: var(--border); min-height: 10px; }
  .body { padding-bottom: 14px; min-width: 0; } .head { font-weight: 600; margin: 2px 0 6px; }
  .head small { font-weight: 400; color: var(--muted); margin-left: 6px; }
  .lanes { display: flex; flex-wrap: wrap; gap: 8px; }
  .lane { flex: 1 1 190px; background: var(--card); border: 1px solid var(--border); border-radius: var(--radius); padding: 10px 12px; min-width: 0; }
  .lane.done { opacity: .6; } .lane.ready { border-color: var(--ok); } .lane.running { border-color: var(--info); }
  .top { display: flex; justify-content: space-between; align-items: baseline; gap: 8px; }
  .lane h4 { margin: 0 0 2px; font-size: 13px; } .lane p { margin: 0 0 4px; font-size: 12px; color: var(--muted); }
  .badge { font-size: 11px; padding: 0 7px; border-radius: 999px; border: 1px solid var(--border); color: var(--muted); white-space: nowrap; }
  .badge.ready { color: var(--ok); border-color: var(--ok); } .badge.running { color: var(--info); border-color: var(--info); }
  .badge.stopped { color: var(--warn); border-color: var(--warn); } .badge.done { color: var(--muted); }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 4px; margin-top: 4px; } .arrow { color: var(--muted); font-size: 12px; }
  .chip { font: 12px ui-monospace, monospace; padding: 1px 6px; border-radius: 6px; border: 1px solid var(--border); background: var(--bg);
    display: inline-flex; align-items: center; gap: 4px; white-space: nowrap; }
  .chip.crit { border-color: var(--primary); box-shadow: inset 0 0 0 1px var(--primary); font-weight: 600; }
  .chip.closed { opacity: .55; text-decoration: line-through; }
  .chip.untriaged { border-style: dashed; border-color: var(--warn); }
  .badge.triage { color: var(--warn); border-color: var(--warn); }
  .pull { font: 10px system-ui, sans-serif; padding: 0 4px; border-radius: 4px; border: 1px solid var(--border); text-decoration: none; }
  .pull.open { color: var(--ok); border-color: var(--ok); } .pull.merged { color: var(--primary); border-color: var(--primary); }
  .dot { width: 6px; height: 6px; border-radius: 50%; background: var(--info); display: inline-block; }
  .own { width: 0; height: 0; border-left: 4px solid transparent; border-right: 4px solid transparent; border-bottom: 7px solid var(--warn); display: inline-block; }
  .needs { margin-top: 6px !important; } code { font: 12px ui-monospace, monospace; }
  .act { display: flex; flex-wrap: wrap; gap: 6px; margin-top: 10px; }
  button { font: inherit; font-size: 12px; padding: 4px 10px; border-radius: 6px; border: 1px solid var(--border); background: var(--card);
    color: var(--fg); cursor: pointer; }
  button.go { background: var(--primary); color: #fff; border-color: var(--primary); }
  button.armed { background: var(--bad); border-color: var(--bad); color: #fff; } button:disabled { opacity: .5; cursor: default; }
  #log { font: 12px ui-monospace, monospace; white-space: pre-wrap; background: var(--code); border: 1px solid var(--border);
    border-radius: var(--radius); padding: 8px 10px; margin-top: 4px; display: none; }
  #stamp { color: var(--muted); font-size: 12px; margin-top: 10px; }
</style></head><body>
<div class="proto">Prototype. "Start this lane" starts real work: a coordinator on Opus that takes the lane's tickets to one pull request. A follow-up lane takes its tickets one at a time, a pull request each, and waits for each merge.</div>
<div class="legend">
  <span><span class="chip crit">#n</span> on the longest chain left</span>
  <span><span class="chip"><span class="dot"></span>#n</span> needs the live test deployment</span>
  <span><span class="chip"><span class="own"></span>#n</span> the owner has a step at merge</span>
  <span><span class="chip closed">#n</span> closed</span>
  <span><span class="chip untriaged">#n</span> needs triage before it is built</span>
</div>
<div id="board">__BOARD__</div>
<div id="log"></div>
<div id="stamp"></div>
<script>
  const board = document.getElementById("board"), log = document.getElementById("log"), stamp = document.getElementById("stamp");
  let armed = null, busy = false, lines = [];
  const say = (line) => { lines.push(new Date().toLocaleTimeString() + "  " + line); log.style.display = "block"; log.textContent = lines.join("\\n"); };
  const refresh = async () => {
    if (armed !== null || busy) return;
    try {
      const answer = await fetch("/board");
      if (answer.headers.get("x-page-version") !== "__VERSION__") { location.reload(); return; }
      if (answer.ok && armed === null && !busy) board.innerHTML = await answer.text();
      stamp.textContent = "Page refreshed at " + new Date().toLocaleTimeString() + ". It asks again every 30 seconds.";
    } catch (error) { stamp.textContent = "The page's server did not answer at " + new Date().toLocaleTimeString() + "."; }
  };
  const triage = async (lane) => {
    busy = true;
    try {
      const answer = await fetch("/triage", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ lane }) });
      say("triage " + lane + "  HTTP " + answer.status + "  " + await answer.text());
    } catch (error) { say("triage " + lane + "  not sent: " + error); }
    busy = false;
    refresh();
  };
  const send = async (lane, dryRun) => {
    busy = true;
    try {
      const answer = await fetch("/start", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ lane, dryRun }) });
      say((dryRun ? "dry run " : "start ") + lane + "  HTTP " + answer.status + "  " + await answer.text());
    } catch (error) { say((dryRun ? "dry run " : "start ") + lane + "  not sent: " + error); }
    busy = false;
    refresh();
  };
  board.addEventListener("click", (event) => {
    const button = event.target.closest("button");
    if (button === null) return;
    if (button.dataset.dry) return send(button.dataset.dry, true);
    if (button.dataset.triage) { button.disabled = true; return triage(button.dataset.triage); }
    if (!button.dataset.start) return;
    if (armed !== button) {
      armed = button; button.classList.add("armed"); button.textContent = "Click again to start real work";
      setTimeout(() => { if (armed === button) { armed = null; refresh(); } }, 6000);
      return;
    }
    armed = null; button.disabled = true; send(button.dataset.start, false);
  });
  setInterval(refresh, 30000);
  stamp.textContent = "Page loaded at " + new Date().toLocaleTimeString() + ". It asks again every 30 seconds.";
</script></body></html>
"""


class Handler(BaseHTTPRequestHandler):
    def reply(self, status: int, body: str, kind: str = "text/html; charset=utf-8") -> None:
        data = body.encode()
        self.send_response(status)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(data)))
        self.send_header("cache-control", "no-store")
        self.send_header("x-page-version", PAGE_VERSION)
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self) -> None:
        if self.path == "/":
            self.reply(200, PAGE.replace("__SPEC__", str(SPEC)).replace("__VERSION__", PAGE_VERSION).replace("__BOARD__", board()))
        elif self.path == "/board":
            self.reply(200, board())
        else:
            self.reply(404, "not found", "text/plain")

    def do_POST(self) -> None:
        # Only this page may start a lane: another site's page cannot send this origin,
        # and cannot send JSON here without a preflight this server never answers.
        ours = {f"http://127.0.0.1:{PORT}", f"http://localhost:{PORT}"}
        if self.path not in ("/start", "/triage") or self.headers.get("origin") not in ours or \
                not (self.headers.get("content-type") or "").startswith("application/json"):
            return self.reply(403, json.dumps({"problem": "Only the lane page may start a lane."}), "application/json")
        try:
            ask = json.loads(self.rfile.read(int(self.headers.get("content-length") or 0)) or b"{}")
            if self.path == "/triage":
                status, said = triage(str(ask.get("lane")))
            else:
                status, said = start(str(ask.get("lane")), ask.get("dryRun") is True)
        except Exception as error:
            status, said = 500, {"problem": (getattr(error, "stderr", "") or str(error)).strip()[:300]}
        self.reply(status, json.dumps(said), "application/json")

    def log_message(self, format: str, *args) -> None:  # one line per request is noise in the journal
        if args and str(args[1] if len(args) > 1 else "").startswith(("4", "5")):
            sys.stderr.write("%s %s\n" % (self.address_string(), format % args))


if __name__ == "__main__":
    print(f"lanes of spec #{SPEC} at http://127.0.0.1:{PORT}/", flush=True)
    ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
