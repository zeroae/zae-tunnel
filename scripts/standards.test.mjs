// What a review reads in `CODING_STANDARDS.md` stays true of the repository: the
// section that foresight's review quotes by name, a why for each rule, and the
// checks it names as holding the rest.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path) => readFileSync(join(root, path), "utf8");

const CHECKS = "Rules a check holds";

/** Each `## ` section of the file, by its heading. */
const sections = (text) =>
  new Map(
    text
      .split(/^## /m)
      .slice(1)
      .map((part) => {
        const end = part.indexOf("\n");
        return [part.slice(0, end).trim(), part.slice(end + 1)];
      }),
  );

/** Each row of the table of checks, as the rule and what holds it. */
const rows = (section) =>
  section
    .split("\n")
    .filter((line) => line.startsWith("|"))
    .slice(2)
    .map((line) => {
      const [, rule, heldBy] = line.split(/\s*\|\s*/);
      return { rule, heldBy };
    });

/** Whether the check a row names is there: a test by its title, or a step of a workflow. */
const holds = (heldBy) => {
  const file = /^`([^`]+)`/.exec(heldBy)?.[1];
  assert.ok(file, `no file in "${heldBy}"`);
  const text = read(file);
  const title = /^`[^`]+`, "(.+)"$/.exec(heldBy)?.[1];
  if (title !== undefined) {
    return [`test("${title}"`, `test(\`${title}\``].some((call) =>
      text.includes(call),
    );
  }
  const step = /^`[^`]+`, `(.+)`$/.exec(heldBy)?.[1];
  assert.ok(step, `"${heldBy}" names neither a test nor a step`);
  return text.split("\n").some((line) => line.trim().endsWith(`run: ${step}`));
};

const standards = sections(read("CODING_STANDARDS.md"));

test("the file has the section that foresight's review quotes by name", () => {
  assert.ok(
    standards.has("An edge case no tracked file has is recorded, not ticketed"),
  );
});

test("every rule says why", () => {
  const rules = [...standards].filter(([heading]) => heading !== CHECKS);
  assert.notEqual(rules.length, 0);
  for (const [heading, text] of rules) {
    assert.match(text, /^Why \(\d{4}-\d{2}-\d{2}/m, heading);
  }
});

test("every check the file names as holding a rule is there", () => {
  const table = rows(standards.get(CHECKS) ?? "");
  assert.notEqual(table.length, 0);
  for (const { rule, heldBy } of table) {
    assert.ok(holds(heldBy), `${rule}: ${heldBy}`);
  }
});

test("a check that is gone, or a test whose title changed, is told apart", () => {
  assert.ok(!holds('`scripts/repository.test.mjs`, "no such test"'));
  assert.ok(!holds("`.github/workflows/checks.yml`, `cargo no-such-step`"));
  assert.ok(
    holds(
      '`scripts/repository.test.mjs`, "every action a workflow uses is pinned by its commit"',
    ),
  );
  assert.ok(holds("`.github/workflows/checks.yml`, `pnpm lint`"));
});
