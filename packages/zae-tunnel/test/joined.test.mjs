// The package's client and an agent's core, joined directly: the client calls a broker
// that stands in for a deployment's, and the WebSocket that it opens is the agent's own.
// There is no AWS, and nothing that acts as its session service.
import assert from "node:assert/strict";
import { createServer, connect as tcp } from "node:net";
import { test } from "node:test";
import { setFlagsFromString } from "node:v8";
import { runInNewContext } from "node:vm";
import { Driver } from "../dist/driver.js";
import { Client } from "../dist/index.js";
import { Session } from "../dist/session.js";
import { Deployment, TOKEN, token } from "./stand-in.mjs";

async function ends(t, options) {
  const deployment = await Deployment.start();
  const client = new Client(deployment.url, () => TOKEN, options);
  const others = [];
  t.after(async () => {
    await Promise.all([client, ...others].map((each) => each.close()));
    await deployment.stop();
  });
  await deployment.mapsToEcho("echo");
  /** A client with a token of its own, closed after the test. */
  const clientWith = (token, options) => {
    const each = new Client(deployment.url, () => token, options);
    others.push(each);
    return each;
  };
  /** A client of a person's. */
  const clientOf = (person, options) =>
    clientWith(token(person, person), options);
  return { deployment, client, clientWith, clientOf };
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

test("a program reaches an app on a device", async (t) => {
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

const FIRST = "Noise_IK_25519_ChaChaPoly_SHA256";
const SECOND = "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256";

test("an agent's core whose tunnel accepts the second encryption protocol alone takes a session of it and none of the first", async (t) => {
  const { deployment, client } = await ends(t);
  deployment.protocols = [SECOND];

  const stream = await client.connect("home", "echo");

  assert.deepEqual(
    await echo(stream, Buffer.from("hello")),
    Buffer.from("hello"),
  );
  assert.deepEqual(deployment.granted, [SECOND]);
  // A broker that grants the first all the same, as one that someone else controls may.
  const { deployment: another, client: refused } = await ends(t);
  another.protocols = [SECOND];
  another.grantsProtocol = FIRST;
  await assert.rejects(async () => {
    const stream = await refused.connect("home", "echo");
    await echo(stream, Buffer.from("hello"));
  });
  assert.deepEqual(another.granted, [FIRST]);
});

test("no session is started before a program connects", async (t) => {
  const { deployment, client } = await ends(t);
  for (const [tunnel, service] of [
    ["", "echo"],
    ["a home", "echo"],
    ["home", "No Name"],
  ]) {
    await assert.rejects(client.connect(tunnel, service), {
      name: "invalid name",
    });
  }
  assert.deepEqual(deployment.calls, []);

  await client.connect("home", "echo");

  const asked = deployment.asked["/sessions"];
  assert.deepEqual(asked, [
    {
      tunnel: "home",
      service: "echo",
      client_key: asked[0].client_key,
      protocols: [
        "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256",
        "Noise_IK_25519_ChaChaPoly_SHA256",
      ],
    },
  ]);
  assert.deepEqual(Object.keys(asked[0].client_key).sort(), [
    "crv",
    "kty",
    "x",
  ]);
});

test("streams to two services of a tunnel share one session", async (t) => {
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
    { session: "session-1", service: "another" },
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

test("a session whose driver fails to close is still ended, and its close says why", async (t) => {
  const { deployment, client } = await ends(t);
  const close = Driver.prototype.close;
  t.after(() => {
    Driver.prototype.close = close;
  });
  Driver.prototype.close = function () {
    Driver.prototype.close = close;
    close.call(this);
    throw new Error("the core trapped");
  };

  await client.connect("home", "echo");
  let timer;
  const closed = await Promise.race([
    client.close().then(
      () => "closed",
      (error) => error.message,
    ),
    new Promise((resolve) => {
      timer = setTimeout(() => resolve("hung"), 10_000);
    }),
  ]);
  clearTimeout(timer);

  assert.equal(closed, "the core trapped");
  assert.deepEqual(deployment.asked["/terminate"], [{ session: "session-1" }]);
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

test("a stream whose tunnel is removed says that its session was terminated", async (t) => {
  const { deployment, client } = await ends(t);
  const stream = await client.connect("home", "echo");
  assert.deepEqual(await echo(stream, Buffer.from("one")), Buffer.from("one"));

  deployment.terminateSessions();

  await assert.rejects(rest(stream), {
    name: "session lost",
    message: "the session was terminated in AWS",
  });
});

test("the agent's refusals and the broker's errors reach the caller by their names", async (t) => {
  const { deployment, client } = await ends(t);

  // The grant is the broker's, for a service that the broker's copy has.
  const stream = await client.connect("home", "ghost");
  const refused = await rest(stream).catch((error) => error);
  assert.equal(refused.name, "refused");
  assert.equal(refused.refusal, "service unknown");
  assert.equal(String(refused), "refused: service unknown");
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

test("a stream says the encryption protocol of its session", async (t) => {
  // The encryption protocols, as a grant names them (ADR-0003-001, decision 6).
  const first = "Noise_IK_25519_ChaChaPoly_SHA256";
  const hybrid = "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256";
  // An agent of this release, which lists the second protocol first; one that lists the
  // first first, as before the written review; and one whose tunnel requires the hybrid key
  // exchange.
  for (const [protocols, encryption] of [
    [[hybrid, first], { protocol: hybrid, hybrid: true }],
    [[first, hybrid], { protocol: first, hybrid: false }],
    [[hybrid], { protocol: hybrid, hybrid: true }],
  ]) {
    const { deployment, client } = await ends(t);
    deployment.protocols = protocols;

    const stream = await client.connect("home", "echo");

    assert.deepEqual(
      await echo(stream, Buffer.from("hello")),
      Buffer.from("hello"),
    );
    assert.deepEqual(stream.encryption, encryption);
  }
});

test("a tunnel that shares no encryption protocol with the client is refused, with which end to update", async (t) => {
  const { deployment, client } = await ends(t);
  // One of a later release's, which this client does not have.
  deployment.protocols = ["Noise_XXhfs_25519+MLKEM1024_ChaChaPoly_SHA256"];

  const refused = await client.connect("home", "echo").catch((error) => error);

  assert.equal(refused.name, "refused");
  assert.equal(refused.refusal, "protocol unsupported");
  assert.equal(
    String(refused),
    "refused: protocol unsupported: the tunnel requires an encryption protocol that this client does not have: update this client",
  );
});

// Two callers start one session together, the first for a service that the agent refuses.
// The agent refuses a service by its stream, once the session is open, so the other caller
// reaches its own service through that session, and only the first is refused, by its name.
// In the second, the start's grant is for the other caller's service, which asks for none;
// the refused caller asks for one again, and is given another that is not for its service.
for (const [refusal, refused, grants, granted] of [
  ["service unknown", "ghost", null, ["echo"]],
  ["service not allowed", "http", "echo", ["http"]],
]) {
  test(`a ${refusal} at a shared start reaches only its caller`, async (t) => {
    const { deployment, client } = await ends(t);
    await deployment.mapsToEcho("http");
    deployment.grants = grants;

    const [a, b] = await Promise.all([
      client.connect("home", refused),
      client.connect("home", "echo"),
    ]);

    assert.deepEqual(await echo(b, Buffer.from("hello")), Buffer.from("hello"));
    await assert.rejects(rest(a), { name: "refused", refusal });
    // The start was the refused service's, and the only one.
    assert.deepEqual(
      deployment.asked["/sessions"].map(({ service }) => service),
      [refused],
    );
    assert.deepEqual(
      deployment.asked["/grants"].map(({ service }) => service),
      granted,
    );
  });
}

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
    assert.deepEqual(asked, { session: "session-1", service: "echo" });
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

test("clients that one person has in a process share a session", async (t) => {
  const { deployment, clientOf } = await ends(t);
  await deployment.mapsToEcho("sink");
  const [first, second] = ["ann", "ann"].map((person) => clientOf(person));

  await first.connect("home", "echo");
  const stream = await second.connect("home", "echo");

  assert.deepEqual(
    await echo(stream, Buffer.from("hello")),
    Buffer.from("hello"),
  );
  assert.equal(deployment.asked["/sessions"].length, 1);
  // The broker gave it to each, and to each once.
  await second.connect("home", "echo");
  const further = (service) => ({ session: "session-1", service });
  assert.deepEqual(deployment.asked["/grants"], [further("echo")]);
  await second.connect("home", "sink");
  await first.connect("home", "sink");
  assert.deepEqual(deployment.asked["/grants"], [
    further("echo"),
    further("sink"),
  ]);
});

test("a session that clients share lasts while any of them has it, and its streams with it", async (t) => {
  const { deployment, clientOf } = await ends(t);
  const [first, second] = ["ann", "ann"].map((person) => clientOf(person));
  const stream = await first.connect("home", "echo");
  await second.connect("home", "echo");

  // A client that is closed ends only what no other client has.
  await first.close();

  assert.deepEqual(
    await echo(stream, Buffer.from("hello")),
    Buffer.from("hello"),
  );
  await second.connect("home", "echo");
  assert.equal(deployment.asked["/sessions"].length, 1);
  assert.deepEqual(deployment.ended, []);
  assert.deepEqual(deployment.asked["/terminate"], []);

  await second.close();

  assert.deepEqual(deployment.ended, ["session-1"]);
  assert.deepEqual(deployment.asked["/terminate"], [{ session: "session-1" }]);
  await assert.rejects(rest(stream), { name: "session lost" });
});

// The client that started a session is closed, and its person signed out of it, while
// another client of the person's keeps the session: that one calls the broker for it.
test("a shared session whose starter is gone is resumed and ended by another client", async (t) => {
  const { deployment, clientOf } = await ends(t);
  let signedOut = false;
  const first = new Client(deployment.url, () => {
    if (signedOut) throw new Error("signed out");
    return token("ann", "ann");
  });
  t.after(() => first.close());
  (await first.connect("home", "echo")).destroy();
  const second = clientOf("ann");
  const stream = await second.connect("home", "echo");
  await first.close();
  signedOut = true;

  deployment.dropConnections();

  let timer;
  const answered = await Promise.race([
    echo(stream, Buffer.from("hello")),
    new Promise((resolve) => {
      timer = setTimeout(() => resolve("no answer"), 10_000);
    }),
  ]);
  clearTimeout(timer);
  assert.deepEqual(answered, Buffer.from("hello"));
  assert.deepEqual(deployment.asked["/resume"], [{ session: "session-1" }]);
  assert.equal(deployment.asked["/sessions"].length, 1);
  // The second has no stream of it, and the first is closed: only the second can end it.
  stream.destroy();
  await second.close();
  assert.deepEqual(deployment.asked["/terminate"], [{ session: "session-1" }]);
  assert.deepEqual(deployment.ended, ["session-1"]);
});

// What the broker answers for a reason of its own it would answer each client: the
// session goes on, and the next try is the agent's to time.
test("a shared session is not lost while the broker cannot resume it for now", async (t) => {
  const { deployment, clientOf } = await ends(t);
  let turned = false;
  // A client whose token comes to say that it is somebody else's.
  const first = new Client(deployment.url, () =>
    token("ann", turned ? "bob" : "ann"),
  );
  t.after(() => first.close());
  (await first.connect("home", "echo")).destroy();
  const second = clientOf("ann");
  await second.connect("home", "echo");
  await first.close();
  // The second is asked first, as the one that held it last.
  const stream = await second.connect("home", "echo");
  // The broker does not have the session as the first's.
  turned = true;

  deployment.refuse("/resume", 503, { error: "unavailable", message: "why" });
  deployment.dropConnections();

  assert.deepEqual(
    await echo(stream, Buffer.from("hello")),
    Buffer.from("hello"),
  );
  assert.deepEqual(deployment.asked["/resume"], [
    { session: "session-1" },
    { session: "session-1" },
  ]);
  stream.destroy();
});

// Only a client whose own sign-in does not hold leaves it to another.
test("a shared session is asked to end once where the broker refuses for a reason of its own", async (t) => {
  const { deployment, clientOf } = await ends(t);
  const [first, second] = ["ann", "ann"].map((person) => clientOf(person));
  (await first.connect("home", "echo")).destroy();
  (await second.connect("home", "echo")).destroy();
  await first.close();

  deployment.refuse("/terminate", 503, {
    error: "unavailable",
    message: "why",
  });
  await second.close();

  assert.deepEqual(deployment.asked["/terminate"], [{ session: "session-1" }]);
});

test("a client that is closed ends no session another client of the person's is joining", async (t) => {
  const { deployment, clientOf } = await ends(t);
  const first = clientOf("ann");
  const stream = await first.connect("home", "echo");
  // The joining client's second token, asked for once it holds the session, waits.
  let calls = 0;
  let answer;
  const held = new Promise((resolve) => {
    answer = resolve;
  });
  let asked;
  const askedTwice = new Promise((resolve) => {
    asked = resolve;
  });
  const ann = token("ann", "ann");
  const joining = new Client(deployment.url, async () => {
    calls += 1;
    if (calls !== 2) return ann;
    asked();
    await held;
    return ann;
  });
  t.after(() => joining.close());

  const second = joining.connect("home", "echo");
  await askedTwice;
  first.close();
  await new Promise((resolve) => setTimeout(resolve, 100));
  answer();
  const joined = await second;

  assert.deepEqual(
    await echo(joined, Buffer.from("hello")),
    Buffer.from("hello"),
  );
  assert.equal(deployment.asked["/sessions"].length, 1);
  assert.deepEqual(deployment.asked["/terminate"], []);
  // The closed client's stream goes on in the session that the other has.
  assert.deepEqual(
    await echo(stream, Buffer.from("still")),
    Buffer.from("still"),
  );
});

test("each client keeps a shared session for its own idle limit, and a stream holds it while no client does", async (t) => {
  const { deployment, clientOf } = await ends(t);
  const lasting = clientOf("ann");
  const brief = clientOf("ann", { idleLimit: 300 });
  const wait = (millis) =>
    new Promise((resolve) => setTimeout(resolve, millis));
  const stream = await lasting.connect("home", "echo");
  (await brief.connect("home", "echo")).destroy();

  // The one lets go at its limit, and the other keeps it.
  await wait(800);
  assert.deepEqual(deployment.asked["/terminate"], []);
  (await brief.connect("home", "echo")).destroy();
  assert.equal(deployment.asked["/sessions"].length, 1);

  // Neither keeps it, and a stream of it is open.
  await lasting.close();
  await wait(800);
  assert.deepEqual(
    await echo(stream, Buffer.from("hello")),
    Buffer.from("hello"),
  );
  assert.deepEqual(deployment.asked["/terminate"], []);

  stream.destroy();
  await wait(500);
  assert.deepEqual(deployment.asked["/terminate"], [{ session: "session-1" }]);
  assert.equal(deployment.asked["/sessions"].length, 1);
});

test("a client that lets a shared session go at its idle limit, and comes back, keeps nothing of the times before", async (t) => {
  const { clientOf } = await ends(t);
  setFlagsFromString("--expose-gc");
  const gc = runInNewContext("gc");
  const keep = Session.prototype.keep;
  t.after(() => {
    Session.prototype.keep = keep;
  });
  const kept = [];
  Session.prototype.keep = function (...args) {
    const it = keep.apply(this, args);
    kept.push(new WeakRef(it));
    return it;
  };
  const wait = (millis) =>
    new Promise((resolve) => setTimeout(resolve, millis));
  const lasting = clientOf("ann");
  const brief = clientOf("ann", { idleLimit: 100 });
  await lasting.connect("home", "echo");

  for (let time = 0; time < 3; time += 1) {
    (await brief.connect("home", "echo")).destroy();
    await wait(400);
  }
  for (let time = 0; time < 3; time += 1) {
    gc();
    await wait(50);
  }

  // The lasting client's, and the brief one's last; those before are gone.
  assert.equal(kept.length, 4);
  assert.deepEqual(
    kept.map((it) => it.deref() !== undefined),
    [true, false, false, true],
  );
});

test("a client uses no session that the broker does not give it", async (t) => {
  const { deployment, clientOf, clientWith } = await ends(t);
  const ann = clientOf("ann");
  await ann.connect("home", "echo");

  // Those who are not known to be the same person ask for no session of another's.
  const strangers = [
    clientOf("bob"),
    clientWith(TOKEN),
    clientWith(TOKEN),
    clientWith("e30.e30.ann"),
    clientWith("e30.e30.ann"),
    clientWith("e30.%.ann"),
    clientWith(token("", "ann")),
    clientWith(token("", "ann")),
  ];
  for (const client of strangers) await client.connect("home", "echo");
  assert.equal(deployment.asked["/sessions"].length, 9);
  assert.deepEqual(deployment.asked["/grants"], []);

  // Whoever says that they are one has the broker's word for it, or their own session.
  const eve = clientWith(token("ann", "eve"));
  const stream = await eve.connect("home", "echo");
  assert.equal(deployment.asked["/sessions"].length, 10);
  const further = { session: "session-1", service: "echo" };
  const nobody = clientWith(token("ann", "nobody"));
  await assert.rejects(nobody.connect("home", "echo"), {
    name: "sign-in needed",
  });

  await ann.connect("home", "echo");
  assert.equal(deployment.asked["/sessions"].length, 10);
  // What the broker was asked for by whoever it knows, and nothing for `nobody`.
  assert.deepEqual(deployment.asked["/grants"], [further]);
  // Each has a session of their own, whoever closes theirs.
  await ann.close();
  assert.deepEqual(
    await echo(stream, Buffer.from("hello")),
    Buffer.from("hello"),
  );
});

test("a session that the broker does not give makes room for one that is shared", async (t) => {
  const { deployment, clientOf, clientWith } = await ends(t);
  const eve = clientWith(token("ann", "eve"));
  const stream = await eve.connect("home", "echo");

  // One after the other, and at the same time.
  await clientOf("ann").connect("home", "echo");
  const [a, b] = [clientOf("ann"), clientOf("ann")];
  await Promise.all([a.connect("home", "echo"), b.connect("home", "echo")]);

  assert.equal(deployment.asked["/sessions"].length, 2);
  const further = (session) => ({ session, service: "echo" });
  assert.deepEqual(
    deployment.asked["/grants"],
    ["session-1", "session-2", "session-2"].map(further),
  );
  // Whoever has the other goes on with it.
  assert.deepEqual(
    await echo(stream, Buffer.from("hello")),
    Buffer.from("hello"),
  );
  await eve.connect("home", "echo");
  assert.equal(deployment.asked["/sessions"].length, 2);
});

test("clients that connect at the same time share a session, and the next after it", async (t) => {
  const { deployment, clientOf } = await ends(t);
  await deployment.mapsToEcho("sink");
  const [a, b, c] = ["ann", "ann", "ann"].map((person) => clientOf(person));
  const connect = () =>
    Promise.all([
      a.connect("home", "echo"),
      b.connect("home", "sink"),
      c.connect("home", "sink"),
    ]);

  const [stream] = await connect();
  assert.equal(deployment.asked["/sessions"].length, 1);

  deployment.endSessions();
  await assert.rejects(rest(stream), { name: "session lost" });
  await connect();
  assert.equal(deployment.asked["/sessions"].length, 2);
});

test("what stops one client's start is not told to another, which has no part in the session until the broker says so", async (t) => {
  const { deployment, clientOf } = await ends(t);
  const [first, second] = [clientOf("ann"), clientOf("ann")];
  deployment.refuse("/sessions", 409, {
    error: "tunnel_offline",
    message: "why",
  });

  const [a, b] = await Promise.allSettled([
    first.connect("home", "echo"),
    second.connect("home", "echo"),
  ]);

  assert.equal(a.reason?.name, "tunnel offline");
  assert.equal(b.status, "fulfilled");
  assert.equal(deployment.asked["/sessions"].length, 2);
  for (const path of ["/grants", "/check"]) {
    deployment.refuse(path, 404, { error: "no_such_service", message: "why" });
  }
  await assert.rejects(first.connect("home", "echo"), {
    name: "no such service",
    message: "why",
  });
  await first.connect("home", "echo");
  assert.equal(deployment.asked["/sessions"].length, 2);
});

test("a session to a tunnel that had the name before is not joined", async (t) => {
  const { deployment, clientOf } = await ends(t);
  const [first, second] = [clientOf("ann"), clientOf("ann")];
  await first.connect("home", "echo");
  const refusal = { error: "no_such_service", message: "why" };

  // The broker has the service, and not for the session's tunnel.
  deployment.refuse("/grants", 404, refusal);
  await second.connect("home", "echo");

  assert.equal(deployment.asked["/sessions"].length, 2);
  assert.deepEqual(deployment.asked["/check"], [
    { tunnel: "home", service: "echo" },
  ]);
  // It has it for neither.
  const third = clientOf("ann");
  for (const path of ["/grants", "/check"]) {
    deployment.refuse(path, 404, refusal);
  }
  await assert.rejects(third.connect("home", "another"), {
    name: "no such service",
    message: "why",
  });
  await third.connect("home", "echo");
  assert.equal(deployment.asked["/sessions"].length, 2);
});

test("a session is there for whoever waited for it, though its starter was closed meanwhile", async (t) => {
  const { deployment, clientOf } = await ends(t);
  for (let round = 1; round <= 5; round += 1) {
    const person = `ann-${round}`;
    const [first, second] = [clientOf(person), clientOf(person)];
    const starting = first.connect("home", "echo");
    while (deployment.asked["/sessions"].length < round) {
      await new Promise((resolve) => setImmediate(resolve));
    }
    const waiting = second.connect("home", "echo");
    await new Promise((resolve) => setImmediate(resolve));

    await first.close();

    await assert.rejects(starting, { message: "the client is closed" });
    const stream = await waiting;
    assert.deepEqual(await echo(stream, Buffer.from("hi")), Buffer.from("hi"));
    assert.equal(deployment.asked["/sessions"].length, round);
    assert.deepEqual(deployment.asked["/terminate"], []);
  }

  // Where nobody waited, it ends.
  const alone = clientOf("bob");
  const starting = alone.connect("home", "echo");
  while (deployment.asked["/sessions"].length < 6) {
    await new Promise((resolve) => setImmediate(resolve));
  }
  await alone.close();
  await assert.rejects(starting, { message: "the client is closed" });
  assert.deepEqual(deployment.asked["/terminate"], [{ session: "session-6" }]);
});

test("a session that clients share has the lowest of their caps", async (t) => {
  const { deployment, clientOf } = await ends(t);
  const [first, second] = [clientOf("ann"), clientOf("ann")];
  const stream = await first.connect("home", "echo");
  const uncapped = async () => {
    const took = await echoes(stream, 300_000);
    assert.ok(took < 1000, `${took} ms`);
  };

  first.setRateCap(10_000_000);
  await uncapped();
  second.setRateCap(200_000);
  await uncapped();
  const its = await second.connect("home", "echo");
  isAt(200_000, 300_000, await echoes(stream, 300_000));

  // A client's cap lasts as long as it does, and its streams.
  await second.close();
  isAt(200_000, 300_000, await echoes(stream, 300_000));
  its.destroy();
  await new Promise((resolve) => setTimeout(resolve, 100));
  await uncapped();
  assert.equal(deployment.asked["/sessions"].length, 1);
});

test("a stream's fresh grants are asked for with the token of whoever opened it", async (t) => {
  const { deployment, clientOf } = await ends(t);
  deployment.grantHolds = 4;
  // The one who starts the session has a token, and then none.
  let given = 0;
  const first = new Client(deployment.url, () => {
    given += 1;
    if (given > 1) throw new Error("no more");
    return token("ann", "ann");
  });
  t.after(() => first.close());
  await first.connect("home", "echo");
  const stream = await clientOf("ann").connect("home", "echo");

  // Echoes, four a second, for six seconds.
  for (let echoes = 0; echoes < 24; echoes += 1) {
    assert.deepEqual(
      await echo(stream, Buffer.from("hello")),
      Buffer.from("hello"),
    );
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  assert.equal(deployment.asked["/sessions"].length, 1);
  assert.ok(given > 1, `${given}`);
});
