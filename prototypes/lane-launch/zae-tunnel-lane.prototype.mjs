// PROTOTYPE, throwaway. Do not build on it.
//
// Question: can a click on a lane's block in the lane graph start a coordinator
// that sees that lane of a spec to its end?
//
// A T3 Code workflow. T3 loads it from the workflows folder of the T3 home
// (~/.t3/workflows); install.sh copies it there. `T3`, `Effect`, `Schema` and
// `Option` are globals T3 gives a workflow file.
//
// serve.py calls its hook with the lane to start: its id, its title, its
// tickets, the spec's other tickets, the spec, the project and a branch name. A
// lane of one ticket runs foresight:implement. A lane of several runs
// foresight:implement-spec with laneRules() as its arguments, which hold it to
// the lane until the skill can build one itself (zeroae/foresight#2466). A dry run starts a small agent that changes nothing,
// to prove the path from the click to a thread and back.
//
// A lane of kind "follow-ups" holds tickets that are not sub-issues of the spec
// (review and retro follow-ups), so implement-spec cannot see them. Its run takes
// them one at a time, in order: a thread with foresight:implement on the ticket,
// then the wait for that pull request's merge, then the next ticket. A ticket that
// ends with no pull request, or one not merged, ends the run there.
//
// The coordinator is started with `t3 thread start`, not with T3.agent. Why
// (2026-12-02, T3 Code 0.1.12): a thread that T3.agent starts is marked as a
// workflow step, and the thread list leaves those out, so the owner could not
// find the coordinator in the project. A thread the command line starts is an
// ordinary one. The price: the run cannot read the thread's result, so the
// coordinator tells the run itself, with `t3 workflow signal`.

const FORESIGHT = "/home/sodre/ghq/github.com/zeroae/foresight";
const PLUGIN_SCRIPTS = `${FORESIGHT}/.claude/plugins/foresight/scripts`;
const T3_BIN = "/home/sodre/.local/bin/t3";
const WAIT = "pull-request";

const tell = (runId, example, wait = WAIT) =>
  `${T3_BIN} workflow signal --run ${runId} --wait ${wait} '${JSON.stringify(example)}'`;

/** What differs from foresight:implement-spec when it builds one lane of a spec. */
const laneRules = (ask) => [
  `Build only the lane "${ask.lane}" of spec #${ask.spec}: tickets ${ask.tickets.map((n) => `#${n}`).join(", ")}. The skill takes a whole spec; where it and the rules below differ, these rules win. Everything else in the skill holds, its reviews and its pauses for the owner included.`,
  "",
  `1. Tickets. Assign and build only the lane's tickets. Run every \`frontier\` with this left-out list, plus any ticket you leave out: \`--left-out ${ask.others.join(",")}\`. Other lanes' coordinators build those tickets, perhaps now: never assign, edit or build them, and do not report them to the owner as left out. A blocker outside the lane counts only once it is closed.`,
  `2. Branch. The integration branch is the one this thread starts on, \`${ask.branch}\`. Do not make another.`,
  `3. Resuming. Find this lane's draft pull request only by its head branch: \`gh pr list --state open --head ${ask.branch}\`. Never by the spec's number, which finds other lanes' pull requests.`,
  "4. Pull request. It closes the lane's tickets only. Its Tracking section names the spec and the lane's tickets.",
  "5. Children. Start each implementer with the T3 tool `delegate_task`, not the Agent tool and not `git worktree add`: role `implementation`, isolation `worktree`, provider instance `personal`, model `claude-opus-5-5`, option effort `high`, mode async. Commit your integration branch first, since the child's checkout starts from your commit, and call `orchestrator_capabilities` once before the first. Give the skill's brief, with the worktree it was given as its place of work. Cap: two implementers at once, since other lanes share this machine. The criteria check (Sonnet, low) and the review's sub-agents stay native Agent calls, as the skills say, with run_in_background false.",
  "6. A child never pushes, never opens a pull request, starts no subagents, and never signs in to AWS. This repository has no hook that stops it, so say so in its brief. Read each child's branch from its report and merge it with `git merge --no-ff`.",
  "7. AWS. Only you may use AWS, one ticket at a time, and only against the test deployment. Before the first deploy or other write to AWS, pause and ask the owner. A criterion whose proof needs `main` or the owner goes on the `Not run:` line.",
  `8. Files the skill names that this repository lacks (\`.claude/rules/*.md\`, \`CODING_STANDARDS.md\`): read the process rules from ${FORESIGHT}. Skip what is about the foresight product (its \`control-plane\` suite, \`scripts/run-tests.sh\`, \`scripts/ci/*\`, its deploys): build and test as this repository's CLAUDE.md says, and run its whole test suite before each push.`,
];

