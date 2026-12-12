#!/usr/bin/env python3
"""The lanes board: a plan's lanes of tickets, drawn from what GitHub and T3 say now.

  lanes.py check                 check the plan, and say what is wrong with it
  lanes.py status [--json]       print each lane's state
  lanes.py serve [--port N]      serve the board on 127.0.0.1
  lanes.py start LANE [--dry-run] [--print-request]
                                 start a lane's run of the lane workflow
  lanes.py triage LANE           start a triage thread on a follow-up lane's untriaged tickets

Every command takes --plan (default: .claude/lanes.json of the main checkout of the
repository this file is in, which git ignores: each person keeps their own; copy
lanes.example.json beside this file to start one) and --project (the T3 project's folder; default: the main checkout of the
repository the plan is in). status, serve and start also take --github-file and
--runs-file, which read a saved answer of GitHub's query and of `t3 workflow list
--json` in place of asking them.

The plan names the repository, its specs, the port, the T3 workflow, the provider
instance, the model and the branch prefix; SKILL.md beside this file describes it.
The server reads the plan again whenever the file changes, and an open page reloads
itself when the plan or this file has changed.

A start puts lane-workflow.mjs in the workflows folder of the T3 home first, when the
copy there differs, so nothing has to be installed. FORESIGHT_HOME names the foresight
checkout the lanes read the process from (default: ~/ghq/github.com/zeroae/foresight).

The hook that starts the workflow holds a secret. It is read from `t3 workflow hooks`
when a lane starts, and never written to a file or sent to the page.

Only the standard library, `gh` and `t3`.
"""

from __future__ import annotations

import argparse
import hashlib
import html
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
T3_BIN = os.environ.get("T3_BIN", "t3")
GH_BIN = os.environ.get("GH_BIN", "gh")
T3_HOME = Path(os.environ.get("T3CODE_HOME", Path.home() / ".t3"))
FORESIGHT = Path(os.environ.get("FORESIGHT_HOME", Path.home() / "ghq" / "github.com" / "zeroae" / "foresight"))

KINDS = {"spec", "follow-ups", "owner"}
# A ticket's `Models:` line (foresight:to-tickets) names a model by its family, ranked
# here from the highest; a plan's "modelIds" gives the id a family has on its provider.
FAMILIES = ("fable", "opus", "sonnet", "haiku")
EFFORTS = ("max", "xhigh", "high", "medium", "low")
MODEL_IDS = {"fable": "claude-fable-5-2", "opus": "claude-opus-5-5", "sonnet": "claude-sonnet-5-5", "haiku": "claude-haiku-5-5"}
MODELS_LINE = re.compile(r"^Models:(.*)$", re.M)
BUILD_PART = re.compile(rf"^\s*build[^:]*:\s*({'|'.join(FAMILIES)})\s+({'|'.join(EFFORTS)})\b")
TRIAGED = {"triage:ready-for-agent", "triage:ready-for-human"}
UNFINISHED = {"running", "waiting", "paused"}
TICKETS_EVERY = 30  # seconds between reads of GitHub
RUNS_EVERY = 10  # seconds between reads of T3's runs


# ---------------------------------------------------------------- the plan


class PlanError(ValueError):
    """The plan file is not one this program can draw; the message lists every problem."""


