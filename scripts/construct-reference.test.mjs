// The construct reference names every setting of the construct, and no other (ADR 0008,
// decision 3; #190, decision 17): a setting added to `BrokerProps`, or one taken away,
// changes the page in the same pull request.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path) => readFileSync(join(root, path), "utf8");

/**
 * The properties of `BrokerProps`, as the construct's source declares them. Biome
 * formats the source, so a member is a line two spaces in; a line there that is no
 * `readonly` property fails, rather than being left out.
 */
const settings = (source) => {
  const lines = source.split("\n");
  const start = lines.findIndex((line) =>
    line.startsWith("export interface BrokerProps "),
  );
  assert.notEqual(start, -1, "the source declares no BrokerProps");
  assert.equal(
    lines[start],
    "export interface BrokerProps {",
    "BrokerProps extends another interface, whose properties this test does not read",
  );
  const end = lines.indexOf("}", start);
  return lines
    .slice(start + 1, end)
    .filter(
      (line) => /^ {2}\S/.test(line) && !/^ {2}(\/\*\*|\*|\/\/)/.test(line),
    )
    .map((line) => {
      const name = /^ {2}readonly (\w+)\??:/.exec(line)?.[1];
      assert.ok(name, `not a readonly property of BrokerProps: ${line.trim()}`);
      return name;
    });
};

/** The settings the page names: each `### \`name\`` heading of its section "Settings". */
const named = (page) => {
  const section = page
    .split(/^## /m)
    .find((part) => part.startsWith("Settings\n"));
  assert.ok(section, "the page has no section Settings");
  return [...section.matchAll(/^### `(\w+)`$/gm)].map(([, name]) => name);
};

test("the construct reference names every setting of the construct, and no other", () => {
  const declared = settings(read("packages/zae-tunnel-cdk/src/broker.ts"));
  assert.ok(declared.length > 0, "BrokerProps has no property this test reads");
  assert.deepEqual(
    named(read("docs/reference/construct.md")).toSorted(),
    declared.toSorted(),
  );
});
