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

/** Runs the check against a broker that gives each answer in turn, then the last. */
async function check(t, answers) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-build-"));
  t.after(() => rmSync(folder, { recursive: true }));
  const zip = join(folder, "broker.zip");
  writeFileSync(zip, "test");

  const asked = [];
  const broker = createServer((request, response) => {
    asked.push(request.url);
    const [status, body] = answers[Math.min(asked.length, answers.length) - 1];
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

const document = (build) => [200, JSON.stringify({ build, scope: "x" })];

test("a broker that shows the deployed build passes", async (t) => {
  const { code, asked, text } = await check(t, [document(BUILD)]);

  assert.equal(code, 0, text);
  assert.deepEqual(asked, ["/.well-known/zae-tunnel"]);
});

test("a broker that shows the deployed build after a moment passes", async (t) => {
  const { code, text } = await check(t, [
    document("another"),
    [503, "{}"],
    document(BUILD),
  ]);

  assert.equal(code, 0, text);
});

for (const [what, answer] of [
  ["shows another build", document("another")],
  ["shows no build", document(undefined)],
  ["answers no document", [200, "<html>"]],
  ["answers an error that names the build", [500, document(BUILD)[1]]],
]) {
  test(`a broker that ${what} fails the check`, async (t) => {
    const { code, text } = await check(t, [answer]);

    assert.equal(code, 1, text);
    assert.ok(text.includes(BUILD), text);
  });
}
