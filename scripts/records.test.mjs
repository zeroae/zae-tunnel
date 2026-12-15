// What holds for the glossary and the decision records (`GLOSSARY.md`, `docs/adr/`).
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

const root = join(import.meta.dirname, "..");
const read = (path) => readFileSync(join(root, path), "utf8");

// The glossary's entries: a term in bold with a colon after it, what it means on the
// lines below, and last the words to avoid for it.
// A block that opens in bold and is no such entry is an entry written another way, which
// fails here and is not passed over.
const glossary = () =>
  new Map(
    read("GLOSSARY.md")
      .split(/\n{2,}/)
      .filter((block) => block.startsWith("**"))
      .map((block) => {
        const entry = /^\*\*(.+)\*\*:\n([\s\S]*)$/.exec(block);
        assert.ok(entry, `not written as an entry: ${block.split("\n")[0]}`);
        return entry;
      })
      .map(([, term, body]) => {
        const avoid = /^_Avoid_: (.+)$/m.exec(body);
        return [
          term,
          {
            meaning: body.replace(/^_Avoid_: .+$/m, "").trim(),
            avoid: avoid ? avoid[1].split(", ") : [],
          },
        ];
      }),
  );

test("every term of the glossary says what it means and which words to avoid for it", () => {
  const terms = glossary();
  assert.ok(terms.size > 0);
  for (const [term, { meaning, avoid }] of terms) {
    assert.notEqual(meaning, "", `${term} has no meaning`);
    assert.notDeepEqual(avoid, [], `${term} has no words to avoid`);
  }
});

// Spec #360, decision 62. A client document and a discovery document are both a
// "metadata document" in their standards (RFC 9728's and the client ID metadata
// document's draft), so each entry has to say which of the two it is.
test("the glossary holds a client document and admission, and tells a discovery document from a client document (#381)", () => {
  const terms = glossary();
  const document = terms.get("Client document");
  assert.ok(document, "no Client document");
  assert.match(document.meaning, /client ID metadata document/);
  assert.ok(terms.get("Admission"), "no Admission");
  const discovery = terms.get("Discovery document");
  assert.match(discovery.meaning, /client document/);
  assert.doesNotMatch(discovery.meaning, /the client registration/);
});

// A decision record: its number, its file, and the front matter every one has
// (`docs/agents/domain.md`).
const records = () =>
  readdirSync(join(root, "docs/adr"))
    .sort()
    .map((file) => {
      const text = read(`docs/adr/${file}`);
      const matter = Object.fromEntries(
        /^---\n([\s\S]*?)\n---\n/
          .exec(text)[1]
          .split("\n")
          .filter(Boolean)
          .map((line) => /^([a-z-]+): (.+)$/.exec(line).slice(1)),
      );
      return { number: file.slice(0, 4), file, text, matter };
    });

// The one superseded record that names nothing: ADR 0011 superseded it in #319 and left it
// as it was, and a test of `scripts/repository.test.mjs` keeps the rest from pointing at it.
const LEFT_UNMARKED = ["0003"];

test("the decision records are numbered in order, and one that another takes the place of, whole or in part, points to it (#381)", () => {
  const all = records();
  assert.deepEqual(
    all.map(({ number }) => number),
    all.map((_, at) => String(at + 1).padStart(4, "0")),
  );
  const superseded = new Map();
  for (const { number, file, matter } of all) {
    for (const key of ["status", "date", "supersedes"])
      assert.ok(matter[key], `${file} has no ${key}`);
    for (const [earlier] of matter.supersedes.matchAll(/\b\d{4}\b/g)) {
      const taken = all.find((record) => record.number === earlier);
      assert.ok(taken && earlier < number, `${file} supersedes ${earlier}`);
      superseded.set(earlier, number);
      if (LEFT_UNMARKED.includes(earlier)) continue;
      assert.ok(
        taken.text.includes(`ADR ${number}`),
        `${taken.file} does not name ADR ${number}, which supersedes it`,
      );
    }
  }
  // A record whose status is neither `accepted` nor `proposed` is one that another
  // supersedes, and says so. A proposed one waits for the work it is for, and binds
  // nobody yet (`docs/agents/domain.md`). The reverse is not held: ADR 0003 is superseded
  // whole and still reads `accepted`.
  for (const { number, file, matter } of all)
    if (!["accepted", "proposed"].includes(matter.status))
      assert.ok(
        matter.status === "superseded" && superseded.has(number),
        `${file} is ${matter.status}, and no record supersedes it`,
      );
});
