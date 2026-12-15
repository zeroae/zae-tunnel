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

// A decision record: its name, `<milestone>-<nnn>-<slug>.md`, and the `Status:` line under
// its title. `<milestone>` is the number of the GitHub milestone the decision belongs to,
// `0000` for one in no milestone, and `<nnn>` counts within it.
const records = () =>
  readdirSync(join(root, "docs/adr"))
    .sort()
    .map((file) => {
      const text = read(`docs/adr/${file}`);
      const name = /^(\d{4}-\d{3})-([a-z0-9]+(?:-[a-z0-9]+)*)\.md$/.exec(file);
      const status = /^# .+\n\nStatus: (.+)\n/.exec(text);
      return {
        file,
        text,
        id: name?.[1],
        slug: name?.[2],
        status: status?.[1],
      };
    });

test("a decision record is named by its milestone, with a short slug, and says whether it is proposed or accepted", () => {
  const all = records();
  for (const { file, id, slug, status } of all) {
    assert.ok(id, `${file} is not named <milestone>-<nnn>-<slug>.md`);
    assert.ok(
      slug.split("-").length <= 8,
      `${file} has a slug of more than eight words`,
    );
    assert.ok(
      ["Proposed", "Accepted"].includes(status),
      `${file} has no line "Status: Proposed" or "Status: Accepted" under its title`,
    );
  }
  const ids = all.map(({ id }) => id);
  assert.deepEqual(ids, [...new Set(ids)], "two records share a number");
});

test("a record that another record names is in docs/adr/", () => {
  const all = records();
  const ids = new Set(all.map(({ id }) => id));
  for (const { file, text } of all)
    for (const [, id] of text.matchAll(/\bADR-(\d{4}-\d{3})\b/g))
      assert.ok(ids.has(id), `${file} names ADR-${id}, which is not a record`);
});
