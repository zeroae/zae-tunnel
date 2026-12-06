// The example's page in headless Chromium, against the package's stand-in for a
// deployment, which stands in for the user pool's sign-in too: the page signs in with
// PKCE and an ordinary redirect, holds a WebSocket and moves bytes each way through
// fetch. There is no AWS.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { Deployment } from "../../../packages/zae-tunnel/test/stand-in.mjs";
import { TestApp } from "../../../packages/zae-tunnel/test/test-app.mjs";
import { REDIRECT } from "../address.mjs";
import { runInBrowser, serve } from "../run.mjs";

const BUNDLE = fileURLToPath(new URL("../bundle.mjs", import.meta.url));

async function deployment(t) {
  const stand = await Deployment.start();
  const app = await TestApp.start();
  stand.mapsTo("http", app.port);
  t.after(async () => {
    await stand.stop();
    await app.stop();
  });
  return stand;
}

/** The stand-in's sign-in, which sends the person back at once. */
async function signIn(address) {
  const answer = await fetch(address, { redirect: "manual" });
  return answer.headers.get("location");
}

function options(stand, more) {
  return {
    broker: stand.url,
    tunnel: "home",
    service: "http",
    bytes: 3_000_000,
    // Any free port: the stand-in takes any page.
    port: 0,
    signIn,
    onServing: (origin) => stand.pageOrigins.push(origin),
    log: () => {},
    ...more,
  };
}

test("the page signs in, holds a WebSocket and moves bytes each way with matching checksums", async (t) => {
  const stand = await deployment(t);

  const result = await runInBrowser(options(stand));

  assert.equal(result.ok, true, result.lines.join("\n"));
  const [signedIn, opened, received, sent, held] = result.lines;
  assert.equal(signedIn, "signed in");
  assert.equal(opened, "WebSocket open, echoed: yes");
  assert.match(
    received,
    /^received 3000000 bytes in [\d.]+ s: \d+ bytes a second, checksum matches: yes$/,
  );
  assert.match(
    sent,
    /^sent 3000000 bytes in [\d.]+ s: \d+ bytes a second, checksum matches: yes$/,
  );
  assert.equal(held, "the WebSocket was held through the transfers: yes");
  assert.ok(result.receivedBytesPerSecond > 0 && result.sentBytesPerSecond > 0);
  // With PKCE, back to the page's own address.
  const [asked] = stand.authorized;
  assert.equal(asked.code_challenge_method, "S256");
  assert.match(asked.redirect_uri, /^http:\/\/localhost:\d+\/$/);
  // One session for all of it, ended when the page was done.
  assert.equal(stand.asked["/sessions"].length, 1);
  assert.deepEqual(stand.asked["/terminate"], [{ session: "session-1" }]);
});

test("the page says by its name that the device refuses a service it does not know", async (t) => {
  const stand = await deployment(t);

  const result = await runInBrowser(options(stand, { service: "ghost" }));

  assert.equal(result.ok, false);
  assert.deepEqual(result.lines, ["signed in", "refused: service unknown"]);
});

test("the page's address is where the test deployment sends the person back", () => {
  assert.equal(REDIRECT, "http://localhost:8080/");
});

test("the example bundled for the examples' run needs nothing beside it", async (t) => {
  const stand = await deployment(t);
  const programs = mkdtempSync(join(tmpdir(), "zae-tunnel-programs-"));
  t.after(() => rmSync(programs, { recursive: true, force: true }));

  execFileSync(process.execPath, [BUNDLE, programs]);
  const { runInBrowser: bundled } = await import(
    join(programs, "browser-example", "run.mjs")
  );
  const result = await bundled(options(stand, { bytes: 1000 }));

  assert.equal(result.ok, true, result.lines.join("\n"));
});

test("the page takes its settings from its address, but never the broker", async (t) => {
  const server = await serve(0);
  const browser = await chromium.launch();
  t.after(async () => {
    await browser.close();
    server.closeAllConnections();
    await new Promise((resolve) => server.close(resolve));
  });
  const page = await browser.newPage();
  // A link that someone else made, to a broker of theirs.
  const settings = new URLSearchParams({
    broker: "https://broker.example",
    tunnel: "elsewhere",
  });
  await page.goto(`http://127.0.0.1:${server.address().port}/?${settings}`);
  await page.waitForFunction(() => window.exampleReady === true);

  assert.equal(await page.inputValue('input[name="broker"]'), "");
  assert.equal(await page.inputValue('input[name="tunnel"]'), "elsewhere");
});
