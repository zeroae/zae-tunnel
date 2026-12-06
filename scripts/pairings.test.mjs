// The pairings against the real service: the parts that need no AWS, the report into
// GitHub with a stand-in for it, and the workflow. The run itself is proven by the
// workflow, every week and on each pull request that the drift workflow opens.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { once } from "node:events";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createServer as createHttpServer } from "node:http";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { parse } from "yaml";
import { CLOCK_SKEW, content, report } from "./examples/parts.mjs";
import {
  answersHttpThrough,
  BEGIN,
  END,
  EXPECTED_SESSIONS,
  earlierRuns,
  echoesThrough,
  inWords,
  LONGEST_RUN,
  ownLeft,
  PAIRINGS,
  packages,
  removeEarlierRuns,
  standIn,
  version,
  withResults,
} from "./pairings/parts.mjs";

const folder = (t) => {
  const made = mkdtempSync(join(tmpdir(), "zae-tunnel-pairings-test-"));
  t.after(() => rmSync(made, { recursive: true, force: true }));
  return made;
};

test("a version is four numbers, and nothing else goes into the address of AWS's packages", () => {
  assert.equal(version("3.3.5828.0", "it"), "3.3.5828.0");
  for (const text of [undefined, "", "latest", "3.3.5828", "3.3.5828.0/../x"]) {
    assert.throws(() => version(text, "AWS's agent"), /is no version of/);
  }
  assert.deepEqual(packages("3.3.5828.0", "1.2.896.0", "x64"), {
    agent:
      "https://s3.us-east-1.amazonaws.com/amazon-ssm-us-east-1/3.3.5828.0/debian_amd64/amazon-ssm-agent.deb",
    client:
      "https://s3.us-east-1.amazonaws.com/session-manager-downloads/plugin/1.2.896.0/ubuntu_64bit/session-manager-plugin.deb",
  });
  assert.deepEqual(packages("3.3.5828.0", "1.2.896.0", "arm64"), {
    agent:
      "https://s3.us-east-1.amazonaws.com/amazon-ssm-us-east-1/3.3.5828.0/debian_arm64/amazon-ssm-agent.deb",
    client:
      "https://s3.us-east-1.amazonaws.com/session-manager-downloads/plugin/1.2.896.0/ubuntu_arm64/session-manager-plugin.deb",
  });
  assert.throws(() => packages("3.3.5828.0", "1.2.896.0", "ia32"), /ia32/);
  assert.throws(() => packages("3.3.5828.0", "1.2.896.0/x", "x64"));
});

test("the stand-in for AWS's client says its version, and keeps AWS's answer, whether it is given by name or itself", (t) => {
  const made = folder(t);
  const program = join(made, "session-manager-plugin.cjs");
  writeFileSync(program, standIn("1.2.896.0"));
  const kept = join(made, "start.json");
  const answer = '{"SessionId":"s","TokenValue":"t","StreamUrl":"wss://x"}';
  const stand = (args, env = {}) =>
    spawnSync(process.execPath, [program, ...args], {
      encoding: "utf8",
      env: { PATH: process.env.PATH, ZAE_PAIRING_START: kept, ...env },
    });

  assert.equal(stand(["--version"]).stdout, "1.2.896.0\n");
  // As AWS's command line of now hands it, and as an older one did.
  const named = stand(["AWS_SSM_START_SESSION_RESPONSE", "us-east-1"], {
    AWS_SSM_START_SESSION_RESPONSE: answer,
  });
  assert.equal(named.status, 0, named.stderr);
  assert.equal(readFileSync(kept, "utf8"), answer);
  rmSync(kept);
  assert.equal(stand([answer, "us-east-1"]).status, 0);
  assert.equal(readFileSync(kept, "utf8"), answer);
});

/** Serves on loopback until the test ends, and gives the address. */
async function serve(t, server) {
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => server.close());
  return `127.0.0.1:${server.address().port}`;
}

const echo = (change = (data) => data) =>
  createServer((socket) => {
    socket.on("data", (data) => socket.write(change(data)));
    socket.on("error", () => {});
  });