def problems(plan: object) -> list[str]:
    """What is wrong with a plan, each a sentence; an empty list when nothing is."""
    if not isinstance(plan, dict):
        return ["The plan is not a JSON object."]
    out = []
    text = {"repository", "workflow", "provider", "model", "effort", "dryRunModel", "branchPrefix"}
    for key in sorted(text):
        if not isinstance(plan.get(key), str) or not plan.get(key):
            out.append(f'"{key}" is not a string.')
    if isinstance(plan.get("repository"), str) and not re.fullmatch(r"[\w.-]+/[\w.-]+", plan["repository"]):
        out.append('"repository" is not OWNER/NAME.')
    for key in ("workflow", "provider", "model", "effort", "dryRunModel"):
        if isinstance(plan.get(key), str) and not re.fullmatch(r"[\w.-]+", plan[key]):
            out.append(f'"{key}" holds more than letters, digits, ".", "_" and "-".')
    if not isinstance(plan.get("port"), int) or not 1024 <= plan["port"] <= 65535:
        out.append('"port" is not a number from 1024 to 65535.')
    specs = plan.get("specs")
    if not isinstance(specs, list) or not specs or not all(isinstance(n, int) for n in specs):
        out.append('"specs" is not a list of issue numbers.')
        specs = []
    if plan.get("spec") not in specs:
        out.append('"spec", the spec of a lane that names none, is not one of "specs".')
    labels = plan.get("followUpLabels", [])
    if not isinstance(labels, list) or not all(isinstance(l, str) for l in labels):
        out.append('"followUpLabels" is not a list of labels.')
    for key, pattern in (plan.get("marks") or {}).items():
        if key not in ("live", "ownerStep"):
            out.append(f'"marks" has "{key}"; it takes "live" and "ownerStep".')
        else:
            try:
                re.compile(pattern)
            except (re.error, TypeError):
                out.append(f'"marks.{key}" is not a regular expression.')
    ids = plan.get("modelIds", {})
    if not isinstance(ids, dict) or not all(k in FAMILIES and isinstance(v, str) and re.fullmatch(r"[\w.-]+", v)
                                            for k, v in ids.items()):
        out.append(f'"modelIds" does not map a family ({", ".join(FAMILIES)}) to a model\'s id.')
    rules = plan.get("rules", [])
    if not isinstance(rules, list) or not all(isinstance(r, str) for r in rules):
        out.append('"rules" is not a list of sentences.')
    steps = plan.get("steps")
    if not isinstance(steps, list) or not steps:
        return out + ['"steps" is not a list of steps.']
    seen: dict[str, str] = {}
    placed: dict[int, str] = {}
    lanes = []
    for i, step in enumerate(steps, 1):
        if not isinstance(step, dict) or not isinstance(step.get("title"), str) or not isinstance(step.get("lanes"), list) \
                or not step["lanes"]:
            out.append(f"Step {i} has no title or no lanes.")
            continue
        for lane in step["lanes"]:
            if not isinstance(lane, dict) or not isinstance(lane.get("id"), str) or not re.fullmatch(r"[a-z0-9][a-z0-9-]*", lane["id"]):
                out.append(f'Step {i} ("{step["title"]}") has a lane whose "id" is not lower case letters, digits and "-".')
                continue
            name = lane["id"]
            lanes.append(lane)
            if name in seen:
                out.append(f'Two lanes are named "{name}".')
            seen[name] = step["title"]
            if not isinstance(lane.get("title"), str) or not lane["title"]:
                out.append(f'Lane "{name}" has no title.')
            if lane.get("kind", "spec") not in KINDS:
                out.append(f'Lane "{name}" is of kind "{lane.get("kind")}"; a kind is {", ".join(sorted(KINDS))}.')
            if "spec" in lane and lane["spec"] not in specs:
                out.append(f'Lane "{name}" builds spec {lane["spec"]}, which is not one of "specs".')
            tickets = lane.get("tickets")
            if not isinstance(tickets, list) or not tickets or not all(isinstance(n, int) and n > 0 for n in tickets):
                out.append(f'Lane "{name}" has no list of ticket numbers.')
                continue
            for n in tickets:
                if n in placed:
                    out.append(f'#{n} is in two lanes, "{placed[n]}" and "{name}".')
                placed[n] = name
            if not isinstance(lane.get("note", ""), str):
                out.append(f'Lane "{name}"\'s note is not a sentence.')
    for lane in lanes:
        after = lane.get("after", [])
        if not isinstance(after, list):
            out.append(f'Lane "{lane["id"]}"\'s "after" is not a list of lanes.')
            continue
        for other in after:
            if other not in seen:
                out.append(f'Lane "{lane["id"]}" waits after "{other}", which no lane is named.')
            elif other == lane["id"]:
                out.append(f'Lane "{lane["id"]}" waits after itself.')
    return out


class Plan:
    """A checked plan, with what the board asks of it."""

    def __init__(self, data: dict, text: bytes = b""):
        wrong = problems(data)
        if wrong:
            raise PlanError("\n".join(wrong))
        self.data, self.text = data, text
        self.owner, self.name = data["repository"].split("/")
        self.specs: list[int] = data["specs"]
        self.steps: list[dict] = data["steps"]
        self.lanes: list[dict] = [lane for step in self.steps for lane in step["lanes"]]
        self.model_ids: dict[str, str] = {**MODEL_IDS, **data.get("modelIds", {})}
        marks = data.get("marks") or {}
        self.live = re.compile(marks["live"], re.I) if "live" in marks else None
        self.owner_step = re.compile(marks["ownerStep"], re.M) if "ownerStep" in marks else None

    @classmethod
    def read(cls, path: Path) -> "Plan":
        text = path.read_bytes()
        try:
            data = json.loads(text)
        except json.JSONDecodeError as error:
            raise PlanError(f"{path} is not JSON: {error}") from None
        return cls(data, text)

    def __getitem__(self, key: str):
        return self.data[key]

    def lane(self, lane_id: str) -> dict | None:
        return next((l for l in self.lanes if l["id"] == lane_id), None)

    def spec_of(self, lane: dict) -> int:
        return lane.get("spec", self.data["spec"])

    def build_model(self, build: tuple[str, str] | None) -> dict:
        """The model's id and the effort a ticket is built on: its `Models:` line's build, else the plan's."""
        if build is None:
            return {"model": self.data["model"], "effort": self.data["effort"]}
        return {"model": self.model_ids[build[0]], "effort": build[1]}

    def rank(self, model_id: str) -> int:
        """Where a model's id stands among the families; one the plan names alone stands as opus, foresight's default."""
        return next((FAMILIES.index(f) for f, i in self.model_ids.items() if i == model_id), FAMILIES.index("opus"))

    def run_title(self, lane: dict) -> str:
        """The title the workflow gives a lane's run. The board finds a lane's runs by it."""
        return f"{lane['title']} lane of spec #{self.spec_of(lane)}"

    def triage_title(self, lane: dict) -> str:
        return f"Triage: {self.run_title(lane)}"

    def query(self) -> str:
        """Each spec's sub-issues, each ticket the plan names (so a ticket with no label and no
        spec is still read) and the labelled follow-ups."""
        specs = "\n".join(f"    s{n}: issue(number: {n}) {{ title subIssues(first: 100) {{ nodes {{ ...ticket }} }} }}"
                          for n in self.specs)
        named = sorted({n for lane in self.lanes for n in lane["tickets"]})
        loose = "\n".join(f"    t{n}: issue(number: {n}) {{ ...ticket }}" for n in named)
        return (FRAGMENT + "query($owner: String!, $name: String!, $followups: String!) {\n"
                "  repository(owner: $owner, name: $name) {\n" + specs + "\n" + loose + "\n  }\n"
                "  search(query: $followups, type: ISSUE, first: 100) { nodes { ...ticket } }\n}\n")

    def follow_up_search(self) -> str:
        labels = self.data.get("followUpLabels", ["origin:review", "origin:retro"])
        quoted = ",".join(f'"{l}"' for l in labels)
        return f"repo:{self.data['repository']} is:issue label:{quoted}" if labels else f"repo:{self.data['repository']} is:issue label:no-follow-ups"


