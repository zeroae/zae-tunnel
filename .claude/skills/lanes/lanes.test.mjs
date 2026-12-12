// The lanes skill (.claude/skills/lanes): its example plan, lanes.example.json, checks;
// lanes.py draws each lane's state from saved answers of GitHub and of T3's runs, in
// the shapes `gh api graphql` and `t3 workflow list --json` give, so no test reaches
// either; and a start's copy of the workflow goes into a T3 home the test makes.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const skill = import.meta.dirname;
const root = join(skill, "../../..");
const lanes = join(skill, "lanes.py");
const examplePlan = join(skill, "lanes.example.json");

const folder = () => mkdtempSync(join(tmpdir(), "lanes-test-"));
const python = (args, env = {}) =>
  spawnSync("python3", [lanes, ...args], {
    encoding: "utf8",
    env: { ...process.env, ...env },
  });

const PLAN = {
  repository: "example/repo",
  port: 47999,
  workflow: "example-lane",
  provider: "someAccount",
  model: "some-model",
  effort: "high",
  dryRunModel: "small-model",
  modelIds: { sonnet: "sonnet-of-this-account" },
  branchPrefix: "e9/",
  spec: 10,
  specs: [10],
  followUpLabels: ["origin:review"],
  marks: { live: "test deployment" },
  rules: ["Ask the owner before any deploy."],
  steps: [
    { title: "One", lanes: [{ id: "done", title: "Done", tickets: [11] }] },
    {
      title: "Two",
      lanes: [
        { id: "core", title: "Core", tickets: [12, 13] },
        { id: "blocked", title: "Blocked", tickets: [14] },
      ],
    },
    {
      title: "Three",
      lanes: [
        { id: "later", title: "Later", tickets: [15], after: ["core"] },
        { id: "own", kind: "owner", title: "Own", tickets: [16] },
      ],
    },
    {
      title: "Four",
      lanes: [
        { id: "running", title: "Running", tickets: [17] },
        { id: "stopped", title: "Stopped", tickets: [18] },
      ],
    },
    {
      title: "Follow-ups",
      lanes: [
        {
          id: "fu",
          kind: "follow-ups",
          title: "Follow-ups",
          tickets: [21, 22],
        },
        {
          id: "fu-triage",
          kind: "follow-ups",
          title: "To triage",
          tickets: [23],
        },
      ],
    },
  ],
};

const issue = (
  number,
  { open = true, labels = [], blockedBy = [], pulls = [], body = "" } = {},
) => ({
  number,
  title: `Ticket ${number}`,
  state: open ? "OPEN" : "CLOSED",
  body,
  url: `https://github.com/example/repo/issues/${number}`,
  labels: { nodes: labels.map((name) => ({ name })) },
  blockedBy: { nodes: blockedBy.map(([n, state]) => ({ number: n, state })) },
  closedByPullRequestsReferences: { nodes: pulls },
});

const ISSUES = {
  11: issue(11, { open: false }),
  12: issue(12, {
    body: "Proved against the test deployment.\n\nModels: build: sonnet medium (small code)",
  }),
  13: issue(13, {
    blockedBy: [[12, "OPEN"]],
    body: "Models: build, the migration: fable medium (SQL); build, the screen: opus high (new logic); the evidence: haiku low",
  }),
  14: issue(14, { blockedBy: [[12, "OPEN"]] }),
  15: issue(15),
  16: issue(16),
  17: issue(17),
  18: issue(18, {
    pulls: [
      {
        number: 40,
        state: "OPEN",
        url: "https://github.com/example/repo/pull/40",
        isDraft: true,
      },
    ],
  }),
  19: issue(19),
  20: issue(20, { open: false }),
  21: issue(21, { labels: ["origin:review", "triage:ready-for-agent"] }),
  22: issue(22, { labels: ["origin:review", "triage:needs-triage"] }),
  23: issue(23, { labels: ["origin:review"] }),
};
const SPEC_TICKETS = [11, 12, 13, 14, 15, 16, 17, 18, 19, 20];
const GITHUB = {
  data: {
    repository: {
      s10: {
        title: "The example spec",
        subIssues: { nodes: SPEC_TICKETS.map((n) => ISSUES[n]) },
      },
      ...Object.fromEntries(
        [11, 12, 13, 14, 15, 16, 17, 18, 21, 22, 23].map((n) => [
          `t${n}`,
          ISSUES[n],
        ]),
      ),
    },
    search: { nodes: [ISSUES[21], ISSUES[22], ISSUES[23]] },
  },
};
const run = (title, status, startedAt) => ({
  runId: `${status}0000000000`,
  workflow: "example-lane",
  title,
  status,
  detail: null,
  startedAt,
});
const RUNS = [
  run("Running lane of spec #10", "running", "2026-12-09T10:00:00Z"),
  // A run the workflow refused before it named itself keeps T3's title, which ends in its key.
  run(
    "example-lane hook:wf-example-lane.start:lane:10:core",
    "stopped",
    "2026-12-09T08:00:00Z",
  ),
  run("Stopped lane of spec #10", "completed", "2026-12-09T09:00:00Z"),
  {
    ...run("Core lane of spec #10", "running", "2026-12-09T11:00:00Z"),
    workflow: "another-workflow",
  },
];

