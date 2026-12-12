// The page's sign-in at the deployment's own user pool, in Node, where a test can hold
// the token endpoint's answer back. A page has the rest of it, in headless Chromium
// (browser.test.mjs), and the sign-in at an issuer outside the deployment is
// issuer.test.mjs's.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { test } from "node:test";
import { PageSignIn } from "../dist/sign-in.js";
import { Deployment } from "./stand-in.mjs";

/** A tab's `sessionStorage`. */
class Storage {
  #items = new Map();
  getItem(key) {
    return this.#items.get(key) ?? null;
  }
  setItem(key, value) {
    this.#items.set(key, String(value));
  }
  removeItem(key) {
    this.#items.delete(key);
  }
}

/** A token endpoint that answers each request once it is let go. */
async function heldTokenEndpoint(t) {
  const waiting = [];
  let asked;
  const isAsked = new Promise((resolve) => {
    asked = resolve;
  });
  const server = createServer((request, response) => {
    request.resume();
    waiting.push(response);
    asked();
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  t.after(() => {
    server.closeAllConnections();
    server.close();
  });
  return {
    url: `http://127.0.0.1:${server.address().port}/oauth2/token`,
    isAsked,
    answer(body) {
      for (const response of waiting.splice(0)) {
        response.writeHead(200, { "content-type": "application/json" });
        response.end(JSON.stringify(body));
      }
    },
  };
}

/** Where the page goes, as `location.assign` is told. */
function pageAddress(t) {
  const assigned = [];
  globalThis.location = {
    href: "http://localhost:8080/",
    assign: (href) => assigned.push(new URL(href)),
  };
  t.after(() => delete globalThis.location);
  return assigned;
}

/** A tab signed in at the deployment, as `complete` leaves it. */
function signedInTab(deployment, signedIn = {}) {
  const storage = new Storage();
  const signIn = new PageSignIn(deployment.url, {
    redirect: "http://localhost:8080/",
    storage,
  });
  storage.setItem(
    `zae-tunnel sign-in ${signIn.broker}`,
    JSON.stringify({
      signedIn: {
        refreshToken: "the-refresh-token",
        tokenEndpoint: `${deployment.url}/oauth2/token`,
        revocationEndpoint: `${deployment.url}/oauth2/revoke`,
        clientId: deployment.clientId,
        issuer: deployment.issuer,
        addresses: [deployment.url],
        ...signedIn,
      },
    }),
  );
  return { signIn, storage };
}

test("a tab that signs out while its token is renewed stays signed out", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  const assigned = pageAddress(t);
  const endpoint = await heldTokenEndpoint(t);
  deployment.metadata = { token_endpoint: endpoint.url };
  const { signIn, storage } = signedInTab(deployment);

  const renewed = Promise.resolve(signIn.accessToken());
  await endpoint.isAsked;
  await signIn.signOut();
  assert.equal(assigned.pop().pathname, "/logout");
  endpoint.answer({
    access_token: deployment.accessToken(),
    token_type: "Bearer",
    expires_in: 3600,
    refresh_token: "a-fresh-refresh-token",
  });

  await assert.rejects(renewed, {
    name: "sign-in needed",
    message: "the tab signed out meanwhile",
  });
  assert.equal(signIn.signedIn, false);
  assert.equal(storage.getItem(`zae-tunnel sign-in ${signIn.broker}`), null);
  await assert.rejects(Promise.resolve().then(signIn.accessToken), {
    name: "sign-in needed",
  });
});

test("at a 0.1.x broker the page takes the endpoints from the user pool's own metadata, and not from the broker's document", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  const assigned = pageAddress(t);
  // The pool's own metadata names another token endpoint than the broker's document.
  const endpoint = await heldTokenEndpoint(t);
  deployment.metadata = { token_endpoint: endpoint.url };
  const { signIn } = signedInTab(deployment);

  const renewed = Promise.resolve(signIn.accessToken());
  await endpoint.isAsked;
  endpoint.answer({
    access_token: deployment.accessToken(),
    token_type: "Bearer",
    expires_in: 3600,
  });
  assert.equal(typeof (await renewed), "string");
  assert.deepEqual(deployment.tokenRequests, []);
  // The broker serves no RFC 9728 document, so its old one is read, and the pool's.
  assert.deepEqual(deployment.read, [
    "/.well-known/oauth-protected-resource",
    "/.well-known/zae-tunnel",
    "/.well-known/oauth-authorization-server/us-east-1_Pool",
    "/.well-known/openid-configuration/us-east-1_Pool",
    "/us-east-1_Pool/.well-known/openid-configuration",
  ]);

  // The sign-in goes to the pool's own authorization endpoint, as its client, for the
  // broker's scope, and sends nothing to a registration endpoint.
  await signIn.signIn();
  const page = assigned.pop();
  assert.equal(
    `${page.origin}${page.pathname}`,
    `${deployment.url}/oauth2/authorize`,
  );
  assert.equal(page.searchParams.get("client_id"), deployment.clientId);
  assert.equal(page.searchParams.get("scope"), deployment.scope);
  assert.equal(page.searchParams.get("resource"), deployment.url);
});

