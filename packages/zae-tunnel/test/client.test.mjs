// The client, what an app gives it and what it offers, against a stand-in for a
// deployment.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import * as zaeTunnel from "../dist/index.js";
import { Client, TunnelError } from "../dist/index.js";
import { Deployment, TOKEN } from "./stand-in.mjs";

async function withClient(t, token = () => TOKEN) {
  const deployment = await Deployment.start();
  const client = new Client(deployment.url, token);
  t.after(async () => {
    await client.close();
    await deployment.stop();
  });
  return { deployment, client };
}

test("an owner's tunnels are listed with their services", async (t) => {
  const { deployment, client } = await withClient(t);
  assert.deepEqual(await client.tunnels(), []);
  deployment.tunnels = [
    { id: "id-of-home", name: "home", code_expires_in: 600, services: [] },
    {
      id: "id-of-desk",
      name: "desk",
      services: [
        { name: "web", host: "127.0.0.1", port: 8080, more: 1 },
        // No service of this release, which hides nothing beside it.
        { name: "No Name", host: "127.0.0.1", port: 8080 },
      ],
      more: 1,
    },
  ];

  assert.deepEqual(await client.tunnels(), [
    { name: "home", codeExpiresIn: 600, services: [] },
    {
      name: "desk",
      services: [{ name: "web", host: "127.0.0.1", port: 8080 }],
    },
  ]);
});

test("the client lists, listens, connects and stands in for fetch and WebSocket, and offers no other management call", () => {
  const calls = Object.getOwnPropertyNames(Client.prototype).filter(
    (name) => name !== "constructor",
  );
  assert.deepEqual(calls.sort(), [
    "broker",
    "close",
    "connect",
    "listen",
    // Its rate cap, which is an option of the library and asks nothing of the broker.
    "rateCap",
    "service",
    "setRateCap",
    "tunnels",
  ]);
  assert.deepEqual(Object.keys(zaeTunnel).sort(), [
    "Client",
    "ERROR_NAMES",
    "TunnelError",
    "TunnelStream",
  ]);
});

test("the errors carry the same names as the Rust client's", () => {
  // Each name as the Rust client's `Error::name` gives it.
  const rust = readFileSync(
    new URL("../../../crates/zae-tunnel-client/src/error.rs", import.meta.url),
    "utf8",
  );
  const names = [
    ...rust.matchAll(/Error::\w+(?:\(_\)| \{ \.\. \}) => "([^"]+)"/g),
  ];
  assert.ok(names.length > 10);
  assert.deepEqual(
    [...zaeTunnel.ERROR_NAMES].sort(),
    names.map(([, name]) => name).sort(),
  );
  const error = new TunnelError("sign-in needed", "nobody signed in");
  assert.equal(error.name, "sign-in needed");
  assert.equal(String(error), "sign-in needed: nobody signed in");
  assert.ok(error instanceof Error);
});

test("a client takes its access token from the function the app gives it", async (t) => {
  let calls = 0;
  const { deployment, client } = await withClient(t, async () => {
    calls += 1;
    return TOKEN;
  });
  assert.equal(calls, 0);
  await client.tunnels();
  await client.tunnels();
  assert.equal(calls, 2);
  assert.deepEqual(deployment.calls, ["/tunnels", "/tunnels"]);
});

test("an error of the app's function keeps its name and reason", async (t) => {
  const { client } = await withClient(t, () => {
    throw new TunnelError("sign-in needed", "the app's session ended");
  });
  await assert.rejects(client.tunnels(), {
    name: "sign-in needed",
    message: "the app's session ended",
  });

  // One with no name of ours is that nobody is signed in.
  const another = new Client(client.broker, () => {
    throw new Error("no refresh token");
  });
  await assert.rejects(another.tunnels(), {
    name: "sign-in needed",
    message: "no refresh token",
  });
  const none = new Client(client.broker, () => "");
  await assert.rejects(none.tunnels(), { name: "sign-in needed" });
});

test("a broker's URL is an https origin", () => {
  for (const [url, broker] of [
    ["https://broker.example", "https://broker.example"],
    ["https://broker.example/", "https://broker.example"],
    ["https://Broker.Example:443", "https://broker.example"],
    ["https://broker.example:8443", "https://broker.example:8443"],
    // A broker on this machine, as in these tests.
    ["http://127.0.0.1:8080", "http://127.0.0.1:8080"],
    ["http://[::1]:8080", "http://[::1]:8080"],
  ]) {
    assert.equal(new Client(url, () => TOKEN).broker, broker, url);
  }
  for (const url of [
    "",
    "broker.example",
    "http://broker.example",
    "http://127.0.0.1.example",
    "http://localhost:8080",
    "ftp://127.0.0.1",
    "https://broker.example/a-path",
    "https://broker.example?a=query",
    "https://broker.example#a-fragment",
    "https://a-user@broker.example",
    "https://:a-password@broker.example",
  ]) {
    assert.throws(() => new Client(url, () => TOKEN), {
      name: "broker unreachable",
    });
  }
});