/** A plan, GitHub's answer and T3's runs in files, as the flags of lanes.py take them. */
const saved = (plan = PLAN, github = GITHUB, runs = RUNS) => {
  const at = folder();
  writeFileSync(join(at, "lanes.json"), JSON.stringify(plan));
  writeFileSync(join(at, "github.json"), JSON.stringify(github));
  writeFileSync(join(at, "runs.json"), JSON.stringify(runs));
  return [
    "--plan",
    join(at, "lanes.json"),
    "--github-file",
    join(at, "github.json"),
    "--runs-file",
    join(at, "runs.json"),
    "--project",
    "/projects/example",
  ];
};

test("the example plan checks, names every spec its lanes build, and shows each kind of lane", () => {
  const checked = python(["--plan", examplePlan, "check"]);
  assert.equal(checked.status, 0, checked.stderr);
  const plan = JSON.parse(readFileSync(examplePlan, "utf8"));
  const specs = new Set(
    plan.steps.flatMap((step) =>
      step.lanes.map((lane) => lane.spec ?? plan.spec),
    ),
  );
  assert.deepEqual([...specs].sort(), [...plan.specs].sort());
  const kinds = new Set(
    plan.steps.flatMap((step) => step.lanes.map((lane) => lane.kind ?? "spec")),
  );
  assert.deepEqual([...kinds].sort(), ["follow-ups", "owner", "spec"]);
});

test("a plan is refused with every problem said: a ticket in two lanes, a lane waiting after no lane, an unknown kind, a spec not listed", () => {
  const plan = structuredClone(PLAN);
  plan.steps[1].lanes[1].tickets.push(12);
  plan.steps[2].lanes[0].after = ["nowhere"];
  plan.steps[2].lanes[1].kind = "robot";
  plan.steps[3].lanes[0].spec = 99;
  delete plan.provider;
  const [, path] = saved(plan);
  const checked = python(["--plan", path, "check"]);
  assert.equal(checked.status, 1);
  for (const said of [
    '#12 is in two lanes, "core" and "blocked".',
    'Lane "later" waits after "nowhere", which no lane is named.',
    'Lane "own" is of kind "robot"',
    'Lane "running" builds spec 99, which is not one of "specs".',
    '"provider" is not a string.',
  ]) {
    assert.ok(
      checked.stderr.includes(said),
      `${said} not in:\n${checked.stderr}`,
    );
  }
});

test("each lane's state comes from its tickets, their blockers, the lanes it waits after and the workflow's runs", () => {
  const status = python([...saved(), "status", "--json"]);
  assert.equal(status.status, 0, status.stderr);
  const said = JSON.parse(status.stdout);
  assert.deepEqual(
    Object.fromEntries(said.lanes.map((lane) => [lane.lane, lane.status])),
    {
      done: "done",
      core: "ready",
      blocked: "waiting",
      later: "waiting",
      own: "yours",
      running: "running",
      stopped: "stopped",
      fu: "ready",
      "fu-triage": "triage",
    },
  );
  const lane = (id) => said.lanes.find((it) => it.lane === id);
  assert.deepEqual(lane("blocked").waitsOn, [12]);
  assert.deepEqual(lane("later").after, ["core"]);
  assert.deepEqual(lane("fu").toTriage, [22]);
  assert.deepEqual(lane("stopped").openPullRequests, [
    "https://github.com/example/repo/pull/40",
  ]);
  assert.deepEqual(said.unplaced, [19]);
});

