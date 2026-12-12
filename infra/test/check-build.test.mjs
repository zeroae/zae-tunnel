// That a deployment's broker shows the build that was deployed.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

// The SHA-256 of "test".
const BUILD =
  "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

const STANDARD = "/.well-known/oauth-protected-resource";
const OLD = "/.well-known/zae-tunnel";

/**
 * Runs the check against a broker that gives, at each path, each of its answers in
 * turn, then the last. A path it has none for is not found.
 */
async function check(t, paths) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-build-"));
  t.after(() => rmSync(folder, { recursive: true }));
  const zip = join(folder, "broker.zip");
  writeFileSync(zip, "test");

  const asked = [];
  const broker = createServer((request, response) => {
    asked.push(request.url);
    const answers = paths[request.url] ?? [[404, '{"error":"not_found"}']];
    const times = asked.filter((url) => url === request.url).length;
    const [status, body] = answers[Math.min(times, answers.length) - 1];
    response.writeHead(status).end(body);
  });
  await new Promise((resolve) => broker.listen(0, "127.0.0.1", resolve));
  t.after(() => broker.close());

  const url = `http://127.0.0.1:${broker.address().port}`;
  const outputs = join(folder, "outputs.json");
  writeFileSync(
    outputs,
    JSON.stringify({ "zae-tunnel-test": { BrokerUrl: url } }),
  );
  const program = join(import.meta.dirname, "..", "check-build.ts");
  return await new Promise((resolve) => {
    execFile(
      process.execPath,
      [program, outputs, "zae-tunnel-test", zip, "3"],
      (error, stdout, stderr) =>
        resolve({ code: error?.code ?? 0, asked, text: stdout + stderr }),
    );
  });
}

/** RFC 9728's document, with the build in what is ours (spec #360, decision 3). */
const standard = (build) => [
  200,
  JSON.stringify({
    resource: "https://broker.example",
    authorization_servers: ["https://issuer.example"],
    zae_tunnel: { build, addresses: ["https://broker.example"] },
  }),
];
/** Release 0.1.0's document. */
const old = (build) => [200, JSON.stringify({ build, scope: "x" })];

test("a broker that shows the deployed build at the standard path passes", async (t) => {
  const { code, asked, text } = await check(t, {
    [STANDARD]: [standard(BUILD)],
    [OLD]: [old("another")],
  });

  assert.equal(code, 0, text);
  assert.deepEqual(asked, [STANDARD]);
});

test("a broker that shows the deployed build after a moment passes", async (t) => {
  const { code, text } = await check(t, {
    [STANDARD]: [standard("another"), [503, "{}"], standard(BUILD)],
  });

  assert.equal(code, 0, text);
});

// A broker of release 0.1.x, whose API asks for a token at any path it has no route for,
// or whose Lambda does not know the path yet (spec #360, decision 45).
for (const [what, answer] of [
  ["asks for a token", [401, '{"message":"Unauthorized"}']],
  ["is not found", [404, '{"error":"not_found"}']],
  ["is no document", [200, "<html>"]],
]) {
  test(`a broker whose standard path ${what} is read at the old path`, async (t) => {
    const { code, asked, text } = await check(t, {
      [STANDARD]: [answer],
      [OLD]: [old(BUILD)],
    });

    assert.equal(code, 0, text);
    assert.deepEqual(asked, [STANDARD, OLD]);
  });
}

test("a broker whose standard path shows another build is not read at the old path", async (t) => {
  const { code, asked, text } = await check(t, {
    [STANDARD]: [standard("another")],
    [OLD]: [old(BUILD)],
  });

  assert.equal(code, 1, text);
  assert.ok(!asked.includes(OLD), asked);
});

for (const [what, paths] of [
  ["shows another build", { [STANDARD]: [standard("another")] }],
  ["shows no build", { [STANDARD]: [standard(undefined)] }],
  ["shows another build at the old path alone", { [OLD]: [old("another")] }],
  ["shows no build at the old path alone", { [OLD]: [old(undefined)] }],
  [
    "answers no document",
    { [STANDARD]: [[200, "<html>"]], [OLD]: [[200, "<html>"]] },
  ],
  [
    "answers an error that names the build",
    { [STANDARD]: [[500, standard(BUILD)[1]]], [OLD]: [[500, old(BUILD)[1]]] },
  ],
]) {
  test(`a broker that ${what} fails the check`, async (t) => {
    const { code, text } = await check(t, paths);

    assert.equal(code, 1, text);
    assert.ok(text.includes(BUILD), text);
  });
}

test("a broker whose standard document holds no build says so, and is not read at the old path", async (t) => {
  const [status, body] = standard(BUILD);
  const without = JSON.parse(body);
  delete without.zae_tunnel;
  const { code, asked, text } = await check(t, {
    [STANDARD]: [[status, JSON.stringify(without)]],
    [OLD]: [old(BUILD)],
  });

  assert.equal(code, 1, text);
  assert.ok(text.includes(`no zae_tunnel.build at ${STANDARD}`), text);
  assert.ok(!asked.includes(OLD), asked);
});
