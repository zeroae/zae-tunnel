// What a page of the handbook copies from the code, kept true (ADR-0001-008, decision 3).
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join, posix } from "node:path";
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
 * README beside an npm package's `package.json` under `packages/`, the one a Python
 * package's `pyproject.toml` names, and the one each crate of `crates/` names, which
 * crates.io shows (#257).
 */
const entryPages = (files) => [
  ...files.filter((file) => file === "README.md"),
  ...files.filter((file) => /^packages\/[^/]+\/README\.md$/.test(file)),
  ...files
    .filter(
      (file) =>
        file.endsWith("pyproject.toml") ||
        /^crates\/[^/]+\/Cargo\.toml$/.test(file),
    )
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
  mjs: ["js", "javascript", "mjs", "cjs", "jsx"],
  js: ["js", "javascript", "mjs", "cjs", "jsx"],
  py: ["python", "py", "python3", "py3"],
  ts: ["ts", "typescript", "tsx", "mts", "cts"],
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
        // A block in an example's language, on a handbook page or an entry page, is
        // example code, and says where it is from.
        if (languages.has(block.language))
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
  // The navigation's pages, at any depth, each as `Title: file.md` in mkdocs.yml, or as
  // `file.md` alone, which is how a page leads the section its own title names.
  const flatten = (entries) =>
    entries.flatMap((entry) =>
      typeof entry === "string"
        ? [entry]
        : Object.values(entry).flatMap((value) =>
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
  const row = section("docs/index.md", "Where to start").match(
    /^\|.*\|\s*\[[^\]]+\]\(([^)#]+)\)\s*\|$/m,
  );
  assert.ok(row, "the home page's table has no row that ends with a link");
  assert.equal(row[1], "try.md", "the home page's first link is not the walk");
});

test("the walk installs the program as the command-line page says, and shows the registration diagram", () => {
  const page = read("docs/try.md");
  // The install is kept once, on the command-line page, and the walk links to it.
  section("docs/command-line.md", "Install");
  assert.match(page, /\]\(command-line\.md#install\)/);
  // Both themes are held to it by scripts/diagrams.test.mjs, once the page shows one.
  assert.match(page, /\]\(assets\/diagrams\/registration(-dark)?\.svg#/);
});

test("the command-line page installs the program from crates.io beside the GitHub release's binaries, and the client page the Rust client at a version, each by its manifest's name and with no git address (#257, decision 25)", () => {
  const name = (path) =>
    /^\[package\]\nname = "([^"]+)"$/m.exec(read(path))?.[1];
  const program = name("crates/zae-tunnel/Cargo.toml");
  const client = name("crates/zae-tunnel-client/Cargo.toml");
  assert.ok(program && client, "a manifest names no package");

  // `cargo install <crate>`, not of a path in a checkout.
  const cli = section("docs/command-line.md", "Install");
  const installed = [...cli.matchAll(/^cargo install ([a-z][\w-]*)/gm)];
  assert.ok(
    installed.length,
    "the command-line page installs nothing from crates.io",
  );
  for (const [shown, crate] of installed)
    assert.equal(crate, program, `the command-line page runs ${shown}`);
  assert.match(cli, /^gh release download /m);

  // A dependency at the release's version, from crates.io.
  const rust = section("docs/client.md", "Install");
  const required = [...rust.matchAll(/^([\w-]+) = "X\.Y\.Z"$/gm)];
  assert.ok(required.length, "the client page takes no crate at a version");
  for (const [shown, crate] of required)
    assert.equal(crate, client, `the client page asks for ${shown}`);
  assert.doesNotMatch(rust, /\bgit = /);

  // The Rust that builds them, as the root manifest declares it.
  const rustVersion = /^rust-version = "([^"]+)"$/m.exec(read("Cargo.toml"))[1];
  for (const page of [cli, rust, read("docs/try.md")])
    for (const [shown, named] of page.matchAll(/\bRust ([\d.]+) or later/g))
      assert.equal(named, rustVersion, `a page asks for ${shown}`);
});

test("a crate's page says the client or the program asks for it only when it does, for every crate of crates/ (#257, decision 6)", () => {
  const { packages } = JSON.parse(
    execFileSync(
      "cargo",
      ["metadata", "--no-deps", "--locked", "--format-version", "1"],
      { cwd: root, encoding: "utf8" },
    ),
  );
  const byName = new Map(packages.map((crate) => [crate.name, crate]));
  // The workspace's crates a crate is built of, however far down.
  const builtOf = (name, found = new Set()) => {
    for (const { name: dependency, kind } of byName.get(name).dependencies)
      if (byName.has(dependency) && kind !== "dev" && !found.has(dependency)) {
        found.add(dependency);
        builtOf(dependency, found);
      }
    return found;
  };
  const client = builtOf("zae-tunnel-client");
  const program = builtOf("zae-tunnel");
  const claims = /\b(each|the client|the program) asks for this crate\b/i;
  const rows = packages
    .filter(({ manifest_path }) =>
      /\/crates\/[^/]+\/Cargo\.toml$/.test(manifest_path),
    )
    .filter(({ name }) => !["zae-tunnel", "zae-tunnel-client"].includes(name))
    .map(({ name, manifest_path }) => {
      const readme = /^readme = "([^"]+)"$/m.exec(
        readFileSync(manifest_path, "utf8"),
      )[1];
      const said = claims.exec(
        read(join(dirname(manifest_path).slice(root.length + 1), readme)),
      );
      const expected =
        client.has(name) && program.has(name)
          ? "each"
          : program.has(name)
            ? "the program"
            : client.has(name)
              ? "the client"
              : undefined;
      return [name, said?.[1].toLowerCase(), expected];
    });
  assert.equal(rows.length, 11);
  for (const [name, said, expected] of rows)
    assert.equal(
      said,
      expected,
      `the page of ${name} says ${said ?? "nobody"} asks for it`,
    );
});

test("every page that installs the program from crates.io installs it with --locked, as the release tested it (#257, decision 25)", () => {
  const files = treeFiles();
  for (const page of [...handbookPages(files), ...entryPages(files)])
    for (const [line] of read(page).matchAll(/cargo install [^\n`]*/g))
      if (!line.includes("--path"))
        assert.match(line, /--locked/, `${page}: ${line}`);
});

test("the walk takes the program and the construct from where a release publishes them, and needs no checkout (#279)", () => {
  // The program as the command-line page installs it (the test above), and the construct
  // from the public npm registry (the npm packages' test below): nothing from the tree.
  const found = read("docs/try.md")
    .split("\n")
    .map((line, at) => [
      at + 1,
      /\bgit clone\b|\bpnpm\b|\.tgz\b|--path\b|\bcheckout\b/i.exec(line)?.[0],
    ])
    .filter(([, words]) => words)
    .map(([line, words]) => `docs/try.md:${line}: ${words}`);
  assert.deepEqual(found, []);
});

test("every page installs the npm packages from the public npm registry, by the names the manifests have, with no token, and says how a pre-release is installed (#257, decision 25)", () => {
  const files = treeFiles();
  // The packages a release publishes: those whose manifest makes them public.
  const published = files
    .filter((file) => /^packages\/[^/]+\/package\.json$/.test(file))
    .map((file) => JSON.parse(read(file)))
    .filter((manifest) => manifest.publishConfig?.access === "public")
    .map((manifest) => manifest.name);
  assert.deepEqual(published.sort(), [
    "@zeroae/zae-tunnel",
    "@zeroae/zae-tunnel-cdk",
  ]);
  // What each page installs, from a block of shell, by its name and any tag or version.
  const installed = new Map();
  for (const page of [...handbookPages(files), ...entryPages(files)]) {
    const text = read(page);
    assert.doesNotMatch(
      text,
      /npm\.pkg\.github\.com|_authToken|read:packages|GitHub Packages/,
      `${page} tells a reader to install from GitHub's registry`,
    );
    for (const block of blocks(text)) {
      if (!["sh", "shell", "bash", "console"].includes(block.language))
        continue;
      for (const line of block.lines) {
        if (!/\bnpm (install|i)\b/.test(line)) continue;
        for (const [, name, tag] of line.matchAll(
          /(?<=\s)(@zeroae\/[a-z0-9-]+)(?:@(\S+))?/g,
        )) {
          assert.ok(
            published.includes(name),
            `${page} installs ${name}, which no release publishes`,
          );
          installed.set(page, [
            ...(installed.get(page) ?? []),
            tag ? `${name}@${tag}` : name,
          ]);
        }
      }
    }
  }
  // Each page that says where a package is installed from, the release and its
  // pre-release, under the tag `next` that the release gives one.
  for (const [page, name] of [
    ["docs/client.md", "@zeroae/zae-tunnel"],
    ["packages/zae-tunnel/README.md", "@zeroae/zae-tunnel"],
    ["docs/reference/construct.md", "@zeroae/zae-tunnel-cdk"],
    ["packages/zae-tunnel-cdk/README.md", "@zeroae/zae-tunnel-cdk"],
    ["docs/try.md", "@zeroae/zae-tunnel-cdk"],
  ]) {
    const shown = installed.get(page) ?? [];
    assert.ok(shown.includes(name), `${page} does not install ${name}`);
    assert.ok(
      shown.includes(`${name}@next`),
      `${page} does not say how a pre-release of ${name} is installed`,
    );
  }
});

test("every page installs the Python package from PyPI by the name its pyproject.toml has, with no folder of downloaded wheels, and says how a pre-release is installed (#257, decision 25)", () => {
  const files = treeFiles();
  const published = /^name = "([^"]+)"$/m.exec(
    read("crates/zae-tunnel-python/pyproject.toml"),
  )[1];
  // What each page installs of ours with pip, from a block of shell: the name, and
  // whether pip is let take a pre-release.
  const installed = new Map();
  for (const page of [...handbookPages(files), ...entryPages(files)]) {
    const text = read(page);
    assert.doesNotMatch(
      text,
      /--find-links|--no-index|zae_tunnel-\*\.whl/,
      `${page} installs the Python package from a folder of downloaded wheels`,
    );
    for (const block of blocks(text)) {
      if (!["sh", "shell", "bash", "console"].includes(block.language))
        continue;
      for (const line of block.lines) {
        if (!/\bpip install\b/.test(line)) continue;
        const words = line.split(/\s+/);
        for (const word of words.filter((word) =>
          /^zae[-_]tunnel/.test(word),
        )) {
          const name = word.split(/[=<>!~]/)[0];
          assert.equal(
            name,
            published,
            `${page} installs ${word}, which no release publishes`,
          );
          installed.set(page, [
            ...(installed.get(page) ?? []),
            words.includes("--pre") ? `--pre ${name}` : name,
          ]);
        }
      }
    }
  }
  // Each page that says where the package is installed from, the release and its
  // pre-release, which pip takes only when it is asked to (PEP 440).
  for (const page of ["docs/client.md", "crates/zae-tunnel-python/README.md"]) {
    const shown = installed.get(page) ?? [];
    assert.ok(
      shown.includes(published),
      `${page} does not install ${published}`,
    );
    assert.ok(
      shown.includes(`--pre ${published}`),
      `${page} does not say how a pre-release of ${published} is installed`,
    );
  }
});

