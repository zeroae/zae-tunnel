// The turns that a person's clients in a process share: how long the next start to a
// tunnel waits. Many people's make room, but never one that a start or a session holds.
import assert from "node:assert/strict";
import { test } from "node:test";
import { turnOf, whose } from "../dist/shared.js";

/** So many turns that the next makes room. */
const MANY = 1024;

test("a turn that a session holds stays when the turns make room, and those that nobody holds are let go of", async () => {
  const held = turnOf(whose("https://broker.example", "held", "home"));
  const backoff = await held.backoff;
  // Its session opened and goes on: nothing to wait for.
  backoff.opened();
  const others = [];
  // With the held one, as many as there may be.
  for (let person = 1; person < MANY; person += 1) {
    const turn = turnOf(whose("https://broker.example", `p${person}`, "home"));
    others.push(await turn.backoff);
    turn.release();
  }

  // The next makes room.
  turnOf(whose("https://broker.example", "next", "home")).release();
  const again = turnOf(whose("https://broker.example", "held", "home"));

  assert.equal(await again.backoff, backoff);
  assert.ok(others.every((other) => other.freed));
  assert.throws(() => others[0].next(), { name: "session lost" });
  // A session that ended soon after it opened makes the next wait.
  backoff.ended();
  assert.notEqual((await again.backoff).next(), undefined);
  held.release();
  again.release();
});
