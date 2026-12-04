// The drift workflow: what it reads of AWS's agent and client, and what it opens.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { parse } from "yaml";
import { extract } from "./upstream-drift/extract.mjs";
import { readUpstreams } from "./upstream-drift/read.mjs";
import { upstreams } from "./upstream-drift/upstreams.mjs";

const fixtures = join(import.meta.dirname, "upstream-drift/fixtures");

// A file of AWS's source at a version. The later version's folder holds only the
// files that are not as they were in the earlier one.
const source =
  (name, ...versions) =>
  (path) => {
    const at = versions
      .map((version) => join(fixtures, name, version, path))
      .find((file) => existsSync(file));
    return at && readFileSync(at, "utf8");
  };

// What a manifest lacks of another, and what it has beyond it.
function difference(before, after) {
  const lines = (text) => text.split("\n");
  return [
    ...lines(before)
      .filter((line) => !lines(after).includes(line))
      .map((line) => `- ${line}`),
    ...lines(after)
      .filter((line) => !lines(before).includes(line))
      .map((line) => `+ ${line}`),
  ];
}

test("the extractor finds what AWS changed in its client from 1.2.633.0 to 1.2.764.0", () => {
  const { files } = upstreams["aws-client"];
  const before = extract(files, source("aws-client", "1.2.633.0"));
  const after = extract(files, source("aws-client", "1.2.764.0", "1.2.633.0"));

  assert.deepEqual(difference(before, after), [
    '+ src/config/config.go const ServiceName = "ssmmessages"',
    '+ src/service/service.go OpenDataChannelInput.ClientVersion *string `json:"ClientVersion" min:"1" type:"string" required:"true"`',
  ]);
});

test("the extractor finds what AWS changed in its agent from 3.3.5700.0 to 3.3.5708.0", () => {
  const { files } = upstreams["aws-agent"];
  const before = extract(files, source("aws-agent", "3.3.5700.0"));
  const after = extract(files, source("aws-agent", "3.3.5708.0", "3.3.5700.0"));

  assert.deepEqual(difference(before, after), [
    '+ agent/appconfig/constants.go const GCP Provider = "GCP"',
  ]);
  // One of each kind of thing that crosses the wire.
  for (const line of [
    'agent/session/config/config.go const ServiceName = "ssmmessages"',
    'agent/session/contracts/model.go const InteractiveShellMessage string = "interactive_shell"',
    'agent/session/contracts/model.go HandshakeRequestPayload.AgentVersion string `json:"AgentVersion"`',
    "agent/session/contracts/agentmessage.go const AgentMessage_PayloadDigestLength = 32",
    'agent/session/plugins/port/port.go const muxKeepAliveDisabledAfterThisClientVersion = "1.2.331.0"',
    "extra/aws-sdk-go-v2/service/ssm/api_op_RegisterManagedInstance.go RegisterManagedInstanceInput.Fingerprint *string",
    "extra/aws-sdk-go-v2/service/ssm/api_op_UpdateInstanceInformation.go UpdateInstanceInformationInput.SSMConnectionChannel *string",
  ]) {
    assert.ok(before.split("\n").includes(line), line);
  }
});

const go = (
  text,
  { files = [{ path: "a.go", all: true, names: ["A"] }] } = {},
) => extract(files, () => text);

test("a manifest with anything missing is an error, and never a shorter manifest", () => {
  const cases = [
    ["a.go is not there", undefined],
    ["a.go declares no A", ""],
    ["a.go declares no A", "package a\n"],
    ["a.go declares no A", "package a\n\nconst B = 1\n"],
    ["a.go declares no A", "package a\n\nvar A = 1\n"],
    ["a.go declares no A", "package a\n\nfunc A() {\n\tconst A = 1\n}\n"],
    ["a.go declares no A", "package a\n\n// const A = 1\n"],
    ["a.go declares no A", "package a\n\nconst s = `\nconst A = 1\n`\n"],
    ["a.go cannot be read", "package a\n\nconst A = 1\n\nfunc f() {\n"],
    ["a.go cannot be read", 'package a\n\nconst A = "1\n'],
    ["a.go cannot be read", "package a\n\nconst A\n"],
    ["a.go cannot be read", "<!DOCTYPE html>\n<p>It isn't here</p>\n"],
  ];
  for (const [problem, text] of cases) {
    assert.throws(() => go(text), { message: new RegExp(problem) }, text);
  }
  const provider = [{ path: "a.go", names: ["A"], types: ["Provider"] }];
  assert.throws(() => go("package a\n\nconst A = 1\n", { files: provider }), {
    message: /a.go declares no Provider/,
  });
  for (const { files } of Object.values(upstreams)) {
    assert.notEqual(files.length, 0);
    for (const { path, names } of files) assert.notEqual(names.length, 0, path);
  }
});

