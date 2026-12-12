// The command line's client document, as the site serves it (spec #360, decision 56 and
// site assumption SA7). Its address is the command line's client id at every issuer that
// takes client documents, and such an issuer fetches it at each sign-in, so what is
// served there is the file of site-root/, which scripts/version_handbook.py publishes.
// This is the one test of a pull request that asks the network for anything: a public
// address, with no credentials.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";
import { after, before, test } from "node:test";

const root = join(import.meta.dirname, "..");
const file = JSON.parse(
  readFileSync(join(root, "site-root/oauth/cli.json"), "utf8"),
);

/**
 * Fetches `address` as an issuer does (`crates/zae-tunnel-issuer/src/documents.rs`),
 * following no redirect, and holds what is served there to `document`: an answer of 200,
 * served as JSON, and the same document. An answer of 404 is the one thing that fails
 * nothing: it gives `false`, for a document that has not been published.
 */
const served = async (address, document) => {
  const answer = await fetch(address, {
    headers: { accept: "application/json" },
    redirect: "manual",
    signal: AbortSignal.timeout(30_000),
  });
  if (answer.status === 404) return false;
  assert.equal(answer.status, 200, `${address} answered ${answer.status}`);
  const kind = (answer.headers.get("content-type") ?? "")
    .split(";")[0]
    .trim()
    .toLowerCase();
  assert.equal(kind, "application/json", `${address} is not served as JSON`);
  const text = await answer.text();
  let published;
  try {
    published = JSON.parse(text);
  } catch (error) {
    assert.fail(
      `${address} serves what is no JSON (${error.message}): ${text.slice(0, 200)}`,
    );
  }
  assert.deepEqual(
    published,
    document,
    `${address} serves another document than the file`,
  );
  return true;
};

// A stand-in for the site, on loopback, for what the check makes of each answer.
const answers = {
  "/same.json": [
    200,
    "application/json; charset=utf-8",
    JSON.stringify(file, null, 4),
  ],
  "/another.json": [
    200,
    "application/json",
    JSON.stringify({ ...file, redirect_uris: [] }),
  ],
  "/as-text.json": [200, "text/plain", JSON.stringify(file)],
  "/moved.json": [302, "text/html", "", { location: "/same.json" }],
  "/broken.json": [500, "application/json", JSON.stringify(file)],
  "/not-json.json": [200, "application/json", "<!doctype html>"],
};
const site = createServer((request, response) => {
  const [status, kind, body, headers] = answers[request.url] ?? [
    404,
    "text/html",
    "Not Found",
  ];
  response.writeHead(status, { "content-type": kind, ...headers }).end(body);
});
before(
  () => new Promise((listening) => site.listen(0, "127.0.0.1", listening)),
);
after(() => site.close());
const at = (path) => `http://127.0.0.1:${site.address().port}${path}`;

test("a site that serves the file as JSON, however it is spaced, serves the document", async () => {
  assert.equal(await served(at("/same.json"), file), true);
});

test("a site that serves another document, another type, a redirect, an error or no JSON fails", async () => {
  for (const [path, said] of [
    ["/another.json", /serves another document than the file/],
    ["/as-text.json", /is not served as JSON/],
    ["/moved.json", /answered 302/],
    ["/broken.json", /answered 500/],
    ["/not-json.json", /serves what is no JSON/],
  ]) {
    await assert.rejects(served(at(path), file), said, path);
  }
});

test("a site that answers 404 has not published the document, which fails nothing", async () => {
  assert.equal(await served(at("/absent.json"), file), false);
});

// A change to the file fails this on its own pull request once the document is
// published, since the site serves the file of main: the document is the command line's
// one identity, and every released command line and every issuer that lists it rest on
// what is served, so a change to it is a decision of its own and not an edit.
test("the site serves the command line's client document as the repository holds it", async (t) => {
  const address = file.client_id;
  if (!(await served(address, file))) {
    t.skip(
      `NOT PUBLISHED YET: ${address} answered 404, so nothing was compared (#377)`,
    );
    return;
  }
  t.diagnostic(`${address} serves the file`);
});
