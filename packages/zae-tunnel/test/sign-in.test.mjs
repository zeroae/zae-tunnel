// The page's sign-in, in Node, where a test can hold the token endpoint's answer back. A
// page has the rest of it, in headless Chromium (browser.test.mjs).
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

test("a tab that signs out while its token is renewed stays signed out", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  const endpoint = await heldTokenEndpoint(t);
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
        tokenEndpoint: endpoint.url,
        clientId: deployment.clientId,
      },
    }),
  );

  const renewed = Promise.resolve(signIn.accessToken());
  await endpoint.isAsked;
  // The tab signed in at another token endpoint than the broker names, so the sign-out
  // sends the browser to no sign-out page, and says so.
  await assert.rejects(signIn.signOut(), { name: "sign-out incomplete" });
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

/** A tab signed in at the deployment, as `complete` leaves it. */
function signedInTab(deployment) {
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
      },
    }),
  );
  return { signIn, storage };
}

test("a sign-out that cannot send the browser to the sign-out page says so, and forgets the tokens all the same", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  const cases = [
    [
      { logout_endpoint: undefined },
      `${deployment.url} names no logout_endpoint`,
    ],
    // As the Rust client reads it (crates/zae-tunnel-client/src/sign_in/server.rs).
    [{ logout_endpoint: null }, `${deployment.url} names no logout_endpoint`],
    [
      // The broker names another user pool than the one the tab signed in at.
      Object.fromEntries(
        ["authorization", "token", "revocation", "logout"].map((name) => [
          `${name}_endpoint`,
          `http://127.0.0.1:1/${name}`,
        ]),
      ),
      "the broker's sign-in is another one now",
    ],
  ];
  for (const [metadata, why] of cases) {
    deployment.metadata = metadata;
    deployment.tokenRequests = [];
    const { signIn, storage } = signedInTab(deployment);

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
    assert.equal(deployment.tokenRequests.length, 1, why);
  }
  assert.deepEqual(deployment.logouts, []);
});

test("a document that names an endpoint as null names none, as the Rust client reads it, and the page signs in", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  const assigned = [];
  globalThis.location = { assign: (href) => assigned.push(new URL(href)) };
  t.after(() => delete globalThis.location);
  for (const metadata of [
    { logout_endpoint: null },
    { revocation_endpoint: null },
    { logout_endpoint: null, revocation_endpoint: null },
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

test("a page that signs out at a broker that names no revocation_endpoint says so when it comes back", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  const assigned = [];
  globalThis.location = {
    href: "http://localhost:8080/",
    assign: (href) => assigned.push(new URL(href)),
  };
  t.after(() => delete globalThis.location);
  for (const metadata of [
    { revocation_endpoint: undefined },
    { revocation_endpoint: null },
  ]) {
    deployment.metadata = metadata;
    const { signIn, storage } = signedInTab(deployment);
    // As `complete` keeps a sign-in at a server that names no revocation_endpoint.
    const key = `zae-tunnel sign-in ${signIn.broker}`;
    const kept = JSON.parse(storage.getItem(key));
    delete kept.signedIn.revocationEndpoint;
    storage.setItem(key, JSON.stringify(kept));

    await signIn.signOut();

    assert.equal(assigned.pop().pathname, "/logout", JSON.stringify(metadata));
    await assert.rejects(signIn.complete(), (error) => {
      assert.equal(error.name, "sign-out incomplete");
      assert.equal(
        error.message,
        `${deployment.url} names no revocation_endpoint`,
      );
      return true;
    });
    assert.equal(await signIn.complete(), false);
  }
});

test("a sign-out page of another server than the sign-in's is a broker unreachable", async (t) => {
  const deployment = await Deployment.start();
  t.after(() => deployment.stop());
  for (const logout of [
    "https://elsewhere.example/logout",
    `${deployment.url}/logout?then=elsewhere`,
  ]) {
    deployment.metadata = { logout_endpoint: logout };
    const { signIn } = signedInTab(deployment);
    await assert.rejects(
      signIn.signIn(),
      { name: "broker unreachable" },
      logout,
    );
  }
});

test("a page takes an access token only for this broker, as an access token, of its own client", async (t) => {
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
    // ADR 0005: a token names the one broker it is for, as the Rust client takes it.
    [
      { aud: ["https://elsewhere.example", broker] },
      `names another audience than ${broker}`,
    ],
    [{ aud: [broker, broker] }, `names another audience than ${broker}`],
    [{ aud: undefined }, "names no audience"],
    [{ aud: null }, "names no audience"],
    [{ token_use: "id" }, "is not an access token"],
    [{ token_use: undefined }, "is not an access token"],
    [{ client_id: "another-client" }, "is another client's"],
    [{ client_id: undefined }, "is another client's"],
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

  for (const aud of [broker, [broker]]) {
    deployment.claims = { aud };
    const { signIn } = signedInTab(deployment);
    assert.equal(typeof (await signIn.accessToken()), "string", `${aud}`);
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
