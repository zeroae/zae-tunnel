// Play the public browser API against the deployed GitHub issuer handler. Only the
// upstream GitHub navigation is translated to a local server. AWS clients and the
// upstream GitHub token/membership requests use the native fixture's stand-ins.
import assert from "node:assert/strict";
import { verify } from "node:crypto";
import { createServer } from "node:http";
import { after, test } from "node:test";
import {
  claims,
  client,
  fixture,
  publicKey,
  withClaims,
} from "../../zae-tunnel-cdk/test/github-fixture.mjs";
import { closeBrowser, openPage, servePage } from "./browser.mjs";

after(closeBrowser);

async function listen(t, host) {
  const server = createServer();
  await new Promise((resolve) => server.listen(0, host, resolve));
  t.after(() => {
    server.closeAllConnections();
    return new Promise((resolve) => server.close(resolve));
  });
  return { server, origin: `http://${host}:${server.address().port}` };
}

async function setup(t) {
  const pageOrigin = await servePage(
    t,
    "localhost",
    process.env.ZAE_TEST_BROWSER_DIST,
  );
  const broker = await listen(t, "127.0.0.2");
  const issuer = await listen(t, "127.0.0.1");
  const github = await listen(t, "127.0.0.3");
  const back = `${pageOrigin}/`;
  const f = fixture(broker.origin, {
    issuer: issuer.origin,
    pageOrigins: [pageOrigin],
    pageRedirects: [back],
  });
  const seen = {
    grants: [],
    revoked: [],
    owners: [],
    github: 0,
    unexpected: 0,
  };
  const state = {
    metadata: {},
    server: {},
    redirectPath: undefined,
    changeToken: undefined,
  };
  const cors = {
    "access-control-allow-origin": pageOrigin,
    "access-control-allow-headers": "authorization, content-type",
  };
  broker.server.on("request", (req, res) => {
    if (req.method === "OPTIONS") {
      res.writeHead(204, cors);
      return res.end();
    }
    if (req.url === "/.well-known/zae-tunnel") {
      res.writeHead(200, cors);
      return res.end(
        JSON.stringify({
          github_app: true,
          client_id: client,
          addresses: [broker.origin],
          scope: `${broker.origin}/broker`,
          authorization_server: {
            issuer: issuer.origin,
            jwks_uri: `${issuer.origin}/.well-known/jwks.json`,
            authorization_endpoint: `${issuer.origin}/oauth2/authorize`,
            token_endpoint: `${issuer.origin}/oauth2/token`,
            revocation_endpoint: `${issuer.origin}/oauth2/revoke`,
            logout_endpoint: `${issuer.origin}/logout`,
            response_types_supported: ["code"],
            token_endpoint_auth_methods_supported: ["none"],
            code_challenge_methods_supported: ["S256"],
            ...state.server,
          },
          ...state.metadata,
        }),
      );
    }
    if (req.url === "/tunnels") {
      const token = (req.headers.authorization ?? "").slice(7);
      const [head, payload, sig] = token.split(".");
      const c = claims(token);
      assert.ok(
        verify(
          "RSA-SHA256",
          Buffer.from(`${head}.${payload}`),
          publicKey,
          Buffer.from(sig, "base64url"),
        ),
      );
      assert.equal(c.iss, issuer.origin);
      assert.equal(c.aud, broker.origin);
      assert.equal(c.scope, `${broker.origin}/broker`);
      assert.equal(c.token_use, "access");
      assert.equal(c.client_id, client);
      assert.ok(c.exp > f.time);
      seen.owners.push(c.sub);
      res.writeHead(200, cors);
      return res.end(JSON.stringify({ tunnels: [] }));
    }
    seen.unexpected++;
    res.writeHead(404, cors);
    res.end();
  });
  github.server.on("request", (req, res) => {
    const url = new URL(req.url, github.origin);
    assert.equal(url.pathname, "/login/oauth/authorize");
    assert.equal(url.searchParams.get("client_id"), "Iv1.demo");
    assert.equal(url.searchParams.get("code_challenge_method"), "S256");
    f.challenge = url.searchParams.get("code_challenge");
    const callback = new URL(url.searchParams.get("redirect_uri"));
    assert.equal(callback.href, `${issuer.origin}/github/callback`);
    callback.search = new URLSearchParams({
      state: url.searchParams.get("state"),
      code: "temporary",
    });
    assert.equal(req.headers.cookie, undefined);
    seen.github++;
    res.writeHead(302, { location: callback.href });
    res.end();
  });
  issuer.server.on("request", async (req, res) => {
    const url = new URL(req.url, issuer.origin);
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = Buffer.concat(chunks).toString();
    if (req.method === "POST") {
      assert.equal(req.headers.cookie, undefined);
      const form = new URLSearchParams(body);
      if (url.pathname === "/oauth2/token")
        seen.grants.push(form.get("grant_type"));
      else if (url.pathname === "/oauth2/revoke")
        seen.revoked.push(form.get("token"));
      else seen.unexpected++;
      if (state.redirectPath === url.pathname) {
        res.writeHead(307, {
          ...cors,
          location: `${broker.origin}/unexpected`,
        });
        return res.end();
      }
    }
    const result = await f.handle(
      {
        rawPath: url.pathname,
        rawQueryString: url.search.slice(1),
        body,
        requestContext: { http: { method: req.method } },
        headers: req.headers,
        cookies: req.headers.cookie?.split("; ") ?? [],
      },
      issuer.origin,
    );
    if (result.headers.location?.startsWith("https://github.com/")) {
      const upstream = new URL(result.headers.location);
      assert.equal(upstream.pathname, "/login/oauth/authorize");
      result.headers.location =
        github.origin + upstream.pathname + upstream.search;
    }
    if (
      url.pathname === "/oauth2/token" &&
      result.statusCode === 200 &&
      state.changeToken
    ) {
      const tokens = JSON.parse(result.body);
      tokens.access_token = state.changeToken(tokens.access_token);
      result.body = JSON.stringify(tokens);
    }
    res.writeHead(result.statusCode, {
      ...result.headers,
      ...(result.cookies && { "set-cookie": result.cookies }),
    });
    res.end(result.body);
  });
  const page = await openPage(t, pageOrigin);
  const load = () =>
    page.evaluate(async (address) => {
      const { PageSignIn, Client } = await import("@zeroae/zae-tunnel");
      globalThis.auth = new PageSignIn(address);
      globalThis.client = new Client(address, auth.accessToken);
    }, broker.origin);
  const begin = async () => {
    await page.goto(back);
    await load();
    await Promise.all([
      page.waitForURL(
        (u) => u.origin === pageOrigin && u.searchParams.has("code"),
      ),
      page.evaluate(() => auth.signIn()),
    ]);
    await load();
  };
  return {
    page,
    f,
    state,
    seen,
    begin,
    load,
    back,
    issuer: issuer.origin,
    broker: broker.origin,
  };
}

