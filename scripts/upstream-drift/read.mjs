// Reads what AWS has published, and proposes the versions that are newer than the pins.
// It needs no credentials, and runs nothing of AWS's.
import { execFileSync } from "node:child_process";
import {
  appendFileSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { extract } from "./extract.mjs";
import { PINS, upstreams } from "./upstreams.mjs";

const VERSION = /^\d{1,9}(\.\d{1,9}){3}$/;

// AWS tags a version within 11 days of publishing it.
const MOST_DAYS = 14;

const git = (directory, ...args) =>
  execFileSync("git", args, {
    cwd: directory,
    encoding: "utf8",
    env: { ...process.env, GIT_TERMINAL_PROMPT: "0" },
    maxBuffer: 2 ** 26,
    timeout: 5 * 60 * 1000,
  });

/** The version that AWS's version file holds, and the date AWS wrote it on. */
async function published({ versionFile }) {
  const response = await fetch(versionFile, {
    signal: AbortSignal.timeout(30_000),
  });
  if (!response.ok) {
    throw new Error(`${versionFile} answered ${response.status}`);
  }
  const version = (await response.text()).trim();
  if (!VERSION.test(version)) {
    const text = JSON.stringify(version.slice(0, 100));
    throw new Error(`${versionFile} holds no version: ${text}`);
  }
  const since = Date.parse(response.headers.get("last-modified"));
  if (Number.isNaN(since)) throw new Error(`${versionFile} has no date`);
  return { version, since };
}

/** The wire manifest of an upstream at the tag of a version. */
function manifestAt({ title, repository, files }, version) {
  const clone = mkdtempSync(join(tmpdir(), "zae-tunnel-upstream-"));
  try {
    git(clone, "init", "--quiet", "--bare");
    git(clone, "remote", "add", "origin", repository);
    git(
      ...[clone, "fetch", "--quiet", "--depth", "1", "--filter", "blob:none"],
      ...["origin", `refs/tags/${version}`],
    );
    return extract(files, (path) => {
      const entry = git(clone, "ls-tree", "FETCH_HEAD", "--", path);
      const blob = /^100\d{3} blob ([0-9a-f]+)\t/.exec(entry)?.[1];
      return blob && git(clone, "cat-file", "blob", blob);
    });
  } catch (error) {
    throw new Error(`${title} ${version}: ${error.message}`);
  } finally {
    rmSync(clone, { recursive: true });
  }
}

/** Below zero if a version comes before another, and above if it comes after it. */
function compare(one, other) {
  const [left, right] = [one, other].map((it) => it.split(".").map(Number));
  const at = left.findIndex((number, index) => number !== right[index]);
  return at < 0 ? 0 : left[at] - right[at];
}

/** The versions that an upstream's source is tagged with. */
const tags = ({ repository }) =>
  git(tmpdir(), "ls-remote", "--tags", "--refs", repository)
    .split("\n")
    .map((line) => line.split("\trefs/tags/")[1])
    .filter((tag) => VERSION.test(tag));

/** What to do about one upstream: the version to pin, if one is newer, and what is wrong. */
async function readUpstream(upstream, pinned, log) {
  const { title } = upstream;
  if (!VERSION.test(pinned)) throw new Error(`${title} has no version pinned`);
  const { version, since } = await published(upstream);
  const order = compare(version, pinned);
  if (order === 0) {
    log(`${title}: ${version} is pinned and published`);
    return {};
  }
  if (order < 0) {
    return {
      attention: `${title} ${version} is published, and is older than ${pinned}, which is pinned`,
    };
  }
  const tagged = tags(upstream);
  const [newest] = tagged
    .filter((tag) => compare(tag, pinned) > 0 && compare(tag, version) <= 0)
    .sort(compare)
    .reverse();
  if (newest) log(`${title}: ${pinned} is pinned, and ${newest} is new`);
  if (tagged.includes(version)) return { newest };
  const days = Math.floor((Date.now() - since) / (24 * 3600 * 1000));
  const waits = `${title} ${version} is published and has no tag yet after ${days} days`;
  log(waits);
  return { newest, attention: days > MOST_DAYS ? waits : undefined };
}

const pin = (pins, name) =>
  readFileSync(join(pins, name, "version.txt"), "utf8").trim();

/**
 * Reads every upstream, and writes a new pin and its manifest into the folder `proposal`
 * for each that has a newer version. `attention` is what a person is to look at.
 */
export async function readUpstreams({ upstreams, pins, proposal, log }) {
  const attention = [];
  const proposed = [];
  for (const [name, upstream] of Object.entries(upstreams)) {
    const pinned = pin(pins, name);
    const found = await readUpstream(upstream, pinned, log);
    // Else what a later version changed could not be told from what is wrong here.
    const manifest = join(pins, name, "manifest.txt");
    if (readFileSync(manifest, "utf8") !== manifestAt(upstream, pinned)) {
      throw new Error(
        `${manifest} is not what the extractor finds at ${pinned}. To write it again: node scripts/upstream-drift/read.mjs --manifests`,
      );
    }
    if (found.attention) attention.push(found.attention);
    if (found.newest) {
      proposed.push([name, "version.txt", `${found.newest}\n`]);
      proposed.push([name, "manifest.txt", manifestAt(upstream, found.newest)]);
    }
  }
  for (const [name, file, text] of proposed) {
    mkdirSync(join(proposal, name), { recursive: true });
    writeFileSync(join(proposal, name, file), text);
  }
  return { changed: proposed.length > 0, attention };
}

if (import.meta.main) {
  const pins = join(import.meta.dirname, "../..", PINS);
  const [proposal] = process.argv.slice(2);
  if (!proposal)
    throw new Error("name the folder to propose into, or --manifests");
  if (proposal === "--manifests") {
    for (const [name, upstream] of Object.entries(upstreams)) {
      const manifest = manifestAt(upstream, pin(pins, name));
      writeFileSync(join(pins, name, "manifest.txt"), manifest);
    }
  } else {
    const log = console.log;
    const read = await readUpstreams({ upstreams, pins, proposal, log });
    if (process.env.GITHUB_OUTPUT) {
      appendFileSync(
        process.env.GITHUB_OUTPUT,
        `changed=${read.changed}\nattention=${read.attention.join("; ")}\n`,
      );
    }
  }
}
