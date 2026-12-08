import assert from "node:assert/strict";
import { test } from "node:test";
import { PageSignIn } from "../dist/sign-in.js";

for (const [metadata, message] of [
  [{ authentication: "aws_iam" }, /AWS IAM brokers require the native CLI/],
  [{ authentication: "other" }, /unknown broker authentication method/],
  [
    { github_app: true, entra: {} },
    /conflicting broker authentication methods/,
  ],
  [{ oidc: {}, github_app: true }, /conflicting broker authentication methods/],
  [
    { entra: {}, authentication: "aws_iam" },
    /conflicting broker authentication methods/,
  ],
]) {
  test(`PageSignIn stops at discovery for ${JSON.stringify(metadata)}`, async (t) => {
    const fetch = t.mock.method(globalThis, "fetch", async (url, options) => {
      assert.equal(
        String(url),
        "https://broker.example/.well-known/zae-tunnel",
      );
      assert.equal(options.redirect, "error");
      assert.equal(options.credentials, "omit");
      return Response.json(metadata);
    });
    const signIn = new PageSignIn("https://broker.example", {
      redirect: "https://app.example/callback",
      storage: { getItem: () => null },
    });
    await assert.rejects(signIn.signIn(), message);
    assert.equal(fetch.mock.callCount(), 1);
  });
}

test("a provider change at the same broker cannot take a verifier or a refresh token", async (t) => {
  const broker = "https://broker.example";
  const issuer = "https://issuer.example";
  const callback = "https://app.example/callback";
  let github = false;
  const grants = [];
  const metadata = {
    issuer,
    authorization_endpoint: `${issuer}/oauth2/authorize`,
    token_endpoint: `${issuer}/oauth2/token`,
    revocation_endpoint: `${issuer}/oauth2/revoke`,
    logout_endpoint: `${issuer}/logout`,
    jwks_uri: `${issuer}/.well-known/jwks.json`,
    response_types_supported: ["code"],
    token_endpoint_auth_methods_supported: ["none"],
    code_challenge_methods_supported: ["S256"],
  };
  t.mock.method(globalThis, "fetch", async (url, options) => {
    if (String(url) === `${broker}/.well-known/zae-tunnel`) {
      return Response.json({
        client_id: "public",
        scope: `${broker}/broker`,
        authorization_server: metadata,
        ...(github && { github_app: true }),
      });
    }
    assert.equal(String(url), metadata.token_endpoint);
    assert.equal(github, false);
    grants.push(options.body.get("grant_type"));
    return Response.json({
      access_token: "legacy-access",
      refresh_token: "legacy-refresh",
      token_type: "Bearer",
      expires_in: 3600,
    });
  });

  let navigation;
  const storage = new Map();
  const tab = () =>
    new PageSignIn(broker, {
      redirect: callback,
      storage: {
        getItem: (key) => storage.get(key) ?? null,
        setItem: (key, value) => storage.set(key, value),
        removeItem: (key) => storage.delete(key),
      },
    });
  const location = {
    origin: new URL(callback).origin,
    href: callback,
    assign: (url) => {
      navigation = new URL(url);
    },
  };
  globalThis.location = location;
  globalThis.history = {
    replaceState: (_state, _title, url) => {
      location.href = url;
    },
  };
  t.after(() => {
    delete globalThis.location;
    delete globalThis.history;
  });

  async function begin() {
    await tab().signIn();
    const reply = new URL(callback);
    reply.searchParams.set("state", navigation.searchParams.get("state"));
    reply.searchParams.set("code", "one-use-code");
    if (github) reply.searchParams.set("iss", issuer);
    location.href = reply.href;
  }

  for (const fromGitHub of [false, true]) {
    github = fromGitHub;
    await begin();
    github = !github;
    await assert.rejects(tab().complete(), /another authorization server/);
  }
  assert.deepEqual(grants, []);
  github = false;
  await begin();
  assert.equal(await tab().complete(), true);
  github = true;
  await assert.rejects(tab().accessToken(), /sign-in has changed/);
  assert.deepEqual(grants, ["authorization_code"]);
  github = false;
  assert.equal(await tab().accessToken(), "legacy-access");
  github = true;
  await assert.rejects(tab().signOut(), /sign-in is another one/);
  assert.equal(storage.size, 0);
  assert.deepEqual(grants, ["authorization_code", "refresh_token"]);
});
