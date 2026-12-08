import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createPublicKey, verify } from "node:crypto";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { promisify } from "node:util";
import { ACCESS_LIFE, HANDOFF_LIFE } from "../github/oauth.mjs";

import {
  back,
  claims,
  client,
  fixture,
  params,
  publicKey,
  verifier,
} from "./github-fixture.mjs";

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
          github_app: true,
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

test("page handoffs and logout require an exact registered return, and page grants belong to one Origin", async () => {
  const page = "https://app.example";
  const other = "https://other.example";
  const callback = `${page}/return?x=a%20b`;
  const f = fixture("https://broker.example", {
    pageOrigins: [page, other],
    pageRedirects: [callback, `${other}/`],
  });
  const state = `${Buffer.from(f.origin).toString("base64url")}.page.${"a".repeat(22)}`;
  for (const redirect_uri of [
    `${callback}/`,
    callback.replace("%20", "+"),
    `${page}/elsewhere`,
    back,
  ]) {
    assert.equal((await f.start({ state, redirect_uri })).statusCode, 400);
    assert.equal(
      (await f.call("/logout", { client_id: client, logout_uri: redirect_uri }))
        .statusCode,
      400,
    );
  }
  assert.equal((await f.start({ redirect_uri: callback })).statusCode, 400);
  const start = await f.start({ state, redirect_uri: callback });
  const gh = new URL(start.headers.location);
  f.challenge = gh.searchParams.get("code_challenge");
  const result = await f.call(
    "/github/callback",
    { state: gh.searchParams.get("state"), code: "temporary" },
    false,
    [start.cookies[0].split(";")[0]],
  );
  assert.ok(result.headers.location.startsWith(`${callback}&`));
  const answer = new URL(result.headers.location);
  assert.equal(answer.searchParams.get("iss"), f.issuer);
  const form = {
    grant_type: "authorization_code",
    code: answer.searchParams.get("code"),
    code_verifier: verifier,
    redirect_uri: callback,
    client_id: client,
  };
  const post = (rawPath, fields, origin) =>
    f.handle(
      {
        rawPath,
        requestContext: { http: { method: "POST" } },
        headers: {
          "content-type": "application/x-www-form-urlencoded",
          ...(origin && { origin }),
        },
        body: params(fields),
      },
      f.issuer,
    );
  assert.equal((await post("/oauth2/token", form, other)).statusCode, 400);
  const granted = await post("/oauth2/token", form, page);
  assert.equal(granted.statusCode, 200);
  assert.equal(granted.headers["access-control-allow-origin"], page);
  const { refresh_token } = JSON.parse(granted.body);
  const renew = {
    client_id: client,
    grant_type: "refresh_token",
    refresh_token,
  };
  for (const origin of [undefined, other]) {
    assert.equal((await post("/oauth2/token", renew, origin)).statusCode, 400);
    assert.equal(
      (
        await post(
          "/oauth2/revoke",
          { client_id: client, token: refresh_token },
          origin,
        )
      ).statusCode,
      400,
    );
  }
  assert.equal((await post("/oauth2/token", renew, page)).statusCode, 200);
  assert.equal((await post("/oauth2/token", form, page)).statusCode, 400);
  f.user.id++;
  assert.equal((await post("/oauth2/token", renew, page)).statusCode, 400);
});

test("issuer CORS permits only registered origins and methods on discovery, keys and forms", async () => {
  const origin = "https://app.example";
  const f = fixture("https://broker.example", { pageOrigins: [origin] });
  const call = (rawPath, method, headers) =>
    f.handle(
      { rawPath, requestContext: { http: { method } }, headers },
      f.issuer,
    );
  for (const [path, allowed] of [
    ["/.well-known/jwks.json", "GET"],
    ["/.well-known/openid-configuration", "GET"],
    ["/oauth2/token", "POST"],
    ["/oauth2/revoke", "POST"],
  ]) {
    const headers = {
      origin,
      "access-control-request-method": allowed,
      "access-control-request-headers": "content-type",
    };
    const preflight = await call(path, "OPTIONS", headers);
    assert.equal(preflight.statusCode, 204);
    assert.equal(preflight.headers["access-control-allow-origin"], origin);
    assert.equal(
      preflight.headers["access-control-allow-credentials"],
      undefined,
    );
    assert.equal(
      (
        await call(path, "OPTIONS", {
          ...headers,
          "access-control-request-method": "DELETE",
        })
      ).statusCode,
      403,
    );
    assert.equal(
      (
        await call(path, "OPTIONS", {
          ...headers,
          "access-control-request-headers": "authorization",
        })
      ).statusCode,
      403,
    );
    for (const denied of ["null", `${origin}.somewhere.example`]) {
      const response = await call(path, allowed, { origin: denied });
      assert.equal(response.statusCode, 403);
      assert.equal(response.headers["access-control-allow-origin"], undefined);
    }
  }
  assert.equal(
    (await call("/oauth2/authorize", "GET", { origin })).headers[
      "access-control-allow-origin"
    ],
    undefined,
  );
});