test("GitHub PageSignIn navigates, calls the broker, renews after reload, and revokes after team removal", async (t) => {
  const { page, f, seen, begin, load, back, issuer } = await setup(t);
  await begin();
  assert.equal(new URL(page.url()).searchParams.get("iss"), issuer);
  assert.equal(await page.evaluate(() => auth.complete()), true);
  assert.equal(page.url(), back);
  assert.deepEqual(await page.evaluate(() => client.tunnels()), []);
  assert.doesNotMatch(
    await page.evaluate(() => JSON.stringify(sessionStorage)),
    /ghu_|ghr_|temporary/,
  );
  await page.reload();
  await load();
  assert.equal(await page.evaluate(() => auth.complete()), true);
  assert.deepEqual(await page.evaluate(() => client.tunnels()), []);
  assert.deepEqual(seen.grants, ["authorization_code", "refresh_token"]);
  assert.deepEqual(seen.owners, ["github:25", "github:25"]);
  await page.clock.install();
  f.time += 125;
  await page.clock.fastForward(125_000);
  f.status = 404;
  await assert.rejects(
    page.evaluate(() => client.tunnels()),
    /invalid_grant/,
  );
  assert.equal(seen.owners.length, 2);
  const returned = page.waitForNavigation();
  await page.evaluate(() => auth.signOut());
  await returned;
  assert.equal(page.url(), back);
  await load();
  assert.equal(await page.evaluate(() => auth.complete()), false);
  assert.equal(seen.revoked.length, 1);
  f.status = 200;
  const response = await fetch(`${issuer}/oauth2/token`, {
    method: "POST",
    headers: { origin: new URL(back).origin },
    body: new URLSearchParams({
      client_id: client,
      grant_type: "refresh_token",
      refresh_token: seen.revoked[0],
    }),
  });
  assert.equal(response.status, 400);
  assert.equal(seen.github, 1);
});