FRAGMENT = """
fragment ticket on Issue {
  number title state body url
  labels(first: 20) { nodes { name } }
  blockedBy(first: 50) { nodes { number state } }
  closedByPullRequestsReferences(first: 5, includeClosedPrs: true) {
    nodes { number state url isDraft }
  }
}
"""


# ---------------------------------------------------------------- what GitHub and T3 say


def build_model(body: str) -> tuple[str, str] | None:
    """The family and effort a ticket's `Models:` line names for its build: on each axis the
    highest of its `build` parts, since the line is a floor. None when it names no build."""
    line = MODELS_LINE.search(body)
    parts = [m.groups() for part in (line.group(1).split(";") if line else []) if (m := BUILD_PART.match(part))]
    if not parts:
        return None
    return min((f for f, _ in parts), key=FAMILIES.index), min((e for _, e in parts), key=EFFORTS.index)


def tickets_from(answer: dict, plan: Plan) -> dict:
    """The tickets of GitHub's answer to plan.query(), by number, with the specs' titles."""
    repo = answer["repository"]
    found: list[tuple[dict, int | None]] = []
    for n in plan.specs:
        found += [(node, n) for node in (repo.get(f"s{n}") or {}).get("subIssues", {}).get("nodes", [])]
    found += [(node, None) for key, node in repo.items() if key.startswith("t") and node]
    found += [(node, None) for node in answer.get("search", {}).get("nodes", []) if node]
    tickets: dict[int, dict] = {}
    for node, spec in found:
        if node["number"] in tickets:
            continue  # a spec's own read comes first, so its tickets are not follow-ups
        body = node.get("body") or ""
        tickets[node["number"]] = {
            "follow_up": spec is None,
            "spec": spec,
            "number": node["number"],
            "title": node["title"],
            "url": node["url"],
            "open": node["state"] == "OPEN",
            "blockers": [b["number"] for b in node["blockedBy"]["nodes"]],
            "open_blockers": [b["number"] for b in node["blockedBy"]["nodes"] if b["state"] == "OPEN"],
            "pulls": node["closedByPullRequestsReferences"]["nodes"],
            "labels": [l["name"] for l in node["labels"]["nodes"]],
            "live": bool(plan.live and plan.live.search(body)),
            "owner_step": bool(plan.owner_step and plan.owner_step.search(body)),
            "build": build_model(body),
        }
    titles = {n: (repo.get(f"s{n}") or {}).get("title", f"spec #{n}") for n in plan.specs}
    return {"titles": titles, "tickets": tickets, "read_at": time.time()}


def runs_from(listed: object, plan: Plan) -> list[dict]:
    """The lane workflow's runs, out of `t3 workflow list --json`."""
    listed = listed if isinstance(listed, list) else (listed or {}).get("runs", [])
    return [r for r in listed if r.get("workflow", plan["workflow"]) == plan["workflow"]]


def run(*cmd: str, input: str | None = None) -> str:
    return subprocess.run(cmd, check=True, capture_output=True, text=True, timeout=30, input=input).stdout


class Live:
    """GitHub and T3 as they are: the adapter that asks them."""

    def github(self, plan: Plan) -> dict:
        out = run(GH_BIN, "api", "graphql", "-f", f"query={plan.query()}", "-F", f"owner={plan.owner}",
                  "-F", f"name={plan.name}", "-f", f"followups={plan.follow_up_search()}")
        return json.loads(out)["data"]

    def runs(self, plan: Plan) -> object:
        return json.loads(run(T3_BIN, "workflow", "list", "--json"))


