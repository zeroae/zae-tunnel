// The drift workflow: what it reads of AWS's agent and client, and what it opens.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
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

const go = (text, { files = [{ path: "a.go", all: true, names: ["A"] }] } = {}) =>
  extract(files, () => text);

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
const gitIn = (directory, env = identity) => (...args) =>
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
  assert.match(aws.log.join("\n"), /AWS's wire: 1.2.9.0 is pinned and published/);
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
  assert.match(attention.join("\n"), /^AWS's wire 1.2.10.0 .* no tag .* 15 days$/);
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