test("the README installs what a release publishes from its registry, by the names the manifests have: the program and the Rust client from crates.io, the npm packages from the public npm registry and the Python package from PyPI (#257, decision 25)", () => {
  const crate = (path) =>
    /^\[package\]\nname = "([^"]+)"$/m.exec(read(path))?.[1];
  const program = crate("crates/zae-tunnel/Cargo.toml");
  const client = crate("crates/zae-tunnel-client/Cargo.toml");
  const npm = ["zae-tunnel", "zae-tunnel-cdk"].map(
    (name) => JSON.parse(read(`packages/${name}/package.json`)).name,
  );
  const python = /^name = "([^"]+)"$/m.exec(
    read("crates/zae-tunnel-python/pyproject.toml"),
  )[1];

  const install = section("README.md", "Install");
  const lines = blocks(install).flatMap((block) =>
    block.lines.map((line) => `${block.language}: ${line.trim()}`),
  );
  for (const wanted of [
    `sh: cargo install ${program} --locked`,
    `toml: ${client} = "X.Y.Z"`,
    ...npm.map((name) => `sh: npm install ${name}`),
    `sh: pip install ${python}`,
  ])
    assert.ok(lines.includes(wanted), `the README does not show ${wanted}`);
  // And where to read on, for the binaries, a pre-release and the clients' other ways.
  for (const page of ["command-line/#install", "client/#install"])
    assert.ok(
      install.includes(`(https://zeroae.github.io/zae-tunnel/${page})`),
      `the README's install does not link to ${page}`,
    );
});

test("no page of the handbook, no entry page and not SECURITY.md says that no release has been made, now that 0.1.0 has (#279)", () => {
  const files = treeFiles();
  const said =
    /\bno release (has been|is) made\b|\buntil (a|one) (release )?is made\b|\bbefore the first release\b(?!'s)/i;
  const pages = [...handbookPages(files), ...entryPages(files), "SECURITY.md"];
  const found = pages.flatMap((page) =>
    read(page)
      .split("\n")
      .map((line, at) => [page, at + 1, said.exec(line)?.[0]])
      .filter(([, , words]) => words)
      .map(([page, line, words]) => `${page}:${line}: ${words}`),
  );
  assert.deepEqual(found, []);
});

test("SECURITY.md says which release gets fixes, now that one exists, and where the releases are listed (#279)", () => {
  const supported = read("SECURITY.md")
    .split(/^## /m)
    .find((section) => section.startsWith("What is supported\n"));
  assert.ok(supported, "SECURITY.md has no section What is supported");
  for (const said of [
    /The newest release gets fixes: a fix goes to `main` and comes out in the next release/,
    /an older release gets none/,
    /\(https:\/\/github\.com\/zeroae\/zae-tunnel\/releases\)/,
  ])
    assert.match(supported, said);
});

test("the tested-platforms page says which list of the examples a release runs on which system, as release.yml calls them (#279)", () => {
  const calls = Object.values(parse(read(".github/workflows/release.yml")).jobs)
    .filter((job) => job.uses === "./.github/workflows/examples.yml")
    // `all` runs every system at once, the list asked for on Linux and the subset on
    // the others, which take no full list (examples.yml, its run's LIST).
    .flatMap(({ with: { system, list } }) =>
      system === "all"
        ? [
            ["linux", list],
            ["windows", "subset"],
            ["macos", "subset"],
          ]
        : [[system, list]],
    );
  assert.ok(calls.length, "a release runs none of the examples");
  // The reading of `all` above holds while examples.yml gives the full list to Linux alone.
  const examples = parse(read(".github/workflows/examples.yml")).jobs;
  for (const job of ["build", "run"])
    assert.match(
      String(examples[job].env?.LIST),
      /^\$\{\{ matrix\.system == 'linux' && \([^)]*\binputs\.list == 'full'[^)]*\) && 'full' \|\| 'subset' \}\}$/,
      `examples.yml's ${job} no longer gives the full list to Linux alone, when it is asked for`,
    );
  const page = section("docs/reference/support.md", "Platforms");
  assert.match(page, /`\.github\/workflows\/release\.yml`/);
  // The systems a sentence names after "their full list on" and "their short subset on".
  const said = {
    full: /\btheir full list on ([^.;:(,]+)/.exec(page)?.[1] ?? "",
    subset: /\btheir short subset on ([^.;:(,]+)/.exec(page)?.[1] ?? "",
  };
  for (const [system, list] of calls)
    for (const [named, words] of Object.entries(said))
      assert.equal(
        new RegExp(`\\b${system}\\b`, "i").test(words),
        named === list,
        named === list
          ? `the page does not say that a release runs the ${list} list on ${system}`
          : `the page says that a release runs the ${named} list on ${system}, not the ${list}`,
      );
});

test("the tested-platforms page lists no registry under what is not there yet (#257, decision 26)", () => {
  assert.doesNotMatch(
    section("docs/reference/support.md", "What is not there yet"),
    /crates\.io|npm registry|PyPI|GitHub Packages|public registr/i,
  );
});

test("the developer page withdraws a release on each registry by the names the manifests have: a yank of every crate, a deprecation of each npm package, and PyPI's yank (#257, decision 20)", () => {
  const files = treeFiles();
  const crates = files
    .filter((file) => /^crates\/[^/]+\/Cargo\.toml$/.test(file))
    .map((file) => /^\[package\]\nname = "([^"]+)"$/m.exec(read(file))[1]);
  const npm = files
    .filter((file) => /^packages\/[^/]+\/package\.json$/.test(file))
    .map((file) => JSON.parse(read(file)))
    .filter((manifest) => manifest.publishConfig?.access === "public")
    .map((manifest) => manifest.name);
  const python = /^name = "([^"]+)"$/m.exec(
    read("crates/zae-tunnel-python/pyproject.toml"),
  )[1];

  const page = read("docs/develop.md");
  const shell = blocks(page)
    .filter((block) => block.language === "sh")
    .flatMap((block) => block.lines);
  // Every crate at once, since each asks for the others at exactly its version.
  const yanked = shell
    .filter((line) => /^\s*cargo yank\b/.test(line))
    .flatMap((line) => [...line.matchAll(/\bzae-tunnel[\w-]*(?=@X\.Y\.Z)/g)])
    .map(([name]) => name);
  assert.deepEqual(
    [...yanked].sort(),
    [...crates].sort(),
    "the developer page does not yank every crate of crates/, and no other",
  );
  const deprecated = shell
    .filter((line) => /^\s*npm deprecate\b/.test(line))
    .map((line) => /(@zeroae\/[a-z0-9-]+)@X\.Y\.Z/.exec(line)?.[1]);
  assert.deepEqual(deprecated.sort(), [...npm].sort());
  assert.ok(
    page.includes(`https://pypi.org/manage/project/${python}/releases/`),
    `the developer page does not link to ${python}'s releases on PyPI`,
  );
});

test("the developer page says what each registry shows of where a release's package was built, PyPI's attestation by the package's name and the release's environment (#276)", () => {
  const python = /^name = "([^"]+)"$/m.exec(
    read("crates/zae-tunnel-python/pyproject.toml"),
  )[1];
  const { jobs } = parse(read(".github/workflows/release.yml"));
  const page = read("docs/develop.md");
  const release = page.slice(
    page.indexOf("\n## Release\n"),
    page.indexOf("\n### Finish a release that stopped partway\n"),
  );
  // Each registry's bullet, under the step that publishes to it.
  const bullet = (name) =>
    new RegExp(`^ *- \\*\\*${name}\\*\\*, the job [^\\n]*`, "m").exec(
      release,
    )?.[0] ?? "";
  assert.match(
    bullet("crates\\.io"),
    /shows where it was built[^\n]*`trustpub_data`/,
  );
  assert.match(
    bullet("The public npm registry"),
    /shows where it was built[^\n]*provenance[^\n]*`npm audit signatures`/,
  );
  const pypi = bullet("PyPI");
  assert.ok(
    pypi.includes(
      `https://pypi.org/integrity/${python}/<version>/<file>/provenance`,
    ),
    `the developer page does not read ${python}'s attestations from PyPI's integrity API`,
  );
  // What PyPI's record of the publisher names, said after the job's own environment is.
  const names = pypi.slice(pypi.indexOf("record of that publisher names"));
  assert.ok(
    names.includes("`release.yml`") &&
      names.includes(`the environment \`${jobs.pypi.environment}\``),
    "the developer page does not say what PyPI's attestation names",
  );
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

