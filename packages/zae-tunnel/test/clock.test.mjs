// The time that the binding gives each core, from `Date.now`: one that reads a time
// before the earliest that a clock that is right reads is refused, with an error that
// names it, rather than given to a core (#243).
//
// `Date.now` is replaced before the package is loaded, and stays so, since the package
// may take hold of it once, when it loads.
import assert from "node:assert/strict";
import { test } from "node:test";

/** 2026-12-01T00:00:00Z: `UnixMillis::EARLIEST` (crates/zae-tunnel-core/src/clock.rs). */
const EARLIEST = Date.UTC(2026, 11, 1);
const real = Date.now.bind(Date);
let reads = real;
Date.now = () => reads();

const { Client, TunnelError } = await import("../dist/index.js");
const { Core } = await import("../dist/core.js");
const { Deployment, TOKEN } = await import("./stand-in.mjs");

const wrong = [0, -1, Number.NaN, Number.POSITIVE_INFINITY, EARLIEST - 1];

test("no client's core is made with a clock that reads before the earliest time", async (t) => {
  t.after(() => {
    reads = real;
  });
  for (const time of wrong) {
    reads = () => time;
    await assert.rejects(
      Core.client(),
      (error) =>
        error instanceof TunnelError &&
        error.name === "session lost" &&
        error.message.startsWith("Date.now reads "),
      `${time}`,
    );
  }
  reads = () => EARLIEST;
  (await Core.client()).free();
});

test("a client with such a clock starts no session and asks nothing of the broker for one", async (t) => {
  const deployment = await Deployment.start();
  const client = new Client(deployment.url, () => TOKEN);
  t.after(async () => {
    reads = real;
    await client.close();
    await deployment.stop();
  });
  reads = () => 0;
  await assert.rejects(
    client.connect("home", "web"),
    (error) =>
      error instanceof TunnelError &&
      error.name === "session lost" &&
      error.message.startsWith("Date.now reads "),
  );
  assert.deepEqual(
    deployment.calls.filter((path) => path === "/sessions"),
    [],
  );
});

test("a client asked again with such a clock is refused again, and is not left waiting for its turn", async (t) => {
  const deployment = await Deployment.start();
  const client = new Client(deployment.url, () => TOKEN);
  t.after(async () => {
    reads = real;
    await client.close();
    await deployment.stop();
  });
  reads = () => 0;
  for (const attempt of [1, 2, 3]) {
    let timer;
    const late = new Promise((_, reject) => {
      timer = setTimeout(
        () => reject(new Error(`attempt ${attempt} is still waiting`)),
        2_000,
      );
    });
    await assert.rejects(
      Promise.race([client.connect("home", "web"), late]),
      (error) =>
        error instanceof TunnelError &&
        error.name === "session lost" &&
        error.message.startsWith("Date.now reads "),
      `attempt ${attempt}`,
    );
    clearTimeout(timer);
  }
});

test("no agent's core is made with a clock that reads before the earliest time", async (t) => {
  t.after(() => {
    reads = real;
  });
  for (const time of wrong) {
    reads = () => time;
    await assert.rejects(
      Core.agent({}),
      (error) =>
        error instanceof TunnelError &&
        error.name === "session lost" &&
        error.message.startsWith("Date.now reads "),
      `${time}`,
    );
  }
  // With a clock that is right, the role is read, and this one is refused for itself.
  reads = () => EARLIEST;
  await assert.rejects(Core.agent({}), /no agent's core can be made of that/);
});
