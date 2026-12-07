// What a page of the handbook copies from the code, kept true (ADR 0008, decision 3).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

const root = join(import.meta.dirname, "..");
const read = (path) => readFileSync(join(root, path), "utf8");

test("the errors reference names every error the client has, and no other", () => {
  // Each name as the Rust client's `Error::name` gives it, which every client shares.
  const rust = read("crates/zae-tunnel-client/src/error.rs");
  const names = [
    ...rust.matchAll(/Error::\w+(?:\(_\)| \{ \.\. \}) => "([^"]+)"/g),
  ].map(([, name]) => name);
  assert.ok(names.length > 10, "the names of `Error::name` are not found");

  // Each error the page names is a heading of its own, as "## `session lost`".
  const page = read("docs/reference/errors.md");
  const named = [...page.matchAll(/^##+ `([^`]+)`$/gm)].map(([, name]) => name);
  assert.deepEqual([...named].sort(), [...names].sort());
});