test("every link of a handbook page to a heading of a Markdown file of the repository names an id GitHub gives it", () => {
  // As a page names a measurement: docs/research/2026-12-04-aws-session-behaviour.md#6-…
  const link =
    /https?:\/\/(?:www\.)?github\.com\/zeroae\/zae-tunnel\/blob\/main\/([^\s)#?"'<>\]]+\.md)#([^\s)"'<>\]]+)/gi;
  const files = treeFiles();
  const wrong = [];
  for (const page of handbookPages(files)) {
    read(page)
      .split("\n")
      .forEach((line, at) => {
        for (const [url, raw, anchor] of line.matchAll(link)) {
          const path = decodeURIComponent(raw);
          // A file it does not track is the test above's to tell.
          if (!files.includes(path)) continue;
          if (!githubIds(read(path)).has(decodeURIComponent(anchor)))
            wrong.push(`${page}:${at + 1}: ${url} names no heading of ${path}`);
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

  // The home page's first line is its heading, the wordmark for each theme. GitHub, which
  // a reader of a checkout reads it on, prints an attribute list `{ ... }` as text.
  const heading = read("docs/index.md").split("\n")[0];
  assert.doesNotMatch(
    heading,
    /\{[^}]*\}/,
    `the home page's heading shows braces on GitHub: ${heading}`,
  );
  const shown = [
    ...heading.matchAll(
      /(?:!\[[^\]]+\]\(|<img\b[^>]*\bsrc=")([^)"#\s]+)#gh-(light|dark)-mode-only/g,
    ),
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

/** The site's address, as the entry pages link to it (ADR-0001-008, decision 2). */
const SITE =
  /https?:\/\/zeroae\.github\.io\/zae-tunnel(?![\w.-])([^\s)"'<>\]`]*)/gi;

/**
 * Each page of the handbook by the address MkDocs gives it, below the site's: `index.md`
 * is the site's own, `reference/cli.md` is `reference/cli/`, and a folder's `index.md` is
 * the folder's.
 */
const siteAddresses = (handbook) =>
  new Map(
    handbook.map((page) => [
      page
        .slice("docs/".length, -".md".length)
        .replace(/(^|\/)index$/, "$1")
        .replace(/([^/])$/, "$1/"),
      page,
    ]),
  );

/** A page's text with each line of its fenced blocks, fences included, left blank. */
const unfenced = (text) => {
  const lines = text.split("\n");
  for (const block of blocks(text))
    lines.fill("", block.line - 1, block.line + block.lines.length + 1);
  return lines.join("\n");
};

/**
 * A text's spans of code, each as `[start, end]`, scanned as CommonMark does: a run of
 * backticks opens a span that the next run as long closes, within its paragraph, and a
 * run that none closes is text. A backslash escapes the next character outside a span,
 * and nothing inside one.
 */
const codeSpans = (text) => {
  const spans = [];
  const run = (at) => {
    let end = at;
    while (text[end] === "`") end += 1;
    return end - at;
  };
  for (let at = 0; at < text.length; ) {
    if (text[at] === "\\") {
      at += 2;
      continue;
    }
    if (text[at] !== "`") {
      at += 1;
      continue;
    }
    const opening = run(at);
    let close = -1;
    for (let next = at + opening; next < text.length; ) {
      if (/^\n[ \t]*\n/.test(text.slice(next, next + 80))) break;
      if (text[next] !== "`") {
        next += 1;
        continue;
      }
      const length = run(next);
      if (length === opening) {
        close = next;
        break;
      }
      next += length;
    }
    if (close < 0) {
      at += opening;
      continue;
    }
    spans.push([at, close + opening]);
    at = close + opening;
  }
  return spans;
};

/** A text with each of its spans of code put through `inside`, and the rest through `outside`. */
const bySpans = (text, inside, outside = (part) => part) => {
  let out = "";
  let from = 0;
  for (const [start, end] of codeSpans(text)) {
    out += outside(text.slice(from, start)) + inside(text.slice(start, end));
    from = end;
  }
  return out + outside(text.slice(from));
};

/** A page's text with its fenced blocks and its spans of code taken out, which hold no link. */
const prose = (text) => bySpans(unfenced(text), () => "");

/**
 * A heading's text as it reads: a link's text, no emphasis, tag or entity, and a span of
 * code's text as it is.
 */
const shownHeading = (heading) =>
  bySpans(
    heading,
    (span) => span.replace(/`/g, ""),
    (part) =>
      part
        .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
        .replace(/<[^>]+>/g, "")
        .replace(/&(?:[a-z]+|#\d+|#x[\da-f]+);/gi, "")
        .replace(/(^|[^\w])(_{1,2})(?=\S)(.+?)\2(?![\w])/g, "$1$3")
        .replace(/\*/g, ""),
  );

/**
 * The ids of a file's headings, as GitHub gives them where it shows the file: the
 * heading's text in lower case, with its punctuation gone but for hyphens and
 * underscores, and each space a hyphen. A heading in a block of code is none, and an
 * ATX heading needs a space after its hashes.
 */
const githubIds = (text) =>
  new Set(
    unfenced(text)
      .replace(/<!--[\s\S]*?-->/g, "")
      .split("\n")
      .map(
        (line) =>
          /^ {0,3}#{1,6}[ \t]+(.*?)(?:[ \t]+#+)?[ \t]*$/.exec(line)?.[1],
      )
      .filter((heading) => heading !== undefined)
      .map((heading) =>
        shownHeading(heading)
          .toLowerCase()
          .replace(/[^\p{L}\p{M}\p{N}\p{Pc} -]/gu, "")
          .replace(/ /g, "-"),
      ),
  );

/**
 * The ids of a page's headings, as the site's build gives them (`mkdocs.yml`): an id a
 * heading gives itself, `{ #id }`, as `attr_list` reads it, and otherwise the one
 * Python-Markdown's `toc` makes of its text with its default slugify, `_1`, `_2` and on
 * after an id already taken. A heading in a block of code is none.
 */
const headingIds = (text) => {
  // Python-Markdown's heading starts its line, needs no space after its hashes, and is
  // none in a comment.
  const headings = unfenced(text)
    .replace(/<!--[\s\S]*?-->/g, "")
    .split("\n")
    .map((line) => /^#{1,6}(.*?)#*$/.exec(line)?.[1].trim())
    .filter((heading) => heading !== undefined)
    .map((heading) => {
      const list = /\s*\{:?([^}]*)\}$/.exec(heading);
      const own = list && /(?:^|\s)#([^\s}]+)/.exec(list[1]);
      return own
        ? { id: own[1] }
        : { text: list ? heading.slice(0, list.index) : heading };
    });
  // `toc` takes the ids headings give themselves first, then gives the rest theirs.
  const ids = new Set(headings.map(({ id }) => id).filter(Boolean));
  for (const { text: heading } of headings) {
    if (heading === undefined) continue;
    let id = shownHeading(heading)
      .normalize("NFKD")
      .replace(/\P{ASCII}/gu, "")
      .replace(/[^\w\s-]/g, "")
      .trim()
      .toLowerCase()
      .replace(/[-\s]+/g, "-");
    while (ids.has(id) || !id) {
      const counted = /^(.*)_(\d+)$/.exec(id);
      id = counted ? `${counted[1]}_${Number(counted[2]) + 1}` : `${id}_1`;
    }
    ids.add(id);
  }
  return ids;
};

/**
 * What is wrong with the links of the entry pages: each link to the site that names no
 * page of the handbook, whatever its anchor, or names an anchor that is not the id of a
 * heading of its page; each relative link of a package's page; and each relative link of
 * the root README that names no file or folder the tree has. `pages` holds each entry
 * page's text by its path, `files` the tree's files and `handbook` each handbook page's
 * text by its path.
 */
const entryLinkProblems = ({ pages, files, handbook }) => {
  const addresses = siteAddresses([...handbook.keys()]);
  const problems = [];
  for (const [page, text] of pages) {
    const shown = prose(text);
    for (const [url, raw] of shown.matchAll(SITE)) {
      // An address with no version, its anchor and query apart; a folder's address may
      // leave out its last slash, which GitHub Pages adds.
      const path = decodeURIComponent(raw.replace(/[#?].*$/, ""))
        .replace(/^\//, "")
        .replace(/(^|\/)index\.html$/, "$1")
        .replace(/([^/])$/, "$1/");
      const target = addresses.get(path);
      const anchor = /#(.*)$/.exec(raw)?.[1];
      if (!target)
        problems.push(`${page}: ${url} names no page of the handbook`);
      else if (
        anchor &&
        !headingIds(handbook.get(target)).has(decodeURIComponent(anchor))
      )
        problems.push(`${page}: ${url} names an anchor its page does not have`);
    }
    // Each target of a link or an image, in Markdown or in HTML.
    const targets = [
      ...shown.matchAll(/\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)/g),
      ...shown.matchAll(/^\s*\[[^\]]+\]:\s*<?([^\s>]+)>?/gm),
      ...shown.matchAll(/\b(?:src|href|srcset)="([^"]+)"/g),
    ].map(([, target]) => target);
    for (const target of targets) {
      // A relative link: no scheme, not an anchor of the page itself.
      if (/^[a-z][a-z0-9+.-]*:|^#|^\/\//i.test(target)) continue;
      // A package's page links by the site's addresses alone (ADR-0001-008,
      // docs/adr/0001-008-handbook-one-version-per-release.md, decision 2): its registry shows it away from the tree.
      if (page !== "README.md") {
        problems.push(
          `${page}: ${target} is a relative link, which a registry does not resolve`,
        );
        continue;
      }
      const path = posix
        .normalize(
          posix.join(
            target.startsWith("/") ? "" : posix.dirname(page),
            decodeURIComponent(target.replace(/[#?].*$/, "")),
          ),
        )
        .replace(/^\/|\/$/g, "");
      const tracked =
        !path.startsWith("..") &&
        (files.includes(path) ||
          files.some((file) => file.startsWith(`${path}/`)));
      if (!tracked)
        problems.push(
          `${page}: ${target} names no file or folder the tree has`,
        );
    }
  }
  return problems;
};

test("every link of an entry page to the site names a page and its anchor, and every relative one a tracked file", () => {
  const files = treeFiles();
  const pages = entryPages(files);
  assert.ok(pages.includes("README.md"), "the tree has no README.md");
  assert.deepEqual(
    entryLinkProblems({
      pages: new Map(pages.map((page) => [page, read(page)])),
      files,
      handbook: new Map(handbookPages(files).map((page) => [page, read(page)])),
    }),
    [],
  );
});

test("a page's heading ids are those the site's build gives", () => {
  // What Python-Markdown 3.11.4 with toc, attr_list and pymdownx 13.1.2's superfences,
  // as mkdocs.yml has them, gave this text, run in target/handbook/venv on 2026-12-07:
  // an indented line or one in a comment is no heading, `##` needs no space, emphasis
  // and entities leave their text, a tag in a span of code is text, and an own id may
  // follow a class.
  const text = [
    "# Top",
    "  ## Indented",
    "<!-- ## Commented -->",
    "",
    "## The _agent_",
    "## Foo { .cls #bar }",
    "## A &amp; B",
    "## Use `<the url>` here",
    "##NoSpace",
    "## `session lost`",
    "## __strong__ word",
  ].join("\n");
  assert.deepEqual(
    [...headingIds(text)].sort(),
    [
      "top",
      "the-agent",
      "bar",
      "a-b",
      "use-the-url-here",
      "nospace",
      "session-lost",
      "strong-word",
    ].sort(),
  );
});

test("a file's heading ids are those GitHub gives", () => {
  // Headings of docs/research/2026-12-04-aws-session-behaviour.md, and the ids GitHub
  // gave them when it rendered the file on 2026-12-08 (the contents API, as HTML): an
  // apostrophe goes, a span of code leaves its text and an underscore stays.
  const text = [
    "# What AWS's sessions do, measured",
    "## 2. A session our agent ends stays `Terminating` in AWS's history",
    "## 5. AWS refuses a deregistered node's credentials with `AccessDeniedException`",
    "## 6. AWS can ask a node for another key, and no source says when, or what becomes of a node that does not answer",
    "## 10. TerminateSession tells the session's client with a `channel_closed` that has no words",
  ].join("\n");
  assert.deepEqual(
    [...githubIds(text)].sort(),
    [
      "what-awss-sessions-do-measured",
      "2-a-session-our-agent-ends-stays-terminating-in-awss-history",
      "5-aws-refuses-a-deregistered-nodes-credentials-with-accessdeniedexception",
      "6-aws-can-ask-a-node-for-another-key-and-no-source-says-when-or-what-becomes-of-a-node-that-does-not-answer",
      "10-terminatesession-tells-the-sessions-client-with-a-channel_closed-that-has-no-words",
    ].sort(),
  );
});

test("a link to the site that names no page or an anchor its page lacks, or a relative link to no file, is told", () => {
  const site = "https://zeroae.github.io/zae-tunnel";
  const problems = (text, page = "packages/p/README.md") =>
    entryLinkProblems({
      pages: new Map([[page, text]]),
      files: ["LICENSE", "docs/index.md", "docs/try.md", "packages/p/a.md"],
      handbook: new Map([
        ["docs/index.md", "# zae-tunnel\n\n## What it is\n"],
        [
          "docs/try.md",
          [
            "# Try it",
            "## Install",
            "## Install",
            "## Run a `tunnel` -- now! { #run }",
            "## The [client](client.md)'s *keys*",
            "## Ports & hosts -- a guide ##",
            "## `session lost`",
            "```",
            "## Uninstall",
            "```",
          ].join("\n\n"),
        ],
        ["docs/reference/index.md", "# Reference\n"],
      ]),
    });
  // The site's own page, a page, a folder's index, with or without its last slash or an
  // anchor, and an anchor of the page itself.
  for (const fine of [
    `[home](${site}/)`,
    `[home](${site})`,
    `<${site}/try/#install>`,
    `[try](${site}/try)`,
    `[reference](${site}/reference/)`,
    "[here](#install)",
    // An anchor its page has: a heading's id as Python-Markdown's `toc` makes it, an id
    // the heading gives itself, and a second heading's, on a page or on the site's own.
    `[try](${site}/try/#try-it)`,
    `[again](${site}/try/#install_1)`,
    `[run](${site}/try/#run)`,
    `[keys](${site}/try/#the-clients-keys)`,
    `[ports](${site}/try#ports-hosts-a-guide)`,
    `[lost](${site}/try/#session-lost)`,
    `[what](${site}/#what-it-is)`,
    `[what](${site}#what-it-is)`,
    // In code, it is no link.
    "`[try](nowhere.md)`",
    "``[try](nowhere.md) ` here``",
    "```\n[try](nowhere.md)\n```",
  ])
    assert.deepEqual(problems(fine), [], fine);
  // On the root README, which GitHub shows, a file or a folder of the tree.
  for (const fine of [
    "[a](packages/p/a.md#top)",
    "[licence](LICENSE)",
    '<img src="docs/try.md" alt="">',
    "[docs](/docs/)",
  ])
    assert.deepEqual(problems(fine, "README.md"), [], fine);
  // A package's page links by the site's addresses alone (ADR-0001-008, decision 2).
  assert.deepEqual(problems("[a](a.md#top)"), [
    "packages/p/README.md: a.md#top is a relative link, which a registry does not resolve",
  ]);
  // An escaped backtick opens no span of code, so the link after it is checked.
  assert.deepEqual(
    problems(
      "Quote with a \\` and see [setup](nowhere.md) and `cmd`.",
      "README.md",
    ),
    ["README.md: nowhere.md names no file or folder the tree has"],
  );
  // Inside a span of code a backslash escapes nothing, so `C:\` ends where it seems to.
  assert.deepEqual(
    problems("Run `C:\\` then [bad](nowhere.md) and `x`.", "README.md"),
    ["README.md: nowhere.md names no file or folder the tree has"],
  );
  assert.deepEqual(problems(`[try](${site}/0.1/try/)`), [
    `packages/p/README.md: ${site}/0.1/try/ names no page of the handbook`,
  ]);
  // An anchor its page lacks: none of its headings', not one in a block of code, and not
  // the one a heading's own id replaces.
  for (const anchor of [
    "try/#setup",
    "try/#uninstall",
    "try/#run-a-tunnel-now",
    "#install",
  ])
    assert.deepEqual(problems(`[x](${site}/${anchor})`), [
      `packages/p/README.md: ${site}/${anchor} names an anchor its page does not have`,
    ]);
  assert.deepEqual(problems(`[x](${site}/try.md)`), [
    `packages/p/README.md: ${site}/try.md names no page of the handbook`,
  ]);
  assert.deepEqual(problems("[licence](LICENCE)", "README.md"), [
    "README.md: LICENCE names no file or folder the tree has",
  ]);
  assert.deepEqual(problems("[out](../LICENSE)", "README.md"), [
    "README.md: ../LICENSE names no file or folder the tree has",
  ]);
  assert.deepEqual(problems('<source srcset="b.svg">', "README.md"), [
    "README.md: b.svg names no file or folder the tree has",
  ]);
});

test("no page of the handbook and no entry page calls a session quantum-safe, quantum-proof, quantum-resistant or post-quantum: it says what the hybrid key exchange protects, and of whom (#319)", () => {
  const files = treeFiles();
  const said =
    /\bquantum[- ](safe|proof|resistant|secure)\b|\bpost[- ]quantum\b/i;
  const found = [...handbookPages(files), ...entryPages(files)].flatMap(
    (page) =>
      read(page)
        .split("\n")
        .map((line, at) => [page, at + 1, said.exec(line)?.[0]])
        .filter(([, , words]) => words)
        .map(([page, line, words]) => `${page}:${line}: ${words}`),
  );
  assert.deepEqual(found, []);
});

test("the architecture page states the limits of ADR-0003-001, decision 3, names both encryption protocols and what the libraries' audits were, and the home page links there (#319)", () => {
  const text = (page) => read(page).replace(/\s+/g, " ");
  const architecture = text("docs/architecture.md");
  const limits = section(
    "docs/architecture.md",
    "What the hybrid key exchange does not protect",
  );
  for (const [limit, words] of Object.entries({
    "X25519 alone against a recorder":
      /`Noise_IK_25519_ChaChaPoly_SHA256` has no more than X25519 against someone who records it/,
    "the first message, the client's key and the grant":
      /still reads the client's first message:\*\* the client's key and the grant\. The grant says who reached which service of which tunnel, and not what was sent/,
    "who is let in":
      /Who is let in rests on today's algorithms alone[\s\S]*X25519[\s\S]*ES256/,
    "the compromised broker": /compromised broker/,
  })) {
    assert.match(
      limits.replace(/\s+/g, " "),
      words,
      `the limits lack: ${limit}`,
    );
  }
  assert.match(
    text("docs/architecture.md"),
    /ADR-0003-001\]\([^)]*\), decision 3/,
  );

  for (const name of [
    "Noise_IK_25519_ChaChaPoly_SHA256",
    "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256",
    "zae-tunnel set desk --encryption hybrid",
  ]) {
    assert.ok(
      architecture.includes(name),
      `the architecture page lacks ${name}`,
    );
  }
  assert.match(architecture, /Trail of Bits, reported in March 2024/);
  assert.match(
    architecture,
    /does not say whether the extension for hybrid forward secrecy/,
  );
  assert.match(
    architecture,
    /`ml-kem`'s own README says that the implementation has never been independently audited/,
  );
  assert.doesNotMatch(architecture, /has had no formal audit/);

  const home = read("docs/index.md");
  assert.match(
    home,
    /\(architecture\.md#what-the-hybrid-key-exchange-does-not-protect\)/,
  );
});

test("the architecture page says that the commit of snow Trail of Bits reviewed is of 0.9.0, before the 0.10.3 the core takes, whose own README still says it has had no formal audit (#327)", () => {
  const audited = section(
    "docs/architecture.md",
    "What the hybrid key exchange does not protect",
  ).replace(/\s+/g, " ");
  const core = read("crates/zae-tunnel-core/Cargo.toml");
  assert.match(core, /^snow = \{ version = "=0\.10\.3"/m);
  for (const claim of [
    /\(`009411d`\), which its `Cargo\.toml` calls 0\.9\.0: it is 24 commits after the release of 0\.9\.0, and 91 commits before the 0\.10\.3 that the core takes/,
    /the 91 change the handshake's state and the resolvers, and fix the advisory RUSTSEC-2026-0626/,
    /The README published with 0\.10\.3 still says that the library "has not received any formal audit"/,
    /cited the review, and took that line out, only after 0\.10\.3/,
  ]) {
    assert.match(audited, claim);
  }
});

test("the architecture page says that a session between two ends of this release has the hybrid key exchange with nothing set, and an older end still gets the first protocol (#320)", () => {
  const protocols = section(
    "docs/architecture.md",
    "Two encryption protocols",
  ).replace(/\s+/g, " ");
  assert.match(protocols, /Each agent lists the second protocol first/);
  assert.match(
    protocols,
    /a session between a client and an agent of this release has the hybrid key exchange with nothing set/,
  );
  assert.match(
    protocols,
    /an end older than 0\.2\.0, which has the first protocol alone, still gets a session of it/,
  );
  assert.doesNotMatch(protocols, /lists the first protocol first/);
});

test("operators can compare issuers and reach either deployment guide from the navigation and home page (#382, #383)", () => {
  const { nav } = parse(read("mkdocs.yml"));
  const pages = nav.find((item) => item["Run a deployment"])[
    "Run a deployment"
  ];
  assert.deepEqual(
    pages.map((entry) => Object.values(entry)[0]),
    ["operate.md", "sign-in.md", "sign-in/github.md", "sign-in/existing.md"],
  );
  const start = section("docs/index.md", "Where to start");
  for (const item of pages) {
    const [label, path] = Object.entries(item)[0];
    assert.ok(start.includes(`](${path})`), label);
    assert.ok(
      read("README.md").includes(
        path === "operate.md" ? "/operate/" : `docs/${path}`,
      ),
      path,
    );
  }
  assert.match(read("docs/sign-in.md"), /^# Choose who signs in\n/);
  assert.match(read("docs/sign-in/github.md"), /^# Admit by GitHub team\n/);
  assert.match(read("docs/sign-in/existing.md"), /^# Use an existing issuer\n/);
});

test("the sign-in page says that the device authorization grant is the issuer's, that the construct's own pool offers none, and where the build is tracked (#382)", () => {
  const grant = section("docs/sign-in.md", "A machine with no browser").replace(
    /\s+/g,
    " ",
  );
  assert.match(grant, /CLI doesn’t implement the device authorization grant/);
  assert.match(
    grant,
    /Neither the default Cognito setup nor the bundled GitHub issuer offers this grant/,
  );
  assert.match(
    grant,
    /\[#343\]\(https:\/\/github\.com\/zeroae\/zae-tunnel\/issues\/343\)/,
  );
  assert.match(grant, /\(reference\/support\.md#what-is-not-there-yet\)/);
});

test("the existing issuer guide distinguishes pre-registration from a public client document and shows how to check renewal", () => {
  const guide = read("docs/sign-in/existing.md");
  assert.match(guide, /without fetching a client document from GitHub Pages/);
  assert.match(guide, /API Gateway still needs to reach your issuer/);
  assert.match(
    guide,
    /zae-tunnel auth login tunnel.example.com\nzae-tunnel auth whoami\nzae-tunnel list tunnel.example.com/,
  );
  const snippet =
    /```ts title="examples\/cdk\/independent-issuer.ts"\n([\s\S]+?)\n```/.exec(
      guide,
    );
  assert.ok(snippet, "the guide needs a deployable example");
  assert.ok(read("examples/cdk/independent-issuer.ts").includes(snippet[1]));
});

test("the sign-in page names what is not in the release, a change of an existing deployment's provider and owners linked across issuers, and says that auth token --json and subjectClaim are there, by their references, and that the issuer and subjectClaim are chosen at setup (#382)", () => {
  const absent = section(
    "docs/sign-in.md",
    "What is not in this release",
  ).replace(/\s+/g, " ");
  assert.match(
    absent,
    /\*\*Changing an existing deployment's sign-in provider\.\*\*/,
  );
  assert.match(absent, /\*\*Linking owners across issuers\.\*\*/);
  // What is there is said by the pages that hold it, and not said again.
  const there = absent.split("**Available in 0.2.0.**")[1];
  assert.ok(there, "the page does not distinguish the shipped options");
  assert.match(there, /`zae-tunnel auth token --json`/);
  assert.match(there, /\(command-line\.md#sign-in-to-brokers\)/);
  assert.match(there, /\(reference\/cli\.md#zae-tunnel-auth-token\)/);
  assert.match(there, /`subjectClaim`/);
  assert.match(there, /\(reference\/construct\.md#brokerissuerat\)/);
  assert.match(there, /Choose the issuer and `subjectClaim` together at setup/);
  assert.doesNotMatch(
    read("docs/sign-in.md"),
    /^## Changing a deployment's issuer/m,
    "the page describes a change of a deployment's provider, which is outside E2",
  );
  // The option and the setting are the program's and the construct's, where the links lead.
  const token = read("docs/reference/cli.md")
    .split(/^#### /m)
    .find((each) => each.startsWith("`zae-tunnel auth token`\n"));
  assert.match(token ?? "", /^- `--json`: /m);
  assert.match(
    read("docs/reference/construct.md"),
    /^\*\*`subjectClaim`\*\*$/m,
  );
});

test("the sign-in page's table has a row for each sign-in provider with the lowest release it needs, the one a manifest of this release declares for a provider outside the deployment (#382)", () => {
  const rows = section("docs/sign-in.md", "One issuer for each deployment")
    .split("\n")
    .filter((line) => line.startsWith("|"))
    .slice(2)
    .map((line) =>
      line
        .split("|")
        .slice(1, -1)
        .map((cell) => cell.trim()),
    );
  // The release that first reads the standard path, as the construct has it.
  const outside = /^const OUTSIDE_ISSUER_AGENT_VERSION = "([\d.]+)";$/m.exec(
    read("packages/zae-tunnel-cdk/src/broker.ts"),
  )?.[1];
  assert.ok(
    outside,
    "the construct's OUTSIDE_ISSUER_AGENT_VERSION is not found",
  );
  // The oldest release the own pool's broker takes, from the same file.
  const own = /^const LOWEST_AGENT_VERSION = "([\d.]+)";$/m.exec(
    read("packages/zae-tunnel-cdk/src/broker.ts"),
  )?.[1];
  assert.ok(own, "the construct's LOWEST_AGENT_VERSION is not found");
  assert.deepEqual(
    rows.map(([provider, , , release]) => [provider, release]),
    [
      ["You manage users in Amazon Cognito", own],
      ["GitHub team owners manage membership", outside],
      ["Your organisation runs a compatible issuer", outside],
    ],
  );
  assert.match(rows[0][2], /\(operate\.md\)/);
});

test("the tested-platforms page says that the device authorization grant is the issuer's, with where its build is tracked, and gives a removed person's bound as the sign-in page's sum; the walk stays on the construct's own pool with one pointer (#382)", () => {
  const absent = section(
    "docs/reference/support.md",
    "What is not there yet",
  ).replace(/\s+/g, " ");
  assert.match(absent, /CLI doesn’t implement the device authorization grant/);
  assert.match(
    absent,
    /Neither the default Cognito setup nor the bundled GitHub issuer offers this grant/,
  );
  assert.match(
    absent,
    /\[#343\]\(https:\/\/github\.com\/zeroae\/zae-tunnel\/issues\/343\)/,
  );
  assert.doesNotMatch(absent, /no issue is open/);
  assert.match(
    absent,
    /\(\.\.\/sign-in\.md#how-long-a-removed-person-keeps-access\)/,
  );
  assert.match(absent, /\(\.\.\/sign-in\.md#a-machine-with-no-browser\)/);

  // One pointer, and no other sign-in provider's setup, on the shortest way to a tunnel.
  const walk = read("docs/try.md");
  assert.equal([...walk.matchAll(/\]\(sign-in\.md[^)]*\)/g)].length, 1);
  assert.match(section("docs/try.md", "2. Sign in"), /\]\(sign-in\.md\)/);
  assert.doesNotMatch(walk, /GitHub App|BrokerIssuer\.at/);
  assert.match(walk, /\(reference\/support\.md#what-is-not-there-yet\)/);
});

test("the command-line page says what auth logout ends at the construct's own pool and what auth whoami shows, the client page that a program asks zae-tunnel auth token and where a client's id comes from, the configuration reference that a program reads no file of sign-in/, and the errors reference that an issuer that no longer admits a person is sign-in needed, each by the sign-in page (#382)", () => {
  const text = (page, heading) => section(page, heading).replace(/\s+/g, " ");

  const commandLine = text("docs/command-line.md", "Sign in to brokers");
  assert.match(
    commandLine,
    /requests refresh token revocation.*default Cognito pool.*opens the browser’s sign-out page/,
  );
  assert.match(commandLine, /\(sign-in\.md#what-signing-out-ends\)/);
  // The claims in the order the program takes them (`NAMES` in its `auth.rs`).
  const names = /^const NAMES: \[&str; 4\] = \[([^\]]+)\];$/m.exec(
    read("crates/zae-tunnel/src/auth.rs"),
  );
  assert.ok(names, "the program's `NAMES` is not found");
  const [preferred, username, email, sub] = names[1]
    .split(",")
    .map((name) => name.trim().replace(/"/g, ""));
  const shown = `\`${preferred}\`, \`${username}\`, \`${email}\`, then \`${sub}\``;

  assert.ok(
    commandLine.includes(shown),
    `the command-line page lacks: ${shown}`,
  );
  assert.ok(
    text("docs/sign-in.md", "The name `auth whoami` shows").includes(shown),
    `the sign-in page lacks: ${shown}`,
  );
  assert.match(commandLine, /\(sign-in\.md#the-name-auth-whoami-shows\)/);

  const client = text("docs/client.md", "Sign in");
  assert.match(
    client,
    /asks the command line for a token with `zae-tunnel auth token BROKER`/,
  );
  assert.match(client, /\(sign-in\.md#how-a-client-gets-its-client-id\)/);
  assert.doesNotMatch(client, /a program has one of its own/);

  const kept = read("docs/reference/config.md")
    .split("\n")
    .find((line) => line.startsWith("| `sign-in/`"));
  assert.match(
    kept ?? "",
    /Programs should never read these files.*use `zae-tunnel auth token`/,
  );

  const needed = text("docs/reference/errors.md", "`sign-in needed`");
  assert.match(needed, /issuer no longer admits you/);
  assert.doesNotMatch(
    text("docs/reference/errors.md", "`sign-out incomplete`"),
    /no revocation endpoint/,
  );
});

test("the operating page marks its sentences on the user pool, Cognito and a sign-in's life as the construct's own pool's and gives a removed person's bound by the sign-in page, the architecture page names the issuer where it said the user pool, and the home page says that the issuer is the deployment's choice (#382)", () => {
  const text = (page, heading) => section(page, heading).replace(/\s+/g, " ");

  const operate = read("docs/operate.md");
  // The page's opening says whose its Cognito sentences are, and where the rest is.
  assert.match(
    operate.split(/^## /m)[0],
    /\]\(sign-in\.md\)[\s\S]*Only the default setup creates a Cognito user pool/,
  );
  assert.match(
    text("docs/operate.md", "What the construct creates"),
    /\*\*The user pool\*\* exists only in the default Cognito setup/,
  );
  const settings = text("docs/operate.md", "Settings, by what they are for");
  assert.match(
    settings,
    /\(sign-in\.md#how-long-a-removed-person-keeps-access\)/,
  );
  assert.doesNotMatch(settings, /because you removed them from the user pool/);
  assert.match(
    text("docs/operate.md", "How long a sign-in lasts"),
    /^How long a sign-in lasts For the default Cognito pool, /,
  );
  assert.match(
    text("docs/operate.md", "What a page's origin needs"),
    /### A page's own sign-in .*For the default Cognito pool,/,
  );
  assert.match(
    text("docs/operate.md", "What it costs"),
    // The provider's page has the figure since it exists (#383).
    /\(sign-in\/github\.md#what-it-costs-idle\)/,
  );
  assert.match(
    text("docs/operate.md", "Domain names"),
    /At the construct's own pool, sign-in stays on Cognito's own address/,
  );
  assert.match(
    text("docs/operate.md", "Several deployments in one account"),
    /Each default Cognito deployment has its own pool.*share an external issuer/,
  );

  const parts = text("docs/architecture.md", "How the parts fit");
  assert.match(parts, /- \*\*The issuer\*\* signs access tokens/);
  assert.match(parts, /\(sign-in\.md\)/);
  const holds = section(
    "docs/architecture.md",
    "Who holds what, and who sees what",
  )
    .split("\n")
    .filter((line) => line.startsWith("|"))
    .map((line) => line.split("|")[1].trim());
  assert.deepEqual(holds.slice(2), [
    "The client",
    "The issuer",
    "The broker",
    "AWS's session service",
    "The agent",
    "The app",
  ]);
  assert.match(
    text("docs/architecture.md", "The decisions behind it"),
    /\[ADR-0002-002\]\(/,
  );

  assert.match(
    text("docs/index.md", "How the parts fit"),
    /\[issuer your deployment trusts\]\(sign-in\.md\)/,
  );
});

// The first provider's page (spec #360, decision 64; ticket #383).
const GITHUB_PAGE = "docs/sign-in/github.md";

/** A page's `## ` headings, in its order. */
const sections = (page) =>
  [...unfenced(read(page)).matchAll(/^## (.+)$/gm)].map(([, name]) => name);

test("the GitHub page follows the order a deployment comes up in: the issuer, the App, the admission, the clients, the brokers, with the cost before them and what follows a sign-in after (#383; spec #360, decision 36)", () => {
  assert.deepEqual(sections(GITHUB_PAGE), [
    "What it costs idle",
    "Deploy the issuer first",
    "Make the GitHub App",
    "Say who is admitted",
    "Say which clients it takes",
    "Deploy the brokers",
    "Sign in",
    "A person who is refused",
    "Removing a person",
    "How long a sign-in lasts",
    "What depends on the issuer's URL",
    "Replacing the App's key",
    "What your site must provide",
    "What is not there",
    "What each claim rests on",
  ]);
  namesWizardCommand("setup", "Make the GitHub App");
});

/** A section of the GitHub page runs the setup script's command, which the script has. */
function namesWizardCommand(command, heading) {
  assert.match(
    read("scripts/github-app-wizard.sh"),
    new RegExp(`^  ${command}\\) `, "m"),
  );
  assert.ok(
    section(GITHUB_PAGE, heading).includes(
      `scripts/github-app-wizard.sh ${command}\n`,
    ),
    `"${heading}" does not run the script's ${command}`,
  );
}

test("the GitHub page's top names the lowest release its clients and agents need, and says what a 0.1.x client and a 0.1.x agent do; the notes of the release that carries it say the same, and link to the page (#383; spec #360, decisions 59 and 60)", () => {
  // The release that first reads the standard path, as the construct has it.
  const lowest = /^const OUTSIDE_ISSUER_AGENT_VERSION = "([\d.]+)";$/m.exec(
    read("packages/zae-tunnel-cdk/src/broker.ts"),
  )?.[1];
  assert.ok(
    lowest,
    "the construct's OUTSIDE_ISSUER_AGENT_VERSION is not found",
  );
  const notice = [
    new RegExp(
      `Use version ${lowest.replaceAll(".", "\\.")} or later for GitHub sign-in`,
    ),
    /A 0\.1\.x client cannot sign in and may report `broker unreachable`/,
    /A 0\.1\.x agent logs an upgrade notice once and continues on the hostname it registered through.*Upgrade the agent to use other broker hostnames/,
  ];
  const top = read(GITHUB_PAGE).split(/^## /m)[0].replace(/\s+/g, " ");
  // The notes of the release whose construct first has the setting.
  const notes = read(`release-notes/${lowest}.md`).replace(/\s+/g, " ");
  for (const sentence of notice) {
    assert.match(top, sentence);
    assert.match(notes, sentence);
  }
  // The notice comes before anything else the page says.
  assert.match(
    read(GITHUB_PAGE),
    /^# Admit by GitHub team\n\n\*\*Use version /,
  );
  const handbook = handbookPages(treeFiles());
  // Each link names the notes' own version, the one address that holds this release's
  // pages whatever `latest` is; the release step writes a pre-release's own in its place
  // (scripts/repository.test.mjs).
  const linked = [...notes.matchAll(SITE)].map(([, path]) => path);
  assert.ok(
    linked.includes(`/${lowest}/sign-in/github/`),
    "the notes do not link to the page at their version",
  );
  // Every release's notes, each at the version its file is named by.
  const kept = treeFiles().filter((file) => file.startsWith("release-notes/"));
  assert.ok(kept.includes(`release-notes/${lowest}.md`));
  for (const file of kept) {
    const version = /^release-notes\/(\d+\.\d+\.\d+)\.md$/.exec(file)?.[1];
    assert.ok(version, `${file} is not named by a version`);
    for (const [, path] of read(file).matchAll(SITE)) {
      assert.ok(
        path.startsWith(`/${version}/`),
        `${file} links to ${path}, which names no version or another`,
      );
      assert.ok(
        siteAddresses(handbook).has(path.slice(`/${version}/`.length)),
        `${file} links to ${path}, which is no page of the handbook`,
      );
    }
  }
});

test("the GitHub page gives what an idle deployment with an issuer of its own costs as three keys, about $3 a month at list price, computed and not measured, and the operating page's cost points there (#383)", () => {
  const cost = section(GITHUB_PAGE, "What it costs idle").replace(/\s+/g, " ");
  assert.match(cost, /three (customer managed )?KMS keys/);
  for (const key of ["the broker's", "the issuer's token key", "the App's key"])
    assert.ok(
      cost.toLowerCase().includes(key.toLowerCase()),
      `the cost does not name ${key}`,
    );
  assert.match(cost, /about \$3(\.00)? a month at list price/);
  assert.match(cost, /computed[^.]*,? (and )?not measured/);
  assert.match(
    section("docs/operate.md", "What it costs").replace(/\s+/g, " "),
    /computed[^.]*not measured \(\[Admit by GitHub team\]\(sign-in\/github\.md#what-it-costs-idle\)\)/,
  );
});

/** A life in minutes, as a page writes one: 65 is "an hour and 5 minutes". */
const written = (minutes) => {
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  const whole = hours === 1 ? "an hour" : `${hours} hours`;
  if (hours === 0) return `${rest} minutes`;
  return rest === 0 ? whole : `${whole} and ${rest} minutes`;
};

test("the GitHub page bounds a removed person by this issuer's own figures, an access token's default life and a grant's as the constructs have them, and their sum, and gives a sign-in's default life; the sign-in page's table has the row for it and links to the page (#383)", () => {
  const issuer = read("packages/zae-tunnel-cdk/src/issuer.ts");
  const minutes = (source, setting, unit) => {
    const found = new RegExp(
      `props\\.${setting} \\?\\? Duration\\.${unit}\\((\\d+)\\)`,
    ).exec(source)?.[1];
    assert.ok(found, `no default of ${setting} in ${unit} is found`);
    return Number(found) * (unit === "hours" ? 60 : 1);
  };
  const accessToken = minutes(issuer, "accessTokenLife", "minutes");
  const signIn = minutes(issuer, "signInLife", "hours");
  const grant = minutes(
    read("packages/zae-tunnel-cdk/src/broker.ts"),
    "grantLife",
    "hours",
  );
  const sum = written(accessToken + grant);

  const removing = section(GITHUB_PAGE, "Removing a person").replace(
    /\s+/g,
    " ",
  );
  assert.ok(removing.includes(`${written(accessToken)} by default`), removing);
  assert.ok(removing.includes(`${written(grant)} by default`), removing);
  assert.ok(removing.includes(`within ${sum}`), removing);
  assert.match(removing, /refused at (their|the) next renewal/);
  assert.match(removing, /the same owner/);
  for (const setting of ["accesstokenlife", "grantlife"])
    assert.ok(
      removing.includes(`(../reference/construct.md#${setting})`),
      `the bound does not link to ${setting}`,
    );
  // The live measurement used shorter lifetimes than the defaults above.
  assert.ok(
    removing.includes(
      "2026-12-13-live-sign-in-acceptance.md#how-long-a-removed-member-could-still-use-the-tunnel",
    ),
    "link to the measured session cutoff in the live acceptance record",
  );

  const lasts = section(GITHUB_PAGE, "How long a sign-in lasts").replace(
    /\s+/g,
    " ",
  );
  assert.ok(lasts.includes(`${written(signIn)} by default`), lasts);
  assert.ok(lasts.includes("(../reference/construct.md#signinlife_1)"), lasts);

  const page = read("docs/sign-in.md");
  const row = section(
    "docs/sign-in.md",
    "How long a removed person keeps access",
  )
    .split("\n")
    .find((line) => line.split("|")[1]?.trim() === "GitHub");
  assert.ok(row, "the sign-in page's table has no row for the issuer we ship");
  assert.ok(row.toLowerCase().includes(sum), row);
  assert.ok(row.includes("(sign-in/github.md#removing-a-person)"), row);
  assert.match(page, /\[Set up GitHub team access\]\(sign-in\/github\.md\)/);
});

test("the GitHub page quotes what a refused or removed person reads and what the operator's log says, each as the issuer's or the client's code has it, and says which refusals stand-ins alone hold (#383)", () => {
  const refused = section(GITHUB_PAGE, "A person who is refused");
  // Each as the code writes it, and as the page does, with a name in angle brackets
  // where the code puts a value in.
  const quoted = {
    "crates/zae-tunnel-issuer/src/sign_in.rs": [
      [
        '"{login} is not admitted to {resource}; ask its operator"',
        "<login> is not admitted to <address>; ask its operator",
      ],
      ['"refused at sign-in"', "refused at sign-in"],
      ['"admitted at sign-in"', "admitted at sign-in"],
      [
        '"GitHub could not be asked who signed in"',
        "GitHub could not be asked who signed in",
      ],
      [
        '"GitHub could not be asked at sign-in"',
        "GitHub could not be asked at sign-in",
      ],
      [
        '"GitHub refused the App at sign-in"',
        "GitHub refused the App at sign-in",
      ],
      [
        '"GitHub could not be asked; try again"',
        "GitHub could not be asked; try again",
      ],
      [
        '"GitHub refused this issuer; tell its operator"',
        "GitHub refused this issuer; tell its operator",
      ],
    ],
    "crates/zae-tunnel-issuer/src/admission.rs": [
      [
        '"the broker\'s policy names what GitHub does not have"',
        "the broker's policy names what GitHub does not have",
      ],
      [
        '"no member of {named} (team {id})"',
        "no member of <organization>/<team> (team <id>)",
      ],
      ['"the team {named}"', "the team <organization>/<team>"],
      [
        '"the team {named} (team {id}), which is gone"',
        "the team <organization>/<team> (team <id>), which is gone",
      ],
    ],
    "crates/zae-tunnel-issuer/src/renewal.rs": [
      ['"refused at a renewal"', "refused at a renewal"],
      ['"admitted at a renewal"', "admitted at a renewal"],
      [
        '"GitHub could not be asked at a renewal"',
        "GitHub could not be asked at a renewal",
      ],
      [
        '"GitHub refused the App at a renewal"',
        "GitHub refused the App at a renewal",
      ],
      [
        '"the sign-in has ended; sign in again"',
        "the sign-in has ended; sign in again",
      ],
    ],
    "crates/zae-tunnel-issuer/src/exchange.rs": [
      ['"refused at a code exchange"', "refused at a code exchange"],
      ['"admitted at a code exchange"', "admitted at a code exchange"],
      [
        '"GitHub could not be asked at a code exchange"',
        "GitHub could not be asked at a code exchange",
      ],
      [
        '"GitHub refused the App at a code exchange"',
        "GitHub refused the App at a code exchange",
      ],
      [
        '"the sign-in has ended; sign in again"',
        "the sign-in has ended; sign in again",
      ],
    ],
    "crates/zae-tunnel-client/src/sign_in/server.rs": [
      [
        "could not renew the sign-in, which is kept",
        "could not renew the sign-in, which is kept",
      ],
    ],
  };
  for (const [file, pairs] of Object.entries(quoted)) {
    const code = read(file).replace(/\s+/g, " ");
    for (const [inCode, onPage] of pairs) {
      assert.ok(code.includes(inCode), `${file} no longer has ${inCode}`);
      // Whole, between its backticks or on a line of its own: one quote is the start of
      // another, which must not stand in for it.
      assert.ok(
        refused.includes(`\`${onPage}\``) || refused.includes(`\n${onPage}\n`),
        `the page does not quote: ${onPage}`,
      );
    }
  }
  // The log's name, as the construct gives it, and that it holds no secret.
  assert.ok(
    read("packages/zae-tunnel-cdk/src/issuer.ts").includes(
      "logGroupName: `/aws/lambda/${name}`",
    ),
  );
  assert.ok(refused.includes("`/aws/lambda/zae-tunnel-<id>-issuer`"));
  assert.match(refused, /No key, token or secret/);
  assert.match(
    refused.replace(/\s+/g, " "),
    /stand-in for GitHub[^.]*not seen live/,
  );
});

test("the GitHub page covers key replacement, overlap cost and the limits of the live rehearsal (#383, #426)", () => {
  const replacing = section(GITHUB_PAGE, "Replacing the App's key");
  namesWizardCommand("rotate-key", "Replacing the App's key");
  // The procedure's steps, in the order of decision 31: a new key imported and checked,
  // the issuer switched to it, a real read as the installation, the old key retired.
  const steps = [...replacing.matchAll(/^\d+\. \*\*(.+?)\*\*/gm)].map(
    ([, step]) => step,
  );
  assert.deepEqual(steps, [
    "Import the new key, and check it.",
    "Switch the issuer to it.",
    "Check a real read as the installation.",
    "Retire the old key, after the overlap.",
  ]);
  const text = replacing.replace(/\s+/g, " ");
  // A key at a dollar a month, over a month of 30 days, and two of them, to the cent.
  const aDay = (keys) => `about $${(keys / 30).toFixed(2)} a day`;
  assert.ok(text.includes(aDay(1)), text);
  assert.ok(text.includes(aDay(2)), text);
  assert.match(text, /computed[^.]*not measured/);
  assert.match(text, /switched back to the original key/);
  assert.match(text, /brief interruption/);
  assert.match(
    text,
    /2026-12-13-github-app-key-rotation-run-sheet\.md#live-results/,
  );
  const ping =
    section(GITHUB_PAGE, "Make the GitHub App")
      .split("### Checking a webhook ping")[1]
      ?.split("### ")[0] ?? "";
  assert.match(ping, /initial ping and five redeliveries/);
  assert.match(ping, /HTTP 204/);
  // Replacing the key is emergency recovery, and a key someone else may hold is told apart.
  assert.match(text, /does not require[^.]*on a schedule/);
  assert.match(text, /someone else may hold[^|]*there is no going back/);
  // The command that says which key the issuer has asks for the variable the construct
  // gives it.
  const variable = replacing.match(/Environment\.Variables\.(\w+)/)?.[1];
  assert.match(
    read("packages/zae-tunnel-cdk/src/issuer.ts"),
    new RegExp(`${variable}: app\\.keyArn`),
  );
});

test("the GitHub page lists the seven site assumptions an operator checks, each with our answer and what it means for theirs, and distinguishes inherited team access from untested SAML sign-on (#383, #425)", () => {
  const site = section(GITHUB_PAGE, "What your site must provide");
  const rows = site
    .split("\n")
    .filter((line) => line.startsWith("|"))
    .slice(2)
    .map((line) =>
      line
        .split("|")
        .slice(1, -1)
        .map((cell) => cell.trim()),
    );
  assert.deepEqual(
    rows.map(([number]) => number),
    ["SA1", "SA2", "SA3", "SA4", "SA5", "SA6", "SA7"],
  );
  for (const row of rows) {
    assert.equal(row.length, 4, row.join(" | "));
    // Our answer is one of the three the spec has, and says so first.
    assert.match(row[2], /^(Pass|Fail|Unknown)\b/, row[0]);
    assert.notEqual(row[3], "", `${row[0]} says nothing for the reader's site`);
  }
  const cli = rows.find(([id]) => id === "SA7");
  assert.match(cli[2], /^Pass\b/, "the published CLI document worked in #384");
  const text = site.replace(/\s+/g, " ");
  assert.match(text, /SAML single sign-on.*untested/i);
  assert.match(text, /child team.*parent/i);
});

test("the GitHub guide distinguishes the two live admission policies (#424, #425)", () => {
  const policy = section(GITHUB_PAGE, "Say who is admitted");
  assert.match(policy, /wholeOrganization: true/);
  assert.match(policy, /child team.*parent/i);
  const evidence = section(GITHUB_PAGE, "What each claim rests on");
  const live = evidence
    .split("\n")
    .find((line) => line.startsWith("- **Seen live**"));
  assert.match(live, /organisation-wide admission/);
  assert.match(live, /child team/);
  assert.doesNotMatch(
    evidence,
    /Tested locally.*organisation-wide|Unverified.*child team/,
  );
});

test("the GitHub page says what this issuer does not offer, the device authorization grant, dynamic registration and return addresses for signing out, and ends with what each claim rests on (#383; spec #360, decision 33)", () => {
  const missing = section(GITHUB_PAGE, "What is not there");
  const items = [...missing.matchAll(/^- \*\*(.+?)\*\*/gm)].map(
    ([, item]) => item,
  );
  assert.deepEqual(items.slice(0, 3), [
    "The device authorization grant.",
    "Dynamic registration (RFC 7591).",
    "Return addresses for signing out.",
  ]);
  assert.ok(
    missing.includes("(https://github.com/zeroae/zae-tunnel/issues/343)"),
  );

  const rests = section(GITHUB_PAGE, "What each claim rests on");
  assert.deepEqual(
    [...rests.matchAll(/^- \*\*(.+?)\*\*/gm)].map(([, kind]) => kind),
    ["Seen live", "Tested locally", "Cost estimates", "Unverified"],
  );
  assert.match(rests, /\[ADR-0002-002\]\(/);
});

test("the GitHub page says that a team GitHub does not have admits nobody while the policy's other teams admit as before, as the issuer goes on to the next team (#383)", () => {
  // The issuer's loop over a policy's teams goes on past one that is missing.
  assert.match(
    read("crates/zae-tunnel-issuer/src/admission.rs").replace(/\s+/g, " "),
    /why\.push\(format!\("\{named\} is missing"\)\); continue;/,
  );
  for (const title of ["Say who is admitted", "A person who is refused"]) {
    const text = section(GITHUB_PAGE, title).replace(/\s+/g, " ");
    assert.doesNotMatch(
      text,
      /Everyone is refused|so nobody gets in|refuses everyone/,
    );
    assert.match(text, /members of the policy's other teams are admitted/i);
  }
});

test("the GitHub page's deploy after a new App key gives the example's whole context, the organisation and team with it, since the example makes no broker without them (#383)", () => {
  assert.match(
    read("examples/cdk/github-issuer.ts"),
    /const organization = context\("organization"\);\nif \(organization !== undefined\) \{/,
  );
  const replacing = section(GITHUB_PAGE, "Replacing the App's key");
  const command =
    /^ *npx zae-tunnel-cdk-update .*$/m.exec(replacing)?.[0] ?? "";
  for (const name of [
    "appId",
    "appClientId",
    "installationId",
    "appKeyArn",
    "clientSecretParameter",
    "webhookSecretParameter",
    "organization",
    "team",
  ])
    assert.ok(command.includes(`-c ${name}=`), `the command has no -c ${name}`);
  assert.match(replacing.replace(/\s+/g, " "), /removes the broker/);
  // The command stands after the steps and not inside one: a fence in a numbered step
  // ends the list where it is not indented as the page's Markdown wants, and the steps
  // after it then read as one paragraph.
  const lines = replacing.split("\n");
  const numbered = lines.flatMap((line, at) =>
    /^\d+\. /.test(line) ? [at] : [],
  );
  assert.equal(numbered.length, 4);
  assert.deepEqual(
    numbered,
    numbered.map((_, step) => numbered[0] + step),
    "the steps are not one list",
  );
  assert.ok(
    lines.findIndex((line) =>
      line.includes("npx zae-tunnel-cdk-update zae-tunnel-home"),
    ) > numbered[3],
  );
});

test("the GitHub page says what the setup script prints for the next deploy: the issuer alone with no broker, and the broker's context with the App's values once one is deployed, as the script does (#400)", () => {
  const wizard = read("scripts/github-app-wizard.sh");
  // The script's two cases, as it prints them.
  assert.match(wizard, /That is the issuer-only deploy: it makes no broker\./);
  assert.match(wizard, /-c organization=\$ORGANIZATION -c team=\$TEAM"/);
  assert.match(
    wizard.replace(/"\n *say "/g, " "),
    /a deploy with the App's values alone removes the broker\./,
  );
  const made = section(GITHUB_PAGE, "Make the GitHub App").replace(/\s+/g, " ");
  assert.match(made, /only the App settings for the issuer-only deploy/);
  assert.match(made, /after adding a broker removes the broker/);
  assert.match(
    made,
    /updated context that includes `-c organization` and `-c team` alongside the App settings/,
  );
  const replacing = section(GITHUB_PAGE, "Replacing the App's key").replace(
    /\s+/g,
    " ",
  );
  assert.match(
    replacing,
    /the wizard prints the broker's `-c organization` and `-c team` with the App's settings/,
  );
});

test("the GitHub page's figures that the code sets are the code's: the seconds a refused renewal may be tried again, the parameter's and the kept file's default names, and the days before the old key is deleted (#383)", () => {
  const page = read(GITHUB_PAGE);
  const retry =
    /^pub const RETRY: Duration = Duration::from_secs\((\d+)\);$/m.exec(
      read("crates/zae-tunnel-issuer/src/renewal.rs"),
    )?.[1];
  assert.ok(retry, "the issuer's RETRY is not found");
  assert.ok(page.includes(`within the ${retry} seconds`));
  const wizard = read("scripts/github-app-wizard.sh");
  const parameter = /^DEFAULT_PARAMETER="([^"]+)"$/m.exec(wizard)?.[1];
  const kept = /^ENV_FILE="\$\{ZAE_TUNNEL_GITHUB_APP_FILE:-([^}]+)\}"$/m.exec(
    wizard,
  )?.[1];
  const days = /--pending-window-in-days (\d+)/.exec(wizard)?.[1];
  assert.ok(parameter && kept && days, "the wizard's defaults are not found");
  assert.ok(page.includes(`\`${parameter}\` unless you name another`));
  assert.ok(page.includes(`\`./${kept}\``));
  assert.ok(
    section(GITHUB_PAGE, "Replacing the App's key").includes(
      `deletion in ${days} days`,
    ),
  );
});

/** A setting's part of the construct reference: what is under `### \`<name>\`` in `part`. */
const settingOf = (part, name) => {
  const found = section("docs/reference/construct.md", part)
    .split(/^### /m)
    .find((each) => each.startsWith(`\`${name}\`\n`));
  assert.ok(found, `${part} of the construct reference has no ${name}`);
  return found.replace(/\s+/g, " ");
};

test("the construct reference's grantLife gives a removed person's two deadlines apart, a start of a session until the access token they hold runs out and traffic for at most one grant's life after that, by the sign-in page's sum (#382)", () => {
  const grantLife = settingOf("Settings", "grantLife");
  // A grant's life alone is neither deadline: the sign-in page adds an access token's.
  assert.doesNotMatch(grantLife, /for longer than this/);
  assert.match(
    grantLife,
    /starts? sessions? until the access token they hold runs out/,
  );
  assert.match(
    grantLife,
    /moves nothing[^.]* (later|longer) than one grant's life after that/,
  );
  assert.match(
    section("docs/sign-in.md", "How long a removed person keeps access"),
    /access token lifetime \+ \[grant lifetime\]\(reference\/construct\.md#grantlife\)/,
  );
  assert.ok(
    grantLife.includes(
      "(../sign-in.md#how-long-a-removed-person-keeps-access)",
    ),
    grantLife,
  );
});

test("the sign-in page gives the Cognito figures as measured on 2026-12-15 for the access token's life and the refused renewal, and the sum as computed, and the run sheet records both, with no token (#427)", () => {
  const removed = section(
    "docs/sign-in.md",
    "How long a removed person keeps access",
  ).replace(/\s+/g, " ");
  assert.doesNotMatch(removed, /We haven.t measured either/);
  assert.match(
    removed,
    /measured\]\([^)]*cognito-renewal-run-sheet\.md#live-results\) the first two figures on 2026-12-15/,
  );
  assert.match(
    removed,
    /after the user was disabled and, apart from it, after the user was deleted/,
  );
  assert.match(removed, /until its own expiry/);
  assert.match(removed, /The two hours are computed/);
  assert.match(settingOf("Settings", "grantLife"), /measured on 2026-12-15/);
  const sheet = read("docs/research/2026-12-14-cognito-renewal-run-sheet.md");
  const results = sheet.slice(sheet.indexOf("## Live results"));
  assert.doesNotMatch(sheet, /\*\*Not run\.\*\*/);
  for (const heading of ["### Measured", "### Computed"])
    assert.ok(results.includes(heading), heading);
  // A token is three base64url parts, the first of which starts "eyJ".
  assert.doesNotMatch(results, /eyJ[\w-]+\.[\w-]+\.[\w-]*/);
  // The figures that carry the result: the Disabled and the Deleted cell of
  // each Measured row, found by the row's first cell.
  const cells = (name) =>
    (results.split("\n").find((line) => line.startsWith(`| ${name}`)) ?? "")
      .split("|")
      .slice(1, -1)
      .map((cell) => cell.trim());
  for (const [name, disabled, deleted] of [
    ["Access token lifetime", "3,600 s", "3,600 s"],
    ["Last `200`", "−24 s", "−27 s"],
    ["First `401`", "+6 s", "+3 s"],
    ["Samples before `exp`", "119, every one `200`", "119, every one `200`"],
    ["Samples after `exp`", "20, every one `401`", "20, every one `401`"],
  ])
    assert.deepEqual(cells(name).slice(1), [disabled, deleted], name);
  // Nothing that names the deployment: a broker host, an account id, a pool id.
  assert.ok(!results.includes("execute-api"));
  assert.doesNotMatch(results, /\d{12}/);
  assert.doesNotMatch(results, /[a-z]{2}-[a-z]+-\d_[A-Za-z0-9]{5,}/);
});

test("the construct reference's teams says that a deleted team ends admission through that team alone: a member of another team the policy lists is still admitted, as the issuer goes on to the next team, and another team that takes the deleted team's name brings no admission back (#383)", () => {
  const admission = read("crates/zae-tunnel-issuer/src/admission.rs").replace(
    /\s+/g,
    " ",
  );
  // A team that is gone gives a reason and no refusal: the loop goes on to the next
  // team, and refuses with every reason only once no team admitted.
  assert.match(
    admission,
    /false => \{ missing\(&format!\("the team \{named\} \(team \{id\}\), which is gone"\)\); why\.push\(format!\("\{named\} \(team \{id\}\) is gone"\)\); \} \} \} Ok\(Err\(why\.join\("; "\)\)\)/,
  );
  assert.match(
    admission,
    /a deleted team's name, taken by another team, admits/,
  );
  const admissions = settingOf("Issuer settings", "admissions");
  const teams = /\*\*`teams`\*\* (.*?) \*\*`teamIds`\*\*/.exec(admissions)?.[1];
  assert.ok(teams, "admissions names no teams before teamIds");
  assert.doesNotMatch(teams, /refuses everyone/);
  assert.match(teams, /a team that is deleted admits nobody/);
  assert.match(
    teams,
    /members? of the policy's other teams (is|are) admitted as before/,
  );
  assert.match(teams, /another team that takes its old name admits nobody new/);
});