class Saved(Live):
    """Saved answers of GitHub and T3, read from files: the adapter of the tests and of a look offline."""

    def __init__(self, github: str | None, runs: str | None):
        self.github_file, self.runs_file = github, runs

    def github(self, plan: Plan) -> dict:
        if self.github_file is None:
            return super().github(plan)
        data = json.loads(Path(self.github_file).read_text())
        return data.get("data", data)

    def runs(self, plan: Plan) -> object:
        return super().runs(plan) if self.runs_file is None else json.loads(Path(self.runs_file).read_text())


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

    def forget(self) -> None:
        self.at = 0.0


# ---------------------------------------------------------------- lanes' states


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


def lane_state(plan: Plan, lane: dict, tickets: dict, runs: list[dict]) -> dict:
    """A lane's state: done, running, stopped, waiting, yours (a person's step), triage or ready."""
    mine = [tickets[n] for n in lane["tickets"] if n in tickets]
    missing = [n for n in lane["tickets"] if n not in tickets]
    inside = set(lane["tickets"])
    waits = sorted({b for t in mine if t["open"] for b in t["open_blockers"] if b not in inside})
    after = [l for l in plan.lanes if l["id"] in lane.get("after", []) and not lane_done(l, tickets)]
    lane_runs = [r for r in runs if r.get("title") == plan.run_title(lane)]
    lane_runs.sort(key=lambda r: r.get("startedAt") or "", reverse=True)
    last = lane_runs[0] if lane_runs else None
    kind = lane.get("kind", "spec")
    if mine and not any(t["open"] for t in mine):
        status = "done"
    elif last is not None and last.get("status") in UNFINISHED:
        status = "running"
    elif last is not None and kind != "follow-ups":
        # The run ended and the lane did not: its thread is where the work is. The same
        # lane is the same run (the workflow's key), so a second start would do nothing.
        status = "stopped"
    elif waits or after:
        status = "waiting"
    elif kind == "owner":
        status = "yours"  # a person's step: the board shows when it is theirs, and starts nothing
    elif kind == "follow-ups" and not buildable(lane, tickets):
        status = "triage"
    else:
        status = "ready"  # a follow-up lane whose run ended early starts again from its first open ticket
    to_triage = [n for n in lane["tickets"] if n in tickets and untriaged(tickets[n])] if kind == "follow-ups" else []
    return {"status": status, "waits": waits, "after": after, "run": last, "missing": missing, "runs": len(lane_runs),
            "to_triage": to_triage, "takes": buildable(lane, tickets)}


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


def unplaced(plan: Plan, tickets: dict) -> list[int]:
    """Open tickets the plan puts in no lane."""
    placed = {n for lane in plan.lanes for n in lane["tickets"]}
    return sorted(n for n, t in tickets.items() if n not in placed and t["open"])


# ---------------------------------------------------------------- the board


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


BADGE = {"done": "Done", "running": "Running", "ready": "Ready", "waiting": "Waits", "stopped": "Stopped",
         "triage": "Needs triage", "yours": "The owner's step"}


def lane_card(plan: Plan, lane: dict, tickets: dict, runs: list[dict], chain: set[int], triaging: dict[str, float]) -> str:
    state = lane_state(plan, lane, tickets, runs)
    kind = lane.get("kind", "spec")
    rows = "".join(
        '<div class="row">' + ('<span class="arrow">→</span>' if i else "") + "".join(chip(tickets[n], chain) for n in row) + "</div>"
        for i, row in enumerate(ranks(lane, tickets))
    )
    left = sum(1 for n in lane["tickets"] if n in tickets and tickets[n]["open"])
    count = f'{len(lane["tickets"]) - left} of {len(lane["tickets"])} closed'
    lines = []
    if state["status"] == "waiting":
        lines.append("Waits on " + ", ".join([f"#{n}" for n in state["waits"]] + [esc(l["title"]) for l in state["after"]]) + ".")
    if state["missing"]:
        lines.append(("Not found among the follow-ups: " if kind == "follow-ups" else "Not under the spec any more: ")
                     + ", ".join(f"#{n}" for n in state["missing"]) + ".")
    last = state["run"]
    if last is not None:
        detail = f': {esc(last["detail"])}' if last.get("detail") else ""
        lines.append(f'Run <code>{esc(last["runId"][:8])}</code> {esc(last["status"])}{detail}')
    if state["status"] == "ready" and kind == "follow-ups":
        again = "Its last run ended with tickets open. " if last is not None else ""
        lines.append(f"{again}Start takes " + ", ".join(f"#{n}" for n in state["takes"]) + ", one at a time.")
    if state["to_triage"]:
        lines.append("Needs triage before it is built: " + ", ".join(f"#{n}" for n in state["to_triage"]) + ".")
        if lane["id"] in triaging:
            lines.append(f'A triage thread was started at {time.strftime("%H:%M", time.localtime(triaging[lane["id"]]))}: '
                         f'answer it in "{esc(plan.triage_title(lane))}".')
    act = []
    if state["status"] == "ready":
        act += [f'<button class="go" data-start="{esc(lane["id"])}">Start this lane</button>',
                f'<button data-dry="{esc(lane["id"])}">Dry run</button>']
    if state["to_triage"] and lane["id"] not in triaging:
        act.append(f'<button data-triage="{esc(lane["id"])}">Triage ' + ", ".join(f"#{n}" for n in state["to_triage"]) + "</button>")
    buttons = '<div class="act">' + "".join(act) + "</div>" if act else ""
    if state["status"] == "yours":
        lines.append("Nothing is started from here: these tickets are for a person.")
    if state["status"] == "stopped":
        lines.append(f"Its run ended with tickets still open. Go on in its thread, {esc(plan.run_title(lane))}.")
    note = f'<p>{esc(lane["note"])}</p>' if lane.get("note") else ""
    return (f'<div class="lane {state["status"]}" data-lane="{esc(lane["id"])}"><div class="top"><h4>{esc(lane["title"])}</h4>'
            f'<span class="badge {state["status"]}">{BADGE[state["status"]]}</span></div>{note}'
            f'<p class="count">{count}</p>{rows}'
            + "".join(f'<p class="needs">{line}</p>' for line in lines) + buttons + "</div>")