const followUpRules = (ask, n) => [
  `This ticket is a follow-up in the lane "${ask.lane}" (${ask.tickets.map((t) => `#${t}`).join(", ")}), built one ticket at a time; build only #${n}. The others get threads of their own after this pull request merges.`,
  `Its triage label may be \`triage:needs-triage\`, and it may have no milestone: then, before building, show the owner the ticket and ask whether to build it now. If they say no, stop and tell the run \`refused\`.`,
  "Only you may use AWS, and only against the test deployment. Before the first deploy or other write to AWS, pause and ask the owner: other lanes share that deployment, and a merge to main redeploys it.",
  `Files the skill names that this repository lacks (\`.claude/rules/*.md\`, \`CODING_STANDARDS.md\`): read the process rules from ${FORESIGHT}. Skip what is about the foresight product (its \`control-plane\` suite, \`scripts/run-tests.sh\`, \`scripts/ci/*\`, its deploys): build and test as this repository's CLAUDE.md says, and run its whole test suite before each push.`,
];

const brief = (ask, runId, n, wait = WAIT) =>
  [
    ...(n !== undefined
      ? [`/foresight:implement ${n}`, "", ...followUpRules(ask, n)]
      : ask.tickets.length === 1
        ? [`/foresight:implement ${ask.tickets[0]}`]
        : [`/foresight:implement-spec ${ask.spec}`, "", ...laneRules(ask)]),
    "",
    `Started from the lane graph of spec #${ask.spec}, for its lane "${ask.lane}" (prototype workflow zae-tunnel-lane).`,
    `The foresight plugin is not vendored in this repository: run its scripts from ${PLUGIN_SCRIPTS}, not from .claude/plugins/foresight/scripts.`,
    "A workflow run waits on this thread. Tell it once, when you open the pull request or when you stop without one:",
    "",
    `    ${tell(runId, { outcome: "opened", pullRequest: "<pull request URL>", note: "<one line>" }, wait)}`,
    "",
    "`outcome` is `opened`, `stopped` or `refused`; `pullRequest` is the URL, or an empty string.",
  ].join("\n");

const dryBrief = (runId) =>
  [
    "This is a dry run of the prototype workflow zae-tunnel-lane. Do no work: read no files and change nothing.",
    "Run exactly this one command, then reply with the one word done:",
    "",
    `    ${tell(runId, { outcome: "dry-run", pullRequest: "", note: "signalled from the thread" })}`,
  ].join("\n");

const asked = (request) => {
  try {
    return JSON.parse(request.body || "{}");
  } catch {
    return {};
  }
};

/** Runs `t3` with the message on its standard input, and gives what it printed. */
const t3 = (args, message) =>
  Effect.promise(async () => {
    const { spawn } = await import("node:child_process");
    return await new Promise((resolve, reject) => {
      const child = spawn(T3_BIN, args, { stdio: ["pipe", "pipe", "pipe"] });
      let out = "";
      let err = "";
      child.stdout.on("data", (data) => (out += data));
      child.stderr.on("data", (data) => (err += data));
      child.on("error", reject);
      child.on("close", (code) => (code === 0 ? resolve(out.trim()) : reject(new Error(err.trim() || `t3 exited ${code}`))));
      child.stdin.end(message);
    });
  });

