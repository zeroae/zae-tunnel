---
name: lanes
description: Lanes of agents in T3 Code that build a spec's tickets, one pull request per lane, drawn on a board. Use when the owner asks about the lanes or a lane's state, to plan, re-evaluate or rescan the lanes, to start a lane, or to open the board.
---

# Lanes

A **lane** is a set of tickets that one coordinator thread in T3 Code builds to one pull request. A **step** holds lanes that run side by side. A lane waits for its tickets' open blockers outside it and for the lanes its `after` names. The **plan** says which tickets go in which lane; the **board** draws each lane's state from GitHub and T3 as they are now.

`python3 .claude/skills/lanes/lanes.py` does all of it; `--help` lists its commands. `lane-workflow.mjs` beside it is the T3 workflow that runs one lane.

## Read the board

`lanes.py status` prints a line per lane (its step, state, id, title, open tickets and what it waits on), then the open tickets in no lane. `--json` adds each lane's open pull requests, last run and tickets to triage.

| state     | Means                                                                                         |
| --------- | --------------------------------------------------------------------------------------------- |
| `done`    | every ticket is closed                                                                        |
| `running` | its last run is running, waiting or paused                                                    |
| `stopped` | its run ended with tickets open: the work goes on in its thread, `<title> lane of spec #<n>`  |
| `waiting` | a ticket's open blocker outside the lane, or a lane of its `after`, is not done               |
| `yours`   | an `owner` lane whose turn has come                                                           |
| `triage`  | a follow-up lane with no triaged ticket to build                                              |
| `ready`   | Start would run it                                                                            |

## Edit the plan

The plan is `.claude/lanes.json` in the main checkout. Git ignores it: it is the owner's working state, edited many times a session, and every worktree reads the same one. With none yet, copy `lanes.example.json` from beside this file, which shows each kind of lane.

1. **Rescan.** Read each open ticket, its blockers and its latest comments (`gh issue view <n> --comments`), and the pull requests merged since the last edit. Tickets get done outside lanes, so take each lane's tickets from what is still open.
2. **Shape.** Each lane is one pull request, and each pull request costs a CI run of 15 minutes or more, so put tickets that touch the same files in one lane, and keep lanes few. Lanes that share no files go in one step; a lane that would conflict with another gets that lane in its `after`. A lane's `note` says in one line why it is shaped so.
3. **Follow-ups** from reviews and retros (`followUpLabels`) go in a lane of kind `follow-ups`, in a step before the release lane, whose `after` names it.
4. **A new spec** goes in `specs`.
5. **Check.** `lanes.py check` names every problem; edit until it passes.

The plan is done when `lanes.py check` passes and `lanes.py status` shows no ticket in no lane, or the owner has said why one waits. Tell the owner what moved and why before starting anything.

| kind                 | What Start does                                                                                                                        |
| -------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| `spec` (the default) | one coordinator builds the lane's tickets with `/foresight:implement-spec`, to one pull request on `<branchPrefix><spec>-<id>`          |
| `follow-ups`         | one thread per ticket, in the lane's order, each after the last one's pull request merged; only triaged tickets are built              |
| `owner`              | nothing: the tickets are a person's, and the board shows when their turn has come                                                      |

A ticket is in at most one lane. The plan's other fields (the repository, port, provider instance, models, branch prefix, the `rules` every brief carries) are in the example; `lanes.py check` says what each must hold.

## Start a lane

Start the lanes the owner names. `lanes.py start <lane> --print-request` shows what the workflow would get; `--dry-run` runs a thread that does no work and settles itself; with neither, it starts the coordinator. A lane that is not `ready` is refused. `lanes.py triage <lane>` starts a `/foresight:triage` thread on a follow-up lane's untriaged tickets, for the owner to answer.

Each ticket is built on the model and effort its `Models:` line names for the build, and the coordinator runs on the highest of its lane's tickets. A ticket with no such line takes the plan's `model` and `effort`. The plan's `modelIds` gives a family (`fable`, `opus`, `sonnet`, `haiku`) its id on the provider instance, when that id is not the one `lanes.py` knows. `--print-request` shows each ticket's model under `models`.

A start is done when you have told the owner the run's id and its thread's title.

A run keeps the tickets and the workflow version it started with, and a second start of a spec lane is the same run. So when a running lane's tickets change, edit the plan and also send the lane's thread a message saying what changed. To change the workflow's behaviour, edit `lane-workflow.mjs` and raise its `version`: the next start puts it in T3's workflows folder, and runs already going keep theirs.

## Open the board

Serve the page as a background command while the owner wants it, and give them its address:

```sh
python3 .claude/skills/lanes/lanes.py serve [--port N]
```

It reloads the plan when the file changes. Its Start and Triage buttons do what `lanes.py start` and `lanes.py triage` do.

The hook that starts the workflow holds a secret: `lanes.py` asks `t3 workflow hooks` for it at each start, and it stays in memory, out of every file, page and message.
