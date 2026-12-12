// The example as a program, against the package's stand-in for a deployment, with a
// stand-in for the command line that gives it a token as `zae-tunnel auth token` does.
import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import {
  Deployment,
  TOKEN,
} from "../../../packages/zae-tunnel/test/stand-in.mjs";

const MAIN = fileURLToPath(new URL("../main.mjs", import.meta.url));
const BUNDLE = fileURLToPath(new URL("../bundle.mjs", import.meta.url));

/**
 * A folder with a stand-in for `zae-tunnel` in it, to put first on the PATH. Each run
 * adds its arguments to `calls`, and prints the token and a newline, or, given what to
 * say, fails and says it on its standard error, as `zae-tunnel auth token` does.
 */
function commandLine(t, { says } = {}) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-command-line-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const calls = join(folder, "calls");
  writeFileSync(calls, "");
  const program = join(folder, "zae-tunnel");
  writeFileSync(
    program,
    `#!${process.execPath}
const { appendFileSync } = require("node:fs");
appendFileSync(${JSON.stringify(calls)}, JSON.stringify(process.argv.slice(2)) + "\\n");
const says = ${JSON.stringify(says ?? null)};
if (says === null) {
  process.stdout.write(${JSON.stringify(TOKEN)} + "\\n");
} else {
  process.stderr.write(says);
  process.exitCode = 1;
}
`,
  );
  chmodSync(program, 0o755);
  const called = () =>
    readFileSync(calls, "utf8")
      .split("\n")
      .filter(Boolean)
      .map((line) => JSON.parse(line));
  return { folder, called };
}

/** A user pool's token endpoint, which renews one refresh token. */
async function tokenEndpoint(t) {
  const asked = [];
  const server = createServer(async (request, response) => {
    let body = "";
    for await (const chunk of request) body += chunk;
    asked.push(Object.fromEntries(new URLSearchParams(body)));
    response.writeHead(200, { "content-type": "application/json" });
    response.end(
      JSON.stringify({
        access_token: TOKEN,
        token_type: "Bearer",
        expires_in: 3600,
      }),
    );
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  t.after(() => new Promise((resolve) => server.close(resolve)));
  return {
    url: `http://127.0.0.1:${server.address().port}/oauth2/token`,
    asked,
  };
}

/**
 * A folder of the command line's, with a sign-in to a broker kept in it, as release 0.1.x
 * kept one, where an endpoint is given.
 */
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

/** Runs the example, with the command line's stand-in first on the PATH. */
function example(folder, commandLine, args, main = MAIN, path = undefined) {
  return new Promise((resolve) => {
    execFile(
      process.execPath,
      [main, ...args],
      {
        env: {
          ...process.env,
          ZAE_TUNNEL_CONFIG_DIR: folder,
          PATH: path ?? [commandLine.folder, process.env.PATH].join(delimiter),
        },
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
  const folder = signedIn(t, stand.url, undefined);
  const zaeTunnel = commandLine(t);

  const { code, stdout, stderr } = await example(folder, zaeTunnel, [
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
  // Each access token was the command line's, for this broker.
  const called = zaeTunnel.called();
  assert.ok(called.length > 0);
  for (const call of called) {
    assert.deepEqual(call, ["auth", "token", stand.url]);
  }
});

test("the example says what the command line says when it gives no token, and reads no kept sign-in", async (t) => {
  const stand = await deployment(t);
  // A sign-in as release 0.1.x kept one, which the example renewed until #375.
  const endpoint = await tokenEndpoint(t);
  const folder = signedIn(t, stand.url, endpoint.url);
  const says = `sign-in needed: not signed in to ${stand.url}\nTo sign in: zae-tunnel auth login ${stand.url}\n`;
  const zaeTunnel = commandLine(t, { says });

  const { code, stdout, stderr } = await example(folder, zaeTunnel, [
    stand.url,
    "home",
    "echo",
    "1000",
  ]);

  assert.equal(code, 1);
  assert.equal(stdout, "");
  assert.equal(stderr, says);
  assert.deepEqual(stand.calls, []);
  assert.deepEqual(endpoint.asked, []);
});

test("the example says by its name that the command line could not renew the sign-in", async (t) => {
  const stand = await deployment(t);
  const folder = signedIn(t, stand.url, undefined);
  const says = `broker unreachable: the issuer https://issuer.example could not renew the sign-in, which is kept: issuer.example answered 503\n`;
  const zaeTunnel = commandLine(t, { says });

  const { code, stdout, stderr } = await example(folder, zaeTunnel, [
    stand.url,
    "home",
    "echo",
    "1000",
  ]);

  assert.equal(code, 1);
  assert.equal(stdout, "");
  assert.equal(stderr, says);
  assert.deepEqual(stand.calls, []);
});

// The package names an error a token function throws `sign-in needed` unless it is a
// TunnelError, so the reason is where the person learns that it was no sign-in's fault.
test("the example says that the command line could not be run, where it is not there", async (t) => {
  const stand = await deployment(t);
  const folder = signedIn(t, stand.url, undefined);
  // A PATH with no zae-tunnel on it.
  const nowhere = mkdtempSync(join(tmpdir(), "zae-tunnel-no-command-line-"));
  t.after(() => rmSync(nowhere, { recursive: true, force: true }));

  const { code, stdout, stderr } = await example(
    folder,
    { folder: nowhere },
    [stand.url, "home", "echo", "1000"],
    MAIN,
    nowhere,
  );

  assert.equal(code, 1);
  assert.equal(stdout, "");
  assert.match(
    stderr,
    /: zae-tunnel auth token did not start, or did not end within 60 seconds: .*ENOENT\n$/,
  );
  assert.deepEqual(stand.calls, []);
});

test("the example says by its name that the device refuses a service it does not know", async (t) => {
  const stand = await deployment(t);
  const folder = signedIn(t, stand.url, undefined);

  const { code, stderr } = await example(folder, commandLine(t), [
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
  const folder = signedIn(t, stand.url, undefined);
  const programs = mkdtempSync(join(tmpdir(), "zae-tunnel-programs-"));
  t.after(() => rmSync(programs, { recursive: true, force: true }));

  execFileSync(process.execPath, [BUNDLE, programs]);
  const { code, stdout, stderr } = await example(
    folder,
    commandLine(t),
    [stand.url, "home", "echo", "1000"],
    join(programs, "node-example", "main.mjs"),
  );

  assert.equal(code, 0, stderr);
  assert.match(stdout, /through a stream: 1000 bytes echoed, the same: yes\n$/);
});
