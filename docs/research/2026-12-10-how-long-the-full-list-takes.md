# How long the examples' full list takes, measured

How long each check of the examples' full list took, and the run's setup and teardown, for ticket #330. The full list (`scripts/examples/full.mjs`) gives each check its own time, past which it fails and the run goes on. Its job's time holds the time a run gives way to another run's tunnel, the checks in the foreground one after another, each within its own time, with those in the background running beside them, and 20 minutes to set up and tear down, with five to spare (`scripts/examples.test.mjs`). Measured AWS behaviour goes in `docs/research/2026-12-04-aws-session-behaviour.md`, or in a dated note beside it; this one is mostly about the run on GitHub's runner, and only the cap's sessions are AWS's.

## The checks take a small part of their own times, but for the two in the background

| Check      | Where      | Its own time | Took             |
| ---------- | ---------- | ------------ | ---------------- |
| `cap`      | foreground | 7 min        | 15 to 29 s       |
| `hybrid`   | foreground | 1 min        | 7 s              |
| `quiet`    | background | 35 min       | 25.0 to 25.1 min |
| `asleep`   | background | 25 min       | 10.0 to 10.1 min |
| `rate`     | foreground | 35 min       | 16 to 125 s      |
| `streams`  | foreground | 5 min        | 2 to 5 s         |
| `cut`      | foreground | 10 min       | 63 to 73 s       |
| `renewal`  | foreground | 8 min        | 182 to 183 s     |
| `lost`     | foreground | 7 min        | 7 to 9 s         |
| `expired`  | foreground | 10 min       | 180 to 182 s     |
| `stranger` | foreground | 5 min        | 2 s              |
| `unknown`  | foreground | 7 min        | 3 to 5 s         |

`quiet` and `asleep` wait out their stream's 25 minutes and their client's 10 minutes of sleep, and `renewal` and `expired` a grant's life or more: those take most of what they are, by design. The `cap` check's ten sessions, each started once the one before it was ready, took about 2.5 s each: Systems Manager's documentation gives no time within which `StartSession` answers or a session's data channel opens.

## The run's setup and teardown take about a minute

From the job's start to the agent's `online` took 0.4 to 0.8 minutes, and from the last check to the job's end, the teardown and the count of the sessions, about 10 seconds. Each job took 26 minutes, the quiet stream's 25 minutes and a little more.

## How it was measured

The Linux jobs of the full list in `.github/workflows/examples.yml`, on GitHub's `ubuntu-latest`, against the test deployment: runs 47885797739 and 47915499357 on 2026-12-07, 48422097801 on 2026-12-09, and 48632262208 on 2026-12-10, the first with the `hybrid` check (commit 9ba05f7). A foreground check's time is from the `ok:` line of the foreground check before it, or the agent's `online` for the first, to its own `ok:` line, and a background check's from the `ok:` line of the foreground check before it to its own, read from the timestamps of `gh run view --log --job <id>`. The ranges are over the four; `hybrid` ran in the last alone. At the time the `cap` check had 12 minutes.

**Relied on by** the `cap` check's 7 minutes in `scripts/examples/full.mjs`, and the 20 minutes `scripts/examples.test.mjs` gives the run to set up and tear down.