test("the echo passes through a port only when both connections get back what they sent", async (t) => {
  const bytes = 300_000;
  await echoesThrough(await serve(t, echo()), bytes);

  // One of the two connections at a time: the small one, then the large one.
  const small = echo((data) =>
    data.length <= 6 ? Buffer.from("HELLO\n") : data,
  );
  const large = echo((data) =>
    data.length > 6 ? Buffer.from(data).fill(7, 0, 1) : data,
  );
  for (const altered of [small, large]) {
    await assert.rejects(
      echoesThrough(await serve(t, altered), bytes),
      /sent back other than/,
    );
  }
  const closing = createServer((socket) => socket.end());
  await assert.rejects(
    echoesThrough(await serve(t, closing), bytes),
    /closed after 0 of/,
  );
});

/** The test app's HTTP source and sink, or one that sends one byte more than it should. */
const testAppHttp = (more = 0) =>
  createHttpServer(async (request, response) => {
    const [, kind, count] = request.url.split("/");
    if (kind === "source") {
      return response.end(
        Buffer.concat([content(Number(count)), Buffer.alloc(more)]),
      );
    }
    const parts = [];
    for await (const part of request) parts.push(part);
    response.end(report(Buffer.concat(parts)));
  });

test("the HTTP service passes through a port only when its source and its sink are the test app's", async (t) => {
  await answersHttpThrough(await serve(t, testAppHttp()), 200_000);

  await assert.rejects(
    answersHttpThrough(await serve(t, testAppHttp(1)), 200_000),
    /GET \/source\/200000 answered 200 with 200001 bytes/,
  );
});

const results = (changes = {}) => ({
  versions: { "aws-agent": "3.3.5828.0", "aws-client": "1.2.896.0" },
  pairings: {
    "ours-aws-agent": true,
    "aws-client-ours": true,
    "ours-ours": true,
  },
  sessions: EXPECTED_SESSIONS,
  failures: [],
  ...changes,
});

// What AWS lists of the pairings' nodes and activations, at 12:40, while another run
// goes on. A run makes its activation and node after it starts, so one made longer ago
// than the longest run, give or take a clock that runs ahead, is a run's that is over.
const now = Date.parse("2026-12-05T12:40:00Z");
const minute = 60_000;
const over = now - LONGEST_RUN - CLOCK_SKEW - minute;
const going = now - LONGEST_RUN - CLOCK_SKEW + minute;
const twoRuns = {
  nodes: [
    { id: "mi-over", activation: "act-over", registered: over },
    { id: "mi-going", activation: "act-going", registered: going },
    { id: "mi-ours", activation: "act-ours", registered: now - minute },
    { id: "mi-undated", activation: "act-gone", registered: NaN },
  ],
  activations: [
    { id: "act-over", created: over },
    { id: "act-going", created: going },
    { id: "act-ours", created: now - 2 * minute },
    { id: "act-undated", created: NaN },
  ],
};

test("a run removes the nodes and activations of runs that are over, and leaves another run's that is still going", () => {
  const left = earlierRuns(twoRuns, now);

  assert.deepEqual(left.nodes, ["mi-over"]);
  assert.deepEqual(left.activations, ["act-over"]);
  // Made within the longest run, give or take the clock: a run still going may have
  // made it. A date AWS did not give says nothing, and nothing is removed for it.
  assert.deepEqual(left.others, [
    "mi-going",
    "mi-ours",
    "mi-undated",
    "act-going",
    "act-ours",
    "act-undated",
  ]);
});

test("removing what earlier runs left lets pass what another run removed first, and fails on what AWS still lists", async () => {
  const removing = (listed) => {
    const asked = [];
    const gone = (id) => {
      asked.push(id);
      return Promise.reject(new Error(`AWS refused ${id}`));
    };
    return {
      asked,
      remove: (left) =>
        removeEarlierRuns(left, {
          deregister: gone,
          deleteActivation: gone,
          listed: async () => listed,
          log: () => {},
        }),
    };
  };
  const left = { nodes: ["mi-a", "mi-b"], activations: ["act-a"], others: [] };

  const raced = removing(["mi-going"]);
  await raced.remove(left);
  assert.deepEqual(raced.asked, ["mi-a", "mi-b", "act-a"]);

  for (const still of ["mi-b", "act-a"]) {
    await assert.rejects(removing([still]).remove(left), {
      message: `AWS refused ${still}`,
    });
  }
});

test("a run's nothing-left check counts its own activation and the node that registered with it, and no other run's", () => {
  assert.deepEqual(ownLeft(twoRuns, "act-ours"), ["mi-ours", "act-ours"]);
  assert.deepEqual(ownLeft(twoRuns, "act-gone"), ["mi-undated"]);
  assert.deepEqual(ownLeft(twoRuns, "act-none"), []);
});

