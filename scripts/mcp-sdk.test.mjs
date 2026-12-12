// An MCP client that is not zae-tunnel's, signing in at the production issuer with code
// it already has (spec #360, "Independent MCP interoperability" and decision 12; #379):
// the official TypeScript SDK, unmodified, through its own `auth()`, against the issuer
// on loopback with AWS's emulator and the stand-in for GitHub
// (crates/zae-tunnel-issuer/examples/on_loopback.rs). It is the proof's test of the SDK
// (`scripts/proof-352/mcp-sdk.mjs` on `prototype/github-rust-sign-in` at 59d1574) kept
// as a regression check of its own, apart from the shipping clients' use of the SDK. It
// needs no MCP endpoint or transport: the broker here serves its discovery document and
// nothing else.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { auth } from "@modelcontextprotocol/client";

const root = join(import.meta.dirname, "..");
const linux = process.platform === "linux";
const skip =
  !linux && "the issuer on loopback runs on AWS's emulator, on Linux alone";

/** Where the SDK is sent back to, as its client document lists it. */
const REDIRECT = "http://127.0.0.1:54321/callback";

/**
 * The issuer on loopback, the broker that names it, the stand-in for GitHub and the site
 * of client documents, as a program of their own: what it printed when it started, and
 * one command a line on its standard input, each answered with one line.
 */
async function world(t) {
  const program = spawn(
    "cargo",
    [
      "run",
      "--quiet",
      "--locked",
      ...["-p", "zae-tunnel-issuer", "--example", "on_loopback"],
    ],
    { cwd: root, stdio: ["pipe", "pipe", "inherit"] },
  );
  // A write to a program that ended fails as its next line does; not as an uncaught error.
  program.stdin.on("error", () => {});
  const lines = createInterface({ input: program.stdout })[
    Symbol.asyncIterator
  ]();
  t.after(() => {
    program.stdin.end();
    return new Promise((resolve) =>
      // A program killed by a signal has no exit code, and its exit has been heard.
      program.exitCode === null && program.signalCode === null
        ? program.on("exit", resolve)
        : resolve(),
    );
  });
  const first = await lines.next();
  assert.ok(!first.done, "the program printed nothing");
  const started = JSON.parse(first.value);
  const ask = async (command) => {
    program.stdin.write(`${command}\n`);
    const { done, value } = await lines.next();
    assert.ok(!done, `${command}: the program ended`);
    assert.ok(!value.startsWith("error"), `${command}: ${value}`);
    return value === "ok" ? undefined : JSON.parse(value);
  };
  return { ...started, ask };
}

/**
 * An SDK's client, with what a provider of the SDK keeps, and every request the SDK sent:
 * its method and address.
 */
function client(world, clientMetadataUrl) {
  const kept = { redirected: 0 };
  const sent = [];
  const provider = {
    redirectUrl: REDIRECT,
    clientMetadataUrl,
    clientMetadata: {
      redirect_uris: [REDIRECT],
      grant_types: ["authorization_code", "refresh_token"],
      response_types: ["code"],
      token_endpoint_auth_method: "none",
      scope: "tunnels",
    },
    state: () => {
      kept.state = crypto.randomUUID();
      return kept.state;
    },
    clientInformation: () => kept.client,
    saveClientInformation: (information) => {
      kept.client = information;
    },
    tokens: () => kept.tokens,
    saveTokens: (tokens) => {
      kept.tokens = tokens;
    },
    discoveryState: () => kept.discovery,
    saveDiscoveryState: (discovery) => {
      kept.discovery = discovery;
    },
    redirectToAuthorization: (url) => {
      kept.authorization = new URL(url);
      kept.redirected++;
    },
    saveCodeVerifier: (verifier) => {
      kept.verifier = verifier;
    },
    codeVerifier: () => kept.verifier,
  };
  const options = {
    serverUrl: world.broker,
    scope: "tunnels",
    fetchFn: (url, init) => {
      sent.push(`${init?.method ?? "GET"} ${url}`);
      return fetch(url, { ...init, signal: AbortSignal.timeout(20_000) });
    },
  };
  return { provider, options, kept, sent };
}

/**
 * What a person's browser does with the address the SDK sends it to, signed in to the
 * stand-in for GitHub: follows each redirect, and brings each site's cookie back to that
 * site alone. Where it was left: an address of the SDK's, or a page.
 */
