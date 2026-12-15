// The construct reference names every setting of the construct, and no other (ADR-0001-008,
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

/**
 * The settings the page names in a part: each `### \`name\`` heading of its section
 * `part`, "Settings" for the broker's.
 */
const named = (page, part = "Settings") => {
  const section = page
    .split(/^## /m)
    .find((each) => each.startsWith(`${part}\n`));
  assert.ok(section, `the page has no section ${part}`);
  return [...section.matchAll(/^### `(\w+)`$/gm)].map(([, name]) => name);
};

/** The issuer's source, and the part of the page that holds its settings (#369). */
const ISSUER = "packages/zae-tunnel-cdk/src/issuer.ts";
const ISSUER_SETTINGS = "Issuer settings";

test("the construct reference names every setting of the construct, and no other", () => {
  const declared = settings(read("packages/zae-tunnel-cdk/src/broker.ts"));
  assert.ok(declared.length > 0, "BrokerProps has no property this test reads");
  const page = read("docs/reference/construct.md");
  assert.deepEqual(named(page).toSorted(), declared.toSorted());
  // #369: and the issuer's, as the page's second part.
  const issuer = properties(read(ISSUER), "IssuerProps").map(
    ({ name }) => name,
  );
  assert.ok(issuer.length > 0, "IssuerProps has no property this test reads");
  assert.deepEqual(named(page, ISSUER_SETTINGS).toSorted(), issuer.toSorted());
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

// #369: a setting of the issuer that holds several values names each of them.
test("the construct reference names each member of the issuer's admissions, GitHub App and registered clients under its setting", () => {
  const source = read(ISSUER);
  const page = read(PAGE);
  const part = page
    .split(/^## /m)
    .find((each) => each.startsWith(`${ISSUER_SETTINGS}\n`));
  assert.ok(part, `the page has no section ${ISSUER_SETTINGS}`);
  for (const [setting, members] of [
    ["admissions", "IssuerAdmission"],
    ["gitHubApp", "IssuerGitHubApp"],
    ["registeredClients", "IssuerRegisteredClient"],
  ]) {
    const described = section(`## ${part}`, `### \`${setting}\``);
    const declared = properties(source, members);
    assert.ok(declared.length > 0, members);
    for (const { name } of declared) {
      assert.ok(
        described.split("\n").includes(`**\`${name}\`**`),
        `${setting} names no ${name}`,
      );
    }
  }
});