test("at a broker of this release, the page reads RFC 9728's document and never the old one", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  const assigned = pageAddress(t);
  deployment.resource = deployment.poolResource;
  const signIn = new PageSignIn(deployment.url, {
    redirect: "http://localhost:8080/",
    storage: new Storage(),
  });

  await signIn.signIn();

  const page = assigned.pop();
  assert.equal(page.searchParams.get("client_id"), deployment.clientId);
  assert.equal(page.searchParams.get("scope"), deployment.scope);
  assert.ok(!deployment.read.includes("/.well-known/zae-tunnel"));
});

test("a sign-out that cannot send the browser to the sign-out page says so, and forgets the tokens all the same", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  const cases = [
    [
      { end_session_endpoint: undefined },
      {},
      `${deployment.issuer} names no end_session_endpoint`,
    ],
    [
      { end_session_endpoint: null },
      {},
      `${deployment.issuer} names no end_session_endpoint`,
    ],
    // The tab signed in at another issuer than the broker names now.
    [
      {},
      { issuer: "http://127.0.0.1:1/another-pool" },
      "the broker's sign-in is another one now",
    ],
    // The tab signed in as another client than the broker names now.
    [
      {},
      { clientId: "another-client" },
      "the broker's sign-in is another one now",
    ],
  ];
  for (const [metadata, signedIn, why] of cases) {
    deployment.metadata = metadata;
    deployment.tokenRequests = [];
    const { signIn, storage } = signedInTab(deployment, signedIn);

    await assert.rejects(signIn.signOut(), (error) => {
      assert.equal(error.name, "sign-out incomplete", why);
      assert.equal(
        error.message,
        `the browser's sign-in may still hold: ${why}`,
      );
      return true;
    });
    assert.equal(signIn.signedIn, false, why);
    assert.equal(storage.getItem(`zae-tunnel sign-in ${signIn.broker}`), null);
    // The refresh token was revoked all the same.
    assert.equal(deployment.tokenRequests.length, 1, why);
  }
  assert.deepEqual(deployment.logouts, []);
});

test("metadata that names an endpoint as null names none, and the page signs in", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  const assigned = pageAddress(t);
  for (const metadata of [
    { end_session_endpoint: null },
    { revocation_endpoint: null },
    { end_session_endpoint: null, revocation_endpoint: null },
  ]) {
    deployment.metadata = metadata;
    const signIn = new PageSignIn(deployment.url, {
      redirect: "http://localhost:8080/",
      storage: new Storage(),
    });

    await signIn.signIn();

    const page = assigned.pop();
    assert.equal(
      `${page.origin}${page.pathname}`,
      `${deployment.url}/oauth2/authorize`,
      JSON.stringify(metadata),
    );
  }
});

test("a page that signs out where the issuer names no revocation_endpoint ends the browser's sign-in, and that is all", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  const assigned = pageAddress(t);
  deployment.metadata = { revocation_endpoint: undefined };
  // As `complete` keeps a sign-in at an issuer that names no revocation_endpoint.
  const { signIn } = signedInTab(deployment, {
    revocationEndpoint: undefined,
  });

  await signIn.signOut();

  const page = assigned.pop();
  assert.equal(page.pathname, "/logout");
  assert.deepEqual(
    { ...Object.fromEntries(page.searchParams), state: undefined },
    {
      client_id: deployment.clientId,
      state: undefined,
      post_logout_redirect_uri: "http://localhost:8080/",
      logout_uri: "http://localhost:8080/",
    },
  );
  assert.deepEqual(deployment.tokenRequests, []);
  // The sign-out was complete: the page that comes back hears nothing of it.
  assert.equal(await signIn.complete(), false);
});