async function browser(world, address) {
  const cookies = new Map([[new URL(world.github).origin, world.session]]);
  let url = new URL(address);
  for (let step = 0; step < 6; step++) {
    if (url.origin === new URL(REDIRECT).origin) return { at: url };
    const cookie = cookies.get(url.origin);
    const answer = await fetch(url, {
      redirect: "manual",
      headers: cookie ? { cookie } : {},
      signal: AbortSignal.timeout(20_000),
    });
    const set = answer.headers.get("set-cookie");
    if (set) cookies.set(url.origin, set.split(";")[0]);
    const location = answer.headers.get("location");
    if (answer.status !== 302 || !location)
      return { page: answer.status, text: await answer.text() };
    url = new URL(location, url);
  }
  assert.fail(`the browser was sent around too long: ${url}`);
}

/** A whole sign-in by the SDK, from the broker's host alone. */
async function signIn(world, sdk) {
  assert.equal(await auth(sdk.provider, sdk.options), "REDIRECT");
  const { at, page, text } = await browser(world, sdk.kept.authorization);
  assert.ok(at, `the browser was left at a page: ${page} ${text}`);
  assert.equal(at.origin + at.pathname, REDIRECT);
  assert.equal(at.searchParams.get("state"), sdk.kept.state);
  const answered = await auth(sdk.provider, {
    ...sdk.options,
    authorizationCode: at.searchParams.get("code"),
    iss: at.searchParams.get("iss") ?? undefined,
  });
  assert.equal(answered, "AUTHORIZED");
}

/** An access token's claims, read as the SDK never reads them. */
function claims(token) {
  return JSON.parse(Buffer.from(token.split(".")[1], "base64url"));
}

/** The claims a token for the broker, of Alice, to the SDK's client must hold. */
function forTheBroker(world, sdk) {
  const seen = claims(sdk.kept.tokens.access_token);
  assert.equal(seen.aud, world.broker, "aud");
  assert.equal(seen.iss, world.issuer, "iss");
  assert.equal(seen.sub, world.person, "sub");
  assert.equal(seen.client_id, sdk.provider.clientMetadataUrl, "client_id");
  return seen;
}

test("the SDK finds the issuer from the broker's document, signs in with its own listed client document, and renews, for the broker it asked for", {
  skip,
}, async (t) => {
  const it = await world(t);
  const sdk = client(it, it.client_document);
  await signIn(it, sdk);
  const first = forTheBroker(it, sdk);
  console.log("signed in:", first);
  const refresh = sdk.kept.tokens.refresh_token;

  assert.equal(await auth(sdk.provider, sdk.options), "AUTHORIZED");
  const renewed = forTheBroker(it, sdk);
  console.log("renewed:", renewed);
  assert.notEqual(renewed.jti, first.jti);
  assert.notEqual(sdk.kept.tokens.refresh_token, refresh);
  assert.equal(sdk.kept.redirected, 1, "a browser was opened once");
});

test("the issuer offers the SDK no registration endpoint, the SDK sends no registration request, and the broker is asked for its discovery document alone", {
  skip,
}, async (t) => {
  const it = await world(t);
  const sdk = client(it, it.client_document);
  await signIn(it, sdk);
  assert.equal(await auth(sdk.provider, sdk.options), "AUTHORIZED");
  console.log("the SDK sent:", sdk.sent);

  const metadata = await fetch(
    `${it.issuer}/.well-known/oauth-authorization-server`,
  ).then((answer) => answer.json());
  assert.equal(
    metadata.registration_endpoint,
    undefined,
    "a registration endpoint",
  );
  assert.equal(metadata.client_id_metadata_document_supported, true);
  // Each request the SDK sent is to read a discovery document, or to the token
  // endpoint: none registers, and none reaches an endpoint of the broker's.
  const reads = new Set([
    `GET ${it.broker}/.well-known/oauth-protected-resource`,
    `GET ${it.issuer}/.well-known/oauth-authorization-server`,
    `GET ${it.issuer}/.well-known/openid-configuration`,
  ]);
  const others = sdk.sent.filter(
    (request) =>
      !reads.has(request) && request !== `POST ${metadata.token_endpoint}`,
  );
  assert.deepEqual(others, [], "requests other than discovery and tokens");
  assert.equal(
    sdk.sent.filter((request) => request.startsWith("POST ")).length,
    2,
    "one code exchange and one renewal",
  );
  // What the SDK keeps as its client is its document's address, which no issuer gave it.
  assert.deepEqual(sdk.kept.client, {
    client_id: it.client_document,
    issuer: it.issuer,
  });

  const { broker } = await it.ask("asked");
  console.log("the broker was asked:", broker);
  assert.ok(broker.length > 0);
  for (const request of broker)
    assert.equal(request, "GET /.well-known/oauth-protected-resource");
});

