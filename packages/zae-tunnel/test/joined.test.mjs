// The package's client and an agent's core, joined directly: the client calls a broker
// that stands in for a deployment's, and the WebSocket that it opens is the agent's own.
// There is no AWS, and nothing that acts as its session service.
import assert from "node:assert/strict";
import { createServer, connect as tcp } from "node:net";
import { test } from "node:test";
import { Client } from "../dist/index.js";
import { Deployment, TOKEN } from "./stand-in.mjs";

async function ends(t, options) {
  const deployment = await Deployment.start();
  const client = new Client(deployment.url, () => TOKEN, options);
  t.after(async () => {
    await client.close();
    await deployment.stop();
  });
  await deployment.mapsToEcho("echo");
  return { deployment, client };
}

/** Writes bytes, and reads as many back. */
async function echo(stream, bytes) {
  if (stream.destroyed) throw stream.errored ?? new Error("destroyed");
  const back = [];
  let length = 0;
  const read = new Promise((resolve, reject) => {
    const take = (chunk) => {
      back.push(chunk);
      length += chunk.length;
      if (length >= bytes.length) {
        stream.off("data", take);
        stream.pause();
        resolve();
      }
    };
    stream.on("data", take);
    stream.resume();
    stream.once("error", reject);
  });
  stream.write(bytes);
  await read;
  return Buffer.concat(back);
}

/** What is left to read, to its end. */
async function rest(stream) {
  const chunks = [];
  for await (const chunk of stream) chunks.push(chunk);
  return Buffer.concat(chunks);
}

test("a program reaches an app on a box", async (t) => {
  const { client } = await ends(t);

  const stream = await client.connect("home", "echo");

  assert.deepEqual(
    await echo(stream, Buffer.from("hello")),
    Buffer.from("hello"),
  );
  // The other end of each way is its own.
  stream.end();
  assert.deepEqual(await rest(stream), Buffer.alloc(0));
});

test("no session is started before a program connects", async (t) => {
  const { deployment, client } = await ends(t);
  for (const [tunnel, mapping] of [
    ["", "echo"],
    ["a home", "echo"],
    ["home", "No Name"],
  ]) {
    await assert.rejects(client.connect(tunnel, mapping), {
      name: "invalid name",
    });
  }
  assert.deepEqual(deployment.calls, []);

  await client.connect("home", "echo");

  const asked = deployment.asked["/sessions"];
  assert.deepEqual(asked, [
    {
      tunnel: "home",
      mapping: "echo",
      client_key: asked[0].client_key,
      protocols: ["Noise_IK_25519_ChaChaPoly_SHA256"],
    },
  ]);
  assert.deepEqual(Object.keys(asked[0].client_key).sort(), [
    "crv",
    "kty",
    "x",
  ]);
});

test("streams to two mappings of a tunnel share one session", async (t) => {
  const { deployment, client } = await ends(t);
  await deployment.mapsToEcho("another");

  const [first, second, third] = await Promise.all([
    client.connect("home", "echo"),
    client.connect("home", "another"),
    client.connect("home", "echo"),
  ]);

  for (const stream of [first, second, third]) {
    assert.deepEqual(await echo(stream, Buffer.from("hi")), Buffer.from("hi"));
  }
  // One was started, and one further grant was issued in it.
  assert.equal(deployment.asked["/sessions"].length, 1);
  assert.deepEqual(deployment.asked["/grants"], [
    { session: "session-1", mapping: "another" },
  ]);
});

/** A connection to a listener's port. */
function dial(listener) {
  return new Promise((resolve, reject) => {
    const socket = tcp(
      { host: listener.host, port: listener.port, allowHalfOpen: true },
      () => resolve(socket),
    );
    socket.once("error", reject);
  });
}

test("a listener's port leads to the app, and its first connection starts the session", async (t) => {
  const { deployment, client } = await ends(t);

  const listener = await client.listen("home", "echo");
  assert.deepEqual(deployment.calls, ["/check"]);

  for (const word of ["one", "two"]) {
    const socket = await dial(listener);
    assert.deepEqual(await echo(socket, Buffer.from(word)), Buffer.from(word));
    socket.end();
    assert.deepEqual(await rest(socket), Buffer.alloc(0));
  }
  assert.equal(deployment.asked["/sessions"].length, 1);
});

test("a session is kept until its client is closed, which ends it at both ends", async (t) => {
  const { deployment, client } = await ends(t);

  (await client.connect("home", "echo")).destroy();
  await new Promise((resolve) => setTimeout(resolve, 200));
  const stream = await client.connect("home", "echo");
  assert.equal(deployment.asked["/sessions"].length, 1);
  assert.deepEqual(deployment.ended, []);

  await client.close();

  // The agent knew from the client, and the broker was asked to end it.
  assert.deepEqual(deployment.ended, ["session-1"]);
  assert.deepEqual(deployment.asked["/terminate"], [{ session: "session-1" }]);
  await assert.rejects(rest(stream), { name: "session lost" });
  await assert.rejects(client.connect("home", "echo"), {
    name: "session lost",
    message: "the client is closed",
  });
  assert.equal(deployment.asked["/sessions"].length, 1);
});

