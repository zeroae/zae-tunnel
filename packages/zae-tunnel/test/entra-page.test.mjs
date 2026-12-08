// An actual tab running the published browser entry. Microsoft and the two broker
// origins are fulfilled inside Chromium's test context; the app is served on loopback.
import assert from "node:assert/strict";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { after, test } from "node:test";
import { closeBrowser, openPage, servePage } from "./browser.mjs";

after(closeBrowser);
const broker = "https://tunnel.zeroae.com";
const copy = "https://copy.invalid";
const tenant = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const api = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
const client = "cccccccc-cccc-cccc-cccc-cccccccccccc";
const oid = "dddddddd-dddd-dddd-dddd-dddddddddddd";
const authority = `https://login.microsoftonline.com/${tenant}`;
const oauth = `${authority}/oauth2/v2.0`;
const permission = "broker.tunnel.zeroae.com";
const scope = `api://${api}/${permission}`;
const requested = `${scope} openid profile offline_access`;
const signing = generateKeyPairSync("rsa", { modulusLength: 2048 });
const jwk = {
  ...signing.publicKey.export({ format: "jwk" }),
  kid: "fixture",
  alg: "RS256",
  use: "sig",
};
const metadata = {
  issuer: `${authority}/v2.0`,
  authorization_endpoint: `${oauth}/authorize`,
  token_endpoint: `${oauth}/token`,
  end_session_endpoint: `${oauth}/logout`,
  jwks_uri: `${authority}/discovery/v2.0/keys`,
  response_types_supported: ["code"],
  token_endpoint_auth_methods_supported: ["none"],
  code_challenge_methods_supported: ["S256"],
};
const encoded = (value) =>
  Buffer.from(JSON.stringify(value)).toString("base64url");
const jwt = (claims, forged) => {
  const text = `${encoded({ alg: "RS256", kid: jwk.kid })}.${encoded(claims)}`;
  return `${text}.${sign("RSA-SHA256", Buffer.from(forged ? "different" : text), signing.privateKey).toString("base64url")}`;
};

async function fixture(t) {
  const app = await servePage(t);
  const page = await openPage(t, app);
  const doc = {
    entra: { tenant_id: tenant, api_id: api, client_id: client },
    client_id: client,
    scope,
    page_redirect_uris: [`${app}/`],
    authorization_server: { ...metadata },
  };
  const registered = `${app}/?zae_entra=${permission}`;
  const f = {
    page,
    app,
    doc,
    registered,
    changed: {},
    forged: false,
    tokens: [],
    calls: [],
    launches: [],
    logouts: [],
    leaks: [],
    failures: [],
  };
  t.after(() => assert.deepEqual(f.failures, []));
  await page.context().route("https://**/*", async (route) => {
    const req = route.request();
    const url = new URL(req.url());
    const headers = {
      "access-control-allow-origin": app,
      "access-control-allow-methods": "GET, POST, OPTIONS",
      "access-control-allow-headers": "authorization, content-type",
    };
    const respond = (status, obj) =>
      route.fulfill({ status, headers, json: obj });
    const go = (loc, status = 302) =>
      route.fulfill({ status, headers: { ...headers, location: loc } });
    try {
      if (req.method() === "OPTIONS") return await respond(200, {});
      if (
        [broker, copy].includes(url.origin) &&
        url.pathname === "/.well-known/zae-tunnel"
      )
        return await respond(200, doc);
      if (
        url.href === metadata.authorization_endpoint ||
        url.href.startsWith(`${metadata.authorization_endpoint}?`)
      ) {
        const auth = Object.fromEntries(url.searchParams);
        f.launches.push(auth);
        // Model the operator's actual registration. The copy cannot extend this list.
        if (auth.redirect_uri !== registered || auth.scope !== requested)
          return await respond(400, { error: "invalid_request" });
        const back = new URL(auth.redirect_uri);
        back.searchParams.set("code", "fixture-code");
        back.searchParams.set("state", auth.state);
        back.searchParams.set("session_state", "fixture-session");
        return await go(back.href);
      }
      if (url.href === metadata.token_endpoint) {
        const form = Object.fromEntries(new URLSearchParams(req.postData()));
        f.tokens.push(form);
        assert.equal(await req.headerValue("origin"), app);
        assert.equal(form.client_id, client);
        assert.equal(form.scope, requested);
        assert.equal(form.client_secret, undefined);
        if (form.grant_type === "authorization_code") {
          assert.equal(form.redirect_uri, registered);
          assert.equal(form.code, "fixture-code");
          assert.equal(
            createHash("sha256").update(form.code_verifier).digest("base64url"),
            f.launches.at(-1).code_challenge,
          );
        } else {
          assert.equal(form.grant_type, "refresh_token");
          assert.equal(form.refresh_token, `refresh-${f.tokens.length - 1}`);
        }
        if (f.redirectToken) return await go(`${copy}/receive`, 307);
        if (f.expired) return await respond(400, { error: "invalid_grant" });
        f.latest = jwt(
          {
            iss: metadata.issuer,
            ver: "2.0",
            tid: tenant,
            aud: api,
            azp: client,
            oid,
            sub: "pairwise",
            scp: permission,
            exp: Math.floor(Date.now() / 1000) + 3600,
            serial: f.tokens.length,
            ...f.changed,
          },
          f.forged,
        );
        return await respond(200, {
          token_type: "Bearer",
          scope: `openid profile ${permission}`,
          expires_in: 3600,
          access_token: f.latest,
          refresh_token: `refresh-${f.tokens.length}`,
          id_token: "unused",
        });
      }
      if (url.href === metadata.jwks_uri)
        return await respond(200, { keys: [jwk] });
      if (url.href.startsWith(`${metadata.end_session_endpoint}?`)) {
        const params = Object.fromEntries(url.searchParams);
        f.logouts.push(params);
        assert.equal(params.post_logout_redirect_uri, registered);
        return await go(registered);
      }
      if (url.href === `${broker}/tunnels`) {
        f.calls.push(await req.headerValue("authorization"));
        assert.equal(f.calls.at(-1), `Bearer ${f.latest}`);
        return await respond(200, { tunnels: [] });
      }
      f.leaks.push(url.href);
      return await respond(400, {});
    } catch (error) {
      f.failures.push(String(error));
      await respond(500, {});
    }
  });
  return f;
}