/**
 * The OAuth error the SDK's `auth()` throws for a renewal it could not make, once it is
 * clear the SDK kept its sign-in and opened no browser.
 */
async function renewalRefused(sdk) {
  const { refresh_token } = sdk.kept.tokens;
  const redirected = sdk.kept.redirected;
  const error = await auth(sdk.provider, sdk.options).then(
    (answered) => assert.fail(`auth() answered ${answered}`),
    (error) => error,
  );
  assert.equal(
    sdk.kept.tokens.refresh_token,
    refresh_token,
    "the refresh token is kept",
  );
  assert.equal(sdk.kept.redirected, redirected, "a browser was opened");
  return error;
}

test("with GitHub not answering the SDK keeps its sign-in and renews once it answers, and after removal from the team it is refused with invalid_grant", {
  skip,
}, async (t) => {
  const it = await world(t);
  const sdk = client(it, it.client_document);
  await signIn(it, sdk);

  await it.ask("github down");
  const down = await renewalRefused(sdk);
  console.log(`GitHub not answering: ${down.code}: ${down.message}`);
  assert.equal(down.code, "temporarily_unavailable", String(down));

  await it.ask("github up");
  const refresh = sdk.kept.tokens.refresh_token;
  assert.equal(await auth(sdk.provider, sdk.options), "AUTHORIZED");
  assert.notEqual(sdk.kept.tokens.refresh_token, refresh);
  forTheBroker(it, sdk);

  await it.ask("off the team");
  const removed = await renewalRefused(sdk);
  console.log(`off the team: ${removed.code}: ${removed.message}`);
  assert.equal(removed.code, "invalid_grant", String(removed));
});

test("with its client document not listed the SDK gets no token, and the issuer does not fetch the document", {
  skip,
}, async (t) => {
  const it = await world(t);
  assert.ok(it.unlisted_document, "a document the issuer does not list");
  const sdk = client(it, it.unlisted_document);
  assert.equal(await auth(sdk.provider, sdk.options), "REDIRECT");
  const left = await browser(it, sdk.kept.authorization);
  console.log("the browser was left at:", left);
  // Refused at the issuer with no redirect, so no code comes back to the SDK.
  assert.equal(left.at, undefined, "the browser came back to the SDK");
  assert.equal(left.page, 400);
  assert.match(left.text, /invalid_client/);
  assert.equal(sdk.kept.tokens, undefined, "the SDK has a token");
  const { documents } = await it.ask("asked");
  console.log("the site of documents was asked:", documents);
  assert.ok(!documents.includes(new URL(it.unlisted_document).pathname));
});

test("the SDK is the official package at the version the private root pins exactly, unpatched, and no shipped package gives it to this test", () => {
  const manifest = (folder) =>
    JSON.parse(readFileSync(join(root, folder, "package.json"), "utf8"));
  const pinned = manifest(".").devDependencies["@modelcontextprotocol/client"];
  assert.match(pinned ?? "", /^\d+\.\d+\.\d+$/, "an exact version");
  assert.equal(manifest(".").private, true, "the root is never published");
  // Where this test's import is found: the root's own dependency, at that version, with
  // no patch of pnpm's, whose folder would carry its hash.
  const found = fileURLToPath(
    import.meta.resolve("@modelcontextprotocol/client"),
  );
  console.log("the SDK is", found);
  assert.ok(
    found.startsWith(
      join(root, `node_modules/.pnpm/@modelcontextprotocol+client@${pinned}/`),
    ),
    found,
  );
  const installed = manifest("node_modules/@modelcontextprotocol/client");
  assert.equal(installed.version, pinned);
  for (const file of ["package.json", "pnpm-workspace.yaml"])
    assert.doesNotMatch(
      readFileSync(join(root, file), "utf8"),
      /patchedDependencies/,
      file,
    );
});