test("GitHub page handoffs reject a changed callback, issuer, client, or provider before exchange", async (t) => {
  const { page, state, seen, begin, load, back } = await setup(t);
  for (const change of [
    "state",
    "iss",
    "missing-iss",
    "redirect",
    "client",
    "endpoint",
    "provider",
  ]) {
    await begin();
    const url = new URL(page.url());
    if (change === "missing-iss") url.searchParams.delete("iss");
    if (change === "state" || change === "iss")
      url.searchParams.set(change, "other");
    if (change === "redirect") url.pathname = "/different";
    if (change === "client") state.metadata.client_id = "other";
    if (change === "endpoint")
      state.server.token_endpoint = new URL(
        "/other",
        url.searchParams.get("iss"),
      ).href;
    if (change === "provider") state.metadata.github_app = undefined;
    await page.goto(url.href);
    await load();
    await assert.rejects(page.evaluate(() => auth.complete()));
    assert.equal(seen.grants.length, 0, change);
    state.metadata = {};
    state.server = {};
    await page.goto(back);
  }
});

test("GitHub page secrets stay at their pinned endpoints across redirects and metadata changes", async (t) => {
  const { page, state, seen, begin, load, issuer } = await setup(t);
  await begin();
  state.redirectPath = "/oauth2/token";
  await assert.rejects(page.evaluate(() => auth.complete()));
  state.redirectPath = undefined;
  await begin();
  state.changeToken = (token) =>
    `${token.slice(0, token.lastIndexOf(".") + 1)}AAAA`;
  await assert.rejects(page.evaluate(() => auth.complete()));
  assert.equal(await page.evaluate(() => auth.signedIn), false);
  state.changeToken = undefined;
  await begin();
  assert.equal(await page.evaluate(() => auth.complete()), true);
  await page.reload();
  state.server.token_endpoint = `${issuer}/changed`;
  await load();
  await assert.rejects(page.evaluate(() => client.tunnels()));
  assert.equal(seen.grants.includes("refresh_token"), false);
  state.server = {};
  await page.reload();
  await load();
  state.redirectPath = "/oauth2/token";
  await assert.rejects(page.evaluate(() => client.tunnels()));
  state.redirectPath = "/oauth2/revoke";
  const returned = page.waitForNavigation();
  await page.evaluate(() => auth.signOut());
  await returned;
  await load();
  await assert.rejects(page.evaluate(() => auth.complete()));
  assert.equal(await page.evaluate(() => auth.signedIn), false);
  assert.equal(seen.unexpected, 0);
});

test("the browser verifies signed broker claims and keeps the same owner on renewal", async (t) => {
  const { begin, page, state, broker, seen, load } = await setup(t);
  for (const invalid of [
    { iss: broker },
    { aud: [broker, "https://elsewhere.example"] },
    { client_id: "another" },
    { scope: "other" },
    { token_use: "id" },
    { exp: 1 },
    { sub: "alice" },
  ]) {
    state.changeToken = (token) => withClaims(token, invalid);
    await begin();
    await assert.rejects(page.evaluate(() => auth.complete()));
    assert.equal(await page.evaluate(() => auth.signedIn), false);
  }
  state.changeToken = undefined;
  await begin();
  await page.evaluate(() => auth.complete());
  await page.reload();
  await load();
  state.changeToken = (token) => withClaims(token, { sub: "github:26" });
  await assert.rejects(page.evaluate(() => client.tunnels()));
  assert.deepEqual(seen.owners, []);
});