test("the extractor reads Go as Go does, and writes one line of plain text for each thing", () => {
  const text = String.raw`package a // a package

/* const Not = 1
   type Not struct { */
import ("fmt"; "time")

const A, B uint8 = 1, 2
const (
	First = iota + 1 // one
	Second
	Text string = "a } \" // not a comment"
	Same
	Rune = '{'; Sum = 1 +
		2
)

func f() { const Not = '}' }

type (
	Named   map[string][]Other
	Field   struct {
		C, D, e int  ${"`"}json:"c"${"`"}
		Deep struct {
			F string
		} ${"`"}json:"deep"${"`"}
		Embedded
		*pkg.Pointer ${"`"}json:",inline"${"`"}
		embedded
		_ struct{}
		hidden string
	}
	Not interface{ M() }
)

const Raw = ${"`"}<!-- @someone
${"\u202e\u00e9`"}
const Ticks = "${"```"}"
`;
  assert.deepEqual(go(text).split("\n"), [
    "a.go const A, B uint8 = 1, 2",
    "a.go const First = iota + 1 (iota is 0)",
    "a.go const Second = iota + 1 (iota is 1)",
    String.raw`a.go const Text string = "a } \" // not a comment"`,
    String.raw`a.go const Same string = "a } \" // not a comment"`,
    "a.go const Rune = '{'",
    "a.go const Sum = 1 + 2",
    "a.go type Named map[string][]Other",
    "a.go type Field struct",
    'a.go Field.C int `json:"c"`',
    'a.go Field.D int `json:"c"`',
    'a.go Field.Deep struct { F string; } `json:"deep"`',
    "a.go Field embeds Embedded",
    'a.go Field embeds *pkg.Pointer `json:",inline"`',
    "a.go const Raw = `<!-- @someone\\u{a}\\u{202e}\\u{e9}`",
    'a.go const Ticks = "```"',
    "",
  ]);
});

const root = join(import.meta.dirname, "..");

test("each upstream's version is pinned in one place, with the manifest at that version", () => {
  for (const [name, { files }] of Object.entries(upstreams)) {
    const file = (it) => readFileSync(join(root, "upstream", name, it), "utf8");
    assert.match(file("version.txt"), /^\d+\.\d+\.\d+\.\d+\n$/);
    const manifest = file("manifest.txt");
    for (const { path, names } of files) {
      for (const declared of names) {
        const line = new RegExp(`^${path} (const|type) ${declared} `, "m");
        assert.match(manifest, line);
      }
    }
  }
});

function folder(t) {
  const path = mkdtempSync(join(tmpdir(), "zae-tunnel-drift-"));
  t.after(() => rmSync(path, { recursive: true }));
  return path;
}

function write(path, text) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text);
}

