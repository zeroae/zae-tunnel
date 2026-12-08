// What a page of the handbook copies from the code, kept true (ADR 0008, decision 3).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

const root = join(import.meta.dirname, "..");
const read = (path) => readFileSync(join(root, path), "utf8");

test("the errors reference names every error the client has, and no other", () => {
  // Each name as the Rust client's `Error::name` gives it, which every client shares.
  // Every arm of its `match`, whatever its pattern: a unit variant, a tuple, a struct.
  const rust = read("crates/zae-tunnel-client/src/error.rs");
  const body = rust.match(
    /pub fn name\(&self\) -> &'static str \{\n\s*match self \{\n([\s\S]*?)\n\s*\}\n\s*\}/,
  );
  assert.ok(body, "`Error::name` is not found");
  const arms = body[1].split("\n").filter((line) => line.includes("=>"));
  const names = arms.map((arm) => arm.match(/=> "([^"]+)",?$/)?.[1]);
  assert.ok(names.length > 10, "the names of `Error::name` are not found");
  assert.ok(
    names.every(Boolean),
    `an arm of \`Error::name\` gives no name as a literal: ${arms.join("; ")}`,
  );

  // Each error the page names is a heading of its own, as "## `session lost`".
  const page = read("docs/reference/errors.md");
  const named = [...page.matchAll(/^##+ `([^`]+)`$/gm)].map(([, name]) => name);
  assert.deepEqual([...named].sort(), [...names].sort());
});

test("the configuration reference names every environment variable of the top help, and no other", () => {
  // Each variable of the top help's environment, as the program's `AFTER` spells it: a
  // line two spaces in, the variable's name, then its help.
  const main = read("crates/zae-tunnel/src/main.rs");
  const after = main.match(/^const AFTER: &str = "\\\n([\s\S]*?)";$/m);
  assert.ok(after, "the top help's `AFTER` is not found");
  const environment = after[1].split("\nEnvironment:\n")[1];
  assert.ok(environment, "the top help has no section Environment");
  const variables = [...environment.matchAll(/^ {2}(\w+) /gm)].map(
    ([, name]) => name,
  );
  assert.ok(
    variables.length > 0,
    "the top help's environment names no variable",
  );

  // Each variable the page names is a heading of its own, as "### `ZAE_TUNNEL_BROWSER`",
  // in its section "Environment variables".
  const page = read("docs/reference/config.md");
  const section = page
    .split(/^## /m)
    .find((part) => part.startsWith("Environment variables\n"));
  assert.ok(section, "the page has no section Environment variables");
  const named = [...section.matchAll(/^### `(\w+)`$/gm)].map(
    ([, name]) => name,
  );
  assert.deepEqual(named.toSorted(), variables.toSorted());
});
