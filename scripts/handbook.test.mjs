// What a page of the handbook copies from the code, kept true (ADR 0008, decision 3).
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { parse } from "yaml";

const root = join(import.meta.dirname, "..");
const read = (path) => readFileSync(join(root, path), "utf8");

/** The section of a page under its heading `## <heading>`, up to the next such heading. */
const section = (page, heading) => {
  const part = read(page)
    .split(/^## /m)
    .find((each) => each.startsWith(`${heading}\n`));
  assert.ok(part, `${page} has no section ${heading}`);
  return part;
};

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

/**
 * The files of the tree, as git lists them: those it tracks, and those it would that are
 * not added yet, so that a new page or example is read before its first commit.
 */
const treeFiles = () =>
  execFileSync(
    "git",
    ["ls-files", "-z", "--cached", "--others", "--exclude-standard"],
    { cwd: root, encoding: "utf8" },
  )
    .split("\0")
    .filter(Boolean);

/**
 * The handbook's pages: the Markdown under `docs/` that the site holds, which is all of
 * it but the folders `exclude_docs` in `mkdocs.yml` leaves out, each written as `/name/`.
 */
const handbookPages = (files) => {
  const excluded = parse(read("mkdocs.yml"))
    .exclude_docs.split("\n")
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => {
      const folder = /^\/([^/*!]+)\/$/.exec(line)?.[1];
      assert.ok(
        folder,
        `exclude_docs has a line this test cannot read: ${line}`,
      );
      return `docs/${folder}/`;
    });
  return files.filter(
    (file) =>
      file.startsWith("docs/") &&
      file.endsWith(".md") &&
      !excluded.some((folder) => file.startsWith(folder)),
  );
};

/**
 * The entry pages: the root README, and the page a registry shows for each package, the
 * README beside an npm package's `package.json` under `packages/`, and the one a Python
 * package's `pyproject.toml` names.
 */
const entryPages = (files) => [
  ...files.filter((file) => file === "README.md"),
  ...files.filter((file) => /^packages\/[^/]+\/README\.md$/.test(file)),
  ...files
    .filter((file) => file.endsWith("pyproject.toml"))
    .map((file) => {
      const readme = /^readme = "([^"]+)"$/m.exec(read(file))?.[1];
      assert.ok(readme, `${file} names no readme`);
      return join(dirname(file), readme);
    }),
];

/**
 * Each fenced block of code of a page: its line, its language, the file its `title`
 * names, and its lines. A fence opens with three backticks or three tildes or more,
 * indented as a list item's may be, and the block ends at a fence of as many or more of
 * the same.
 */
const blocks = (text) => {
  const found = [];
  const lines = text.split("\n");
  for (let at = 0; at < lines.length; at += 1) {
    const open = /^\s*(`{3,}|~{3,})\s*([^\s`~]*)(.*)$/.exec(lines[at]);
    if (!open) continue;
    const [, fence, language, rest] = open;
    const closing = new RegExp(`^\\s*\\${fence[0]}{${fence.length},}\\s*$`);
    const end = lines.findIndex(
      (line, after) => after > at && closing.test(line),
    );
    assert.notEqual(end, -1, `the block at line ${at + 1} is never closed`);
    found.push({
      line: at + 1,
      language: language.toLowerCase(),
      title: /\btitle="([^"]*)"/.exec(rest)?.[1],
      lines: lines.slice(at + 1, end),
    });
    at = end;
  }
  return found;
};

/** A block's lines and a file's, as they are compared: apart from indentation. */
const unindented = (lines) => lines.map((line) => line.trim());

/** Whether the block's lines are a run of the file's, in order and one after another. */
const isIn = (block, file) => {
  const part = unindented(block);
  const whole = unindented(file);
  if (part.length === 0) return false;
  for (let at = 0; at + part.length <= whole.length; at += 1) {
    if (part.every((line, offset) => whole[at + offset] === line)) return true;
  }
  return false;
};

/** The languages the examples are written in, by a block's name for each, from their files. */
const EXAMPLE_LANGUAGES = {
  rs: ["rust", "rs"],
  mjs: ["js", "javascript", "mjs"],
  js: ["js", "javascript"],
  py: ["python", "py"],
  html: ["html"],
};