test("an endpoint of the user pool that is not https is a broker unreachable", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  for (const [name, value] of [
    ["end_session_endpoint", "http://elsewhere.example/logout"],
    ["revocation_endpoint", "http://elsewhere.example/revoke"],
    ["token_endpoint", "http://elsewhere.example/token"],
    ["end_session_endpoint", `${deployment.url}/logout#then-elsewhere`],
  ]) {
    deployment.metadata = { [name]: value };
    const { signIn } = signedInTab(deployment);
    await assert.rejects(
      signIn.signIn(),
      {
        name: "broker unreachable",
        message: new RegExp(`^${deployment.issuer}'s metadata: ${name} `),
      },
      value,
    );
  }
});

test("a page takes an access token only for this broker, of the issuer, and asks nothing else of it", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  const broker = deployment.url;
  const refused = [
    [
      { aud: "https://elsewhere.example" },
      `names another audience than ${broker}`,
    ],
    [{ aud: `${broker}/` }, `names another audience than ${broker}`],
    [
      { aud: ["https://elsewhere.example"] },
      `names another audience than ${broker}`,
    ],
    [{ aud: [] }, `names another audience than ${broker}`],
    // A token names the one broker it is for, as the command line takes it.
    [
      { aud: ["https://elsewhere.example", broker] },
      `names another audience than ${broker}`,
    ],
    [{ aud: [broker, broker] }, `names another audience than ${broker}`],
    [{ aud: undefined }, "names no audience"],
    [{ aud: null }, "names no audience"],
    [
      { iss: "https://cognito-idp.example/another-pool" },
      `is of another issuer than ${deployment.issuer}`,
    ],
    [{ iss: undefined }, `is of another issuer than ${deployment.issuer}`],
  ];
  for (const [claims, why] of refused) {
    deployment.claims = claims;
    const { signIn } = signedInTab(deployment);
    await assert.rejects(
      Promise.resolve().then(signIn.accessToken),
      (error) => {
        assert.equal(error.name, "sign-in needed", JSON.stringify(claims));
        assert.equal(error.message, `the access token ${why}`);
        return true;
      },
    );
    // What was refused is not held: the next call asks again.
    deployment.claims = {};
    const token = await signIn.accessToken();
    assert.equal(
      JSON.parse(Buffer.from(token.split(".")[1], "base64url")).aud,
      broker,
    );
  }

  // One that is not a token of a user pool's at all.
  for (const opaque of ["the-access-token", "e30.not-json.x", "e30..x"]) {
    deployment.refuse("/oauth2/token", 200, {
      access_token: opaque,
      token_type: "Bearer",
      expires_in: 3600,
    });
    const { signIn } = signedInTab(deployment);
    await assert.rejects(Promise.resolve().then(signIn.accessToken), {
      name: "sign-in needed",
      message: "the access token cannot be read",
    });
  }

  // Neither its client nor its `token_use` is asked (spec #360, decision 5).
  for (const claims of [
    { aud: broker },
    { aud: [broker] },
    { token_use: "id" },
    { token_use: undefined },
    { client_id: "another-client" },
    { client_id: undefined },
  ]) {
    deployment.claims = claims;
    const { signIn } = signedInTab(deployment);
    assert.equal(
      typeof (await signIn.accessToken()),
      "string",
      JSON.stringify(claims),
    );
  }
});

test("a page that comes back with a code for another audience is not signed in", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  const assigned = [];
  globalThis.location = {
    href: "http://localhost:8080/",
    assign: (href) => assigned.push(href),
  };
  globalThis.history = { state: null, replaceState() {} };
  t.after(() => {
    delete globalThis.location;
    delete globalThis.history;
  });
  const storage = new Storage();
  const signIn = new PageSignIn(deployment.url, {
    redirect: "http://localhost:8080/",
    storage,
  });
  await signIn.signIn();
  // The user pool signs the person in at once and sends them back with a code.
  const back = await fetch(assigned.pop(), { redirect: "manual" });
  location.href = back.headers.get("location");
  deployment.claims = { aud: "https://elsewhere.example" };

  await assert.rejects(signIn.complete(), {
    name: "sign-in needed",
    message: `the access token names another audience than ${deployment.url}`,
  });
  assert.equal(signIn.signedIn, false);
  assert.equal(storage.getItem(`zae-tunnel sign-in ${signIn.broker}`), null);
});

test("a sign-in kept by 0.1.x, with no issuer, is no sign-in at the user pool either", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  const { signIn } = signedInTab(deployment, { issuer: undefined });

  assert.equal(signIn.signedIn, false);
  await assert.rejects(Promise.resolve().then(signIn.accessToken), {
    name: "sign-in needed",
    message: "nobody is signed in on this tab",
  });
  assert.deepEqual(deployment.tokenRequests, []);
});