const identity = {
  GIT_CONFIG_GLOBAL: "/dev/null",
  GIT_AUTHOR_NAME: "AWS",
  GIT_AUTHOR_EMAIL: "aws@example.com",
  GIT_COMMITTER_NAME: "AWS",
  GIT_COMMITTER_EMAIL: "aws@example.com",
};
const gitIn =
  (directory, env = identity) =>
  (...args) =>
    execFileSync("git", args, {
      cwd: directory,
      encoding: "utf8",
      env: { ...process.env, ...env },
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();

const aSource = (value) => `package wire\n\nconst Wire = "${value}"\n`;
const aManifest = (value) => `wire.go const Wire = "${value}"\n`;
const daysAgo = (days) => new Date(Date.now() - days * 24 * 3600 * 1000);

/**
 * An upstream: a repository with what each tag's source holds, and a version file that
 * a server answers with. Our pin of it is in `pins`.
 */
async function anUpstream(t, { pinned, published, since = daysAgo(1), tags }) {
  const repository = folder(t);
  const git = gitIn(repository);
  git("init", "--quiet", "--initial-branch", "main");
  for (const [tag, value] of Object.entries(tags)) {
    write(join(repository, "wire.go"), value === null ? "" : aSource(value));
    git("add", ".");
    git("commit", "--quiet", "--allow-empty", "--message", tag);
    git("tag", tag);
  }
  const server = createServer((_, response) => {
    if (published === null) return response.writeHead(503).end("busy");
    const date = { "last-modified": since.toUTCString() };
    response.writeHead(200, date).end(published);
  });
  await new Promise((listening) => server.listen(0, "127.0.0.1", listening));
  t.after(() => server.close());
  const pins = folder(t);
  write(join(pins, "wire/version.txt"), `${pinned}\n`);
  write(join(pins, "wire/manifest.txt"), aManifest(tags[pinned] ?? ""));
  const log = [];
  const proposal = join(folder(t), "proposal");
  return {
    git,
    log,
    pins,
    proposal,
    repository,
    read: () =>
      readUpstreams({
        upstreams: {
          wire: {
            title: "AWS's wire",
            versionFile: `http://127.0.0.1:${server.address().port}/VERSION`,
            repository: `file://${repository}`,
            files: [{ path: "wire.go", names: ["Wire"] }],
          },
        },
        pins,
        proposal,
        log: (line) => log.push(line),
      }),
    proposed: () =>
      readFileSync(join(proposal, "wire/version.txt"), "utf8") +
      readFileSync(join(proposal, "wire/manifest.txt"), "utf8"),
  };
}

test("a version that is pinned already proposes nothing", async (t) => {
  const aws = await anUpstream(t, {
    pinned: "1.2.9.0",
    published: "1.2.9.0\n",
    tags: { "1.2.9.0": "one" },
  });

  assert.deepEqual(await aws.read(), { changed: false, attention: [] });
  assert.ok(!existsSync(aws.proposal));
  assert.match(
    aws.log.join("\n"),
    /AWS's wire: 1.2.9.0 is pinned and published/,
  );
});

test("a newer version with a tag is proposed, with its manifest", async (t) => {
  const aws = await anUpstream(t, {
    pinned: "1.2.9.0",
    published: "1.2.10.0",
    tags: { "1.2.9.0": "one", "1.2.10.0": "two", "v1.2.99.0": "x", help: "x" },
  });

  assert.deepEqual(await aws.read(), { changed: true, attention: [] });
  assert.equal(aws.proposed(), `1.2.10.0\n${aManifest("two")}`);
  assert.match(aws.log.join("\n"), /1.2.9.0 is pinned, and 1.2.10.0 is new/);
  // What is pinned is a pull request's to change.
  assert.equal(
    readFileSync(join(aws.pins, "wire/version.txt"), "utf8"),
    "1.2.9.0\n",
  );
});

test("a version with no tag yet waits, and is said in the log", async (t) => {
  const aws = await anUpstream(t, {
    pinned: "1.2.9.0",
    published: "1.2.10.0",
    since: daysAgo(13),
    tags: { "1.2.9.0": "one" },
  });

  assert.deepEqual(await aws.read(), { changed: false, attention: [] });
  assert.ok(!existsSync(aws.proposal));
  assert.match(aws.log.join("\n"), /1.2.10.0 .* has no tag yet/);
});

test("a version that waited too long for its tag is for a person to look at", async (t) => {
  const aws = await anUpstream(t, {
    pinned: "1.2.9.0",
    published: "1.2.10.0",
    since: daysAgo(15),
    tags: { "1.2.9.0": "one" },
  });

  const { changed, attention } = await aws.read();
  assert.equal(changed, false);
  assert.match(
    attention.join("\n"),
    /^AWS's wire 1.2.10.0 .* no tag .* 15 days$/,
  );
});

test("while a version waits for its tag, the newest before it that has one is proposed", async (t) => {
  const aws = await anUpstream(t, {
    pinned: "1.2.9.0",
    published: "1.2.12.0",
    since: daysAgo(15),
    tags: {
      "1.2.9.0": "one",
      "1.2.10.0": "two",
      "1.2.11.0": "three",
      // Not published yet.
      "1.2.13.0": "four",
    },
  });

  const { changed, attention } = await aws.read();
  assert.equal(changed, true);
  assert.equal(aws.proposed(), `1.2.11.0\n${aManifest("three")}`);
  assert.equal(attention.length, 1);
});

test("a published version that is older than the pin is for a person to look at", async (t) => {
  const aws = await anUpstream(t, {
    pinned: "1.2.10.0",
    published: "1.2.9.0",
    tags: { "1.2.9.0": "one", "1.2.10.0": "two" },
  });

  const { changed, attention } = await aws.read();
  assert.equal(changed, false);
  assert.match(attention.join("\n"), /1.2.9.0 .* older than 1.2.10.0/);
});

test("what cannot be read fails the run, and proposes nothing", async (t) => {
  const tags = { "1.2.9.0": "one", "1.2.10.0": "two" };
  const at = { pinned: "1.2.9.0", published: "1.2.10.0", tags };
  const cases = [
    [/answered 503/, { ...at, published: null }],
    [/holds no version: ""/, { ...at, published: "" }],
    [/holds no version: "<Error>\\n::x"/, { ...at, published: "<Error>\n::x" }],
    [/holds no version/, { ...at, published: "1.2.10.0; rm -rf" }],
    [/has no date/, { ...at, published: "1.2.10.0", since: new Date("no") }],
    // Its own tag is gone, or holds something else than it did.
    [/1.2.8.0/, { ...at, pinned: "1.2.8.0" }],
    [
      /AWS's wire 1.2.10.0: wire.go declares no Wire/,
      { ...at, tags: { ...tags, "1.2.10.0": null } },
    ],
  ];
  for (const [problem, made] of cases) {
    const aws = await anUpstream(t, made);
    await assert.rejects(aws.read(), { message: problem });
    assert.ok(!existsSync(aws.proposal), String(problem));
  }
});

test("a manifest in the repository that is not of its pin fails the run", async (t) => {
  const aws = await anUpstream(t, {
    pinned: "1.2.9.0",
    published: "1.2.9.0",
    tags: { "1.2.9.0": "one" },
  });
  write(join(aws.pins, "wire/manifest.txt"), aManifest("another"));

  await assert.rejects(aws.read(), {
    message: /wire\/manifest.txt is not .* 1.2.9.0.*--manifests/,
  });
});

test("a file that is no file in AWS's source is not followed", async (t) => {
  const aws = await anUpstream(t, {
    pinned: "1.2.9.0",
    published: "1.2.10.0",
    tags: { "1.2.9.0": "one" },
  });
  const { repository } = aws;
  rmSync(join(repository, "wire.go"));
  symlinkSync("/etc/hostname", join(repository, "wire.go"));
  aws.git("add", ".");
  aws.git("commit", "--quiet", "--message", "a link");
  aws.git("tag", "1.2.10.0");

  await assert.rejects(aws.read(), { message: /wire.go is not there/ });
});

const BRANCH = "upstream/drift";
const bot = {
  GIT_CONFIG_GLOBAL: "/dev/null",
  GIT_AUTHOR_NAME: "github-actions[bot]",
  GIT_AUTHOR_EMAIL: "41898282+github-actions[bot]@users.noreply.github.com",
  GIT_COMMITTER_NAME: "github-actions[bot]",
  GIT_COMMITTER_EMAIL: "41898282+github-actions[bot]@users.noreply.github.com",
};

/** A repository on GitHub with our pins in it, and a checkout of its main. */
function aRepository(t) {
  const github = folder(t);
  const checkout = folder(t);
  const state = join(folder(t), "state.json");
  const output = join(folder(t), "output");
  const bin = folder(t);
  symlinkSync(join(fixtures, "gh"), join(bin, "gh"));
  gitIn(github)("init", "--quiet", "--bare", "--initial-branch", "main");
  const git = gitIn(checkout);
  git("init", "--quiet", "--initial-branch", "main");
  git("remote", "add", "origin", `file://${github}`);
  const pins = {
    "aws-agent": ["3.3.1.0", "a\nb\n"],
    "aws-client": ["1.2.1.0", "c\n"],
  };
  for (const [name, [version, manifest]] of Object.entries(pins)) {
    write(join(checkout, "upstream", name, "version.txt"), `${version}\n`);
    write(join(checkout, "upstream", name, "manifest.txt"), manifest);
  }
  write(join(checkout, "README.md"), "It is here.\n");
  git("add", ".");
  git("commit", "--quiet", "--message", "Our pins");
  git("push", "--quiet", "origin", "main");
  writeFileSync(state, JSON.stringify({ pulls: [], issues: [], writes: [] }));

  return {
    git,
    github: gitIn(github),
    state: () => JSON.parse(readFileSync(state, "utf8")),
    set: (changes) => {
      const now = JSON.parse(readFileSync(state, "utf8"));
      writeFileSync(state, JSON.stringify({ ...now, ...changes }));
    },
    /** Runs a script of the workflow with a proposal, and gives what it wrote. */
    run: (script, proposal, ...args) => {
      const proposed = folder(t);
      for (const [name, [version, manifest]] of Object.entries(proposal)) {
        write(join(proposed, name, "version.txt"), version);
        write(join(proposed, name, "manifest.txt"), manifest);
      }
      const before = JSON.parse(readFileSync(state, "utf8")).writes.length;
      writeFileSync(output, "");
      const done = spawnSync(
        process.execPath,
        [
          join(import.meta.dirname, "upstream-drift", script),
          proposed,
          ...args,
        ],
        {
          cwd: checkout,
          encoding: "utf8",
          env: {
            ...process.env,
            GIT_CONFIG_GLOBAL: "/dev/null",
            PATH: `${bin}:${process.env.PATH}`,
            GH_STATE: state,
            GITHUB_OUTPUT: output,
            GITHUB_REPOSITORY: "zeroae/zae-tunnel",
          },
        },
      );
      return {
        status: done.status,
        said: done.stdout + done.stderr,
        output: readFileSync(output, "utf8"),
        writes: JSON.parse(readFileSync(state, "utf8")).writes.slice(before),
      };
    },
  };
}

const newAgent = { "aws-agent": ["3.3.2.0\n", "a\nB\n"] };

test("a proposal opens a pull request, with the new pin and manifest and the diff", (t) => {
  const repository = aRepository(t);
  const { status, said, output, writes } = repository.run(
    "pull-request.mjs",
    newAgent,
  );

  assert.equal(status, 0, said);
  assert.equal(
    repository.github("diff", "--stat=99", "main", BRANCH),
    [
      "upstream/aws-agent/manifest.txt | 2 +-",
      " upstream/aws-agent/version.txt  | 2 +-",
      " 2 files changed, 2 insertions(+), 2 deletions(-)",
    ].join("\n"),
  );
  assert.equal(
    repository.github("log", "--format=%s %an %ae", `main..${BRANCH}`),
    "chore(upstream): AWS's agent is pinned at 3.3.2.0 github-actions[bot] 41898282+github-actions[bot]@users.noreply.github.com",
  );
  assert.equal(writes.length, 1);
  const [{ body, ...pull }] = writes;
  assert.deepEqual(pull, {
    method: "POST",
    path: "/repos/zeroae/zae-tunnel/pulls",
    title: "chore(upstream): AWS's agent is pinned at 3.3.2.0",
    head: BRANCH,
    base: "main",
  });
  assert.match(body, /AWS's agent 3.3.1.0.*3.3.2.0/);
  assert.match(
    body,
    /https:\/\/github.com\/aws\/amazon-ssm-agent\/compare\/3.3.1.0\.\.\.3.3.2.0/,
  );
  assert.match(body, /\n```diff\n@@ [^\n]+\n-b\n\+B\n```\n/);
  assert.match(body, /\*\*Approve workflows to run\*\*/);
  // The pairings run again whenever the body is written, as it was here.
  assert.equal(
    output,
    "url=https://github.com/zeroae/zae-tunnel/pulls/101\nnumber=101\nwritten=true\n",
  );
});

test("the same proposal again leaves the branch and the pull request as they are", (t) => {
  const repository = aRepository(t);
  const first = repository.run("pull-request.mjs", newAgent);
  const branch = repository.github("rev-parse", BRANCH);
  // Main moved on meanwhile.
  repository.git("commit", "--quiet", "--allow-empty", "--message", "more");
  const second = repository.run("pull-request.mjs", newAgent);

  assert.equal(second.status, 0, second.said);
  assert.deepEqual(second.writes, []);
  assert.equal(repository.github("rev-parse", BRANCH), branch);
  // Nor do the pairings run again.
  assert.equal(
    second.output,
    first.output.replace("written=true", "written=false"),
  );
});

test("a later proposal replaces the one that is open, from main as it is now", (t) => {
  const repository = aRepository(t);
  repository.run("pull-request.mjs", newAgent);
  repository.git("commit", "--quiet", "--allow-empty", "--message", "more");
  repository.git("push", "--quiet", "origin", "main");
  const { status, said, output, writes } = repository.run("pull-request.mjs", {
    "aws-agent": ["3.3.3.0\n", "a\nC\n"],
    "aws-client": ["1.2.2.0\n", "c\n"],
  });

  assert.equal(status, 0, said);
  assert.equal(
    repository.github("rev-parse", `${BRANCH}^`),
    repository.github("rev-parse", "main"),
  );
  assert.equal(
    repository.github("show", `${BRANCH}:upstream/aws-agent/version.txt`),
    "3.3.3.0",
  );
  assert.equal(writes.length, 1);
  assert.equal(writes[0].method, "PATCH");
  assert.equal(writes[0].path, "/repos/zeroae/zae-tunnel/pulls/101");
  assert.equal(
    writes[0].title,
    "chore(upstream): AWS's agent is pinned at 3.3.3.0 and AWS's client is pinned at 1.2.2.0",
  );
  assert.match(writes[0].body, /\n-b\n\+C\n/);
  assert.match(
    writes[0].body,
    /AWS's client 1.2.1.0.*\n\nIts wire manifest is the same/,
  );
  assert.match(output, /^url=.*\/pulls\/101\nnumber=101\nwritten=true\n$/);
});

test("a pull request that a run failed to open is opened by the next", (t) => {
  const repository = aRepository(t);
  repository.run("pull-request.mjs", newAgent);
  repository.set({ pulls: [] });
  const { status, said, writes } = repository.run("pull-request.mjs", newAgent);

  assert.equal(status, 0, said);
  assert.deepEqual(
    writes.map(({ method, path }) => `${method} ${path}`),
    ["POST /repos/zeroae/zae-tunnel/pulls"],
  );
});

test("a pull request that a run failed to update is updated by the next", (t) => {
  const repository = aRepository(t);
  const {
    writes: [{ body }],
  } = repository.run("pull-request.mjs", newAgent);
  const {
    pulls: [pull],
  } = repository.state();
  repository.set({
    pulls: [{ ...pull, title: "of before", body: "of before" }],
  });
  const { status, said, writes } = repository.run("pull-request.mjs", newAgent);

  assert.equal(status, 0, said);
  assert.equal(writes.length, 1);
  assert.equal(writes[0].method, "PATCH");
  assert.equal(writes[0].body, body);
});

const newerAgent = { "aws-agent": ["3.3.3.0\n", "a\nC\n"] };

/** Somebody's commit on the branch, beyond what the workflow put there. */
function somebodysCommit({ git }, env = identity) {
  git("fetch", "--quiet", "origin", BRANCH);
  git("checkout", "--quiet", "--detach", "FETCH_HEAD");
  const commit = [
    "commit",
    "--quiet",
    "--allow-empty",
    "--message",
    "Our side",
  ];
  execFileSync("git", commit, {
    cwd: git("rev-parse", "--show-toplevel"),
    env: { ...process.env, ...env },
  });
  git("push", "--quiet", "origin", `HEAD:refs/heads/${BRANCH}`);
  git("checkout", "--quiet", "main");
}

test("a branch with somebody's commit on it is not written over, and the run fails", (t) => {
  // Written by somebody, and the workflow's own with somebody's hand in it.
  for (const env of [
    identity,
    { ...bot, GIT_COMMITTER_EMAIL: "x@example.com" },
  ]) {
    const repository = aRepository(t);
    repository.run("pull-request.mjs", newAgent);
    somebodysCommit(repository, env);
    const branch = repository.github("rev-parse", BRANCH);

    const same = repository.run("pull-request.mjs", newAgent);
    assert.equal(same.status, 0, same.said);
    assert.deepEqual(same.writes, []);
    const newer = repository.run("pull-request.mjs", newerAgent);
    assert.equal(newer.status, 1);
    assert.match(
      newer.said,
      /upstream\/drift holds a commit of somebody else's/,
    );
    assert.deepEqual(newer.writes, []);
    assert.equal(newer.output, "");
    assert.equal(repository.github("rev-parse", BRANCH), branch);
  }
});

test("a branch that is merged already is written over, and gets a pull request of its own", (t) => {
  const repository = aRepository(t);
  repository.run("pull-request.mjs", newAgent);
  somebodysCommit(repository);
  const {
    pulls: [pull],
  } = repository.state();
  const head = { ref: BRANCH, sha: repository.github("rev-parse", BRANCH) };
  repository.set({
    pulls: [
      { ...pull, head, state: "closed", merged_at: "2026-12-03T00:00:00Z" },
    ],
  });
  const { status, said, writes } = repository.run(
    "pull-request.mjs",
    newerAgent,
  );

  assert.equal(status, 0, said);
  assert.equal(writes.length, 1);
  assert.equal(writes[0].method, "POST");
  assert.equal(
    repository.github("log", "--format=%an", `main..${BRANCH}`),
    "github-actions[bot]",
  );
});

test("a branch with no commit of its own is written over", (t) => {
  const repository = aRepository(t);
  repository.git("push", "--quiet", "origin", `main:refs/heads/${BRANCH}`);
  const { status, said } = repository.run("pull-request.mjs", newAgent);

  assert.equal(status, 0, said);
});

test("AWS's text stays in its code block, whatever it holds and however long it is", (t) => {
  const hostile =
    "`````\n</pre> @someone #1 <!-- upstream-drift: x --> $(id) ${{ 1 }}";
  const long = Array.from({ length: 9000 }, (_, at) => `line ${at} @someone`);
  const manifest = `${hostile}\n${long.join("\n")}\n${"x".repeat(70_000)}\n`;
  const repository = aRepository(t);
  const {
    status,
    said,
    writes: [{ body }],
  } = repository.run("pull-request.mjs", {
    "aws-agent": ["3.3.2.0\n", manifest],
    "aws-client": ["1.2.2.0\n", manifest],
  });

  assert.equal(status, 0, said);
  // GitHub takes 65536, and the pairings' results are to fit in too.
  assert.ok(body.length < 45_000, String(body.length));
  const outside = body.replace(/^(`{6,})diff\n[\s\S]*?^\1$/gm, "(a block)");
  assert.equal(outside.match(/\(a block\)/g).length, 2);
  assert.doesNotMatch(outside, /@|line \d|\$|`{3}|xxx/);
  assert.equal(
    outside.match(
      /The diff is cut short here. The whole of it is in .*manifest.txt/g,
    ).length,
    2,
  );
});

test("a proposal that is not a version and a manifest is refused", (t) => {
  const cases = [
    [/no version/, { "aws-agent": ["3.3.2.0; x\n", "a\n"] }],
    [/no version/, { "aws-agent": ["3.3.2.0\n3.3.3.0\n", "a\n"] }],
    [/no manifest/, { "aws-agent": ["3.3.2.0\n", ""] }],
    [/no manifest/, { "aws-agent": ["3.3.2.0\n", "a\r\n"] }],
    [/no manifest/, { "aws-agent": ["3.3.2.0\n", "a‮\n"] }],
    [/no manifest/, { "aws-agent": ["3.3.2.0\n", "a"] }],
    [/proposes nothing/, { another: ["3.3.2.0\n", "a\n"] }],
  ];
  for (const [problem, proposal] of cases) {
    for (const script of ["pull-request.mjs", "issue.mjs"]) {
      const repository = aRepository(t);
      const { status, said, writes } = repository.run(script, proposal);
      assert.equal(status, 1, String(problem));
      assert.match(said, problem);
      assert.deepEqual(writes, []);
      assert.equal(repository.github("branch", "--list", BRANCH), "");
    }
  }
});

const PULL = "https://github.com/zeroae/zae-tunnel/pull/101";

test("a manifest that differs opens an issue for triage, which links the pull request", (t) => {
  const repository = aRepository(t);
  repository.run("pull-request.mjs", newAgent);
  const { status, said, writes } = repository.run("issue.mjs", newAgent, PULL);

  assert.equal(status, 0, said);
  assert.equal(writes.length, 1);
  const [{ body, ...issue }] = writes;
  assert.deepEqual(issue, {
    method: "POST",
    path: "/repos/zeroae/zae-tunnel/issues",
    title: "The wire manifest of AWS's agent 3.3.2.0 is not that of 3.3.1.0",
    type: "Task",
    labels: ["triage:needs-triage", "origin:alarm"],
  });
  assert.ok(body.includes(PULL));
  assert.match(body, /\n```diff\n@@ [^\n]+\n-b\n\+B\n```\n/);
});

test("a manifest that is the same opens no issue", (t) => {
  const repository = aRepository(t);
  const same = { "aws-agent": ["3.3.2.0\n", "a\nb\n"] };
  const { status, said, writes } = repository.run("issue.mjs", same, PULL);

  assert.equal(status, 0, said);
  assert.deepEqual(writes, []);
});

test("each two versions get one issue, whatever became of it", (t) => {
  const repository = aRepository(t);
  const both = { ...newAgent, "aws-client": ["1.2.2.0\n", "d\n"] };
  assert.equal(repository.run("issue.mjs", both, PULL).writes.length, 2);
  // Many others of the workflow's, so that they are not on the first page.
  const others = Array.from({ length: 5 }, (_, at) => ({
    number: at,
    state: "open",
    user: { login: "github-actions[bot]" },
    body: null,
  }));
  const issues = repository.state().issues.map((issue) => ({
    ...issue,
    state: "closed",
    title: "Triaged",
    labels: [],
  }));
  repository.set({ issues: [...others, ...issues] });

  assert.deepEqual(repository.run("issue.mjs", both, PULL).writes, []);
  const [later, ...rest] = repository.run("issue.mjs", newerAgent, PULL).writes;
  assert.match(later.title, /3.3.3.0 is not that of 3.3.1.0/);
  assert.deepEqual(rest, []);
});

test("nobody else's issue, and no text of AWS's, stands in for the workflow's own", (t) => {
  const repository = aRepository(t);
  const {
    writes: [{ body }],
  } = repository.run("issue.mjs", newAgent, PULL);
  const bots = { login: "github-actions[bot]" };
  repository.set({
    issues: [
      { number: 1, state: "open", user: { login: "someone" }, body },
      { number: 2, state: "open", user: bots, body: `A diff\n${body}` },
    ],
  });

  assert.equal(repository.run("issue.mjs", newAgent, PULL).writes.length, 1);
});

test("an issue that came out with no label for triage fails the run", (t) => {
  const repository = aRepository(t);
  repository.set({ dropsLabels: true });
  const { status, said } = repository.run("issue.mjs", newAgent, PULL);

  assert.equal(status, 1);
  assert.match(said, /issues\/101 has no label triage:needs-triage/);
});

const workflowText = () =>
  readFileSync(join(root, ".github/workflows/upstream-drift.yml"), "utf8");
const workflow = () => parse(workflowText());
const named = (job) =>
  job.steps.map(({ run, uses }) => run ?? uses.split("@")[0]);

test("the drift workflow runs every day, or by hand, one run at a time", () => {
  const { on, concurrency } = workflow();

  assert.deepEqual(Object.keys(on), ["schedule", "workflow_dispatch"]);
  assert.equal(on.schedule.length, 1);
  assert.match(on.schedule[0].cron, /^\d+ \d+ \* \* \*$/);
  assert.equal(on.workflow_dispatch, null);
  assert.match(concurrency.group, /^[a-z-]+$/);
  assert.equal(concurrency["cancel-in-progress"], false);
});

test("each job of the drift workflow may write what it writes and no more", () => {
  const { permissions, jobs } = workflow();

  assert.deepEqual(permissions, { contents: "read" });
  assert.deepEqual(
    Object.fromEntries(
      Object.entries(jobs).map(([name, job]) => [name, job.permissions]),
    ),
    {
      read: undefined,
      attention: {},
      "pull-request": { contents: "write", "pull-requests": "write" },
      pairings: { actions: "write" },
      issue: { contents: "read", issues: "write" },
    },
  );
  // Neither AWS nor a stored secret, and only the workflow's own token.
  const text = JSON.stringify(workflow());
  assert.doesNotMatch(text, /\bsecrets\b|aws-actions|id-token|AWS_/i);
  assert.doesNotMatch(JSON.stringify(jobs.read), /token/i);
  for (const name of ["pull-request", "pairings", "issue"]) {
    const holds = jobs[name].steps.filter((step) =>
      JSON.stringify(step).includes("github.token"),
    );
    // The step that needs it, alone.
    assert.equal(holds.length, 1);
    assert.deepEqual(holds[0], jobs[name].steps.at(-1));
    assert.equal(jobs[name].env, undefined);
  }
});

test("the jobs that may write run only our own scripts, with what the first job found", () => {
  const { jobs } = workflow();
  const before = [
    "scripts/check-toolset.sh git gh",
    "actions/setup-node",
    "actions/download-artifact",
  ];

  assert.deepEqual(named(jobs["pull-request"]), [
    "actions/checkout",
    ...before,
    'node scripts/upstream-drift/pull-request.mjs "$RUNNER_TEMP/proposal"',
  ]);
  assert.deepEqual(named(jobs.issue), [
    "actions/checkout",
    ...before,
    'node scripts/upstream-drift/issue.mjs "$RUNNER_TEMP/proposal" "$PULL_REQUEST"',
  ]);
  for (const job of Object.values(jobs)) {
    for (const { uses, with: given, run, ...step } of job.steps) {
      if (uses?.startsWith("actions/checkout@")) {
        assert.equal(given["persist-credentials"], false);
      }
      // What a job is given comes to a shell as a variable, never as its text.
      assert.doesNotMatch(run ?? "", /\$\{\{/);
      assert.equal(step["continue-on-error"], undefined);
    }
  }
  // Whose commits the branch holds is told from the history.
  assert.equal(jobs["pull-request"].steps[0].with["fetch-depth"], 0);
  for (const name of ["pull-request", "issue"]) {
    const { with: from } = jobs[name].steps.find(({ uses }) =>
      uses?.startsWith("actions/download-artifact@"),
    );
    assert.deepEqual(from, {
      name: "proposal",
      path: "${{ runner.temp }}/proposal",
    });
    // Never Spot, which AWS takes back.
    assert.doesNotMatch(jobs[name]["runs-on"], /spot/);
    assert.equal(
      jobs[name].if,
      "needs.read.outputs.changed == 'true' && github.ref == 'refs/heads/main'",
    );
  }
  assert.equal(jobs["pull-request"].needs, "read");
  assert.deepEqual(jobs.issue.needs, ["read", "pull-request"]);
});

test("the pairings run with the pins it proposes each time its pull request's body is written, in their own workflow on main", () => {
  const { pairings } = workflow().jobs;

  assert.deepEqual(pairings.needs, ["read", "pull-request"]);
  assert.equal(
    pairings.if,
    "needs.read.outputs.changed == 'true' && github.ref == 'refs/heads/main' && needs.pull-request.outputs.written == 'true'",
  );
  assert.deepEqual(workflow().jobs["pull-request"].outputs, {
    url: "${{ steps.open.outputs.url }}",
    number: "${{ steps.open.outputs.number }}",
    written: "${{ steps.open.outputs.written }}",
  });
  assert.deepEqual(pairings.steps, [
    {
      env: {
        GH_TOKEN: "${{ github.token }}",
        PULL_REQUEST: "${{ needs.pull-request.outputs.number }}",
      },
      run: 'gh workflow run pairings.yml --repo "$GITHUB_REPOSITORY" --ref main -f pull-request="$PULL_REQUEST"',
    },
  ]);
});

test("a run in which something needs a person fails, whatever else it does", () => {
  const { read, attention } = workflow().jobs;

  assert.deepEqual(named(read).slice(-2), [
    'node scripts/upstream-drift/read.mjs "$RUNNER_TEMP/proposal"',
    "actions/upload-artifact",
  ]);
  assert.deepEqual(read.outputs, {
    changed: "${{ steps.read.outputs.changed }}",
    attention: "${{ steps.read.outputs.attention }}",
  });
  assert.equal(attention.needs, "read");
  assert.equal(attention.if, "needs.read.outputs.attention != ''");
  const [step, ...rest] = attention.steps;
  assert.deepEqual(rest, []);
  assert.deepEqual(step.env, {
    ATTENTION: "${{ needs.read.outputs.attention }}",
  });
  const done = spawnSync("bash", ["-eo", "pipefail", "-c", step.run], {
    env: { PATH: process.env.PATH, ATTENTION: "AWS's wire waits" },
    encoding: "utf8",
  });
  assert.equal(done.status, 1);
  assert.equal(done.stdout, "::error::AWS's wire waits\n");
});
