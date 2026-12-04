// A session's driver and core once they are let go of: what is asked of them then is
// refused by name, and never reaches the WebAssembly module, whose memory a core that
// was let go of no longer owns.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Core } from "../dist/core.js";
import { Driver } from "../dist/driver.js";

test("a driver that let go of its core opens no stream, and says that the session is lost", async () => {
  const driver = new Driver(await Core.client(), () => {});
  driver.free();

  assert.throws(() => driver.open("http"), { name: "session lost" });
});

test("a core that was let go of is asked nothing more", async () => {
  const core = await Core.client();
  core.free();

  assert.throws(() => core.holdsGrant("http"), { name: "session lost" });
  assert.throws(() => core.open("http"), { name: "session lost" });
  assert.throws(() => core.poll(), { name: "session lost" });
});
