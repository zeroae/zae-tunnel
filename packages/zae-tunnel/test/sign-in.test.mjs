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
  await signIn.signOut();
  endpoint.answer({
    access_token: "a-fresh-token",
    token_type: "Bearer",
    expires_in: 3600,
    refresh_token: "a-fresh-refresh-token",
  });

  await assert.rejects(renewed, { name: "sign-in needed" });
  assert.equal(signIn.signedIn, false);
  assert.equal(storage.getItem(`zae-tunnel sign-in ${signIn.broker}`), null);
  await assert.rejects(Promise.resolve().then(signIn.accessToken), {
    name: "sign-in needed",
  });
});
