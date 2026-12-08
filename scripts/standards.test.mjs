// What a review reads in `CODING_STANDARDS.md` stays true of the repository: the
// section that foresight's review quotes by name, a why for each rule, and the
// checks it names as holding the rest.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { parse } from "yaml";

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

/** Whether a test of that title runs: called as a line of its own, not skipped or left to do. */
const runsTest = (text, title) => {
  const calls = [`test("${title}"`, `test(\`${title}\``];
  const lines = text.split("\n");
  return lines.some((line, at) => {
    if (!calls.some((call) => line.trim().startsWith(call))) return false;
    const opening = lines.slice(at).join("\n");
    const options = opening.slice(0, opening.indexOf("=>"));
    return !/\b(skip|todo)\s*:/.test(options);
  });
};

/** The conditional steps cited in the standards compare one static matrix axis. */
const runsOnMatrix = (condition, matrix) => {
  if (condition === undefined) return true;
  const comparison = /^matrix\.(\w+) (==|!=) '([^']+)'$/.exec(condition);
  if (!comparison) return false;
  const [, axis, operator, value] = comparison;
  const values = matrix?.[axis];
  return (
    Array.isArray(values) &&
    values.some((entry) =>
      operator === "==" ? entry === value : entry !== value,
    )
  );
};

/** Whether a pull request runs that step: one of the workflow's jobs, as it runs on a pull request. */
const runsStep = (text, step) => {
  const workflow = parse(text);
  if (!(workflow.on && "pull_request" in workflow.on)) return false;
  return Object.values(workflow.jobs).some(
    (job) =>
      job.if === undefined &&
      // A job that calls a workflow has no steps of its own.
      (job.steps ?? []).some(
        (it) =>
          it.run?.trim() === step && runsOnMatrix(it.if, job.strategy?.matrix),
      ),
  );
};

/** Whether the check a row names is there: a test by its title, or a step of a workflow. */
const holds = (heldBy, readFile = read) => {
  const file = /^`([^`]+)`/.exec(heldBy)?.[1];
  assert.ok(file, `no file in "${heldBy}"`);
  const text = readFile(file);
  const title = /^`[^`]+`, "(.+)"$/.exec(heldBy)?.[1];
  if (title !== undefined) return runsTest(text, title);
  const step = /^`[^`]+`, `(.+)`$/.exec(heldBy)?.[1];
  assert.ok(step, `"${heldBy}" names neither a test nor a step`);
  return runsStep(text, step);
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
      '`scripts/repository.test.mjs`, "every action a workflow uses is pinned by its commit, and every workflow a job calls is one of ours"',
    ),
  );
  assert.ok(holds("`.github/workflows/checks.yml`, `pnpm lint`"));
});

test("a check commented out, switched off or kept from pull requests does not hold", () => {
  const title = "the check";
  const test_ = (text) => ({ "t.test.mjs": text });
  const workflow = (jobs, on = "  pull_request:\n  push:\n") =>
    `on:\n${on}jobs:\n${jobs}`;
  const cases = [
    [test_(`test("${title}", () => {});`), "`t.test.mjs`", true],
    [test_(`test(\`${title}\`, (t) => {});`), "`t.test.mjs`", true],
    [
      test_(`test("${title}", {\n  timeout: 1,\n}, () => {});`),
      "`t.test.mjs`",
      true,
    ],
    [test_(`// test("${title}", () => {});`), "`t.test.mjs`", false],
    [
      test_(`test("${title}", { skip: true }, () => {});`),
      "`t.test.mjs`",
      false,
    ],
    [
      test_(`test("${title}", {\n  todo: "later",\n}, () => {});`),
      "`t.test.mjs`",
      false,
    ],
    [test_(`test.skip("${title}", () => {});`), "`t.test.mjs`", false],
    [
      { "w.yml": workflow("  a:\n    steps:\n      - run: the step\n") },
      "`w.yml`",
      true,
    ],
    [
      {
        "w.yml": workflow(
          "  a:\n    strategy:\n      matrix:\n        os: [linux]\n    steps:\n      - if: matrix.os == 'linux'\n        run: the step\n",
        ),
      },
      "`w.yml`",
      true,
    ],
    [
      {
        "w.yml": workflow(
          "  a:\n    strategy:\n      matrix:\n        os: [linux]\n    steps:\n      - if: matrix.os != 'linux'\n        run: the step\n",
        ),
      },
      "`w.yml`",
      false,
    ],
    [
      {
        "w.yml": workflow(
          "  a:\n    steps:\n      # - run: the step\n      - run: other\n",
        ),
      },
      "`w.yml`",
      false,
    ],
    [
      {
        "w.yml": workflow(
          "  a:\n    if: github.event_name == 'push'\n    steps:\n      - run: the step\n",
        ),
      },
      "`w.yml`",
      false,
    ],
    [
      {
        "w.yml": workflow(
          "  a:\n    steps:\n      - if: github.event_name == 'push'\n        run: the step\n",
        ),
      },
      "`w.yml`",
      false,
    ],
    [
      {
        "w.yml": workflow(
          "  a:\n    steps:\n      - run: the step\n",
          "  push:\n",
        ),
      },
      "`w.yml`",
      false,
    ],
  ];
  for (const [files, file, expected] of cases) {
    const name = file.endsWith(".yml`") ? "`the step`" : `"${title}"`;
    assert.equal(
      holds(`${file}, ${name}`, (path) => files[path]),
      expected,
      JSON.stringify(files),
    );
  }
});
