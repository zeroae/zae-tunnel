// Exercise the deployed OAuth handler with local GitHub, DynamoDB and KMS stand-ins.
import assert from "node:assert/strict";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { createHandler } from "../github/oauth.mjs";

const digest = (s) => createHash("sha256").update(s).digest("base64url");
const client = "zae-tunnel-native";
const verifier = "a".repeat(43);
const back = "http://127.0.0.1:23456/callback";
const { privateKey, publicKey } = generateKeyPairSync("rsa", {
  modulusLength: 2048,
});
const claims = (token) =>
  JSON.parse(Buffer.from(token.split(".")[1], "base64url"));
const params = (values) => new URLSearchParams(values).toString();

export function fixture(
  origin = "https://broker.example",
  { issuer = origin, pageOrigins = [], pageRedirects = [] } = {},
) {
  const records = new Map();
  const env = {
    ADDRESSES: origin,
    PAGE_ORIGINS: JSON.stringify(pageOrigins),
    PAGE_REDIRECTS: JSON.stringify(pageRedirects),
    CLIENT_ID: client,
    ORGANIZATION: "acme",
    TEAMS: "missing staff",
    SIGNING_KEY: "key",
    SIGNED_OUT: "http://127.0.0.1:21894/signed-out",
  };
  const f = {
    state: "active",
    status: 200,
    user: { type: "User", id: 25, login: "alice" },
    time: Math.floor(Date.now() / 1000),
    origin,
    issuer,
  };
  const store = {
    put: (id, record) => records.set(id, record),
    get: (id) => records.get(id),
    remove: (id) => records.delete(id),
    consume(id, challenge, redirect, now) {
      const record = records.get(id);
      if (
        record?.challenge === challenge &&
        record.back === redirect &&
        record.expires > now
      ) {
        records.delete(id);
        return record;
      }
    },
  };
  f.handle = createHandler({
    env,
    store,
    now: () => f.time,
    appSecret: () => ({
      organization: "acme",
      client_id: "Iv1.demo",
      client_secret: "secret",
      callback: `${issuer}/github/callback`,
    }),
    sign: (msg) => sign("RSA-SHA256", msg, privateKey),
    publicKey: () => publicKey.export({ format: "jwk" }),
    async fetch(url, { headers, body, redirect }) {
      assert.equal(redirect, "error");
      if (url === "https://github.com/login/oauth/access_token") {
        assert.equal(body.get("code"), "temporary");
        assert.equal(body.get("client_id"), "Iv1.demo");
        assert.equal(body.get("client_secret"), "secret");
        assert.equal(body.get("redirect_uri"), `${issuer}/github/callback`);
        assert.equal(digest(body.get("code_verifier")), f.challenge);
        if (f.exchangeError)
          return Response.json({ error: "bad_verification_code" });
        return Response.json({
          access_token: "ghu_fixture",
          token_type: "bearer",
          expires_in: 28800,
          refresh_token: "ghr_fixture",
        });
      }
      assert.equal(headers.authorization, "Bearer ghu_fixture");
      if (url === "https://api.github.com/user") return Response.json(f.user);
      if (
        url ===
        "https://api.github.com/orgs/acme/teams/missing/memberships/alice"
      )
        return new Response(null, { status: 404 });
      assert.equal(
        url,
        "https://api.github.com/orgs/acme/teams/staff/memberships/alice",
      );
      return Response.json({ state: f.state }, { status: f.status });
    },
  });
  f.call = (path, values = {}, form = false, cookies = []) =>
    f.handle(
      {
        requestContext: { http: { method: form ? "POST" : "GET" } },
        rawPath: path,
        rawQueryString: form ? "" : params(values),
        body: form ? params(values) : "",
        headers: { "content-type": "application/x-www-form-urlencoded" },
        cookies,
      },
      issuer,
    );
  f.start = (overrides = {}) =>
    f.call("/oauth2/authorize", {
      state: `${Buffer.from(origin).toString("base64url")}.${"b".repeat(22)}`,
      resource: origin,
      scope: `${origin}/broker`,
      response_type: "code",
      code_challenge_method: "S256",
      code_challenge: digest(verifier),
      client_id: client,
      redirect_uri: back,
      ...overrides,
    });
  f.exchange = (code, more = {}) =>
    f.call(
      "/oauth2/token",
      {
        grant_type: "authorization_code",
        code,
        code_verifier: verifier,
        redirect_uri: back,
        client_id: client,
        ...more,
      },
      true,
    );
  f.refresh = (refresh_token) =>
    f.call(
      "/oauth2/token",
      { grant_type: "refresh_token", refresh_token, client_id: client },
      true,
    );
  return f;
}

/** A signed fixture token with selected claims changed, for browser validation tests. */
export function withClaims(token, changes) {
  const head = token.split(".")[0];
  const body = Buffer.from(
    JSON.stringify({ ...claims(token), ...changes }),
  ).toString("base64url");
  const unsigned = `${head}.${body}`;
  return `${unsigned}.${sign("RSA-SHA256", Buffer.from(unsigned), privateKey).toString("base64url")}`;
}

export { back, claims, client, params, publicKey, verifier };