export default T3.workflow(
  "zae-tunnel-lane",
  {
    version: 6,
    payload: T3.WebhookRequest,
    triggers: [
      T3.webhook("start", {
        // A second click on a lane is the same run. A dry run is its own run each time.
        key: (request) => {
          const ask = asked(request);
          if (ask.dryRun) return `dry:${ask.spec}:${ask.lane}:${ask.nonce}`;
          // serve.py gives a follow-up lane's key, which changes once a run of it has ended.
          return typeof ask.key === "string" ? ask.key : `lane:${ask.spec}:${ask.lane}`;
        },
      }),
    ],
  },
  (request, run) =>
    Effect.gen(function* () {
      const ask = asked(request);
      const whole = typeof ask.lane === "string" && typeof ask.title === "string" && typeof ask.project === "string" &&
        typeof ask.branch === "string" && Number.isInteger(ask.spec) &&
        [ask.tickets, ask.others].every((list) => Array.isArray(list) && list.every(Number.isInteger)) && ask.tickets.length > 0;
      if (!whole) return yield* T3.stop("The request does not name a lane, its title, its tickets, the other tickets, its spec, its project and a branch.");
      const dry = ask.dryRun === true;
      // serve.py finds a lane's run by this title: keep the two in step.
      const title = `${dry ? "Dry run: " : ""}${ask.title}`;
      yield* T3.title(title);

      if (ask.kind === "follow-ups" && !dry) {
        const done = [];
        for (const n of ask.tickets) {
          const wait = `${WAIT}-${n}`;
          const threadTitle = `#${n}, ${ask.title}`;
          const thread = yield* T3.step(
            `coordinator-${n}`,
            { returns: Schema.String },
            t3(
              ["thread", "start", ask.project, "-", "--json", "--title", threadTitle, "--provider", "personal",
                "--model", "claude-opus-5-5", "--option", "effort=high", "--worktree", "origin/main", "--branch", `${ask.branch}-${n}`],
              brief(ask, run.id, n, wait),
            ),
          );
          const told = yield* T3.wait(wait, {
            returns: Schema.Struct({ outcome: Schema.String, pullRequest: Schema.String, note: Schema.String }),
          });
          const result = Option.getOrElse(told, () => ({ outcome: "silent", pullRequest: "", note: "the wait ended with no signal" }));
          if (result.pullRequest === "") return { lane: ask.lane, done, stoppedAt: n, thread, ...result, settled: false };
          const standing = yield* T3.pullRequests.wait(`merged-${n}`, { project: ask.project, url: result.pullRequest }, { until: "merged" });
          const merged = Option.match(standing, { onNone: () => false, onSome: (at) => at.state === "merged" });
          if (!merged) return { lane: ask.lane, done, stoppedAt: n, thread, ...result, merged, settled: false };
          yield* T3.step(
            `settle-${n}`,
            { returns: Schema.String },
            t3(
              ["thread", "send", JSON.parse(thread).threadId, "-", "--json"],
              `The pull request ${result.pullRequest} has merged, so #${n} is done. The workflow run goes on to the lane's next ticket in a new thread. Settle this thread now with the t3_thread_organize tool, action \`settle\`, and reply with the one word settled. Do nothing else.`,
            ),
          );
          done.push(n);
        }
        return { lane: ask.lane, done, merged: true, settled: true };
      }

      const started = yield* T3.step(
        "coordinator",
        { returns: Schema.String },
        t3(
          [
            "thread", "start", ask.project, "-", "--json", "--title", title, "--provider", "personal",
            ...(dry
              ? ["--model", "claude-haiku-5-5"]
              : ["--model", "claude-opus-5-5", "--option", "effort=high", "--worktree", "origin/main", "--branch", ask.branch]),
          ],
          dry ? dryBrief(run.id) : brief(ask, run.id),
        ),
      );

      const told = yield* T3.wait(WAIT, {
        returns: Schema.Struct({ outcome: Schema.String, pullRequest: Schema.String, note: Schema.String }),
      });
      const result = Option.getOrElse(told, () => ({ outcome: "silent", pullRequest: "", note: "the wait ended with no signal" }));

      // The thread settles when the lane is done: a dry run that reported, or a merged
      // pull request. A lane that stopped stays open, since the owner has something to read.
      // T3 has no command that settles a thread, so the thread is asked to settle itself.
      const settle = (why) =>
        T3.step(
          "settle",
          { returns: Schema.String },
          t3(
            ["thread", "send", JSON.parse(started).threadId, "-", "--json"],
            `${why} The workflow run that started this thread has ended. Settle this thread now with the t3_thread_organize tool, action \`settle\`, and reply with the one word settled. Do nothing else.`,
          ),
        );

      if (dry) {
        yield* settle("The dry run is over.");
        return { lane: ask.lane, thread: started, ...result, settled: true };
      }
      if (result.pullRequest === "") return { lane: ask.lane, thread: started, ...result, settled: false };

      // The lane ends when its pull request does. The merge is the owner's.
      const standing = yield* T3.pullRequests.wait("merged", { project: ask.project, url: result.pullRequest }, { until: "merged" });
      const merged = Option.match(standing, { onNone: () => false, onSome: (at) => at.state === "merged" });
      if (merged) yield* settle(`The pull request ${result.pullRequest} has merged, so the lane "${ask.lane}" is done.`);
      return { lane: ask.lane, thread: started, ...result, merged, settled: merged };
    }),
);