test("a start sends the lane's tickets, the spec's others, its branch, its key, each ticket's model and the lane's highest, and a lane not ready starts nothing", () => {
  const flags = saved();
  const spec = python([...flags, "start", "core", "--print-request"]);
  assert.equal(spec.status, 0, spec.stderr);
  const ask = JSON.parse(spec.stdout);
  assert.deepEqual(
    { ...ask, nonce: undefined },
    {
      lane: "core",
      title: "Core lane of spec #10",
      kind: "spec",
      tickets: [12, 13],
      others: [11, 14, 15, 16, 17, 18, 19, 20],
      spec: 10,
      project: "/projects/example",
      branch: "e9/10-core",
      key: "lane:10:core:1",
      dryRun: false,
      nonce: undefined,
      provider: "someAccount",
      model: "claude-fable-5-2",
      effort: "high",
      models: {
        12: { model: "sonnet-of-this-account", effort: "medium" },
        13: { model: "claude-fable-5-2", effort: "high" },
      },
      dryRunModel: "small-model",
      rules: ["Ask the owner before any deploy."],
    },
  );
  const followUps = JSON.parse(
    python([...flags, "start", "fu", "--print-request"]).stdout,
  );
  assert.deepEqual(
    [followUps.tickets, followUps.branch, followUps.key],
    [[21], "e9/fu", "followups:10:fu:0"],
  );
  // A ticket with no Models: line is built on the plan's model and effort.
  assert.deepEqual(
    [followUps.model, followUps.effort, followUps.models],
    ["some-model", "high", { 21: { model: "some-model", effort: "high" } }],
  );
  for (const lane of [
    "done",
    "blocked",
    "own",
    "running",
    "stopped",
    "fu-triage",
  ]) {
    const refused = python([...flags, "start", lane, "--print-request"]);
    assert.equal(refused.status, 2, lane);
    assert.match(
      refused.stderr,
      /is not ready \(its state: \w+\)\. Nothing was started\./,
    );
  }
});

const freePort = () =>
  new Promise((resolve) => {
    const server = createServer();
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });

