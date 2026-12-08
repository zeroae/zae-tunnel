import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import {
  createHash,
  createPublicKey,
  generateKeyPairSync,
  sign,
  verify,
} from "node:crypto";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { promisify } from "node:util";
import { ACCESS_LIFE, createHandler, HANDOFF_LIFE } from "../github/oauth.mjs";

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

function fixture(origin = "https://broker.example") {
  const issuer = origin;
  const records = new Map();
  const env = {
    ADDRESSES: origin,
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

async function begin(f) {
  const start = await f.start();
  assert.equal(start.statusCode, 302);
  const gh = new URL(start.headers.location);
  assert.equal(
    gh.origin + gh.pathname,
    "https://github.com/login/oauth/authorize",
  );
  f.challenge = gh.searchParams.get("code_challenge");
  return {
    params: { state: gh.searchParams.get("state"), code: "temporary" },
    cookie: start.cookies[0].split(";")[0],
  };
}
async function handoff(f) {
  const attempt = await begin(f);
  const result = await f.call("/github/callback", attempt.params, false, [
    attempt.cookie,
  ]);
  assert.equal(result.statusCode, 302);
  assert.doesNotMatch(JSON.stringify(result), /ghu_|ghr_|temporary/);
  return new URL(result.headers.location).searchParams.get("code");
}

test("only the selected broker receives its native client's one-use PKCE handoff", async () => {
  const f = fixture();
  for (const invalid of [
    { resource: "https://other.example" },
    {
      state:
        Buffer.from("https://other.example").toString("base64url") +
        "." +
        "a".repeat(22),
    },
    { redirect_uri: "https://other.example/callback" },
    { redirect_uri: "http://127.0.0.1:123/callback?to=other" },
    { code_challenge_method: "plain" },
  ])
    assert.equal((await f.start(invalid)).statusCode, 400);
  const attempt = await begin(f);
  assert.equal(
    (await f.call("/github/callback", attempt.params)).statusCode,
    400,
  );
  assert.equal(
    (
      await f.call(
        "/github/callback",
        { ...attempt.params, state: "forged" },
        false,
        [attempt.cookie],
      )
    ).statusCode,
    400,
  );
  const code = await handoff(f);
  assert.equal(
    (await f.exchange(code, { code_verifier: "x".repeat(43) })).statusCode,
    400,
  );
  assert.equal(
    (await f.exchange(code, { redirect_uri: `${back}/other` })).statusCode,
    400,
  );
  assert.equal((await f.exchange(code)).statusCode, 200);
  assert.equal((await f.exchange(code)).statusCode, 400);
  const expired = await handoff(f);
  f.time += HANDOFF_LIFE;
  assert.equal((await f.exchange(expired)).statusCode, 400);
});

test("a code GitHub refuses for this App gives the native callback only a refusal", async () => {
  const f = fixture();
  f.exchangeError = true;
  const attempt = await begin(f);
  const reply = await f.call("/github/callback", attempt.params, false, [
    attempt.cookie,
  ]);
  const returned = new URL(reply.headers.location);
  assert.equal(returned.searchParams.get("error"), "access_denied");
  assert.equal(returned.searchParams.get("code"), null);
});

test("signed broker tokens identify the verified GitHub account, and renewal rechecks membership", async () => {
  const f = fixture();
  const { access_token, refresh_token } = JSON.parse(
    (await f.exchange(await handoff(f))).body,
  );
  const [header, payload, sig] = access_token.split(".");
  const jwks = JSON.parse((await f.call("/.well-known/jwks.json")).body);
  const key = createPublicKey({ key: jwks.keys[0], format: "jwk" });
  assert.ok(
    verify(
      "RSA-SHA256",
      Buffer.from(`${header}.${payload}`),
      key,
      Buffer.from(sig, "base64url"),
    ),
  );
  assert.deepEqual(claims(access_token), {
    sub: "github:25",
    username: "alice",
    aud: f.origin,
    iss: f.issuer,
    scope: `${f.origin}/broker`,
    client_id: client,
    token_use: "access",
    iat: f.time,
    exp: f.time + ACCESS_LIFE,
  });
  assert.doesNotMatch(payload + refresh_token, /gh[ur]_/);
  assert.equal((await f.refresh("ghu_other_apps_token")).statusCode, 400);
  for (const state of ["pending", "inactive", null]) {
    f.state = state;
    assert.equal((await f.refresh(refresh_token)).statusCode, 400);
  }
  f.state = "active";
  for (const status of [401, 403, 404]) {
    f.status = status;
    assert.equal((await f.refresh(refresh_token)).statusCode, 400);
  }
  for (const status of [429, 500]) {
    f.status = status;
    assert.equal((await f.refresh(refresh_token)).statusCode, 503);
  }
  f.status = 200;
  assert.equal((await f.refresh(refresh_token)).statusCode, 200);
  await f.call(
    "/oauth2/revoke",
    { client_id: client, token: refresh_token },
    true,
  );
  assert.equal((await f.refresh(refresh_token)).statusCode, 400);
});

test("the CLI signs in, names its user, lists tunnels, and loses access after removal", {
  skip: !process.env.ZAE_GITHUB_TEST_CLI,
  timeout: 30000,
}, async (t) => {
  const server = createServer();
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => server.close());
  const origin = `http://127.0.0.1:${server.address().port}`;
  const f = fixture(origin);
  let listed;
  server.on("request", async (req, res) => {
    const url = new URL(req.url, origin);
    if (url.pathname === "/.well-known/zae-tunnel") {
      res.end(
        JSON.stringify({
          client_id: client,
          scope: `${origin}/broker`,
          addresses: [origin],
          authorization_server: {
            issuer: origin,
            authorization_endpoint: `${origin}/oauth2/authorize`,
            token_endpoint: `${origin}/oauth2/token`,
            revocation_endpoint: `${origin}/oauth2/revoke`,
            jwks_uri: `${origin}/.well-known/jwks.json`,
            response_types_supported: ["code"],
            token_endpoint_auth_methods_supported: ["none"],
            code_challenge_methods_supported: ["S256"],
          },
        }),
      );
      return;
    }
    if (url.pathname === "/tunnels") {
      const token = req.headers.authorization.slice(7);
      const [header, payload, sig] = token.split(".");
      assert.ok(
        verify(
          "RSA-SHA256",
          Buffer.from(`${header}.${payload}`),
          publicKey,
          Buffer.from(sig, "base64url"),
        ),
      );
      listed = claims(token);
      res.end(JSON.stringify({ tunnels: [] }));
      return;
    }
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const result = await f.handle(
      {
        requestContext: { http: { method: req.method } },
        rawPath: url.pathname,
        rawQueryString: url.search.slice(1),
        body: Buffer.concat(chunks).toString(),
        headers: req.headers,
        cookies: req.headers.cookie ? [req.headers.cookie] : [],
      },
      origin,
    );
    res.writeHead(result.statusCode, {
      ...result.headers,
      ...(result.cookies ? { "set-cookie": result.cookies } : {}),
    });
    res.end(result.body);
  });
  const folder = await mkdtemp(join(tmpdir(), "zae-github-cli-"));
  t.after(() => rm(folder, { recursive: true, force: true }));
  const run = (...args) =>
    promisify(execFile)(process.env.ZAE_GITHUB_TEST_CLI, args, {
      env: {
        ...process.env,
        ZAE_TUNNEL_CONFIG_DIR: folder,
        ZAE_TUNNEL_BROWSER: "true",
      },
      timeout: 10000,
    });
  const login = run("auth", "login", origin);
  const opened = await once(login.child.stderr, "data");
  const address = opened[0].toString().match(/http:\/\/[^\s]+/)[0];
  const first = await fetch(address, { redirect: "manual" });
  const gh = new URL(first.headers.get("location"));
  f.challenge = gh.searchParams.get("code_challenge");
  const callback = await fetch(
    origin +
      "/github/callback?" +
      params({ state: gh.searchParams.get("state"), code: "temporary" }),
    {
      redirect: "manual",
      headers: { cookie: first.headers.get("set-cookie").split(";")[0] },
    },
  );
  await fetch(callback.headers.get("location"));
  await login;
  assert.match(
    (await run("auth", "whoami", "--json")).stdout,
    /"person": "alice"/,
  );
  await run("list", "--json");
  assert.equal(listed.sub, "github:25");
  assert.equal(listed.aud, origin);
  f.status = 404;
  await assert.rejects(run("list", "--json"));
});
