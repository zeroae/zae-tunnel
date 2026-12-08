// The randomness that the binding gives each core, from `crypto.getRandomValues`: an
// app's author supplies none (ADR 0004, decision 3), and each session's key is its own.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Core } from "../dist/core.js";

test("each core that the binding makes has a key of its own", async () => {
  const keys = new Set();
  for (let made = 0; made < 16; made++) {
    const core = await Core.client();
    const key = core.clientKey();
    core.free();
    assert.equal(key.kty, "OKP");
    assert.equal(key.crv, "X25519");
    keys.add(key.x);
  }
  assert.equal(keys.size, 16);
});