test("what a run found is put in words: each pairing, the versions, the sessions, and what failed", () => {
  const passed = inWords(results(), "https://run");

  assert.match(passed, /^### The pairings against the real service: passed\n/);
  assert.match(
    passed,
    /AWS's agent 3\.3\.5828\.0 and AWS's client 1\.2\.896\.0, on Linux \(\[the run\]\(https:\/\/run\)\)/,
  );
  for (const { title } of PAIRINGS) {
    assert.match(passed, new RegExp(`\\| ${title} \\| passed \\|`));
  }
  assert.match(passed, /Sessions started: 6, of 6 expected/);
  assert.doesNotMatch(passed, /What failed/);

  // What failed may hold anything a program said, and stays in its block.
  const said = "a ```` fence and @someone";
  const failed = inWords(
    results({
      pairings: { "ours-aws-agent": false, "ours-ours": true },
      sessions: undefined,
      failures: [said],
    }),
  );
  assert.match(failed, /: failed\n/);
  assert.match(failed, /\| Our client with AWS's agent \| failed \|/);
  assert.match(failed, /\| AWS's client with our agent \| not run \|/);
  assert.match(failed, /Sessions started: not counted/);
  assert.ok(failed.includes(`\`\`\`\`\`text\n${said}\n\`\`\`\`\`\n`), failed);

  assert.match(
    inWords(undefined, "https://run"),
    /: not finished\n\nThe run ended before it had results \(\[the run\]\(https:\/\/run\)\)/,
  );
});

test("the results take the place of those in a pull request's body, and are added to one that has none", () => {
  const once = withResults("The proposal.\n", results(), "https://one");

  assert.ok(once.startsWith("The proposal.\n\n<!-- pairings -->\n### "));
  assert.ok(once.endsWith(`${END}\n`));
  const twice = withResults(
    `${once}A line after.\n`,
    results({ failures: ["x"] }),
    "https://two",
  );
  assert.equal(twice.split(BEGIN).length, 2);
  assert.doesNotMatch(twice, /https:\/\/one/);
  assert.match(twice, /: failed\n/);
  assert.ok(twice.endsWith(`${END}\nA line after.\n`));
  assert.match(withResults(null, undefined), /not finished/);
});

const fixtures = join(import.meta.dirname, "upstream-drift", "fixtures");

/** GitHub, as the stand-in for `gh` holds it, and a run of a script of ours with it. */
function aGitHub(t, state = {}) {
  const made = folder(t);
  const bin = join(made, "bin");
  mkdirSync(bin);
  symlinkSync(join(fixtures, "gh"), join(bin, "gh"));
  const file = join(made, "state.json");
  const output = join(made, "output");
  writeFileSync(
    file,
    JSON.stringify({ pulls: [], issues: [], writes: [], ...state }),
  );
  return {
    state: () => JSON.parse(readFileSync(file, "utf8")),
    set: (state) => writeFileSync(file, JSON.stringify(state)),
    run: (script, args, cwd = process.cwd()) => {
      writeFileSync(output, "");
      const done = spawnSync(
        process.execPath,
        [join(import.meta.dirname, "pairings", script), ...args],
        {
          cwd,
          encoding: "utf8",
          env: {
            ...process.env,
            PATH: `${bin}:${process.env.PATH}`,
            GH_STATE: file,
            GITHUB_OUTPUT: output,
            GITHUB_REPOSITORY: "zeroae/zae-tunnel",
          },
        },
      );
      return {
        status: done.status,
        said: done.stdout + done.stderr,
        output: readFileSync(output, "utf8"),
        writes: JSON.parse(readFileSync(file, "utf8")).writes,
      };
    },
  };
}

/** A folder with results in it, as run.mjs writes them. */
function written(t, found) {
  const made = folder(t);
  if (found) writeFileSync(join(made, "results.json"), JSON.stringify(found));
  return made;
}

const drift = {
  number: 7,
  state: "open",
  user: { login: "github-actions[bot]" },
  body: "The proposal.\n",
  head: { ref: "upstream/drift", sha: "abc", repo: { full_name: "x/y" } },
  base: { ref: "main", repo: { full_name: "x/y" } },
};

test("a run that passed puts its results in the drift pull request's body, and opens no issue", (t) => {
  const github = aGitHub(t, { pulls: [{ ...drift }] });
  const { status, said, writes } = github.run("report.mjs", [
    written(t, results()),
    "7",
    "https://run",
  ]);

  assert.equal(status, 0, said);
  assert.equal(writes.length, 1);
  assert.equal(writes[0].method, "PATCH");
  assert.equal(writes[0].path, "/repos/zeroae/zae-tunnel/pulls/7");
  assert.equal(
    writes[0].body,
    withResults(drift.body, results(), "https://run"),
  );
  // The weekly canary has no pull request, and tells nothing when it passes.
  assert.deepEqual(
    github.run("report.mjs", [written(t, results()), "", "https://run"]).writes
      .length,
    1,
  );
});

test("a pull request that is not the drift workflow's keeps its body, and the run is told as not finished", (t) => {
  const other = { ...drift, number: 8, head: { ...drift.head, ref: "mine" } };
  const fork = {
    ...drift,
    number: 9,
    head: { ...drift.head, repo: { full_name: "someone/zae-tunnel" } },
  };
  for (const pull of [other, fork]) {
    const github = aGitHub(t, { pulls: [pull] });
    const { status, said, writes } = github.run("report.mjs", [
      written(t),
      String(pull.number),
      "https://run",
    ]);

    assert.equal(status, 0, said);
    assert.match(said, /not the drift workflow's pull request/);
    assert.deepEqual(
      writes.map(({ method, path }) => `${method} ${path}`),
      ["POST /repos/zeroae/zae-tunnel/issues"],
    );
  }
});

test("a pull request's body that GitHub does not give or take fails the report, after any issue", (t) => {
  const github = aGitHub(t, { pulls: [{ ...drift }] });
  const { status, said, writes } = github.run("report.mjs", [
    written(t, results()),
    "99",
    "https://run",
  ]);

  assert.notEqual(status, 0);
  assert.match(said, /no such pulls: 99/);
  assert.doesNotMatch(said, /left as it is/);
  assert.deepEqual(writes, []);

  // A pairing that failed is told in an issue all the same, before the report fails.
  const failed = github.run("report.mjs", [
    written(t, results({ failures: ["x"] })),
    "99",
    "https://run",
  ]);
  assert.notEqual(failed.status, 0);
  assert.match(failed.said, /no such pulls: 99/);
  assert.deepEqual(
    failed.writes.map(({ method, path }) => `${method} ${path}`),
    ["POST /repos/zeroae/zae-tunnel/issues"],
  );
});

test("a pairing that failed opens an issue for triage, and a later failure is a comment on it while it is open", (t) => {
  const github = aGitHub(t);
  const failed = results({
    pairings: { "ours-aws-agent": false },
    failures: ["AWS's agent did not answer"],
  });
  const first = github.run("report.mjs", [written(t, failed), "", "https://1"]);

  assert.equal(first.status, 0, first.said);
  const [issue] = first.writes;
  assert.equal(issue.method, "POST");
  assert.equal(issue.path, "/repos/zeroae/zae-tunnel/issues");
  assert.deepEqual(issue.labels, ["triage:needs-triage", "origin:alarm"]);
  assert.equal(issue.type, "Task");
  assert.ok(issue.body.startsWith("<!-- pairings: failed -->\n"));
  assert.ok(issue.body.includes(inWords(failed, "https://1")));

  const second = github.run("report.mjs", [written(t), "", "https://2"]);
  assert.equal(second.status, 0, second.said);
  assert.deepEqual(second.writes.slice(1), [
    {
      method: "POST",
      path: "/repos/zeroae/zae-tunnel/issues/101/comments",
      body: inWords(undefined, "https://2"),
    },
  ]);

  // Once it is closed, the next failure opens another.
  const state = github.state();
  state.issues[0].state = "closed";
  github.set(state);
  const third = github.run("report.mjs", [written(t), "", "https://3"]);
  assert.equal(third.status, 0, third.said);
  assert.equal(third.writes.at(-1).path, "/repos/zeroae/zae-tunnel/issues");
});

test("a run that did not finish opens an issue too, and an issue that came out with no label for triage fails the report", (t) => {
  const github = aGitHub(t, { dropsLabels: true });
  const { status, said, writes } = github.run("report.mjs", [
    written(t),
    "",
    "https://run",
  ]);

  assert.notEqual(status, 0);
  assert.match(said, /has no label triage:needs-triage/);
  assert.match(writes[0].body, /not finished/);
});

test("nobody else's issue, and no pull request, stands in for the workflow's own", (t) => {
  const marked = "<!-- pairings: failed -->\nA copy.";
  const github = aGitHub(t, {
    issues: [
      { number: 3, state: "open", user: { login: "someone" }, body: marked },
    ],
    pulls: [{ ...drift, number: 4, body: marked }],
  });
  const { status, said, writes } = github.run("report.mjs", [
    written(t, results({ failures: ["x"] })),
    "",
    "https://run",
  ]);

  assert.equal(status, 0, said);
  assert.equal(writes.length, 1);
  assert.equal(writes[0].path, "/repos/zeroae/zae-tunnel/issues");
});

test("the pins are main's, or those at the head of the drift workflow's pull request, and are four numbers", (t) => {
  const main = aGitHub(t).run("pins.mjs", []);
  assert.equal(main.status, 0, main.said);
  const pinned = (name) =>
    readFileSync(join("upstream", name, "version.txt"), "utf8").trim();
  assert.equal(
    main.output,
    `aws-agent=${pinned("aws-agent")}\naws-client=${pinned("aws-client")}\n`,
  );

  const contents = {
    "abc:upstream/aws-agent/version.txt": "3.3.9999.0\n",
    "abc:upstream/aws-client/version.txt": "1.2.999.0\n",
  };
  const github = aGitHub(t, { pulls: [drift], contents });
  const proposed = github.run("pins.mjs", ["7"]);
  assert.equal(proposed.status, 0, proposed.said);
  assert.equal(proposed.output, "aws-agent=3.3.9999.0\naws-client=1.2.999.0\n");
  assert.deepEqual(proposed.writes, []);

  const other = { ...drift, number: 8, head: { ...drift.head, ref: "mine" } };
  const fork = {
    ...drift,
    number: 9,
    head: { ...drift.head, repo: { full_name: "someone/zae-tunnel" } },
  };
  const odd = aGitHub(t, {
    pulls: [
      other,
      fork,
      { ...drift, number: 10, head: { ...drift.head, sha: "bad" } },
    ],
    contents: {
      ...contents,
      "bad:upstream/aws-agent/version.txt": "3.3.1.0; curl x\n",
    },
  });
  for (const [pull, why] of [
    ["8", /not the drift workflow's pull request/],
    ["9", /not the drift workflow's pull request/],
    ["10", /is no version of AWS's agent/],
    ["x", /no pull request's number/],
  ]) {
    const refused = odd.run("pins.mjs", [pull]);
    assert.notEqual(refused.status, 0, pull);
    assert.match(refused.said, why, pull);
    assert.equal(refused.output, "", pull);
  }
});

const workflow = () =>
  parse(readFileSync(".github/workflows/pairings.yml", "utf8"));
const steps = (job) =>
  job.steps.map(({ run, uses }) => run ?? uses.split("@")[0]);

test("the pairings run every week, or by hand, one run at a time, and never on a pull request", () => {
  const { on, permissions, concurrency, jobs } = workflow();

  assert.deepEqual(Object.keys(on), ["schedule", "workflow_dispatch"]);
  assert.equal(on.schedule.length, 1);
  assert.match(on.schedule[0].cron, /^\d+ \d+ \* \* \d$/);
  assert.deepEqual(Object.keys(on.workflow_dispatch.inputs), ["pull-request"]);
  assert.deepEqual(permissions, { contents: "read" });
  assert.deepEqual(concurrency, {
    group: "pairings",
    "cancel-in-progress": false,
  });
  assert.deepEqual(Object.keys(jobs), ["pins", "build", "run", "report"]);
  // What a run takes at most, by which another run tells what is left from what is in use.
  assert.equal(LONGEST_RUN, jobs.run["timeout-minutes"] * 60_000);
});

test("the pairings build with no token, and hold AWS's credentials only for what was built, on a runner of GitHub's", () => {
  const { pins, build, run } = workflow().jobs;

  // The pull request is read with the token, which in a private repository needs this.
  assert.deepEqual(pins.permissions, {
    contents: "read",
    "pull-requests": "read",
  });
  assert.equal(build.permissions, undefined);
  for (const job of [pins, build]) {
    assert.doesNotMatch(
      JSON.stringify(job),
      /\bsecrets\b|configure-aws-credentials|id-token/i,
    );
  }
  assert.doesNotMatch(JSON.stringify(build), /github\.token/);
  assert.deepEqual(run.needs, ["pins", "build"]);
  assert.deepEqual(run.permissions, { contents: "read", "id-token": "write" });
  assert.equal(run.environment, undefined);
  // Docker and AWS's agent, on a machine that AWS cannot take back, and the programs
  // built for its architecture. The rest on the repository's runners while it has them.
  for (const job of [build, run]) assert.equal(job["runs-on"], "ubuntu-latest");
  for (const [name, kind] of [
    ["pins", "ci-fargate-spot"],
    ["report", "ci-fargate"],
  ]) {
    assert.equal(
      workflow().jobs[name]["runs-on"],
      `\${{ vars.ZAE_CI_RUNNER && fromJSON(format('["self-hosted","${kind}","ci-cpu-2","arm64","ci-job-{0}-{1}-${name}-{2}"]', github.run_id, github.run_attempt, strategy.job-index)) || 'ubuntu-latest' }}`,
    );
  }
  assert.doesNotMatch(
    JSON.stringify(run),
    /\b(cargo|pnpm|npm|rustup)\b|install-rust/,
  );
  assert.equal(
    steps(run).at(-2),
    'node scripts/pairings/run.mjs "$RUNNER_TEMP/pairings" "$RUNNER_TEMP/results" "$AWS_AGENT" "$AWS_CLIENT"',
  );
  const signIn = run.steps.find(({ uses }) =>
    uses?.startsWith("aws-actions/configure-aws-credentials@"),
  ).with;
  assert.equal(signIn["role-to-assume"], "${{ steps.role.outputs.arn }}");
  for (const job of Object.values(workflow().jobs)) {
    for (const { uses, with: given, run: shell } of job.steps) {
      if (uses?.startsWith("actions/checkout@")) {
        assert.equal(given["persist-credentials"], false);
      }
      // What a job is given comes to a shell as a variable, never as its text.
      assert.doesNotMatch(shell ?? "", /\$\{\{/);
    }
  }
});

test("the pairings' role is the test deployment's pairings role, in the deploy role's account, and the account's id is masked", () => {
  const step = workflow().jobs.run.steps.find(({ id }) => id === "role");
  const made = mkdtempSync(join(tmpdir(), "zae-tunnel-role-"));
  const file = join(made, "output");
  writeFileSync(file, "");
  const bash = spawnSync("bash", ["-eo", "pipefail", "-c", step.run], {
    env: {
      PATH: process.env.PATH,
      GITHUB_OUTPUT: file,
      ROLE: "arn:aws:iam::123456789012:role/PowerUserPB-zae-tunnel-github-actions-deploy",
    },
    encoding: "utf8",
  });
  const output = readFileSync(file, "utf8");
  rmSync(made, { recursive: true });

  assert.equal(bash.status, 0, bash.stderr);
  assert.equal(bash.stdout, "::add-mask::123456789012\n");
  assert.equal(
    output,
    "arn=arn:aws:iam::123456789012:role/PowerUserPB-zae-tunnel-test-pairings-us-east-1\n",
  );
});

test("the report runs on main after every run that was not cancelled, whether it finished or not, and may write issues and pull requests alone", () => {
  const { run, report } = workflow().jobs;

  assert.deepEqual(report.needs, ["pins", "build", "run"]);
  assert.equal(
    report.if,
    "${{ !cancelled() && github.ref == 'refs/heads/main' }}",
  );
  assert.deepEqual(report.permissions, {
    contents: "read",
    issues: "write",
    "pull-requests": "write",
  });
  assert.equal(
    steps(report).at(-1),
    'node scripts/pairings/report.mjs "$RUNNER_TEMP/results" "$PULL_REQUEST" "$RUN"',
  );
  const holds = report.steps.filter((step) =>
    JSON.stringify(step).includes("github.token"),
  );
  assert.deepEqual(holds, [report.steps.at(-1)]);
  const upload = run.steps.at(-1);
  assert.equal(upload.if, "${{ !cancelled() }}");
  assert.equal(upload.with.name, "results");
  const download = report.steps.find(({ uses }) =>
    uses?.startsWith("actions/download-artifact@"),
  );
  assert.equal(download.with.name, "results");
  assert.equal(download.with.path, "${{ runner.temp }}/results");
});