test("a stream goes on over the session's next connection when one drops", async (t) => {
  const { deployment, client } = await ends(t);
  const stream = await client.connect("home", "echo");
  assert.deepEqual(
    await echo(stream, Buffer.from("before")),
    Buffer.from("before"),
  );

  deployment.dropConnections();
  const payload = Buffer.alloc(200_000, 7);

  assert.deepEqual(await echo(stream, payload), payload);
  assert.deepEqual(deployment.asked["/resume"], [{ session: "session-1" }]);
  assert.equal(deployment.asked["/sessions"].length, 1);
});

test("a stream whose session is gone ends with session lost, and the next connection starts a fresh one", async (t) => {
  const { deployment, client } = await ends(t);
  const errors = [];
  const listener = await client.listen("home", "echo", {
    onError: (error) => errors.push(error),
  });
  const socket = await dial(listener);
  assert.deepEqual(await echo(socket, Buffer.from("one")), Buffer.from("one"));
  const stream = await client.connect("home", "echo");
  const closed = new Promise((resolve) => socket.once("close", resolve));

  deployment.endSessions();

  await assert.rejects(rest(stream), { name: "session lost" });
  await closed;
  assert.deepEqual(
    errors.map((error) => error.name),
    ["session lost"],
  );
  // The port stays, and a retry simply works.
  const again = await dial(listener);
  assert.deepEqual(await echo(again, Buffer.from("two")), Buffer.from("two"));
  assert.equal(deployment.asked["/sessions"].length, 2);
});

test("the agent's refusals and the broker's errors reach the caller by their names", async (t) => {
  const { deployment, client } = await ends(t);

  // The grant is the broker's, for a mapping that the broker's copy has.
  const stream = await client.connect("home", "ghost");
  const refused = await rest(stream).catch((error) => error);
  assert.equal(refused.name, "refused");
  assert.equal(refused.refusal, "mapping unknown");
  assert.equal(String(refused), "refused: mapping unknown");
  await client.close();

  const another = new Client(deployment.url, () => TOKEN);
  t.after(() => another.close());
  deployment.grantHolds = -3600;
  await assert.rejects(another.connect("home", "echo"), {
    name: "refused",
    message: "grant expired",
    refusal: "grant expired",
  });
  deployment.grantHolds = 3600;

  // Each by a client of its own, which waits for no start of another's.
  for (const [status, body, expected] of [
    [
      409,
      { error: "tunnel_offline", message: "why" },
      { name: "tunnel offline", message: "why" },
    ],
    [
      429,
      { error: "cap_reached", message: "ten live", retry_after: 60 },
      { name: "cap reached", message: "ten live", retryAfter: 60 },
    ],
    [503, { error: "busy", message: "AWS" }, { name: "busy", message: "AWS" }],
  ]) {
    const each = new Client(deployment.url, () => TOKEN);
    t.after(() => each.close());
    deployment.refuse("/sessions", status, body);
    await assert.rejects(each.connect("home", "echo"), expected);
  }
});

test("after a start that failed, the next waits, longer each time", async (t) => {
  const { deployment, client } = await ends(t);
  const offline = { error: "tunnel_offline", message: "why" };

  for (let start = 0; start < 3; start += 1) {
    deployment.refuse("/sessions", 409, offline);
    await assert.rejects(client.connect("home", "echo"), {
      name: "tunnel offline",
    });
  }
  // What is not the tunnel's starts nothing, and adds no wait.
  await assert.rejects(client.connect("home", "No Name"), {
    name: "invalid name",
  });
  await client.connect("home", "echo");

  const [first, second, third, fourth] = deployment.startsAt;
  assert.ok(second - first >= 900, `${second - first} ms`);
  assert.ok(third - second >= 1900, `${third - second} ms`);
  assert.ok(fourth - third >= 3900, `${fourth - third} ms`);
});

test("the binding gives the core the system's randomness and the real time", async (t) => {
  const { deployment } = await ends(t);
  const began = Date.now();
  for (let client = 0; client < 2; client += 1) {
    const each = new Client(deployment.url, () => TOKEN);
    await each.connect("home", "echo");
    await each.close();
  }

  // The messages of AWS's protocol that the clients sent, as they crossed.
  const messages = deployment.crossed
    .filter(([byClient, bytes]) => byClient && bytes[0] !== 0x7b)
    .map(([, bytes]) => bytes);
  assert.ok(messages.length > 4);
  const ids = new Map();
  for (const message of messages) {
    // Where AWS's protocol has a message's date, and its id.
    const date = Number(message.readBigUInt64BE(40));
    assert.ok(began <= date && date <= Date.now(), `${date}`);
    const id = message.subarray(48, 56).toString("hex");
    const known = ids.get(message.subarray(64, 80).toString("hex"));
    assert.ok(known === undefined || known === id);
    ids.set(message.subarray(64, 80).toString("hex"), id);
  }
  assert.ok(ids.size > 4);
  const [first, second] = deployment.asked["/sessions"];
  assert.notDeepEqual(first.client_key, second.client_key);
});

