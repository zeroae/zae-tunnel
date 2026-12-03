// PROTOTYPE, throwaway. Do not build on it.
//
// Question: can a click on a lane's block in the lane graph start a coordinator
// that sees that lane of spec #51 to its end?
//
// A T3 Code workflow. T3 loads it from the workflows folder of the T3 home
// (~/.t3/workflows); run.sh copies it there. `T3`, `Effect` and `Schema` are
// globals T3 gives a workflow file.
//
// Only the Foundation lane is wired. A dry run starts a small agent that
// changes nothing, to prove the path from the click to a thread and back.
//
// The coordinator is started with `t3 thread start`, not with T3.agent. Why
// (2026-12-02, T3 Code 0.1.12): a thread that T3.agent starts is marked as a
// workflow step, and the thread list leaves those out, so the owner could not
// find the coordinator in the project. A thread the command line starts is an
// ordinary one. The price: the run cannot read the thread's result, so the
// coordinator tells the run itself, with `t3 workflow signal`.

const PROJECT = "/home/sodre/ghq/github.com/zeroae/zae-tunnel";
const PLUGIN_SCRIPTS = "/home/sodre/ghq/github.com/zeroae/foresight/.claude/plugins/foresight/scripts";
const T3_BIN = "/home/sodre/.local/bin/t3";
const WAIT = "pull-request";

const tell = (runId, example) =>
  `${T3_BIN} workflow signal --run ${runId} --wait ${WAIT} '${JSON.stringify(example)}'`;

const LANES = {
  foundation: {
    title: "Foundation",
    branch: "e1/56-workspaces-and-checks",
    // One ticket, so the coordinator is foresight:implement, not implement-spec.
    brief: (runId) =>
      [
        "/foresight:implement 56",
        "",
        "Started from the lane graph of spec #51, for its Foundation lane (prototype workflow zae-tunnel-lane).",
        `The foresight plugin is not vendored in this repository: run its scripts from ${PLUGIN_SCRIPTS}, not from .claude/plugins/foresight/scripts.`,
        "A workflow run waits on this thread. Tell it once, when you open the pull request or when you stop without one:",
        "",
        `    ${tell(runId, { outcome: "opened", pullRequest: "<the pull request's URL>", note: "<one line>" })}`,
        "",
        "`outcome` is `opened`, `stopped` or `refused`; `pullRequest` is the URL, or an empty string.",
      ].join("\n"),
  },
};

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
    version: 3,
    payload: T3.WebhookRequest,
    triggers: [
      T3.webhook("start", {
        // A second click on a lane is the same run. A dry run is its own run each time.
        key: (request) => {
          const ask = asked(request);
          return ask.dryRun ? `dry:${ask.lane}:${ask.nonce}` : `lane:${ask.lane}`;
        },
      }),
    ],
  },
  (request, run) =>
    Effect.gen(function* () {
      const ask = asked(request);
      const lane = LANES[ask.lane];
      if (lane === undefined) return yield* T3.stop(`No lane named "${ask.lane}" is wired in this prototype.`);
      const dry = ask.dryRun === true;
      const title = `${dry ? "Dry run: " : ""}${lane.title} lane of spec #51`;
      yield* T3.title(title);

      const started = yield* T3.step(
        "coordinator",
        { returns: Schema.String },
        t3(
          [
            "thread", "start", PROJECT, "-", "--json", "--title", title, "--provider", "personal",
            ...(dry
              ? ["--model", "claude-haiku-5-5"]
              : ["--model", "claude-opus-5-5", "--option", "effort=high", "--worktree", "origin/main", "--branch", lane.branch]),
          ],
          dry ? dryBrief(run.id) : lane.brief(run.id),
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
      const standing = yield* T3.pullRequests.wait("merged", { project: PROJECT, url: result.pullRequest }, { until: "merged" });
      const merged = Option.match(standing, { onNone: () => false, onSome: (at) => at.state === "merged" });
      if (merged) yield* settle(`The pull request ${result.pullRequest} has merged, so the ${lane.title} lane is done.`);
      return { lane: ask.lane, thread: started, ...result, standing, settled: merged };
    }),
);