def draw(plan: Plan, read: dict | None, runs: list[dict] | None, troubles: list[tuple[str, str]] = (),
         triaging: dict[str, float] | None = None) -> str:
    """The board's HTML, from a read of GitHub (tickets_from) and T3's runs (runs_from)."""
    out = [f'<div class="problem">{esc(what)} could not be read at {esc(problem)}. What is below is the last good read.</div>'
           for what, problem in troubles if problem]
    if read is None:
        return "".join(out) + '<div class="problem">Nothing has been read from GitHub yet.</div>'
    tickets, runs, triaging = read["tickets"], runs or [], triaging or {}
    chain = set(longest_chain(tickets))
    loose = unplaced(plan, tickets)
    follow = [t for t in tickets.values() if t["follow_up"]]
    heads = "<br>".join(
        f'<b>{esc(read["titles"][n])}</b> <span>spec #{n}</span> · '
        f'{sum(1 for t in tickets.values() if t["spec"] == n and not t["open"])} of '
        f'{sum(1 for t in tickets.values() if t["spec"] == n)} tickets closed' for n in plan.specs)
    out.append(f'<div class="summary">{heads}<br>'
               f'{sum(1 for t in follow if not t["open"])} of {len(follow)} follow-ups closed · '
               f'longest chain left: {len(chain)} tickets · '
               f'GitHub read at {time.strftime("%H:%M:%S", time.localtime(read["read_at"]))}</div>')
    for i, step in enumerate(plan.steps, 1):
        last = i == len(plan.steps) and not loose
        cards = "".join(lane_card(plan, lane, tickets, runs, chain, triaging) for lane in step["lanes"])
        note = f' <small>{esc(step["note"])}</small>' if step.get("note") else ""
        out.append(f'<div class="step"><div class="rail"><div class="num">{i}</div>{"" if last else "<div class=line></div>"}</div>'
                   f'<div class="body"><div class="head">{esc(step["title"])}{note}</div><div class="lanes">{cards}</div></div></div>')
    if loose:
        chips = "".join(chip(tickets[n], chain) for n in loose)
        out.append(f'<div class="step" data-lane="none"><div class="rail"><div class="num">?</div></div><div class="body">'
                   f'<div class="head">In no lane <small>add them to the plan</small></div>'
                   f'<div class="lanes"><div class="lane waiting"><div class="row">{chips}</div></div></div></div></div>')
    return "".join(out)


def report(plan: Plan, read: dict, runs: list[dict]) -> list[dict]:
    """Each lane's state, in the plan's order, for `status`."""
    tickets = read["tickets"]
    out = []
    for i, step in enumerate(plan.steps, 1):
        for lane in step["lanes"]:
            state = lane_state(plan, lane, tickets, runs)
            last = state["run"]
            pulls = sorted({p["url"] for n in lane["tickets"] if n in tickets for p in tickets[n]["pulls"] if p["state"] == "OPEN"})
            out.append({"step": i, "lane": lane["id"], "title": lane["title"], "kind": lane.get("kind", "spec"),
                        "spec": plan.spec_of(lane), "status": state["status"],
                        "open": [n for n in lane["tickets"] if n in tickets and tickets[n]["open"]],
                        "waitsOn": state["waits"], "after": [l["id"] for l in state["after"]],
                        "toTriage": state["to_triage"], "missing": state["missing"], "openPullRequests": pulls,
                        "run": None if last is None else {"runId": last.get("runId"), "status": last.get("status")}})
    return out


# ---------------------------------------------------------------- starting lanes


