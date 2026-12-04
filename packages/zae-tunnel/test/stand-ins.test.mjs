// The `fetch` and `WebSocket` stand-ins in Node, against a stand-in for a deployment
// whose box maps `http` to a stand-in for the test app's HTTP service. A page has the
// same, in headless Chromium (browser.test.mjs).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Client } from "../dist/index.js";
import { Deployment, TOKEN } from "./stand-in.mjs";
import { content, report, sha256, TestApp } from "./test-app.mjs";

async function ends(t, options) {
  const deployment = await Deployment.start();
  const app = await TestApp.start();
  deployment.mapsTo("http", app.port);
  const client = new Client(deployment.url, () => TOKEN, options);
  t.after(async () => {
    await client.close();
    await deployment.stop();
    await app.stop();
  });
  return { deployment, app, client };
}

/** All of a body, as bytes, read as it streams in. */
async function bytesOf(body) {
  const chunks = [];
  for await (const chunk of body) chunks.push(chunk);
  return Buffer.concat(chunks);
}

test("fetch gives the app's status, headers and streamed body", async (t) => {
  const { client } = await ends(t);
  const { fetch } = client.mapping("home", "http");

  const response = await fetch("/source/1000000");

  assert.equal(response.status, 200);
  assert.equal(response.ok, true);
  assert.equal(
    response.headers.get("content-type"),
    "application/octet-stream",
  );
  assert.equal(response.headers.get("transfer-encoding"), "chunked");
  const body = await bytesOf(response.body);
  assert.equal(sha256(body), sha256(content(1_000_000)));
});

test("fetch sends the request's method, headers and body, whole or streamed", async (t) => {
  const { client } = await ends(t);
  const { fetch } = client.mapping("home", "http");

  const asked = await fetch("http://app.example:8080/request?a=1", {
    method: "PUT",
    headers: { "x-from": "the page", "content-type": "text/plain" },
    body: "hello",
  });
  assert.equal(asked.status, 201);
  assert.equal(asked.statusText, "Made");
  assert.equal(asked.headers.get("x-test-app"), "yes");
  assert.equal(asked.url, "http://app.example:8080/request?a=1");
  const seen = await asked.json();
  assert.equal(seen.method, "PUT");
  assert.equal(seen.url, "/request?a=1");
  assert.equal(seen.headers.host, "app.example:8080");
  assert.equal(seen.headers["x-from"], "the page");
  assert.equal(seen.headers["content-length"], "5");
  assert.equal(seen.body, "hello");

  const sent = content(3_000_000);
  const whole = await fetch("/sink", { method: "POST", body: sent });
  assert.equal(await whole.text(), report(sent));

  let at = 0;
  const piecemeal = new ReadableStream({
    pull(controller) {
      if (at >= sent.length) return controller.close();
      controller.enqueue(sent.subarray(at, at + 100_000));
      at += 100_000;
    },
  });
  const streamed = await fetch("/sink", {
    method: "POST",
    body: piecemeal,
    duplex: "half",
  });
  assert.equal(await streamed.text(), report(sent));
});

/** The next event of a type. */
const next = (target, type) =>
  new Promise((resolve) =>
    target.addEventListener(type, resolve, { once: true }),
  );

test("a WebSocket holds a live socket to the app", async (t) => {
  const { app, client } = await ends(t);
  const { WebSocket } = client.mapping("home", "http");

  const socket = new WebSocket("/websocket?a=1");
  assert.equal(socket.readyState, WebSocket.CONNECTING);
  assert.equal(socket.url, "ws://localhost/websocket?a=1");
  socket.binaryType = "arraybuffer";
  const opened = [];
  socket.onopen = (event) => opened.push(event.type);
  await next(socket, "open");
  assert.deepEqual(opened, ["open"]);
  assert.equal(socket.readyState, WebSocket.OPEN);
  assert.equal(socket.protocol, "");
  assert.equal(app.upgrades[0].url, "/websocket?a=1");

  socket.send("hello");
  assert.equal((await next(socket, "message")).data, "hello");
  const bytes = content(1_000_000);
  socket.send(bytes);
  const back = (await next(socket, "message")).data;
  assert.ok(back instanceof ArrayBuffer);
  assert.equal(sha256(Buffer.from(back)), sha256(bytes));

  socket.close(1000, "done");
  assert.equal(socket.readyState, WebSocket.CLOSING);
  const closed = await next(socket, "close");
  assert.equal(closed.code, 1000);
  assert.equal(closed.reason, "done");
  assert.equal(closed.wasClean, true);
  assert.equal(socket.readyState, WebSocket.CLOSED);
});

