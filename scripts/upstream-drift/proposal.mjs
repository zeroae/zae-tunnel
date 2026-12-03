// What `read.mjs` proposed, and how it is put in words.
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { upstreams } from "./upstreams.mjs";

// Of 65536 that GitHub takes, so that two fit with what else is to go in.
const MOST_CHARACTERS = 20_000;

/** How the lines of one file became the lines of another. */
function difference(before, after) {
  const { status, stdout, stderr } = spawnSync(
    "git",
    ["diff", "--no-index", "--no-color", "--no-ext-diff", "-U0", before, after],
    { encoding: "utf8", maxBuffer: 2 ** 26 },
  );
  if (status > 1) throw new Error(stderr);
  return stdout.slice(Math.max(0, stdout.indexOf("\n@@ ") + 1));
}

/** What the folder proposes of each upstream, against the pins of the checkout. */
export function readProposal(folder, pins = "upstream") {
  const changes = Object.entries(upstreams)
    .filter(([name]) => existsSync(join(folder, name)))
    .map(([name, { title, repository }]) => {
      const file = (of, it) => readFileSync(join(of, name, it), "utf8");
      const version = file(folder, "version.txt");
      const manifest = file(folder, "manifest.txt");
      if (!/^\d+(\.\d+){3}\n$/.test(version)) {
        throw new Error(`the proposal has no version of ${title}`);
      }
      if (!/^([ -~]+\n)+$/.test(manifest)) {
        throw new Error(`the proposal has no manifest of ${title}`);
      }
      const before = join(pins, name, "manifest.txt");
      const after = join(folder, name, "manifest.txt");
      return {
        name,
        title,
        repository,
        from: file(pins, "version.txt").trim(),
        to: version.trim(),
        files: { "version.txt": version, "manifest.txt": manifest },
        diff: difference(before, after),
      };
    });
  if (changes.length === 0) throw new Error("the proposal proposes nothing");
  return changes;
}

/**
 * A diff as a code block that nothing in it can end. What is in one mentions nobody and
 * links nothing.
 */
function block(diff, file) {
  let shown = "";
  let rest = "";
  for (const line of diff.split(/(?<=\n)/)) {
    if (shown.length + line.length > MOST_CHARACTERS) {
      rest = `\nThe diff is cut short here. The whole of it is in \`${file}\`.\n`;
      break;
    }
    shown += line;
  }
  const ticks = (diff.match(/`+/g) ?? []).map(({ length }) => length);
  const fence = "`".repeat(Math.max(3, ...ticks.map((length) => length + 1)));
  return `${fence}diff\n${shown}${fence}\n${rest}`;
}

/** A change in words, with the diff of its manifest. */
export function inWords({ name, title, repository, from, to, diff }) {
  const manifest = diff
    ? `Its wire manifest differs:\n\n${block(diff, `upstream/${name}/manifest.txt`)}`
    : "Its wire manifest is the same.\n";
  return `${title} ${from} → ${to} ([AWS's source](${repository}/compare/${from}...${to})).\n\n${manifest}`;
}

/** A line that shows nothing, and says which versions a text is about. */
export const marker = (changes) =>
  `<!-- upstream-drift: ${changes.map(({ name, from, to }) => `${name} ${from} ${to}`).join(", ")} -->`;
