// What a listener is before anything connects to it, against a stand-in for a
// deployment. What connects is tested with an agent at the other end, in joined.test.mjs.
import assert from "node:assert/strict";
import { createServer, Server, connect as tcp } from "node:net";
import { test } from "node:test";
import { Client } from "../dist/index.js";
import { Deployment, TOKEN } from "./stand-in.mjs";

async function withClient(t) {
  const deployment = await Deployment.start();
  const client = new Client(deployment.url, () => TOKEN);
  t.after(async () => {
    await client.close();
    await deployment.stop();
  });
  return { deployment, client };
}

test("a name that is not the caller's fails at once and starts no session", async (t) => {
  const { deployment, client } = await withClient(t);
  deployment.refuse("/check", 404, {
    error: "no_such_mapping",
    message: "you have none",
  });

  await assert.rejects(client.listen("hoem", "web"), {
    name: "no such mapping",
    message: "you have none",
  });
  assert.deepEqual(deployment.calls, ["/check"]);
  assert.deepEqual(deployment.asked["/check"], [
    { tunnel: "hoem", mapping: "web" },
  ]);

  // What no name can be is sent to nobody.
  for (const [tunnel, mapping] of [
    ["", "web"],
    ["My Home", "web"],
    ["home", "a/b"],
  ]) {
    await assert.rejects(client.listen(tunnel, mapping), {
      name: "invalid name",
    });
  }
  assert.deepEqual(deployment.calls, ["/check"]);
});

test("a broker that does not answer the check fails it by its name", async (t) => {
  const { deployment, client } = await withClient(t);
  deployment.refuse("/check", 401, {});
  await assert.rejects(client.listen("home", "web"), {
    name: "sign-in needed",
  });

  await deployment.stop();
  await assert.rejects(client.listen("home", "web"), {
    name: "broker unreachable",
  });
});

test("a listener binds this machine alone on a port the system picks", async (t) => {
  const { deployment, client } = await withClient(t);

  const first = await client.listen("home", "web");
  const second = await client.listen("home", "web");

  for (const listener of [first, second]) {
    assert.equal(listener.host, "127.0.0.1");
    assert.notEqual(listener.port, 0);
  }
  assert.notEqual(first.port, second.port);
  // Not at another address of the machine's, which not every system has.
  if (process.platform === "linux") {
    await assert.rejects(reach("127.0.0.2", first.port));
  }
  assert.deepEqual(deployment.calls, ["/check", "/check"]);
});

test("a listener takes the port that the app names and says when it is taken", async (t) => {
  const { client } = await withClient(t);
  const taken = createServer();
  await new Promise((resolve) => taken.listen(0, "127.0.0.1", resolve));
  const { port } = taken.address();

  await assert.rejects(client.listen("home", "web", { port }), (error) => {
    assert.equal(error.name, "port unavailable");
    assert.match(error.message, new RegExp(`127\\.0\\.0\\.1:${port}`));
    return true;
  });

  await new Promise((resolve) => taken.close(resolve));
  const listener = await client.listen("home", "web", { port });
  assert.equal(listener.port, port);
  // Its port is free once the listener is closed.
  await listener.close();
  const again = createServer();
  await new Promise((resolve) => again.listen(port, "127.0.0.1", resolve));
  await new Promise((resolve) => again.close(resolve));
});

/** Connects to an address, and lets go at once. */
function reach(host, port) {
  return new Promise((resolve, reject) => {
    const socket = tcp({ host, port }, () => {
      socket.destroy();
      resolve();
    });
    socket.once("error", reject);
  });
}

test("a listener's port stays through errors in taking connections", async (t) => {
  const { client } = await withClient(t);
  // The listener's own server, as Node makes it.
  const listen = Server.prototype.listen;
  let server;
  Server.prototype.listen = function (...rest) {
    server = this;
    return listen.apply(this, rest);
  };
  let listener;
  try {
    listener = await client.listen("home", "web");
  } finally {
    Server.prototype.listen = listen;
  }

  // As an accept fails when the process is out of file descriptors.
  const emfile = Object.assign(new Error("accept EMFILE"), { code: "EMFILE" });
  server.emit("error", emfile);
  server.emit("error", emfile);

  const socket = tcp({ host: listener.host, port: listener.port });
  await new Promise((resolve, reject) => {
    socket.once("connect", resolve);
    socket.once("error", reject);
  });
  socket.destroy();
});
