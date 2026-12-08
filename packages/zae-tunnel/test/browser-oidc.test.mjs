// Run with ZAE_TEST_BROWSER_DIST=/absolute/path/to/dist to exercise another build.
import assert from "node:assert/strict";
import {
  createHash,
  createPublicKey,
  generateKeyPairSync,
  sign,
  verify,
} from "node:crypto";
import { createServer } from "node:http";
import { after, test } from "node:test";
import { closeBrowser, openPage, servePage } from "./browser.mjs";
import { startKeycloak } from "./keycloak.mjs";

after(closeBrowser);
const clientId = "zae-tunnel-cli";
const subject = "1bc3acf6-5ac0-4416-a361-c2092c4a2580";
const { privateKey, publicKey } = generateKeyPairSync("rsa", {
  modulusLength: 2048,
});
const jwk = {
  ...publicKey.export({ format: "jwk" }),
  kid: "provider-key",
  alg: "RS256",
  use: "sig",
};

async function serve(t, pageOrigin, handler) {
  const server = createServer(async (req, res) => {
    if (req.headers.origin === pageOrigin) {
      res.setHeader("access-control-allow-origin", pageOrigin);
      res.setHeader(
        "access-control-allow-headers",
        "authorization, content-type",
      );
      res.setHeader("access-control-allow-methods", "GET, POST");
    }
    if (req.method === "OPTIONS") {
      res.writeHead(204);
      res.end();
      return;
    }
    try {
      const chunks = [];
      for await (const chunk of req) chunks.push(chunk);
      const value = await handler(
        new URL(req.url, origin),
        req,
        res,
        new URLSearchParams(Buffer.concat(chunks).toString()),
      );
      if (!res.writableEnded) {
        res.setHeader("content-type", "application/json");
        res.end(JSON.stringify(value));
      }
    } catch (error) {
      res.writeHead(400);
      res.end(String(error));
    }
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const origin = `http://127.0.0.1:${server.address().port}`;
  t.after(() => {
    server.closeAllConnections();
    return new Promise((resolve) => server.close(resolve));
  });
  return origin;
}

async function fixture(t, real = false) {
  const origin = await servePage(t);
  const state = {
    issuer: "",
    claims: {},
    discovery: {},
    mapping: {
      subject: "sub",
      client: "azp",
      tokenKind: "typ",
      accessValue: "Bearer",
    },
    posts: [],
    forms: [],
    protected: 0,
    leaked: 0,
  };
  const broker = await serve(t, origin, async (url, req) => {
    if (url.pathname === "/.well-known/zae-tunnel")
      return {
        client_id: clientId,
        scope: "tunnels",
        oidc: {
          issuer: state.issuer,
          claims: state.mapping,
        },
        ...state.document,
      };
    if (url.pathname === "/trap") {
      state.leaked++;
      return {};
    }
    assert.equal(url.pathname, "/tunnels");
    const [header, payload, sig] = req.headers.authorization
      .slice(7)
      .split(".");
    const kid = JSON.parse(Buffer.from(header, "base64url")).kid;
    const metadata = await (
      await fetch(`${state.issuer}/.well-known/openid-configuration`)
    ).json();
    const { keys } = await (await fetch(metadata.jwks_uri)).json();
    const key = createPublicKey({
      format: "jwk",
      key: keys.find((k) => k.kid === kid),
    });
    assert.ok(
      verify(
        "RSA-SHA256",
        Buffer.from(`${header}.${payload}`),
        key,
        Buffer.from(sig, "base64url"),
      ),
    );
    const claims = JSON.parse(Buffer.from(payload, "base64url"));
    assert.equal(claims.aud, broker);
    assert.equal(claims.iss, state.issuer);
    assert.equal(claims[state.mapping.client], clientId);
    assert.equal(claims[state.mapping.tokenKind], state.mapping.accessValue);
    assert.ok(claims.scope.split(" ").includes("tunnels"));
    assert.equal(claims[state.mapping.subject], subject);
    state.protected++;
    return { tunnels: [] };
  });
  const redirect = `${origin}/`;
  const codes = new Map();
  if (real) {
    state.issuer = await startKeycloak(t, {
      origin,
      broker,
      clientId,
      subject,
    });
  } else {
    const provider = await serve(t, origin, (url, req, res, form) => {
      const issuer = state.issuer;
      if (req.method === "POST") state.posts.push(url.pathname);
      const back = (target, status = 302) => {
        res.writeHead(status, { location: target });
        res.end();
      };
      switch (url.pathname) {
        case "/realm/.well-known/openid-configuration":
          return {
            issuer,
            authorization_endpoint: `${issuer}/auth`,
            token_endpoint: `${issuer}/token`,
            revocation_endpoint: `${issuer}/revoke`,
            jwks_uri: `${issuer}/keys`,
            end_session_endpoint: `${issuer}/logout`,
            response_types_supported: ["code"],
            code_challenge_methods_supported: ["S256"],
            ...state.discovery,
          };
        case "/realm/keys":
          return { keys: [jwk] };
        case "/realm/auth": {
          const params = url.searchParams;
          assert.equal(params.get("client_id"), clientId);
          assert.equal(params.get("resource"), broker);
          assert.equal(params.get("redirect_uri"), redirect);
          assert.equal(params.get("scope"), "tunnels openid");
          assert.equal(params.get("code_challenge_method"), "S256");
          const code = crypto.randomUUID();
          codes.set(code, params.get("code_challenge"));
          const callback = new URL(redirect);
          callback.search = new URLSearchParams({
            code,
            iss: issuer,
            state: params.get("state"),
            session_state: "session",
          });
          return back(callback.href);
        }
        case "/realm/token": {
          state.forms.push(Object.fromEntries(form));
          if (state.bounce === "token") return back(`${broker}/trap`, 307);
          assert.equal(form.get("client_id"), clientId);
          if (form.get("grant_type") === "authorization_code") {
            assert.equal(form.get("redirect_uri"), redirect);
            assert.equal(
              createHash("sha256")
                .update(form.get("code_verifier"))
                .digest("base64url"),
              codes.get(form.get("code")),
            );
            codes.delete(form.get("code"));
          } else {
            assert.equal(form.get("refresh_token"), state.refresh);
          }
          const part = (obj) =>
            Buffer.from(JSON.stringify(obj)).toString("base64url");
          const data = [
            part({ alg: "RS256", kid: jwk.kid }),
            part({
              iss: issuer,
              aud: broker,
              azp: clientId,
              typ: "Bearer",
              sub: subject,
              scope: "openid tunnels",
              exp: Math.floor(Date.now() / 1000) + 3600,
              ...state.claims,
            }),
          ].join(".");
          const signature = sign(
            "RSA-SHA256",
            Buffer.from(data),
            privateKey,
          ).toString("base64url");
          state.refresh = crypto.randomUUID();
          return {
            token_type: "Bearer",
            access_token: `${data}.${state.badSignature ? "AAAA" : signature}`,
            refresh_token: state.refresh,
            expires_in: 3600,
          };
        }
        case "/realm/revoke":
          if (state.bounce === "revoke") return back(`${broker}/trap`, 307);
          assert.equal(form.get("token"), state.refresh);
          state.revoked = true;
          return {};
        case "/realm/logout": {
          assert.equal(url.searchParams.get("client_id"), clientId);
          assert.equal(
            url.searchParams.get("post_logout_redirect_uri"),
            redirect,
          );
          const callback = new URL(redirect);
          callback.searchParams.set("state", url.searchParams.get("state"));
          return back(callback.href);
        }
        default:
          throw new Error("unexpected provider endpoint");
      }
    });
    state.issuer = `${provider}/realm`;
  }
  const page = await openPage(t, origin);
  const login = async () => {
    const navigating = page.waitForURL((u) =>
      real
        ? u.origin === new URL(state.issuer).origin
        : u.searchParams.has("code"),
    );
    await page.evaluate(async (broker) => {
      const { PageSignIn } = await import("@zeroae/zae-tunnel");
      await new PageSignIn(broker).signIn();
    }, broker);
    await navigating;
    if (real) {
      await page.locator("#username").fill("tester");
      await page.locator("#password").fill("fixture-only");
      await Promise.all([
        page.waitForURL((u) => u.searchParams.has("code")),
        page.locator("#kc-login").click(),
      ]);
    }
  };
  const complete = () =>
    page.evaluate(async (broker) => {
      const { PageSignIn } = await import("@zeroae/zae-tunnel");
      return new PageSignIn(broker).complete();
    }, broker);
  const list = () =>
    page.evaluate(async (broker) => {
      const { Client, PageSignIn } = await import("@zeroae/zae-tunnel");
      const helper = new PageSignIn(broker);
      if (!(await helper.complete())) throw new Error("missing sign-in");
      const client = new Client(broker, helper.accessToken);
      try {
        return await client.tunnels();
      } finally {
        await client.close();
      }
    }, broker);
  const logout = () =>
    page.evaluate(async (broker) => {
      const { PageSignIn } = await import("@zeroae/zae-tunnel");
      await new PageSignIn(broker).signOut();
    }, broker);
  return { state, page, origin, broker, login, complete, list, logout };
}

async function roundTrip(t, real) {
  const { state, page, origin, login, complete, list, logout } = await fixture(
    t,
    real,
  );
  await login();
  assert.deepEqual(await list(), []);
  assert.equal(page.url(), `${origin}/`);
  await page.reload();
  assert.deepEqual(await list(), []);
  assert.equal(state.protected, 2);
  if (!real)
    assert.deepEqual(
      state.forms.map((f) => f.grant_type),
      ["authorization_code", "refresh_token"],
    );
  const returned = page.waitForURL(
    (u) => u.origin === origin && u.searchParams.has("state"),
  );
  const reachedProvider =
    real &&
    page.waitForURL(
      (u) =>
        u.origin === new URL(state.issuer).origin ||
        u.searchParams.has("state"),
    );
  await logout();
  if (real) {
    await reachedProvider;
    if (new URL(page.url()).origin !== origin)
      await page.locator("#kc-logout").click();
  }
  await returned;
  assert.equal(await complete(), false);
  assert.equal(page.url(), `${origin}/`);
  if (!real) assert.equal(state.revoked, true);
  assert.equal(await page.evaluate(() => sessionStorage.length), 0);
}
test("OIDC page sign-in, protected request, reload, renewal and RP logout", (t) =>
  roundTrip(t, false));
test(
  "Keycloak 26 browser round trip",
  { skip: process.env.ZAE_TEST_KEYCLOAK !== "1", timeout: 180000 },
  (t) => roundTrip(t, true),
);

test("a changed callback or provider gets no verifier", async (t) => {
  const { page, state, login, complete } = await fixture(t);
  for (const change of [
    "iss",
    "state",
    "duplicate",
    "path",
    "client",
    "token",
    "jwks",
    "mapping",
    "issuer",
  ]) {
    await login();
    const callback = new URL(page.url());
    if (change === "client") state.document = { client_id: "other" };
    else if (change === "token")
      state.discovery.token_endpoint = `${state.issuer}/changed`;
    else if (change === "jwks")
      state.discovery.jwks_uri = `${state.issuer}/other-keys`;
    else if (change === "mapping") state.mapping.client = "scope";
    else if (change === "issuer")
      state.discovery.issuer = "https://other.example";
    else if (change === "path") callback.pathname = "/other";
    else if (change === "duplicate")
      callback.searchParams.append("code", "other");
    else callback.searchParams.set(change, "other");
    await page.goto(callback.href);
    await assert.rejects(complete());
    assert.deepEqual(state.posts, [], change);
    state.mapping.client = "azp";
    state.discovery = {};
    state.document = {};
    await page.goto(new URL("/", callback).href);
  }
});

test("invalid signed access tokens and refresh identity changes never reach the broker", async (t) => {
  const { state, login, list, page, origin } = await fixture(t);
  // ADR 0005: even a broker advertising this other origin cannot receive its token.
  state.document = { addresses: ["https://other.example"] };
  for (const claims of [
    { aud: "https://other.example" },
    { iss: "https://other.example" },
    { sub: "invalid" },
    { azp: "other" },
    { typ: "ID" },
    { scope: "openid" },
    { exp: 1 },
    { iat: 4102444800 },
    { aud: ["another"] },
    {},
  ]) {
    state.claims = claims;
    state.badSignature = !Object.keys(claims).length;
    await login();
    await assert.rejects(list());
    assert.equal(state.protected, 0);
    assert.equal(await page.evaluate(() => sessionStorage.length), 0);
  }
  state.badSignature = false;
  await login();
  await list();
  state.claims = { sub: "ed532871-ee8d-4663-acad-49197f6d8270" };
  await page.goto(origin);
  await assert.rejects(list());
  assert.equal(state.protected, 1);
});

test("redirected token and revocation requests carry no credential to the redirect destination", async (t) => {
  const { state, login, complete, list, logout, page } = await fixture(t);
  state.bounce = "token";
  await login();
  await assert.rejects(complete());
  delete state.bounce;
  state.discovery.end_session_endpoint = null;
  await login();
  assert.equal(await complete(), true);
  await page.reload();
  state.bounce = "token";
  await assert.rejects(list());
  state.bounce = "revoke";
  await assert.rejects(logout(), /307|fetch|redirect/i);
  assert.equal(state.leaked, 0);
});

test("custom mapped claims work and changed endpoints cannot receive a saved credential", async (t) => {
  const { state, page, login, list, logout } = await fixture(t);
  const original = {
    subject: "uid",
    client: "issued_to",
    tokenKind: "kind",
    accessValue: "api",
  };
  state.mapping = original;
  state.claims = {
    uid: subject,
    issued_to: clientId,
    kind: "api",
    sub: null,
    azp: null,
    typ: null,
  };
  await login();
  await list();
  state.discovery.token_endpoint = `${state.issuer}/changed-token`;
  state.discovery.revocation_endpoint = `${state.issuer}/changed-revoke`;
  await page.reload();
  await assert.rejects(list(), /provider has changed/);
  await assert.rejects(logout(), /another one/);
  assert.deepEqual(state.posts, ["/realm/token", "/realm/revoke"]);
  assert.equal(state.revoked, true);
  assert.equal(state.protected, 1);
});

test("revocation without an end-session endpoint completes locally", async (t) => {
  const { state, page, origin, login, complete, logout } = await fixture(t);
  state.discovery.end_session_endpoint = null;
  await login();
  assert.equal(await complete(), true);
  await logout();
  assert.equal(state.revoked, true);
  assert.equal(page.url(), `${origin}/`);
  assert.equal(await complete(), false);
});

test("the logout return belongs to this tab and its registered page", async (t) => {
  const { page, origin, login, complete, logout } = await fixture(t);
  for (const change of ["state", "path"]) {
    await login();
    await complete();
    const returned = page.waitForURL(
      (url) => url.origin === origin && url.searchParams.has("state"),
    );
    await logout();
    await returned;
    const callback = new URL(page.url());
    if (change === "state") callback.searchParams.set("state", "wrong");
    else callback.pathname = "/wrong";
    await page.goto(callback.href);
    await assert.rejects(complete(), /logout return/);
    assert.equal(await page.evaluate(() => sessionStorage.length), 0);
    await page.goto(origin);
  }
});
