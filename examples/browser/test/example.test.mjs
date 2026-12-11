// The example's page in headless Chromium, against the package's stand-in for a
// deployment, which stands in for the user pool's sign-in too: the page signs in with
// PKCE and an ordinary redirect, holds a WebSocket and moves bytes each way through
// fetch. There is no AWS.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { Issuer } from "../../../packages/zae-tunnel/test/issuer.mjs";
import { Deployment } from "../../../packages/zae-tunnel/test/stand-in.mjs";
import { TestApp } from "../../../packages/zae-tunnel/test/test-app.mjs";
import { REDIRECT } from "../address.mjs";
import { runInBrowser, serve } from "../run.mjs";

const BUNDLE = fileURLToPath(new URL("../bundle.mjs", import.meta.url));
const PROOF_SITE = fileURLToPath(new URL("../proof-site.mjs", import.meta.url));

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

// PROTOTYPE (issue #352): the page at a broker that names an issuer outside the
// deployment, with stand-ins for both (crates/zae-tunnel-issuer/PROTOTYPE.md).

/** A deployment whose broker names a stand-in issuer. */
async function withIssuer(t) {
  const stand = await deployment(t);
  const issuer = await Issuer.start();
  t.after(() => issuer.stop());
  stand.resource = (broker) => issuer.resource(broker);
  return { stand, issuer };
}

test("the page signs in at the issuer a broker names, as the client its own document names", async (t) => {
  const { stand, issuer } = await withIssuer(t);

  const result = await runInBrowser(
    options(stand, {
      bytes: 1000,
      clientDocument: "https://page.example/client.json",
    }),
  );

  assert.equal(result.ok, true, result.lines.join("\n"));
  assert.equal(result.lines[0], "signed in");
  const [asked] = issuer.authorized;
  assert.equal(asked.client_id, "https://page.example/client.json");
  assert.equal(asked.resource, stand.url);
  assert.equal(asked.scope, "tunnels");
  assert.equal(stand.asked["/sessions"].length, 1);
});

test("the proof's site is static files that hold the page and both clients' documents, and the page runs from them", async (t) => {
  const { stand, issuer } = await withIssuer(t);
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-proof-site-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));

  execFileSync(process.execPath, [PROOF_SITE, "https://proof.example", folder]);

  assert.deepEqual(readdirSync(folder).sort(), [
    "cli.json",
    "client.json",
    "index.html",
    "main.js",
    "zae-tunnel",
  ]);
  const read = (file) => JSON.parse(readFileSync(join(folder, file), "utf8"));
  const shared = {
    grant_types: ["authorization_code", "refresh_token"],
    response_types: ["code"],
    token_endpoint_auth_method: "none",
    scope: "tunnels",
  };
  assert.deepEqual(
    { ...read("client.json"), client_name: undefined },
    {
      client_id: "https://proof.example/client.json",
      client_name: undefined,
      redirect_uris: [
        "https://proof.example/",
        "https://proof.example/index.html",
      ],
      ...shared,
    },
  );
  assert.deepEqual(
    { ...read("cli.json"), client_name: undefined },
    {
      client_id: "https://proof.example/cli.json",
      client_name: undefined,
      redirect_uris: ["http://127.0.0.1:1/callback"],
      ...shared,
    },
  );

  // Any server of static files serves it: here one that knows nothing of the example.
  const types = {
    ".html": "text/html",
    ".js": "text/javascript",
    ".json": "application/json",
    ".wasm": "application/wasm",
  };
  const server = createServer((request, response) => {
    const { pathname } = new URL(request.url, "http://site");
    try {
      const file = join(folder, pathname === "/" ? "index.html" : pathname);
      const body = readFileSync(file);
      response.writeHead(200, { "content-type": types[extname(file)] });
      response.end(body);
    } catch {
      response.writeHead(404);
      response.end();
    }
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const browser = await chromium.launch();
  t.after(async () => {
    await browser.close();
    server.closeAllConnections();
    await new Promise((resolve) => server.close(resolve));
  });
  const origin = `http://127.0.0.1:${server.address().port}`;
  stand.pageOrigins.push(origin);
  const page = await browser.newPage();
  const ready = () => page.waitForFunction(() => window.exampleReady === true);
  await page.goto(`${origin}/?bytes=1000`);
  await ready();
  // The page was built with its own document's address.
  assert.equal(
    await page.inputValue('input[name="client"]'),
    "https://proof.example/client.json",
  );
  await page.fill('input[name="broker"]', stand.url);

  // The stand-in issuer signs the person in at once and sends the page back.
  await Promise.all([
    page.waitForURL((url) => url.searchParams.has("code")),
    page.evaluate(() => window.signIn()).catch(() => {}),
  ]);
  await ready();
  const result = await page.evaluate(() => window.runExample());
  await page.evaluate(() => window.signOut());
  const lines = (await page.textContent("#log")).trim().split("\n");

  assert.equal(result.ok, true, lines.join("\n"));
  assert.equal(lines[0], "signed in");
  assert.equal(lines.at(-1), "signed out");
  assert.equal(
    issuer.authorized[0].client_id,
    "https://proof.example/client.json",
  );
  assert.equal(issuer.authorized[0].redirect_uri, `${origin}/`);
  // The sign-out revoked the refresh token at the issuer, and the page stayed.
  assert.equal(issuer.revoked.length, 1);
  assert.equal(page.url(), `${origin}/`);
});