test("a stream outlasts its grant while the broker gives fresh ones", async (t) => {
  const { deployment, client } = await ends(t);
  deployment.grantHolds = 4;
  const stream = await client.connect("home", "echo");

  // Echoes, four a second, for ten seconds.
  for (let echoes = 0; echoes < 40; echoes += 1) {
    assert.deepEqual(
      await echo(stream, Buffer.from("hello")),
      Buffer.from("hello"),
    );
    await new Promise((resolve) => setTimeout(resolve, 250));
  }

  assert.equal(deployment.asked["/sessions"].length, 1);
  const further = deployment.asked["/grants"];
  for (const asked of further) {
    assert.deepEqual(asked, { session: "session-1", mapping: "echo" });
  }
  assert.ok(further.length >= 3 && further.length <= 6, `${further.length}`);
});

test("a connection that ends what it sends, and then closes before it read all, lets go of its stream", async (t) => {
  // An app that sends far more than is read of it, whether or not its peer sends more.
  const source = createServer({ allowHalfOpen: true }, async (socket) => {
    socket.on("error", () => {});
    const piece = Buffer.alloc(1 << 16, 7);
    for (
      let sent = 0;
      sent < 64 << 20 && !socket.destroyed;
      sent += piece.length
    ) {
      if (!socket.write(piece)) {
        await new Promise((resolve) => socket.once("drain", resolve));
      }
    }
    socket.end();
  });
  await new Promise((resolve) => source.listen(0, "127.0.0.1", resolve));
  const deployment = await Deployment.start();
  const client = new Client(deployment.url, () => TOKEN, { idleLimit: 300 });
  t.after(async () => {
    await client.close();
    await deployment.stop();
    source.close();
  });
  deployment.mapsTo("source", source.address().port);
  const listener = await client.listen("home", "source");

  const socket = await dial(listener);
  socket.end("all that is sent");
  await new Promise((resolve) =>
    socket.once("data", () => {
      // Nothing more is read of it.
      socket.pause();
      resolve();
    }),
  );
  await new Promise((resolve) => setTimeout(resolve, 200));
  socket.destroy();

  // With its stream let go of, the session has none, and ends at its idle limit.
  await new Promise((resolve) => setTimeout(resolve, 1000));
  assert.deepEqual(deployment.asked["/terminate"], [{ session: "session-1" }]);
});

/** How long a stream takes to echo so many bytes, in milliseconds. */
async function echoes(stream, bytes) {
  const sent = Buffer.alloc(bytes, 7);
  const began = performance.now();
  assert.deepEqual(await echo(stream, sent), sent);
  return performance.now() - began;
}

/**
 * Whether a time is what a cap implies for so many bytes, as the Rust crate's test has
 * it: a busy machine makes it longer, up to twice, and what goes at once, the core's
 * allowance of 100 ms and its first message, shorter by up to 150 ms.
 */
function isAt(cap, bytes, took) {
  const expected = (bytes * 1000) / cap;
  assert.ok(took >= expected - 150, `${took} ms and not ${expected} ms`);
  assert.ok(took <= expected * 2, `${took} ms and not ${expected} ms`);
}

test("a client sends no more a second than the rate cap it was made with", async (t) => {
  const { client } = await ends(t, { rateCap: 200_000 });
  const stream = await client.connect("home", "echo");

  isAt(200_000, 300_000, await echoes(stream, 300_000));
});

test("a client changes its rate cap while its session runs, and lifts it", async (t) => {
  const { deployment, client } = await ends(t);
  const stream = await client.connect("home", "echo");
  const uncapped = await echoes(stream, 600_000);

  client.setRateCap(200_000);
  isAt(200_000, 300_000, await echoes(stream, 300_000));
  client.setRateCap(400_000);
  isAt(400_000, 600_000, await echoes(stream, 600_000));
  client.setRateCap(null);
  const lifted = await echoes(stream, 600_000);

  for (const took of [uncapped, lifted]) assert.ok(took < 1000, `${took} ms`);
  assert.equal(deployment.asked["/sessions"].length, 1);

  // One that is set before there is a session.
  const another = new Client(deployment.url, () => TOKEN);
  t.after(() => another.close());
  another.setRateCap(200_000);
  const capped = await another.connect("home", "echo");
  isAt(200_000, 300_000, await echoes(capped, 300_000));
  // Before the deployment stops, which its goodbye would wait for.
  await another.close();
});

test("a rate cap is a whole number of bytes a second, or null", async (t) => {
  const { client } = await ends(t, { rateCap: 1_000_000 });
  for (const wrong of [0, -1, 1.5, Number.NaN, Infinity, "100", 2 ** 64]) {
    assert.throws(
      () => new Client(client.broker, () => TOKEN, { rateCap: wrong }),
      TypeError,
    );
    assert.throws(() => client.setRateCap(wrong), TypeError);
  }
  assert.equal(client.rateCap, 1_000_000);
  assert.equal(new Client(client.broker, () => TOKEN).rateCap, null);
});