async function start(f, origin = broker) {
  await f.page.evaluate(async (b) => {
    const { PageSignIn } = await import("@zeroae/zae-tunnel");
    await new PageSignIn(b).signIn();
  }, origin);
  await f.page.waitForURL((url) => url.searchParams.has("code"));
}

function complete(f, origin = broker) {
  return f.page.evaluate(async (b) => {
    const { PageSignIn, Client } = await import("@zeroae/zae-tunnel");
    window.helper = new PageSignIn(b);
    const signed = await window.helper.complete();
    window.client = new Client(b, window.helper.accessToken);
    return signed;
  }, origin);
}

test("Entra PageSignIn redirects, completes, supplies Client, renews after reload and returns from tenant logout", async (t) => {
  const f = await fixture(t);
  await start(f);
  const auth = f.launches[0];
  assert.equal(auth.response_type, "code");
  assert.equal(auth.code_challenge_method, "S256");
  assert.equal(auth.response_mode, "query");
  assert.equal(auth.resource, undefined);
  assert.equal(auth.prompt, "select_account");
  assert.equal(await complete(f), true);
  assert.equal(f.page.url(), `${f.app}/`);
  await assert.rejects(
    f.page.evaluate(async (origin) => {
      const { Client } = await import("@zeroae/zae-tunnel");
      await new Client(origin, window.helper.accessToken).tunnels();
    }, copy),
    /different broker/,
  );
  assert.deepEqual(await f.page.evaluate(() => window.client.tunnels()), []);
  await f.page.reload();
  assert.equal(await complete(f), true);
  assert.deepEqual(await f.page.evaluate(() => window.client.tunnels()), []);
  assert.deepEqual(
    f.tokens.map((x) => x.grant_type),
    ["authorization_code", "refresh_token"],
  );
  assert.equal(f.calls.length, 2);
  assert.notEqual(f.calls[0], f.calls[1]);
  await f.page.evaluate(() => window.helper.signOut());
  await f.page.waitForURL(f.registered);
  assert.equal(await complete(f), false);
  assert.equal(f.page.url(), `${f.app}/`);
  assert.equal(await f.page.evaluate(() => sessionStorage.length), 0);
  assert.equal(f.logouts.length, 1);
  assert.equal(f.tokens.length, 2);
  assert.deepEqual(f.leaks, []);
});