class Board:
    """The plan's file, the answers it was drawn from, and the starts it sends."""

    def __init__(self, plan_path: Path, project: str, source: Live):
        self.plan_path, self.project, self.source = plan_path, project, source
        self._plan, self._stamp, self.plan_problem = None, None, ""
        self.tickets = Kept(lambda: tickets_from(self.source.github(self.plan()), self.plan()), TICKETS_EVERY)
        self.runs = Kept(lambda: runs_from(self.source.runs(self.plan()), self.plan()), RUNS_EVERY)
        self.triaging: dict[str, float] = {}  # lane id -> when its triage thread was started, while this runs
        self.starting = threading.RLock()  # two clicks at once must not both find a follow-up lane ready

    def plan(self) -> Plan:
        """The plan as its file is now. A plan that does not check keeps the last good one."""
        stamp = self.plan_path.stat().st_mtime_ns
        if stamp != self._stamp:
            self._stamp = stamp
            try:
                self._plan, self.plan_problem = Plan.read(self.plan_path), ""
            except PlanError as error:
                if self._plan is None:
                    raise
                self.plan_problem = str(error)  # an edit half done: the board says so, and keeps drawing
            self.tickets.forget()  # the plan may name other tickets
        return self._plan

    def version(self) -> str:
        """Changes with this file or the plan, so an open page reloads itself and runs no older script."""
        return hashlib.sha256(Path(__file__).read_bytes() + self.plan().text).hexdigest()[:12]

    def html(self) -> str:
        plan = self.plan()
        read, tickets_problem = self.tickets.get()
        runs, runs_problem = self.runs.get()
        drawn = draw(plan, read, runs, [("GitHub", tickets_problem), ("T3's runs", runs_problem)], self.triaging)
        if self.plan_problem:
            drawn = (f'<div class="problem">The plan file does not check, so the board is of its last good version:'
                     f"<pre>{esc(self.plan_problem)}</pre></div>") + drawn
        return drawn

    def fresh(self) -> tuple[Plan, dict, list[dict]]:
        self.tickets.forget()
        self.runs.forget()
        read, problem = self.tickets.get()
        runs, _ = self.runs.get()
        if read is None or problem:
            raise Refused(503, f"GitHub could not be read, so nothing was started: {problem}")
        return self.plan(), read, runs or []

    def request(self, lane_id: str, dry: bool) -> dict:
        """What /start sends the workflow's hook for a lane, or Refused when the lane is not ready."""
        with self.starting:
            plan = self.plan()
            lane = plan.lane(lane_id)
            if lane is None:
                raise Refused(404, f"No lane named {lane_id}.")
            plan, read, runs = self.fresh()
            every = read["tickets"]
            state = lane_state(plan, lane, every, runs)
            if state["status"] != "ready":
                raise Refused(409, f"{lane['title']} is not ready (its state: {state['status']}). Nothing was started.")
            spec, prefix = plan.spec_of(lane), plan["branchPrefix"]
            if lane.get("kind") == "follow-ups":
                # Open and triaged, in the lane's order. A run of the lane is keyed by how many
                # came before it, so a lane whose run ended early can start again.
                tickets, others = state["takes"], []
                branch, key = f"{prefix}{lane['id']}", f"followups:{spec}:{lane['id']}:{state['runs']}"
            else:
                tickets = [n for n in lane["tickets"] if n in every]
                others = sorted(n for n, t in every.items() if t["spec"] == spec and n not in tickets)
                branch, key = f"{prefix}{spec}-{lane['id']}", f"lane:{spec}:{lane['id']}"
            # A run the workflow refused before naming itself keeps T3's title, which ends in its
            # key, and holds that key: the next start takes the key with how many there were.
            refused = re.compile(rf"\.start:{re.escape(key)}(:\d+)?$")
            held = sum(1 for r in runs if refused.search(r.get("title") or ""))
            key = f"{key}:{held}" if held else key
            models = {n: plan.build_model(every[n].get("build")) for n in tickets}
            # The coordinator runs on the highest its tickets name, as a builder may raise and never lower.
            model = min((m["model"] for m in models.values()), key=plan.rank)
            effort = min((m["effort"] for m in models.values()), key=lambda e: EFFORTS.index(e) if e in EFFORTS else len(EFFORTS))
            return {"lane": lane["id"], "title": plan.run_title(lane), "kind": lane.get("kind", "spec"), "tickets": tickets,
                    "others": others, "spec": spec, "project": self.project, "branch": branch, "key": key, "dryRun": dry,
                    "nonce": str(time.time_ns()), "provider": plan["provider"], "model": model, "effort": effort,
                    "models": {str(n): m for n, m in models.items()}, "dryRunModel": plan["dryRunModel"],
                    "rules": plan.data.get("rules", [])}

    def start(self, lane_id: str, dry: bool) -> dict:
        with self.starting:
            ask = self.request(lane_id, dry)
            workflow = self.plan()["workflow"]
            placed = place_workflow(workflow)
            request = urllib.request.Request(hook_url(workflow, wait=10 if placed else 0), data=json.dumps(ask).encode(), method="POST",
                                             headers={"content-type": "text/plain"})
            with urllib.request.urlopen(request, timeout=20) as answer:
                said = json.loads(answer.read() or b"{}")
            self.runs.forget()
            return {"lane": lane_id, "dryRun": dry, **said}

    def triage(self, lane_id: str) -> dict:
        with self.starting:
            plan = self.plan()
            lane = plan.lane(lane_id)
            if lane is None or lane.get("kind") != "follow-ups":
                raise Refused(404, f"No follow-up lane named {lane_id}.")
            if lane_id in self.triaging:
                raise Refused(409, f'A triage thread for {lane["title"]} was already started: "{plan.triage_title(lane)}".')
            plan, read, _ = self.fresh()
            numbers = [n for n in lane["tickets"] if n in read["tickets"] and untriaged(read["tickets"][n])]
            if not numbers:
                raise Refused(409, f"{lane['title']} has no ticket waiting for triage.")
            listed = ", ".join(f"#{n}" for n in numbers)
            message = "\n".join([
                f"/foresight:triage Let's look at {listed}.",
                "",
                f'They are follow-ups from reviews, in the lane "{lane["title"]}" of the lanes board of spec #{plan.spec_of(lane)}. '
                "That lane builds only tickets labelled triage:ready-for-agent or triage:ready-for-human, so each needs a state "
                "before it is built. Take them one at a time with the owner. Do not build any of them here.",
            ])
            said = run(T3_BIN, "thread", "start", self.project, "-", "--json", "--title", plan.triage_title(lane),
                       "--provider", plan["provider"], "--model", plan["model"], "--option", f"effort={plan['effort']}",
                       input=message)
            self.triaging[lane_id] = time.time()
            return {"lane": lane_id, "triage": numbers, **json.loads(said or "{}")}


