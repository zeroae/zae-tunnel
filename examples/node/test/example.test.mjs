// The example as a program, against the package's stand-in for a deployment, with a
// sign-in kept as `zae-tunnel auth login` keeps one.
import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import {
  Deployment,
  TOKEN,
} from "../../../packages/zae-tunnel/test/stand-in.mjs";

const MAIN = fileURLToPath(new URL("../main.mjs", import.meta.url));
const BUNDLE = fileURLToPath(new URL("../bundle.mjs", import.meta.url));

/** A user pool's token endpoint, which renews one refresh token. */
async function tokenEndpoint(t) {
  const asked = [];
  const server = createServer(async (request, response) => {
    let body = "";
    for await (const chunk of request) body += chunk;
    const form = Object.fromEntries(new URLSearchParams(body));
    asked.push(form);
    const ok =
      form.grant_type === "refresh_token" &&
      form.refresh_token === "the-refresh-token" &&
      form.client_id === "the-client";
    response.writeHead(ok ? 200 : 400, { "content-type": "application/json" });
    response.end(
      JSON.stringify(
        ok
          ? { access_token: TOKEN, token_type: "Bearer", expires_in: 3600 }
          : { error: "invalid_grant" },
      ),
    );
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  t.after(() => new Promise((resolve) => server.close(resolve)));
  return {
    url: `http://127.0.0.1:${server.address().port}/oauth2/token`,
    asked,
  };
}

/** A folder of the command line's, with a sign-in to a broker kept in it. */
function signedIn(t, broker, endpoint) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-node-example-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  if (endpoint === undefined) return folder;
  mkdirSync(join(folder, "sign-in"));
  const name = `${broker.replace("://", "_").replaceAll(":", "-")}.json`;
  writeFileSync(
    join(folder, "sign-in", name),
    JSON.stringify({
      issuer: "https://issuer.example",
      token_endpoint: endpoint,
      client_id: "the-client",
      refresh_token: "the-refresh-token",
    }),
  );
  return folder;
}

function example(folder, args, main = MAIN) {
  return new Promise((resolve) => {
    execFile(
      process.execPath,
      [main, ...args],
      {
        env: { ...process.env, ZAE_TUNNEL_CONFIG_DIR: folder },
        timeout: 60_000,
      },
      (error, stdout, stderr) =>
        resolve({ code: error ? (error.code ?? 1) : 0, stdout, stderr }),
    );
  });
}

async function deployment(t) {
  const it = await Deployment.start();
  t.after(() => it.stop());
  await it.mapsToEcho("echo");
  it.tunnels = [
    {
      id: "id-of-home",
      name: "home",
      services: [{ name: "echo", host: "127.0.0.1", port: 9000 }],
    },
  ];
  return it;
}

test("the example echoes through a port and through a stream, in one session", async (t) => {
  const stand = await deployment(t);
  const endpoint = await tokenEndpoint(t);
  const folder = signedIn(t, stand.url, endpoint.url);

  const { code, stdout, stderr } = await example(folder, [
    stand.url,
    "home",
    "echo",
    "300000",
  ]);

  assert.equal(code, 0, stderr);
  const lines = stdout.trim().split("\n");
  assert.equal(lines[0], "home: echo");
  assert.match(lines[1], /^listening at 127\.0\.0\.1:\d+$/);
  assert.equal(
    lines[2],
    "through the port: 300000 bytes echoed, the same: yes",
  );
  assert.equal(
    lines[3],
    "through a stream: 300000 bytes echoed, the same: yes",
  );
  assert.equal(lines.length, 4);
  // The port and the stream share the session to the tunnel.
  assert.equal(stand.asked["/sessions"].length, 1);
  assert.deepEqual(stand.asked["/terminate"], [{ session: "session-1" }]);
  // The access token was the kept sign-in's, renewed once.
  assert.equal(endpoint.asked.length, 1);
});

test("the example says by its name that nobody is signed in", async (t) => {
  const stand = await deployment(t);
  const folder = signedIn(t, stand.url, undefined);

  const { code, stdout, stderr } = await example(folder, [
    stand.url,
    "home",
    "echo",
    "1000",
  ]);

  assert.equal(code, 1);
  assert.equal(stdout, "");
  assert.match(
    stderr,
    /^sign-in needed: not signed in to http:\/\/127\.0\.0\.1:\d+\n$/,
  );
  assert.deepEqual(stand.calls, []);
});

test("the example says by its name that the device refuses a service it does not know", async (t) => {
  const stand = await deployment(t);
  const endpoint = await tokenEndpoint(t);
  const folder = signedIn(t, stand.url, endpoint.url);

  const { code, stderr } = await example(folder, [
    stand.url,
    "home",
    "ghost",
    "1000",
  ]);

  assert.equal(code, 1);
  assert.equal(stderr, "refused: service unknown\n");
});

test("the example bundled for the examples' run needs nothing beside it", async (t) => {
  const stand = await deployment(t);
  const endpoint = await tokenEndpoint(t);
  const folder = signedIn(t, stand.url, endpoint.url);
  const programs = mkdtempSync(join(tmpdir(), "zae-tunnel-programs-"));
  t.after(() => rmSync(programs, { recursive: true, force: true }));

  execFileSync(process.execPath, [BUNDLE, programs]);
  const { code, stdout, stderr } = await example(
    folder,
    [stand.url, "home", "echo", "1000"],
    join(programs, "node-example", "main.mjs"),
  );

  assert.equal(code, 0, stderr);
  assert.match(stdout, /through a stream: 1000 bytes echoed, the same: yes\n$/);
});
