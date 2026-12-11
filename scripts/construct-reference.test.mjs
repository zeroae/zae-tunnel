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
 * The properties of an interface, as the construct's source declares them, each with
 * whether its doc comment says it is deprecated. Biome formats the source, so a member
 * is a line two spaces in, after its doc comment; a line there that is no `readonly`
 * property fails, rather than being left out.
 */
const properties = (source, name) => {
  const lines = source.split("\n");
  const start = lines.findIndex((line) =>
    line.startsWith(`export interface ${name} `),
  );
  assert.notEqual(start, -1, `the source declares no ${name}`);
  assert.equal(
    lines[start],
    `export interface ${name} {`,
    `${name} extends another interface, whose properties this test does not read`,
  );
  const end = lines.indexOf("}", start);
  const found = [];
  let comment = "";
  for (const line of lines.slice(start + 1, end)) {
    if (/^ {2}\/\*\*/.test(line)) comment = "";
    if (/^ {2}(\/\*\*| \*)/.test(line)) {
      comment += `${line}\n`;
      continue;
    }
    if (!/^ {2}\S/.test(line) || line.startsWith("  //")) continue;
    const property = /^ {2}readonly (\w+)\??:/.exec(line)?.[1];
    assert.ok(property, `not a readonly property of ${name}: ${line.trim()}`);
    found.push({ name: property, deprecated: /@deprecated\b/.test(comment) });
    comment = "";
  }
  return found;
};

const settings = (source) =>
  properties(source, "BrokerProps").map(({ name }) => name);

/** The functions of `BrokerIssuer` that make one. */
const issuerFunctions = (source) => {
  const start = source.indexOf("export class BrokerIssuer {");
  assert.notEqual(start, -1, "the source declares no class BrokerIssuer");
  const body = source.slice(start, source.indexOf("\n}\n", start));
  return [...body.matchAll(/^ {2}public static (\w+)\(/gm)].map(
    ([, name]) => name,
  );
};

/** A section of the page by its heading's line, up to the next heading as high. */
const section = (page, heading) => {
  const lines = page.split("\n");
  const start = lines.indexOf(heading);
  assert.notEqual(start, -1, `the page has no heading ${heading}`);
  const level = /^#+/.exec(heading)[0].length;
  const end = lines.findIndex(
    (line, index) =>
      index > start && /^#+ /.test(line) && /^#+/.exec(line)[0].length <= level,
  );
  return lines.slice(start + 1, end === -1 ? undefined : end).join("\n");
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

const SOURCE = "packages/zae-tunnel-cdk/src/broker.ts";
const PAGE = "docs/reference/construct.md";

// #361: a name kept for release 0.1.0's stacks says so, and where its value goes now.
test("the construct reference marks each deprecated setting deprecated, and no other", () => {
  const page = read(PAGE);
  const declared = properties(read(SOURCE), "BrokerProps");
  assert.ok(declared.some(({ deprecated }) => deprecated));
  for (const { name, deprecated } of declared) {
    const marked = section(page, `### \`${name}\``)
      .trimStart()
      .startsWith("**Deprecated.**");
    assert.equal(marked, deprecated, name);
  }
});

test("the construct reference names each function of BrokerIssuer under issuer, and each setting of the own pool under its function", () => {
  const source = read(SOURCE);
  const page = read(PAGE);
  const issuer = section(page, "### `issuer`");
  const functions = issuerFunctions(source);
  assert.ok(functions.includes("ownPool"));
  for (const name of functions) {
    assert.ok(
      issuer.split("\n").includes(`#### \`BrokerIssuer.${name}\``),
      `issuer has no heading for BrokerIssuer.${name}`,
    );
  }
  // #363: and the settings of each that has them, by their interface.
  for (const [name, options] of [
    ["ownPool", "OwnPoolOptions"],
    ["at", "IssuerAtOptions"],
  ]) {
    assert.ok(functions.includes(name), `BrokerIssuer has no ${name}`);
    const described = section(page, `#### \`BrokerIssuer.${name}\``);
    const declared = properties(source, options);
    assert.ok(declared.length > 0, options);
    for (const { name: option } of declared) {
      assert.ok(
        described.split("\n").includes(`**\`${option}\`**`),
        `BrokerIssuer.${name} names no ${option}`,
      );
    }
  }
});
