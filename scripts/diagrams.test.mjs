// A diagram's renderings are of its source as committed, in both themes, and a page
// shows both themes of a diagram or neither (ADR-0001-008, decision 3; #190, decision 18).
// No check renders a diagram: two renderings of one source differ in a few of their
// numbers, so each rendering holds the hash of the source it was rendered from, as
// scripts/render-diagrams.py writes it, and a test compares the hashes.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  cpSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const root = join(import.meta.dirname, "..");
const DIAGRAMS = "docs/assets/diagrams";
const read = (path) => readFileSync(join(root, path), "utf8");

// An address a rendering would fetch: a link, a source, a `url()` or an `@import` that
// names neither a part of the rendering (`#…`) nor what it holds (`data:`). A
// namespace (`xmlns="http://…"`) names and fetches nothing.
const OUTSIDE =
  /(?<![\w:-])(?:xlink:)?(?:href|src)\s*=\s*["'](?!#|data:)|url\((?![\s"']*(?:#|data:))|@import\b/i;

/**
 * What is wrong with the diagrams: `sources` holds each Mermaid source by its name,
 * `renderings` each SVG beside them by its file name, and `pages` each Markdown page
 * by its path.
 */
const diagramProblems = ({ sources, renderings, pages }) => {
  const problems = [];
  for (const [name, source] of sources) {
    const hash = createHash("sha256").update(source).digest("hex");
    for (const [theme, file] of [
      ["light", `${name}.svg`],
      ["dark", `${name}-dark.svg`],
    ]) {
      const rendering = renderings.get(file);
      if (rendering === undefined) {
        problems.push(
          `${name}.mmd has no ${theme} rendering, ${file}: render it`,
        );
        continue;
      }
      if (OUTSIDE.test(rendering)) {
        problems.push(
          `${file} refers to an address outside itself: render it self-contained`,
        );
      }
      const held = /sha256:([0-9a-f]{64})/.exec(rendering)?.[1];
      if (held !== hash) {
        problems.push(
          `${file} was rendered from another ${name}.mmd: render it again`,
        );
      }
    }
  }
  // Each theme ends its address with the suffix that hides it in the other theme, on
  // GitHub and in Material alike; without it, it shows in both.
  const SHOWN = /diagrams\/([^/#)\s"']+?)(-dark)?\.svg(#[\w-]+)?/g;
  for (const [path, text] of pages) {
    const shown = new Map();
    for (const [, name, dark, suffix] of text.matchAll(SHOWN)) {
      const themes = shown.get(name) ?? new Set();
      const theme = dark ? "dark" : "light";
      if (suffix === `#gh-${theme}-mode-only`) themes.add(theme);
      shown.set(name, themes);
    }
    for (const [name, themes] of shown) {
      const light = `${name}.svg`;
      const dark = `${name}-dark.svg`;
      if (!themes.has("dark")) {
        problems.push(
          `${path} shows ${light} without ${dark}#gh-dark-mode-only: show both themes`,
        );
      }
      if (!themes.has("light")) {
        problems.push(
          `${path} shows ${dark} without ${light}#gh-light-mode-only: show both themes`,
        );
      }
    }
  }
  return problems;
};

/** The diagrams and the pages of this checkout. */
const tree = () => {
  const files = readdirSync(join(root, DIAGRAMS));
  const pick = (ending) =>
    new Map(
      files
        .filter((file) => file.endsWith(ending))
        .map((file) => [file, read(join(DIAGRAMS, file))]),
    );
  const pages = execFileSync("git", ["ls-files", "*.md"], {
    cwd: root,
    encoding: "utf8",
  })
    .split("\n")
    .filter(Boolean);
  return {
    sources: new Map(
      [...pick(".mmd")].map(([file, text]) => [file.slice(0, -4), text]),
    ),
    renderings: pick(".svg"),
    pages: new Map(pages.map((path) => [path, read(path)])),
  };
};

// The hashes below were worked out with `sha256sum`, apart from the code.
const SOURCE = "flowchart LR\n  a --> b\n";
const HASH = "6f6b792eff678dab26795dffd124a9c0b854ffb58de4355be3142a7cad880be2";
const EDITED =
  "2048012dcb0d08d80f82f04ab27d5b9e5b9fe62f6f9ce225a426a5ca75550deb";
const rendered = (hash) => `<!-- sha256:${hash} -->\n<svg></svg>\n`;

test("every diagram's renderings are of its source as committed, in both themes, and a page shows both", () => {
  assert.deepEqual(diagramProblems(tree()), []);
});

test("a rendering of a source that has changed since is told", () => {
  const diagrams = (light, dark) => ({
    sources: new Map([["flow", SOURCE]]),
    renderings: new Map([
      ["flow.svg", rendered(light)],
      ["flow-dark.svg", rendered(dark)],
    ]),
    pages: new Map(),
  });
  assert.deepEqual(diagramProblems(diagrams(HASH, HASH)), []);
  assert.deepEqual(diagramProblems(diagrams(HASH, EDITED)), [
    "flow-dark.svg was rendered from another flow.mmd: render it again",
  ]);
  assert.deepEqual(diagramProblems(diagrams(EDITED, HASH)), [
    "flow.svg was rendered from another flow.mmd: render it again",
  ]);
  assert.equal(
    diagramProblems({
      ...diagrams(HASH, HASH),
      renderings: new Map([
        ["flow.svg", "<svg></svg>\n"],
        ["flow-dark.svg", rendered(HASH)],
      ]),
    }).length,
    1,
    "a rendering that holds no hash",
  );
});

test("a source that lacks either theme's rendering is told", () => {
  const diagrams = (...files) => ({
    sources: new Map([["flow", SOURCE]]),
    renderings: new Map(files.map((file) => [file, rendered(HASH)])),
    pages: new Map(),
  });
  assert.deepEqual(diagramProblems(diagrams("flow.svg")), [
    "flow.mmd has no dark rendering, flow-dark.svg: render it",
  ]);
  assert.deepEqual(diagramProblems(diagrams("flow-dark.svg")), [
    "flow.mmd has no light rendering, flow.svg: render it",
  ]);
  assert.equal(diagramProblems(diagrams()).length, 2);
});

test("a page that shows one theme of a diagram without the other is told", () => {
  const LIGHT = "![A flow.](assets/diagrams/flow.svg#gh-light-mode-only)";
  const DARK = "![A flow.](assets/diagrams/flow-dark.svg#gh-dark-mode-only)";
  const page = (text) => ({
    sources: new Map([["flow", SOURCE]]),
    renderings: new Map([
      ["flow.svg", rendered(HASH)],
      ["flow-dark.svg", rendered(HASH)],
    ]),
    pages: new Map([["docs/index.md", `# Home\n\n${text}\n`]]),
  });
  assert.deepEqual(diagramProblems(page(`${LIGHT}${DARK}`)), []);
  assert.deepEqual(diagramProblems(page("No diagram.")), []);
  assert.deepEqual(diagramProblems(page(LIGHT)), [
    "docs/index.md shows flow.svg without flow-dark.svg#gh-dark-mode-only: show both themes",
  ]);
  assert.deepEqual(diagramProblems(page(DARK)), [
    "docs/index.md shows flow-dark.svg without flow.svg#gh-light-mode-only: show both themes",
  ]);
  // Without its suffix a theme shows in the other theme too.
  assert.deepEqual(
    diagramProblems(page(`${LIGHT.replace("#gh-light-mode-only", "")}${DARK}`)),
    [
      "docs/index.md shows flow-dark.svg without flow.svg#gh-light-mode-only: show both themes",
    ],
  );
  assert.deepEqual(
    diagramProblems(page(`${LIGHT}${DARK.replace("dark-mode", "light-mode")}`)),
    [
      "docs/index.md shows flow.svg without flow-dark.svg#gh-dark-mode-only: show both themes",
    ],
  );
  // Whatever the diagram's name, as the script renders any source's.
  assert.deepEqual(
    diagramProblems(
      page("![A flow.](assets/diagrams/Flow_v2.svg#gh-light-mode-only)"),
    ),
    [
      "docs/index.md shows Flow_v2.svg without Flow_v2-dark.svg#gh-dark-mode-only: show both themes",
    ],
  );
});

test("a rendering that refers to an address outside itself is told", () => {
  const diagrams = (body) => ({
    sources: new Map([["flow", SOURCE]]),
    renderings: new Map([
      ["flow.svg", rendered(HASH).replace("</svg>", `${body}</svg>`)],
      ["flow-dark.svg", rendered(HASH)],
    ]),
    pages: new Map(),
  });
  // A namespace names, and an address inside the rendering or held in it is its own.
  const own = [
    '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">',
    '<use href="#icon"/><use xlink:href="#icon"/>',
    '<path marker-end="url(#arrow)"/><rect style="fill: url( \'#band\' )"/>',
    '<image href="data:image/png;base64,AAAA"/>',
  ];
  for (const body of own) assert.deepEqual(diagramProblems(diagrams(body)), []);
  const outside = [
    '<image href="https://unpkg.com/icon.svg"/>',
    "<image xlink:href='icon.svg'/>",
    "<style>@import url(https://fonts.example/font.css);</style>",
    '<rect style="fill: url(other.svg#band)"/>',
  ];
  for (const body of outside) {
    assert.deepEqual(
      diagramProblems(diagrams(body)),
      [
        "flow.svg refers to an address outside itself: render it self-contained",
      ],
      body,
    );
  }
});

test("the script stops on a colour that is not a name of the palette, before it renders", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "diagrams-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  cpSync(join(root, DIAGRAMS, "palette.json"), join(dir, "palette.json"));
  cpSync(join(root, DIAGRAMS, "theme.json"), join(dir, "theme.json"));
  const render = (sources, theme) => {
    for (const file of readdirSync(dir)) {
      if (file.endsWith(".mmd")) rmSync(join(dir, file));
    }
    for (const [name, text] of Object.entries(sources)) {
      writeFileSync(join(dir, `${name}.mmd`), text);
    }
    if (theme) writeFileSync(join(dir, "theme.json"), theme);
    return spawnSync(
      "python3",
      [join(root, "scripts/render-diagrams.py"), "--diagrams", dir],
      { encoding: "utf8", timeout: 30_000 },
    );
  };
  const GOOD =
    "flowchart LR\n  a --> b\n  classDef zone fill:{zone-fill},stroke:{zone-stroke}\n";
  const strays = [
    ["flowchart LR\n  a --> b\n  classDef zone fill:#ff0000\n", "#ff0000"],
    ["flowchart LR\n  a --> b\n  style a stroke:red\n", "stroke: red"],
    [
      "flowchart LR\n  a --> b\n  linkStyle 0 stroke:{no-such-token}\n",
      "{no-such-token}",
    ],
    ["sequenceDiagram\n  rect rgb(1, 2, 3)\n  a->>b: hi\n  end\n", "rgb("],
  ];
  for (const [stray, value] of strays) {
    const run = render({ good: GOOD, stray });
    assert.notEqual(run.status, 0, stray);
    assert.match(run.stderr, /stray\.mmd/, stray);
    assert.ok(run.stderr.includes(value), `${stray}\n${run.stderr}`);
    assert.deepEqual(
      readdirSync(dir).filter((file) => file.endsWith(".svg")),
      [],
      "it rendered before it stopped",
    );
  }
  const theme = JSON.parse(read(join(DIAGRAMS, "theme.json")));
  theme.themeVariables.lineColor = "#123456";
  const run = render({ good: GOOD }, JSON.stringify(theme));
  assert.notEqual(run.status, 0);
  assert.match(run.stderr, /theme\.json.*#123456/);
});
