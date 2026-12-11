// Called by the optional SDK trial in the issuer's command-line test.
// GitHub, KMS and DynamoDB are fixtures. OAuth requests go to the Rust issuer.
import assert from "node:assert/strict";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { auth } from "@modelcontextprotocol/client";

// The mode is one step of the trial; the state file carries the SDK's provider state
// from one step to the next, while the Rust test changes the stand-in for GitHub.
const [broker, issuer, github, mode = "sign-in", stateFile] =
  process.argv.slice(2);
const allowedOrigins = [issuer, new URL(github).origin];
assert.ok(
  [broker, ...allowedOrigins].every(
    (url) => new URL(url).hostname === "127.0.0.1",
  ),
);

const redirectUrl = "http://127.0.0.1:54321/callback";
const clientMetadataUrl = "https://clients.example.test/documents/cli.json";
const saved =
  stateFile && existsSync(stateFile)
    ? JSON.parse(readFileSync(stateFile, "utf8"))
    : {};
const keep = () =>
  stateFile && writeFileSync(stateFile, JSON.stringify(saved), { mode: 0o600 });
const provider = {
  redirectUrl,
  clientMetadataUrl,
  clientMetadata: {
    redirect_uris: [redirectUrl],
    grant_types: ["authorization_code", "refresh_token"],
    response_types: ["code"],
    token_endpoint_auth_method: "none",
    scope: "tunnels",
  },
  state: () => (saved.state = crypto.randomUUID()),
  clientInformation: () => saved.client,
  saveClientInformation: (client) => {
    saved.client = client;
  },
  tokens: () => saved.tokens,
  saveTokens: (tokens) => {
    saved.tokens = tokens;
  },
  discoveryState: () => saved.discovery,
  saveDiscoveryState: (discovery) => {
    saved.discovery = discovery;
  },
  redirectToAuthorization: (url) => {
    saved.authorizationUrl = String(url);
    saved.redirected = (saved.redirected ?? 0) + 1;
  },
  saveCodeVerifier: (verifier) => {
    saved.verifier = verifier;
  },
  codeVerifier: () => saved.verifier,
};

const signal = AbortSignal.timeout(20_000);
const options = {
  serverUrl: broker,
  scope: "tunnels",
  fetchFn: (url, init) => fetch(url, { ...init, signal }),
};
function checkToken() {
  const payload = saved.tokens.access_token.split(".")[1];
  const claims = JSON.parse(Buffer.from(payload, "base64url"));
  assert.equal(claims.iss, issuer);
  assert.equal(claims.aud, broker);
  assert.equal(claims.sub, "github:1001");
  assert.equal(claims.client_id, clientMetadataUrl);
}

// The OAuth error that `auth()` throws for a renewal, and what was kept.
async function renewalRefused() {
  const refresh = saved.tokens.refresh_token;
  const redirected = saved.redirected ?? 0;
  const error = await auth(provider, options).then(
    (result) => assert.fail(`auth() answered ${result}`),
    (error) => error,
  );
  assert.equal(
    saved.tokens.refresh_token,
    refresh,
    "the refresh token is kept",
  );
  assert.equal(saved.redirected ?? 0, redirected, "no browser is opened");
  return error;
}

if (mode === "sign-in") {
  assert.equal(await auth(provider, options), "REDIRECT");

  // Follow the simulated person's redirects and return the issuer's own cookie.
  let url = new URL(saved.authorizationUrl);
  let cookie;
  for (
    let step = 0;
    step < 5 && url.origin !== new URL(redirectUrl).origin;
    step++
  ) {
    assert.ok(allowedOrigins.includes(url.origin));
    const response = await fetch(url, {
      redirect: "manual",
      signal,
      headers: url.origin === issuer && cookie ? { cookie } : {},
    });
    assert.equal(response.status, 302);
    if (url.origin === issuer && response.headers.has("set-cookie")) {
      cookie = response.headers.get("set-cookie").split(";")[0];
    }
    url = new URL(response.headers.get("location"));
  }
  assert.equal(url.origin + url.pathname, redirectUrl);
  assert.equal(url.searchParams.get("state"), saved.state);
  assert.equal(
    await auth(provider, {
      ...options,
      authorizationCode: url.searchParams.get("code"),
      iss: url.searchParams.get("iss") ?? undefined,
    }),
    "AUTHORIZED",
  );
  checkToken();
  const firstRefreshToken = saved.tokens.refresh_token;
  assert.equal(await auth(provider, options), "AUTHORIZED");
  checkToken();
  assert.notEqual(saved.tokens.refresh_token, firstRefreshToken);
  console.log(
    "MCP SDK exchanged a PKCE code and renewed with the same issuer, audience, subject and client.",
  );
} else if (mode === "github-down") {
  const error = await renewalRefused();
  assert.equal(error.code, "temporarily_unavailable", String(error));
  console.log(
    `MCP SDK with GitHub down: ${error.code}, sign-in kept, no browser.`,
  );
} else if (mode === "renew") {
  // Within the issuer's retry window of 30 seconds after the last renewal, the issuer
  // answers with the tokens it gave then; past it, with new ones. Either is a renewal.
  const refresh = saved.tokens.refresh_token;
  assert.equal(await auth(provider, options), "AUTHORIZED");
  checkToken();
  const how =
    saved.tokens.refresh_token === refresh
      ? "the same tokens, within the issuer's retry window"
      : "a new refresh token";
  console.log(`MCP SDK renewed once GitHub answered again: ${how}.`);
} else if (mode === "removed") {
  const error = await renewalRefused();
  assert.equal(error.code, "invalid_grant", String(error));
  console.log(
    `MCP SDK after removal from the team: ${error.code}: ${error.message}`,
  );
} else {
  assert.fail(`no mode ${mode}`);
}
keep();