test("a copy cannot use the registered page, a changed authority, or another transaction's return", async (t) => {
  const f = await fixture(t);
  const login = (b) =>
    f.page.evaluate(async (broker) => {
      const { PageSignIn } = await import("@zeroae/zae-tunnel");
      await new PageSignIn(broker).signIn();
    }, b);
  await assert.rejects(login(copy), /permission/);
  f.doc.scope = `api://${api}/broker.copy.invalid`;
  await login(copy);
  await f.page.waitForURL((url) => url.pathname.endsWith("/authorize"));
  assert.equal(
    f.launches.at(-1).redirect_uri,
    `${f.app}/?zae_entra=broker.copy.invalid`,
  );
  assert.equal(
    f.launches.at(-1).scope,
    `api://${api}/broker.copy.invalid openid profile offline_access`,
  );
  assert.deepEqual(f.tokens, []);
  await f.page.goto(f.app);
  f.doc.scope = scope;
  for (const [field, value] of [
    ["state", "different"],
    ["iss", copy],
    ["zae_entra", "broker.copy.invalid"],
    ["path", "/another"],
  ]) {
    await start(f);
    const back = new URL(f.page.url());
    if (field === "path") back.pathname = value;
    else back.searchParams.set(field, value);
    await f.page.goto(back.href);
    await assert.rejects(complete(f), /sign-in|redirect|server/);
    await f.page.goto(f.app);
  }
  await start(f);
  const registration = f.doc.entra;
  delete f.doc.entra;
  f.doc.scope = `${broker}/broker`;
  await assert.rejects(complete(f), /another authorization server/);
  f.doc.entra = registration;
  f.doc.scope = scope;
  await start(f);
  f.doc.authorization_server.token_endpoint = `${copy}/receive`;
  await assert.rejects(complete(f), /Entra/);
  assert.deepEqual(f.tokens, []);
  assert.deepEqual(f.leaks, []);
});

test("Entra refuses invalid signed claims, changed registrations and redirects carrying a refresh token", async (t) => {
  const f = await fixture(t);
  for (const changes of [
    { scp: undefined, roles: [permission] },
    { scp: "broker.copy.invalid" },
    { scp: `${permission} broker.copy.invalid` },
    { aud: client },
    { tid: oid },
    { azp: oid },
    { oid: "" },
    { iss: copy },
    { exp: 1 },
    { nbf: 4000000000 },
    { idtyp: "app" },
    { ver: "1.0" },
  ]) {
    f.changed = changes;
    await start(f);
    await assert.rejects(complete(f), /invalid signed delegated/);
  }
  f.changed = {};
  f.forged = true;
  await start(f);
  await assert.rejects(complete(f), /invalid signed delegated/);
  f.forged = false;
  await start(f);
  assert.equal(await complete(f), true);
  await f.page.reload();
  await complete(f);
  const count = f.tokens.length;
  f.doc.entra.api_id = oid;
  f.doc.scope = `api://${oid}/${permission}`;
  await assert.rejects(
    f.page.evaluate(() => window.client.tunnels()),
    /sign-in has changed/,
  );
  assert.equal(f.tokens.length, count);
  f.doc.entra.api_id = api;
  f.doc.scope = scope;
  await f.page.reload();
  await complete(f);
  f.redirectToken = true;
  await assert.rejects(
    f.page.evaluate(() => window.client.tunnels()),
    /fetch|unreachable/i,
  );
  assert.deepEqual(f.calls, []);
  assert.deepEqual(f.leaks, []);
});

test("an expired SPA refresh grant clears the local session and allows interactive sign-in", async (t) => {
  const f = await fixture(t);
  await start(f);
  await complete(f);
  await f.page.reload();
  await complete(f);
  f.expired = true;
  await assert.rejects(
    f.page.evaluate(() => window.client.tunnels()),
    /invalid_grant/,
  );
  assert.equal(await complete(f), false);
  f.expired = false;
  await start(f);
  assert.equal(await complete(f), true);
  assert.deepEqual(await f.page.evaluate(() => window.client.tunnels()), []);
});

test("a redirected code exchange cannot forward the verifier and renewal cannot change owner", async (t) => {
  const f = await fixture(t);
  await start(f);
  f.redirectToken = true;
  await assert.rejects(complete(f), /fetch|unreachable/i);
  assert.deepEqual(f.leaks, []);
  assert.equal(await complete(f), false);
  f.redirectToken = false;
  await start(f);
  await complete(f);
  await f.page.reload();
  await complete(f);
  f.changed = { oid: client };
  await assert.rejects(
    f.page.evaluate(() => window.client.tunnels()),
    /another person/,
  );
  assert.deepEqual(f.calls, []);
});
