---
name: lanes
description: The lanes board, which runs a spec's tickets as parallel lanes of agents in T3 Code. Use when the owner asks what the lanes, a lane or the board say, to start or dry-run a lane, to add tickets or follow-ups to lanes, to plan a spec's lanes, or to start, stop or install the board.
---

# Lanes

A **lane** is a run of tickets that one coordinator thread in T3 Code builds to one pull request. A **step** holds lanes that run side by side; a lane waits for its tickets' open blockers outside it and for the lanes its `after` names. The **board** draws every lane's state from GitHub and T3 now, and its Start button runs the lane workflow, which starts the coordinator.

Three files, beside this one, do the work:

- `lanes.py`: checks the plan, prints the board, serves it, and starts a lane or a triage thread. `python3 .claude/skills/lanes/lanes.py --help` lists its commands and flags.
- `lane-workflow.mjs`: the T3 workflow that runs one lane. It writes the coordinator's brief: `/foresight:implement-spec` held to the lane, `/foresight:implement` for one ticket, and for a follow-up lane one thread per ticket, each after the last one's pull request merged.
- `install.sh`: installs the workflow and the board's user service for whoever runs it, with no sudo; `install.sh remove` takes them away. Its header lists its flags.

## The plan

The plan is `docs/agents/lanes.json`. `lanes.py` reads it for everything that is this repository's: `repository`, `specs` (each spec whose sub-issues it reads) and `spec` (the spec of a lane that names none), `port`, `workflow` and `service` (the names T3 and systemd know them by), `provider`, `model`, `effort` and `dryRunModel` (the T3 provider instance and model of each thread), `branchPrefix`, `followUpLabels` (issues read as follow-ups though no spec holds them), `marks` (regular expressions on a ticket's body: `live` draws a dot, `ownerStep` a triangle), `rules` (sentences every coordinator's brief carries) and `steps`.

A lane is `{"id", "title", "tickets", "note"}` with, when they apply, `"spec"`, `"after": [lane ids]` and `"kind"`:

| kind                 | What Start does                                                                                                                                       |
| -------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- |
| `spec` (the default) | one coordinator builds the lane's tickets, in the spec named, to one pull request on `<branchPrefix><spec>-<id>`                                      |
| `follow-ups`         | one thread per ticket, in the lane's order, a pull request each on `<branchPrefix><id>-<n>`; only triaged tickets are built, the rest wait for Triage |
| `owner`              | nothing: the tickets are a person's, and the board shows when they are theirs to take                                                                 |

A ticket is in at most one lane. `lanes.py check` holds the plan to these rules and names every problem; run it after each edit until it passes. The served board reads the plan again whenever the file changes, so an edit in the checkout it was installed from shows within 30 seconds.

## Edit the plan

1. Read the spec and its tickets (`gh issue view <n> --comments`) and their blockers, and print the board (below) to see what is open and what is in no lane.
2. Put tickets that touch the same files in one lane, since each lane is one pull request; put lanes that share nothing in one step; give a lane `after` when it must wait for another lane though no ticket blocks it. A lane's `note` says in a line why it is shaped so.
3. For follow-ups from reviews and retros, add a lane of kind `follow-ups`, usually in its own step before the release lane, and add its id to the release lane's `after`.
4. For a new spec, add its number to `specs`.
5. Run `lanes.py check` until it passes, then `node --test scripts/lanes.test.mjs`. The plan is a tracked file: its change goes in a pull request, as any other.

The board is done when `lanes.py status` shows no line `in no lane`, or the owner has said why those tickets wait.

## Read the board

`python3 .claude/skills/lanes/lanes.py status` prints a line per lane: its step, its state, its id, its title, its open tickets and what it waits on, then the open tickets in no lane. `--json` gives each lane's open pull requests, last run and tickets to triage as well. The states:

| state     | Means                                                                                         |
| --------- | --------------------------------------------------------------------------------------------- |
| `done`    | every ticket is closed                                                                        |
| `running` | its last run is running, waiting or paused                                                    |
| `stopped` | its run ended with tickets open: the work goes on in its thread, named `<title> lane of spec #<n>` |
| `waiting` | a ticket's open blocker outside the lane, or a lane of its `after`, is not done               |
| `yours`   | an `owner` lane whose turn has come                                                           |
| `triage`  | a follow-up lane with no triaged ticket to build                                              |
| `ready`   | Start would run it                                                                            |

The page on `http://127.0.0.1:<port>/` draws the same, and marks the longest chain of open tickets.

## Start a lane

Start only a lane the owner named. `lanes.py start <lane> --print-request` shows what the workflow would get and sends nothing; `lanes.py start <lane> --dry-run` runs a thread on `dryRunModel` that does no work and settles itself; `lanes.py start <lane>` starts the real coordinator, as the page's Start button does. Either refuses a lane that is not `ready`. A spec lane's run is keyed by its lane, so a second start of it does nothing: a `stopped` lane goes on in its thread.

`lanes.py triage <lane>` starts a thread with `/foresight:triage` on a follow-up lane's untriaged tickets, for the owner to answer.

## Start and stop the board

Install it once per machine, from the main checkout: `.claude/skills/lanes/install.sh`. It copies `lane-workflow.mjs` to `~/.t3/workflows/<workflow>.mjs` with this machine's `t3` and foresight checkout filled in, and starts the user service `<service>`, which serves the board at the plan's port and starts at login. Run it again after `lanes.py` or `lane-workflow.mjs` changes; the installed copies are what runs.

- Stop: `systemctl --user stop <service>`; start again: `systemctl --user start <service>`; its log: `journalctl --user -u <service>`.
- Without the service: `python3 .claude/skills/lanes/lanes.py serve [--port N]`, which a lane's start needs the installed workflow for all the same.

The hook that starts the workflow holds a secret. `lanes.py` asks `t3 workflow hooks` for it at each start, and it goes in no file and never reaches the page; `scripts/lanes.test.mjs` fails on any file of the repository that holds a hook's path.