test("every block of example code names the example it is from, and is in it word for word", () => {
  const files = treeFiles();
  const examples = new Set(
    files.filter((file) => file.startsWith("examples/")),
  );
  const languages = new Set(
    [...examples].flatMap(
      (file) => EXAMPLE_LANGUAGES[file.split(".").pop()] ?? [],
    ),
  );
  const handbook = handbookPages(files);
  const wrong = [];
  for (const page of [...handbook, ...entryPages(files)]) {
    for (const block of blocks(read(page))) {
      const where = `${page}:${block.line}`;
      if (block.title === undefined) {
        // A block in an example's language on a handbook page is example code, and says
        // where it is from. The entry pages are held to it by their own ticket (#204).
        if (handbook.includes(page) && languages.has(block.language))
          wrong.push(`${where}: a block of ${block.language} names no example`);
        continue;
      }
      if (!examples.has(block.title)) {
        wrong.push(`${where}: ${block.title} is no file of examples/`);
        continue;
      }
      if (!isIn(block.lines, read(block.title).split("\n")))
        wrong.push(
          `${where}: the block is not in ${block.title} word for word`,
        );
    }
  }
  assert.deepEqual(wrong, []);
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
  const variablesSection = section(
    "docs/reference/config.md",
    "Environment variables",
  );
  const named = [...variablesSection.matchAll(/^### `(\w+)`$/gm)].map(
    ([, name]) => name,
  );
  assert.deepEqual(named.toSorted(), variables.toSorted());
});

test("every page of the navigation has a row in the home page's table", () => {
  // The navigation's pages, at any depth, each as `Title: file.md` in mkdocs.yml.
  const flatten = (entries) =>
    entries.flatMap((entry) =>
      Object.values(entry).flatMap((value) =>
        Array.isArray(value) ? flatten(value) : [value],
      ),
    );
  const pages = flatten(parse(read("mkdocs.yml")).nav).filter(
    (page) => page !== "index.md",
  );
  assert.ok(pages.length > 0, "the navigation names no page");

  // Each row of the table under "Where to start" links to one page, in its last cell.
  const rows = [
    ...section("docs/index.md", "Where to start").matchAll(
      /^\|.*\|\s*\[[^\]]+\]\(([^)#]+)\)\s*\|$/gm,
    ),
  ].map(([, link]) => link);
  assert.deepEqual(
    pages.filter((page) => !rows.includes(page)),
    [],
    "a page of the navigation has no row in the home page's table",
  );
});

test("the walk to a first tunnel is the first page after the home page, in the navigation and in its table", () => {
  // The navigation's first entries, each as `Title: file.md`, and the first row's link.
  const [home, next] = parse(read("mkdocs.yml")).nav.map(
    (entry) => Object.values(entry)[0],
  );
  assert.deepEqual([home, next], ["index.md", "try.md"]);
  const [first] = section("docs/index.md", "Where to start")
    .match(/^\|.*\|\s*\[[^\]]+\]\(([^)#]+)\)\s*\|$/m)
    .slice(1);
  assert.equal(first, "try.md", "the home page's first link is not the walk");
});

test("the walk installs the program as the command-line page says, and shows the registration diagram", () => {
  const page = read("docs/try.md");
  // The install is kept once, on the command-line page, and the walk links to it.
  section("docs/command-line.md", "Install");
  assert.match(page, /\]\(command-line\.md#install\)/);
  // Both themes are held to it by scripts/diagrams.test.mjs, once the page shows one.
  assert.match(page, /\]\(assets\/diagrams\/registration(-dark)?\.svg#/);
});

test("every link of a handbook page into the repository names a file or folder it tracks", () => {
  // GitHub takes an owner's and a repository's names in any case, over http and at www
  // too, so each of those spellings is a link into the repository; a path's case counts.
  const link =
    /https?:\/\/(?:www\.)?github\.com\/zeroae\/zae-tunnel\/(blob|tree)\/main\/([^\s)#?"'<>\]]+)/gi;
  const files = treeFiles();
  const wrong = [];
  for (const page of handbookPages(files)) {
    read(page)
      .split("\n")
      .forEach((line, at) => {
        for (const [url, kind, raw] of line.matchAll(link)) {
          const path = decodeURIComponent(raw).replace(/\/$/, "");
          const tracked =
            kind.toLowerCase() === "blob"
              ? files.includes(path)
              : files.some((file) => file.startsWith(`${path}/`));
          if (!tracked)
            wrong.push(
              `${page}:${at + 1}: ${url} names no tracked ${kind.toLowerCase() === "blob" ? "file" : "folder"}`,
            );
        }
      });
  }
  assert.deepEqual(wrong, []);
});

test("the header has zae-tunnel's mark and favicon, and the home page its wordmark in both themes", () => {
  // The theme's logo and favicon, each a path under docs/ (#190, decision 32).
  const { theme } = parse(read("mkdocs.yml"));
  const files = treeFiles();
  for (const setting of ["logo", "favicon"]) {
    assert.ok(theme[setting], `mkdocs.yml sets no theme.${setting}`);
    assert.ok(
      files.includes(`docs/${theme[setting]}`),
      `theme.${setting} names docs/${theme[setting]}, which is not in the tree`,
    );
  }

  // The home page's first line is its heading, the wordmark for each theme.
  const heading = read("docs/index.md").split("\n")[0];
  const shown = [
    ...heading.matchAll(/!\[[^\]]+\]\(([^)#\s]+)#gh-(light|dark)-mode-only\)/g),
  ].map(([, path, theme]) => [theme, path]);
  assert.deepEqual(
    shown.map(([theme]) => theme),
    ["light", "dark"],
    `the home page's heading does not show the wordmark in both themes: ${heading}`,
  );
  for (const [, path] of shown)
    assert.ok(
      files.includes(`docs/${path}`),
      `the home page shows docs/${path}, which is not in the tree`,
    );
});