test("the board draws each lane with its badge and buttons, and the open tickets in no lane, and starts nothing for another site's page", async () => {
  const port = await freePort();
  const server = spawn(
    "python3",
    [lanes, ...saved(), "serve", "--port", String(port)],
    { stdio: ["ignore", "pipe", "pipe"] },
  );
  try {
    await new Promise((resolve, reject) => {
      server.stdout.once("data", resolve);
      server.once("exit", (code) =>
        reject(new Error(`lanes.py serve exited ${code}`)),
      );
    });
    const board = await (await fetch(`http://127.0.0.1:${port}/board`)).text();
    const card = (id) => {
      const at = board.indexOf(`data-lane="${id}"`);
      assert.notEqual(at, -1, `no lane ${id}`);
      const next = board.indexOf("data-lane=", at + 1);
      return board.slice(at, next === -1 ? undefined : next);
    };
    assert.match(card("done"), /class="badge done">Done</);
    assert.match(
      card("core"),
      /class="badge ready">Ready<[\s\S]*data-start="core"[\s\S]*data-dry="core"/,
    );
    assert.match(card("blocked"), /Waits on #12\./);
    assert.match(card("later"), /Waits on Core\./);
    assert.match(card("own"), /The owner's step[\s\S]*for a person/);
    assert.doesNotMatch(card("own"), /data-start/);
    assert.match(
      card("stopped"),
      /Go on in its thread, Stopped lane of spec #10\./,
    );
    assert.match(
      card("fu"),
      /Start takes #21, one at a time\.[\s\S]*data-triage="fu">Triage #22</,
    );
    assert.match(card("fu-triage"), /Needs triage</);
    assert.match(card("core"), /<span class="dot"><\/span><a [^>]*>#12</);
    assert.match(card("none"), /In no lane[\s\S]*>#19</);
    assert.doesNotMatch(board, />#20</);

    const page = await fetch(`http://127.0.0.1:${port}/`);
    const text = await page.text();
    assert.match(text, /<title>Lanes of example\/repo<\/title>/);
    assert.ok(
      text.includes(`"${page.headers.get("x-page-version")}"`),
      "the page holds the version it is served with",
    );

    for (const origin of ["https://elsewhere.example", undefined]) {
      const refused = await fetch(`http://127.0.0.1:${port}/start`, {
        method: "POST",
        headers: {
          "content-type": "application/json",
          ...(origin ? { origin } : {}),
        },
        body: JSON.stringify({ lane: "core", dryRun: true }),
      });
      assert.equal(refused.status, 403);
    }
  } finally {
    server.kill();
  }
});

test("a start puts the workflow in T3's workflows folder with this machine's t3 and foresight, once, and takes the prototype's copy away", () => {
  const home = folder();
  mkdirSync(join(home, "workflows"));
  writeFileSync(
    join(home, "workflows/zae-tunnel-lane.prototype.mjs"),
    "// the prototype's copy\n",
  );
  const place = () =>
    spawnSync(
      "python3",
      [
        "-c",
        "import sys; sys.path.insert(0, sys.argv[1]); import lanes; print(lanes.place_workflow('zae-tunnel-lane'))",
        skill,
      ],
      {
        encoding: "utf8",
        env: {
          ...process.env,
          T3CODE_HOME: home,
          T3_BIN: "/opt/t3/bin/t3",
          FORESIGHT_HOME: "/opt/foresight",
        },
      },
    );
  try {
    const first = place();
    assert.equal(first.status, 0, first.stderr);
    assert.equal(first.stdout.trim(), "True");
    const workflow = readFileSync(
      join(home, "workflows/zae-tunnel-lane.mjs"),
      "utf8",
    );
    assert.doesNotMatch(workflow, /__[A-Z0-9_]+__/);
    assert.ok(workflow.includes('const WORKFLOW = "zae-tunnel-lane";'));
    assert.ok(workflow.includes('const T3_BIN = "/opt/t3/bin/t3";'));
    assert.ok(workflow.includes('const FORESIGHT = "/opt/foresight";'));
    assert.ok(
      !existsSync(join(home, "workflows/zae-tunnel-lane.prototype.mjs")),
      "the prototype's copy is left beside it",
    );
    const again = place();
    assert.equal(
      again.stdout.trim(),
      "False",
      "an unchanged copy is written again",
    );
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
});

test("SKILL.md says how to read the board, edit the plan, start a lane and open the board, and names every command of lanes.py", () => {
  const guide = readFileSync(join(skill, "SKILL.md"), "utf8");
  for (const heading of [
    "## Read the board",
    "## Edit the plan",
    "## Start a lane",
    "## Open the board",
  ]) {
    assert.ok(guide.includes(`\n${heading}\n`), heading);
  }
  assert.match(guide, /kind `follow-ups`/);
  const help = python(["--help"]).stdout;
  const commands = /\{([a-z,]+)\}/.exec(help)[1].split(",");
  assert.deepEqual(commands, ["check", "status", "serve", "start", "triage"]);
  for (const command of commands) {
    assert.ok(
      guide.includes(`lanes.py ${command}`),
      `SKILL.md does not name lanes.py ${command}`,
    );
  }
});

// A T3 hook's path is /api/hooks/<id>.<trigger>/<secret> (`t3 workflow hooks`).
test("no file of the repository holds a T3 hook's path, which holds the hook's secret", () => {
  const found = spawnSync(
    "git",
    ["grep", "--untracked", "-lE", "/api/hooks/[A-Za-z0-9_-]{12,}"],
    { cwd: root, encoding: "utf8" },
  );
  assert.equal(
    found.status,
    1,
    `a hook's path is in: ${found.stdout}${found.stderr}`,
  );
});