class Refused(Exception):
    def __init__(self, status: int, problem: str):
        super().__init__(problem)
        self.status, self.problem = status, problem


def place_workflow(workflow: str) -> bool:
    """Put lane-workflow.mjs in the workflows folder of the T3 home as <workflow>.mjs, with
    this machine's `t3` and foresight checkout filled in, when the copy there differs. T3
    loads only that folder, so a start puts it there and nothing else installs it. The
    prototype's copy of the same workflow, which T3 would load beside it, goes. True when
    the copy was written."""
    text = (HERE / "lane-workflow.mjs").read_text()
    for mark, value in (("__WORKFLOW__", workflow), ("__T3_BIN__", shutil.which(T3_BIN) or T3_BIN),
                        ("__FORESIGHT__", str(FORESIGHT))):
        text = text.replace(mark, value)
    folder = T3_HOME / "workflows"
    target = folder / f"{workflow}.mjs"
    (folder / f"{workflow}.prototype.mjs").unlink(missing_ok=True)
    if target.exists() and target.read_text() == text:
        return False
    folder.mkdir(parents=True, exist_ok=True)
    target.write_text(text)
    return True


def hook_url(workflow: str, wait: float = 0) -> str:
    """The URL that starts a run of the workflow. Its path holds the hook's secret, so it is
    asked of T3 each time and kept nowhere. `wait` gives T3 that long to load a copy just
    placed."""
    origin = json.loads((T3_HOME / "userdata" / "server-runtime.json").read_text())["origin"]
    until = time.monotonic() + wait
    while True:
        hooks = json.loads(run(T3_BIN, "workflow", "hooks", "--json"))
        hooks = hooks if isinstance(hooks, list) else hooks.get("hooks", [])
        path = next((h["path"] for h in hooks if h["workflow"] == workflow), None)
        if path is not None:
            return origin + path
        if time.monotonic() >= until:
            raise RuntimeError(f"T3 has no workflow named {workflow}. Check Settings > Labs > Workflows.")
        time.sleep(1)


# ---------------------------------------------------------------- the server

PAGE = """<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Lanes of __REPOSITORY__</title>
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
  .lane.done { opacity: .6; } .lane.ready { border-color: var(--ok); } .lane.yours { border-color: var(--ok); border-style: dashed; } .lane.running { border-color: var(--info); }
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
<div class="proto">"Start this lane" starts real work: a coordinator that takes the lane's tickets to one pull request. A follow-up lane takes its tickets one at a time, a pull request each, and waits for each merge.</div>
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


def serve(board: Board, port: int) -> ThreadingHTTPServer:
    ours = {f"http://127.0.0.1:{port}", f"http://localhost:{port}"}

    class Handler(BaseHTTPRequestHandler):
        def reply(self, status: int, body: str, kind: str = "text/html; charset=utf-8") -> None:
            data = body.encode()
            self.send_response(status)
            self.send_header("content-type", kind)
            self.send_header("content-length", str(len(data)))
            self.send_header("cache-control", "no-store")
            self.send_header("x-page-version", board.version())
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self) -> None:
            try:
                if self.path == "/":
                    page = PAGE.replace("__REPOSITORY__", esc(board.plan()["repository"])).replace("__VERSION__", board.version())
                    self.reply(200, page.replace("__BOARD__", board.html()))
                elif self.path == "/board":
                    self.reply(200, board.html())
                else:
                    self.reply(404, "not found", "text/plain")
            except PlanError as error:
                self.reply(500, f'<div class="problem">The plan does not check:<pre>{esc(error)}</pre></div>')

        def do_POST(self) -> None:
            # Only this page may start a lane: another site's page cannot send this origin,
            # and cannot send JSON here without a preflight this server never answers.
            if self.path not in ("/start", "/triage") or self.headers.get("origin") not in ours or \
                    not (self.headers.get("content-type") or "").startswith("application/json"):
                return self.reply(403, json.dumps({"problem": "Only the lanes page may start a lane."}), "application/json")
            try:
                ask = json.loads(self.rfile.read(int(self.headers.get("content-length") or 0)) or b"{}")
                if self.path == "/triage":
                    status, said = 202, board.triage(str(ask.get("lane")))
                else:
                    status, said = 202, board.start(str(ask.get("lane")), ask.get("dryRun") is True)
            except Refused as refused:
                status, said = refused.status, {"problem": refused.problem}
            except Exception as error:
                status, said = 500, {"problem": (getattr(error, "stderr", "") or str(error)).strip()[:300]}
            self.reply(status, json.dumps(said), "application/json")

        def log_message(self, format: str, *args) -> None:  # one line per request is noise in the journal
            if len(args) > 1 and str(args[1]).startswith(("4", "5")):
                sys.stderr.write("%s %s\n" % (self.address_string(), format % args))

    return ThreadingHTTPServer(("127.0.0.1", port), Handler)


# ---------------------------------------------------------------- the command line


def checkout_of(path: Path) -> str:
    """The main checkout of the repository that holds path: a worktree's project is its main one."""
    common = run("git", "-C", str(path.parent), "rev-parse", "--path-format=absolute", "--git-common-dir").strip()
    return str(Path(common).parent)


