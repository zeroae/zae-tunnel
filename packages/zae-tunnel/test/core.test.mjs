// The randomness that the binding gives each core, from `crypto.getRandomValues`: an
// app's author supplies none (ADR-0001-004, decision 3), and each session's key is its own.
// The binding holds its source and its clock from when it loaded, so that nothing in the
// page or the process that replaces them later supplies either (security review,
// docs/research/2026-12-08-security-review-before-the-first-release.md, finding 7).
import assert from "node:assert/strict";
import { test } from "node:test";
import { Backoff, Core } from "../dist/core.js";

/** The key of a client's core that the binding makes now. */
async function clientKey() {
  const core = await Core.client();
  const key = core.clientKey();
  core.free();
  return key;
}

/** Runs `body` with `crypto.getRandomValues` filling every byte with 7. */
async function withConstantRandom(body) {
  const original = Object.getOwnPropertyDescriptor(crypto, "getRandomValues");
  crypto.getRandomValues = (bytes) => bytes.fill(7);
  try {
    return await body();
  } finally {
    if (original) Object.defineProperty(crypto, "getRandomValues", original);
    else delete crypto.getRandomValues;
  }
}

test("each core that the binding makes has a key of its own", async () => {
  const keys = new Set();
  for (let made = 0; made < 16; made++) {
    const key = await clientKey();
    assert.equal(key.kty, "OKP");
    assert.equal(key.crv, "X25519");
    keys.add(key.x);
  }
  assert.equal(keys.size, 16);
});

test("a getRandomValues replaced after the binding loaded does not make the keys", async () => {
  const [first, second] = await withConstantRandom(async () => [
    await clientKey(),
    await clientKey(),
  ]);
  assert.notEqual(first.x, second.x);
});

test("no core is made while the source the binding loaded with gives bytes all the same", async () => {
  await withConstantRandom(async () => {
    // A load of its own, which holds the source as it is now, as a page whose
    // getRandomValues was replaced before the package loaded would.
    const { Core: Loaded } = await import("../dist/core.js?constant");
    await assert.rejects(Loaded.client(), /random/);
  });
});

test("a Date.now replaced after the binding loaded is not the core's clock", async () => {
  const before = Date.now();
  const backoff = await Backoff.make();
  const original = Date.now;
  // A time in 1970, which the real clock is long past.
  Date.now = () => 1_000_000;
  let next;
  try {
    backoff.ended();
    next = backoff.next();
  } finally {
    Date.now = original;
    backoff.free();
  }
  // After a session that failed, another waits from the time it ended, by the clock.
  assert.ok(next >= before, `the next start, ${next}, is before ${before}`);
});

test("the package loads with require, since nothing of it waits at the top level", async () => {
  const { createRequire } = await import("node:module");
  const require = createRequire(import.meta.url);
  const zae = require("../dist/index.js");
  assert.equal(typeof zae.Client, "function");
});