test("what fails reaches the app by its name, through either stand-in", async (t) => {
  const { client } = await ends(t);

  // The box has no mapping of that name.
  const ghost = client.mapping("home", "ghost");
  await assert.rejects(ghost.fetch("/"), {
    name: "refused",
    refusal: "mapping unknown",
  });
  const refused = new ghost.WebSocket("/websocket");
  // Both in one turn, as a browser fires them.
  const [failed, closed] = await Promise.all([
    next(refused, "error"),
    next(refused, "close"),
  ]);
  assert.equal(failed.error.name, "refused");
  assert.equal(closed.code, 1006);
  assert.equal(closed.wasClean, false);
  assert.equal(refused.readyState, refused.CLOSED);

  await assert.rejects(client.mapping("a home", "http").fetch("/"), {
    name: "invalid name",
  });

  // The app answers a WebSocket's request with a response of its own.
  const { WebSocket } = client.mapping("home", "http");
  const unopened = new WebSocket("/no-websocket-here");
  assert.equal((await next(unopened, "error")).error.status, 404);
});

const sleep = (millis) => new Promise((resolve) => setTimeout(resolve, millis));

test("a session ends once its last stream has been closed for the idle limit", async (t) => {
  const { deployment, client } = await ends(t, { idleLimit: 300 });
  assert.equal(client.idleLimit, 300);
  const { fetch, WebSocket } = client.mapping("home", "http");

  const socket = new WebSocket("/websocket");
  await next(socket, "open");
  await (await fetch("/source/10")).arrayBuffer();
  // A quiet stream keeps it.
  await sleep(700);
  assert.deepEqual(deployment.asked["/terminate"], []);

  socket.close();
  await next(socket, "close");
  await sleep(700);
  // The agent was told, and the broker asked to end it.
  assert.deepEqual(deployment.asked["/terminate"], [{ session: "session-1" }]);
  assert.deepEqual(deployment.ended, ["session-1"]);

  // What comes next starts a fresh one.
  assert.equal((await fetch("/source/10")).status, 200);
  assert.equal(deployment.asked["/sessions"].length, 2);
});

test("in Node a session has no idle limit unless the app gives one", async (t) => {
  const { deployment, client } = await ends(t);
  assert.equal(client.idleLimit, null);
  await (
    await client.mapping("home", "http").fetch("/source/10")
  ).arrayBuffer();
  await sleep(500);
  assert.deepEqual(deployment.asked["/terminate"], []);
  assert.equal(
    new Client(deployment.url, () => TOKEN, { idleLimit: null }).idleLimit,
    null,
  );
});

test("a fetch aborted while its stream opens lets go of the stream, and the idle limit still ends the session", async (t) => {
  const { deployment, client } = await ends(t, { idleLimit: 300 });
  const { fetch } = client.mapping("home", "http");

  const abort = new AbortController();
  const asked = fetch("/source/10", { signal: abort.signal });
  abort.abort();
  await assert.rejects(asked, { name: "AbortError" });
  assert.equal(deployment.asked["/sessions"].length, 1);

  await sleep(700);
  assert.deepEqual(deployment.asked["/terminate"], [{ session: "session-1" }]);
});

test("a WebSocket closed with a reason and no code closes with 1000, as a browser's does", async (t) => {
  const { client } = await ends(t);
  const { WebSocket } = client.mapping("home", "http");
  const socket = new WebSocket("/websocket");
  await next(socket, "open");

  socket.close(undefined, "done");
  const closed = await next(socket, "close");
  assert.equal(closed.code, 1000);
  assert.equal(closed.reason, "done");
});