def print_status(board: Board, as_json: bool) -> None:
    plan, read, runs = board.fresh()
    lanes, loose = report(plan, read, runs), unplaced(plan, read["tickets"])
    if as_json:
        print(json.dumps({"lanes": lanes, "unplaced": loose}, indent=2))
        return
    for lane in lanes:
        why = (" waits on " + ", ".join([f"#{n}" for n in lane["waitsOn"]] + lane["after"])) if lane["status"] == "waiting" else ""
        left = " open " + " ".join(f"#{n}" for n in lane["open"]) if lane["open"] else ""
        print(f'{lane["step"]:>2} {lane["status"]:<8} {lane["lane"]:<20} {lane["title"]}{left}{why}')
    if loose:
        print("   in no lane: " + " ".join(f"#{n}" for n in loose))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="lanes.py", description="The lanes board of a plan of lanes.")
    parser.add_argument("--plan", type=Path, default=None, help="the plan file (default: .claude/lanes.json of the main checkout)")
    parser.add_argument("--project", default=None, help="the T3 project's folder (default: the plan's main checkout)")
    parser.add_argument("--github-file", default=None, help="a saved answer of GitHub's query, read in place of asking")
    parser.add_argument("--runs-file", default=None, help="a saved `t3 workflow list --json`, read in place of asking")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("check", help="check the plan")
    status = commands.add_parser("status", help="print each lane's state")
    status.add_argument("--json", action="store_true")
    served = commands.add_parser("serve", help="serve the board on 127.0.0.1")
    served.add_argument("--port", type=int, default=None, help="default: the plan's port")
    started = commands.add_parser("start", help="start a lane's run of the lane workflow")
    started.add_argument("lane")
    started.add_argument("--dry-run", action="store_true", help="a run whose thread does no work")
    started.add_argument("--print-request", action="store_true", help="print what would be sent, and send nothing")
    triaged = commands.add_parser("triage", help="start a triage thread on a follow-up lane's untriaged tickets")
    triaged.add_argument("lane")
    args = parser.parse_args(argv)

    plan_path = (args.plan or Path(checkout_of(HERE / "lanes.py")) / ".claude" / "lanes.json").resolve()
    if not plan_path.exists():
        print(f"{plan_path} does not exist. Start a plan from the example: "
              f"cp {HERE / 'lanes.example.json'} {plan_path}", file=sys.stderr)
        return 1
    try:
        plan = Plan.read(plan_path)
    except (PlanError, OSError) as error:
        print(f"{plan_path}:\n{error}", file=sys.stderr)
        return 1
    if args.command == "check":
        print(f"{plan_path}: {len(plan.lanes)} lanes in {len(plan.steps)} steps, specs "
              + ", ".join(f"#{n}" for n in plan.specs))
        return 0
    project = args.project or (checkout_of(plan_path) if args.command in ("serve", "start", "triage") else "")
    board = Board(plan_path, project, Saved(args.github_file, args.runs_file))
    try:
        if args.command == "status":
            print_status(board, args.json)
        elif args.command == "start" and args.print_request:
            print(json.dumps(board.request(args.lane, args.dry_run), indent=2))
        elif args.command == "start":
            print(json.dumps(board.start(args.lane, args.dry_run), indent=2))
        elif args.command == "triage":
            print(json.dumps(board.triage(args.lane), indent=2))
        else:
            port = args.port or plan["port"]
            server = serve(board, port)
            print(f"the lanes board of {plan['repository']} is at http://127.0.0.1:{port}/", flush=True)
            server.serve_forever()
    except Refused as refused:
        print(refused.problem, file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
