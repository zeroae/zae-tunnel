// The page's sign-in at a broker whose issuer is outside the deployment (spec #360,
// decisions 46 to 52): in Node against stand-ins for the broker and the issuer, where a
// test can make either answer as it likes, and in headless Chromium, where the issuer is
// another origin. The OAuth calls are the MCP SDK's; each check here is one of ours.
import assert from "node:assert/strict";
import { after, test } from "node:test";
import { PageSignIn } from "../dist/sign-in.js";
import { closeBrowser, openPage, servePage } from "./browser.mjs";
import { Issuer } from "./issuer.mjs";
import { Deployment } from "./stand-in.mjs";
import { TestApp } from "./test-app.mjs";

after(closeBrowser);

/** The page, and its client ID metadata document. */
const PAGE = "https://page.example/";
const CLIENT = "https://page.example/client.json";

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

/** A broker that names an issuer, the issuer, and a tab at the page. */
async function ends(t) {
  const deployment = await Deployment.start();
  const issuer = await Issuer.start();
  deployment.resource = (broker) => issuer.resource(broker);
  // A broker at an issuer outside the deployment serves nothing at the old path.
  deployment.oldDocument = false;
  const assigned = [];
  globalThis.location = {
    href: PAGE,
    assign: (href) => assigned.push(href),
  };
  globalThis.history = {
    state: null,
    replaceState(_state, _title, href) {
      location.href = href;
    },
  };
  t.after(async () => {
    delete globalThis.location;
    delete globalThis.history;
    await deployment.stop();
    await issuer.stop();
  });
  const storage = new Storage();
  const key = `zae-tunnel sign-in ${deployment.url}`;
  const tab = (options) =>
    new PageSignIn(deployment.url, {
      redirect: PAGE,
      clientDocument: CLIENT,
      storage,
      ...options,
    });
  /** The issuer signs the person in at once, and the page comes back. */
  async function comesBack() {
    const back = await fetch(assigned.pop(), { redirect: "manual" });
    location.href = back.headers.get("location");
  }
  return {
    deployment,
    issuer,
    assigned,
    storage,
    key,
    /** What the tab keeps. */
    kept: () => JSON.parse(storage.getItem(key)),
    /** The page's sign-in, as each load of the page makes it. */
    tab,
    comesBack,
    /** A tab that has signed in. */
    async signedIn(options) {
      const signIn = tab(options);
      await signIn.signIn();
      await comesBack();
      assert.equal(await signIn.complete(), true);
      return signIn;
    },
  };
}

const claimsOf = (token) =>
  JSON.parse(Buffer.from(token.split(".")[1], "base64url"));

test("a page signs in at the issuer the broker names, as the client its own document names", async (t) => {
  const { deployment, issuer, assigned, tab, comesBack, kept } = await ends(t);
  // An issuer that would take a registration: the page makes none.
  issuer.metadata = { registration_endpoint: `${issuer.url}/register` };
  const signIn = tab();

  await signIn.signIn();

  assert.equal(assigned.length, 1);
  await comesBack();
  const [asked] = issuer.authorized;
  assert.deepEqual(
    { ...asked, state: undefined, code_challenge: undefined },
    {
      response_type: "code",
      client_id: CLIENT,
      redirect_uri: PAGE,
      // Every scope the document lists, and no other.
      scope: "tunnels",
      state: undefined,
      code_challenge: undefined,
      code_challenge_method: "S256",
      // RFC 8707: the token is for the address the person signed in through.
      resource: deployment.url,
    },
  );
  assert.match(asked.code_challenge, /^[\w-]{43,128}$/);
  assert.match(asked.state, /^[\w-]{22}$/);
  // RFC 8414's place answered, so no other was asked.
  assert.deepEqual(issuer.read, ["/.well-known/oauth-authorization-server"]);

  assert.equal(await signIn.complete(), true);

  // The answer is taken off the page's address, its `iss` too.
  assert.equal(location.href, PAGE);
  const [exchanged] = issuer.tokenRequests;
  assert.equal(exchanged.grant_type, "authorization_code");
  assert.equal(exchanged.client_id, CLIENT);
  assert.equal(exchanged.client_secret, undefined);
  assert.equal(exchanged.resource, deployment.url);
  assert.deepEqual(kept(), {
    signedIn: {
      refreshToken: "refresh-1",
      tokenEndpoint: `${issuer.url}/token`,
      revocationEndpoint: `${issuer.url}/revoke`,
      clientId: CLIENT,
      issuer: issuer.url,
      addresses: [deployment.url],
    },
  });
  const claims = claimsOf(await signIn.accessToken());
  assert.equal(claims.aud, deployment.url);
  // No registration was asked for, and the broker's 0.1.x path was never read.
  assert.deepEqual(issuer.registered, []);
  assert.deepEqual(deployment.read, ["/.well-known/oauth-protected-resource"]);
  assert.deepEqual(deployment.authorized, []);
});

test("a page renews at the issuer, as the client it works out again, and sends its refresh token nowhere else", async (t) => {
  const { issuer, signedIn, tab, kept } = await ends(t);
  await signedIn();

  // The page is loaded again: it holds no access token, and renews.
  const again = tab();
  assert.equal(again.signedIn, true);
  const token = await again.accessToken();

  assert.equal(claimsOf(token).iss, issuer.url);
  const { resource, ...renewal } = issuer.tokenRequests[1];
  assert.deepEqual(renewal, {
    grant_type: "refresh_token",
    refresh_token: "refresh-1",
    client_id: CLIENT,
  });
  // The issuer gave another refresh token, and the tab keeps that one.
  assert.equal(kept().signedIn.refreshToken, "refresh-2");
  // The token held is given again with nobody asked.
  assert.equal(await again.accessToken(), token);
  assert.equal(issuer.tokenRequests.length, 2);

  // A page whose client is another one now sends its refresh token nowhere.
  const another = tab({ clientDocument: "https://page.example/other.json" });
  await assert.rejects(Promise.resolve().then(another.accessToken), {
    name: "sign-in needed",
    message: "the broker's sign-in is another one now",
  });
  assert.equal(issuer.tokenRequests.length, 2);
});

for (const changed of ["client", "issuer"]) {
  test(`a page that stays open sends its refresh token nowhere once the broker names another ${changed}`, async (t) => {
    const { deployment, issuer, assigned, signedIn, kept } = await ends(t);
    const other = await Issuer.start();
    t.after(() => other.stop());
    const now =
      changed === "issuer"
        ? { issuer: other.url, client: CLIENT }
        : { issuer: issuer.url, client: "the-operators-registration" };
    // Each token is due for renewal as soon as it is given.
    issuer.lasts = 0;
    const signIn = await signedIn();
    const before = kept();
    // While the page stays open, the broker's operator changes what it names.
    deployment.resource = (broker) => {
      if (changed === "issuer") return other.resource(broker);
      const document = issuer.resource(broker);
      document.zae_tunnel.client_id = now.client;
      return document;
    };

    await assert.rejects(Promise.resolve().then(signIn.accessToken), {
      name: "sign-in needed",
      message: "the broker's sign-in is another one now",
    });

    // Only the sign-in's code was ever exchanged, at either issuer.
    assert.deepEqual(
      issuer.tokenRequests.map((request) => request.grant_type),
      ["authorization_code"],
    );
    assert.deepEqual(other.tokenRequests, []);
    assert.deepEqual(kept(), before);
    assert.deepEqual(assigned, []);
    // The person signs in again at what the broker names now.
    await signIn.signIn();
    const asked = new URL(assigned.pop());
    assert.equal(asked.origin, now.issuer);
    assert.equal(asked.searchParams.get("client_id"), now.client);
  });
}

test("a page that stays open renews as before where the broker names the same issuer and client, and asks nothing", async (t) => {
  const { deployment, issuer, assigned, signedIn, kept } = await ends(t);
  issuer.lasts = 0;
  const signIn = await signedIn();

  for (const [sent, given] of [
    ["refresh-1", "refresh-2"],
    ["refresh-2", "refresh-3"],
  ]) {
    deployment.read.length = 0;
    issuer.read.length = 0;
    const token = await signIn.accessToken();

    assert.equal(claimsOf(token).iss, issuer.url);
    // The broker and the issuer were read again, and the renewal sent what the tab kept.
    assert.deepEqual(deployment.read, [
      "/.well-known/oauth-protected-resource",
    ]);
    assert.deepEqual(issuer.read, ["/.well-known/oauth-authorization-server"]);
    assert.equal(issuer.tokenRequests.at(-1).refresh_token, sent);
    assert.equal(kept().signedIn.refreshToken, given);
  }
  assert.deepEqual(assigned, []);
});

test("a page reads nothing again while its access token is not yet due", async (t) => {
  const { deployment, issuer, signedIn } = await ends(t);
  const signIn = await signedIn();
  const token = await signIn.accessToken();
  deployment.read.length = 0;
  issuer.read.length = 0;

  assert.equal(await signIn.accessToken(), token);

  assert.deepEqual(deployment.read, []);
  assert.deepEqual(issuer.read, []);
  assert.equal(issuer.tokenRequests.length, 1);
});

test("a renewal that cannot read what the broker or its issuer says sends no refresh token, keeps the sign-in, and renews later", async (t) => {
  const { deployment, issuer, assigned, signedIn, kept } = await ends(t);
  issuer.lasts = 0;
  const signIn = await signedIn();
  const before = kept();
  const resource = deployment.resource;
  const unreachable = async () => {
    await assert.rejects(Promise.resolve().then(signIn.accessToken), {
      name: "broker unreachable",
    });
    assert.deepEqual(kept(), before);
    assert.equal(issuer.tokenRequests.length, 1);
  };

  // The broker answers no document, and has none at the old path.
  deployment.resource = null;
  await unreachable();
  deployment.resource = resource;
  // The issuer serves no metadata.
  issuer.places = [];
  await unreachable();
  issuer.places = ["/.well-known/oauth-authorization-server"];

  assert.equal(typeof (await signIn.accessToken()), "string");
  assert.equal(issuer.tokenRequests.at(-1).refresh_token, "refresh-1");
  assert.deepEqual(assigned, []);
});

test("a tab that signs out while a renewal reads the broker's document sends its refresh token to no token endpoint", async (t) => {
  const { deployment, issuer, signedIn } = await ends(t);
  issuer.lasts = 0;
  const signIn = await signedIn();
  let signingOut;
  deployment.resource = (broker) => {
    signingOut ??= signIn.signOut();
    return issuer.resource(broker);
  };

  await assert.rejects(Promise.resolve().then(signIn.accessToken), {
    name: "sign-in needed",
    message: "nobody is signed in on this tab",
  });

  await signingOut;
  assert.deepEqual(
    issuer.tokenRequests.map((request) => request.grant_type),
    ["authorization_code"],
  );
  assert.equal(signIn.signedIn, false);
});

test("a renewal the issuer could not answer keeps the sign-in, starts none, and can be tried again; invalid_grant ends it", async (t) => {
  const { issuer, assigned, signedIn, tab, kept } = await ends(t);
  await signedIn();
  for (const [status, body] of [
    [503, { error: "temporarily_unavailable" }],
    [500, "an internal error"],
    [500, { error: "server_error" }],
  ]) {
    issuer.tokenRefusals.push({ status, body });
    const signIn = tab();

    await assert.rejects(
      Promise.resolve().then(signIn.accessToken),
      (error) => {
        assert.equal(error.name, "broker unreachable", `${status}`);
        assert.match(
          error.message,
          new RegExp(
            `^${issuer.url} could not be asked at ${issuer.url}/token: `,
          ),
        );
        return true;
      },
    );
    // The sign-in is kept as it was, and the page went nowhere.
    assert.equal(signIn.signedIn, true);
    assert.equal(kept().signedIn.refreshToken, "refresh-1");
    assert.deepEqual(assigned, []);
  }

  // Tried again, the same refresh token renews.
  const signIn = tab();
  assert.equal(typeof (await signIn.accessToken()), "string");
  assert.equal(issuer.tokenRequests.at(-1).refresh_token, "refresh-1");
  assert.equal(
    kept().signedIn.refreshToken,
    `refresh-${issuer.tokenRequests.length}`,
  );

  // Only `invalid_grant` is a sign-in that has ended.
  issuer.tokenRefusals.push({
    status: 400,
    body: {
      error: "invalid_grant",
      error_description: "removed from the team",
    },
  });
  const ended = tab();
  await assert.rejects(Promise.resolve().then(ended.accessToken), {
    name: "sign-in needed",
    message: "invalid_grant: removed from the team",
  });
  assert.equal(ended.signedIn, false);
  assert.equal(kept(), null);
  assert.deepEqual(assigned, []);
});

test("a page can sign in again as soon as the issuer refuses its renewal", async (t) => {
  const { issuer, signedIn, kept, comesBack } = await ends(t);
  // Keep the page open so it still holds the access token when renewal is due.
  issuer.lasts = 0;
  const signIn = await signedIn();
  issuer.tokenRefusals.push({ status: 400, body: { error: "invalid_grant" } });

  await assert.rejects(signIn.accessToken(), { name: "sign-in needed" });
  assert.equal(kept(), null);
  assert.equal(signIn.signedIn, false);

  await signIn.signIn();
  await comesBack();
  assert.equal(await signIn.complete(), true);
  assert.equal(signIn.signedIn, true);
});

test("a page that signs out revokes its refresh token at the issuer, and goes nowhere", async (t) => {
  const { issuer, assigned, storage, key, signedIn, tab } = await ends(t);
  const signIn = await signedIn();

  await signIn.signOut();

  assert.deepEqual(issuer.revoked, [{ token: "refresh-1", client_id: CLIENT }]);
  assert.deepEqual(assigned, []);
  assert.equal(signIn.signedIn, false);
  assert.equal(storage.getItem(key), null);
  await assert.rejects(Promise.resolve().then(signIn.accessToken), {
    name: "sign-in needed",
  });
  assert.equal(await tab().complete(), false);

  // An issuer with no revocation endpoint: the tab is cleared, and the sign-out is
  // complete.
  issuer.metadata = { revocation_endpoint: undefined };
  const second = await signedIn();
  await second.signOut();
  assert.equal(second.signedIn, false);
  assert.equal(issuer.revoked.length, 1);
  assert.deepEqual(assigned, []);
});

test("a sign-out whose revocation cannot be called clears the tab and says that it is incomplete", async (t) => {
  const { issuer, assigned, storage, key, signedIn } = await ends(t);
  // Nothing listens there, as a page gets from an issuer it may not call.
  issuer.metadata = { revocation_endpoint: "http://127.0.0.1:1/revoke" };
  const signIn = await signedIn();

  await assert.rejects(signIn.signOut(), (error) => {
    assert.equal(error.name, "sign-out incomplete");
    assert.match(error.message, /^http:\/\/127\.0\.0\.1:1\/revoke: /);
    return true;
  });
  assert.equal(signIn.signedIn, false);
  assert.equal(storage.getItem(key), null);
  assert.deepEqual(assigned, []);
});

test("a page signs in at no issuer that the broker's document does not name soundly", async (t) => {
  const { deployment, issuer, assigned, tab } = await ends(t);
  const document = (more) => (broker) => ({
    ...issuer.resource(broker),
    ...more,
  });
  const refused = [
    [
      "a resource that is not the address asked at",
      { resource: document({ resource: "https://elsewhere.example" }) },
      "broker unreachable",
      /oauth-protected-resource: resource is not http/,
    ],
    [
      "a resource that is written another way",
      { resource: (broker) => document({ resource: `${broker}/` })(broker) },
      "broker unreachable",
      /resource is not http/,
    ],
    [
      "two issuers",
      {
        resource: document({
          authorization_servers: [issuer.url, "https://elsewhere.example"],
        }),
      },
      "broker unreachable",
      /authorization_servers does not hold exactly one issuer/,
    ],
    [
      "no issuer",
      { resource: document({ authorization_servers: [] }) },
      "broker unreachable",
      /authorization_servers does not hold exactly one issuer/,
    ],
    [
      "no list of issuers",
      { resource: document({ authorization_servers: undefined }) },
      "broker unreachable",
      /authorization_servers does not hold exactly one issuer/,
    ],
    [
      "an issuer that is not https",
      {
        resource: document({
          authorization_servers: ["http://issuer.example"],
        }),
      },
      "broker unreachable",
      /authorization_servers holds no https URL/,
    ],
    [
      "a document the SDK cannot read",
      { resource: document({ authorization_servers: ["not a URL"] }) },
      "broker unreachable",
      /oauth-protected-resource: it is no protected resource's metadata/,
    ],
    [
      "metadata whose issuer differs",
      { metadata: { issuer: "https://elsewhere.example" } },
      "broker unreachable",
      /has no metadata that can be read: .*/,
    ],
    [
      "metadata whose issuer has no slash where the broker's has one",
      {
        resource: document({ authorization_servers: [`${issuer.url}/`] }),
        metadata: { issuer: issuer.url },
      },
      "broker unreachable",
      /has no metadata that names it/,
    ],
    [
      "an issuer that takes other challenges than S256",
      { metadata: { code_challenge_methods_supported: ["plain"] } },
      "broker unreachable",
      /code_challenge_methods_supported has no S256/,
    ],
    [
      "an endpoint that is not https",
      {
        metadata: { authorization_endpoint: "http://issuer.example/authorize" },
      },
      "broker unreachable",
      /authorization_endpoint is not an https URL/,
    ],
    [
      "no client id and no document",
      { options: { clientDocument: undefined } },
      "sign-in needed",
      /names no client_id, and the page gave no client ID metadata document: either .*zae_tunnel\.client_id.*, or .*clientDocument/,
    ],
    [
      "an issuer that takes no client ID metadata document",
      { metadata: { client_id_metadata_document_supported: undefined } },
      "sign-in needed",
      /does not say client_id_metadata_document_supported: either .*zae_tunnel\.client_id.*, or .*clientDocument/,
    ],
  ];
  for (const [
    what,
    { resource, metadata, options },
    name,
    message,
  ] of refused) {
    deployment.resource = resource ?? document({});
    issuer.metadata = {
      registration_endpoint: `${issuer.url}/register`,
      ...metadata,
    };
    await assert.rejects(
      tab(options).signIn(),
      (error) => {
        assert.equal(error.name, name, what);
        assert.match(error.message, message, what);
        return true;
      },
      what,
    );
  }
  // Each stopped before the page went anywhere, and none registered a client.
  assert.deepEqual(assigned, []);
  assert.deepEqual(issuer.authorized, []);
  assert.deepEqual(issuer.registered, []);
  // A broker that serves the document is never read at the old path.
  assert.ok(!deployment.read.includes("/.well-known/zae-tunnel"));
});

test("a page asks for every scope the broker lists, as the client the broker's document names, where it names one", async (t) => {
  const { deployment, issuer, tab, comesBack } = await ends(t);
  deployment.resource = (broker) => {
    const document = issuer.resource(broker);
    document.scopes_supported = ["tunnels", "more"];
    document.zae_tunnel.client_id = "the-operators-registration";
    return document;
  };
  // It needs no document of its own, nor an issuer that takes one.
  issuer.metadata = {
    client_id_metadata_document_supported: undefined,
    // An issuer that does not say which challenges it takes is asked with S256.
    code_challenge_methods_supported: undefined,
  };
  const signIn = tab({ clientDocument: undefined });

  await signIn.signIn();
  await comesBack();
  assert.equal(await signIn.complete(), true);

  assert.equal(issuer.authorized[0].client_id, "the-operators-registration");
  assert.equal(issuer.authorized[0].scope, "tunnels more");
  assert.equal(issuer.authorized[0].code_challenge_method, "S256");
});

test("the broker's client id comes before the page's own document, even where the issuer takes documents", async (t) => {
  const { deployment, issuer, assigned, tab } = await ends(t);
  deployment.resource = (broker) => {
    const document = issuer.resource(broker);
    document.zae_tunnel.client_id = "the-operators-registration";
    return document;
  };

  await tab().signIn();

  assert.equal(
    new URL(assigned.pop()).searchParams.get("client_id"),
    "the-operators-registration",
  );
});

test("a token whose answer has no expires_in is held until its exp", async (t) => {
  const { issuer, signedIn, tab } = await ends(t);
  await signedIn();
  // The issuer's answer of the renewal says nothing of how long the token lasts.
  issuer.lasts = undefined;
  const signIn = tab();

  const token = await signIn.accessToken();

  // The token's `exp` is five minutes away, more than the minute before it is renewed.
  assert.equal(claimsOf(token).exp > Date.now() / 1000 + 240, true);
  assert.equal(signIn.accessToken(), token);
  assert.equal(issuer.tokenRequests.length, 2);
});

test("a page finds the issuer's metadata in MCP's order, and follows no redirect to it", async (t) => {
  const { issuer, assigned, tab } = await ends(t);
  // An issuer with no path, whose metadata is OpenID Connect's alone.
  issuer.places = ["/.well-known/openid-configuration"];
  await tab().signIn();
  assert.deepEqual(issuer.read, [
    "/.well-known/oauth-authorization-server",
    "/.well-known/openid-configuration",
  ]);
  assert.equal(new URL(assigned.pop()).pathname, "/authorize");

  // An issuer with a path, whose metadata is below it.
  issuer.url = `${issuer.url}/tenant`;
  issuer.places = ["/tenant/.well-known/openid-configuration"];
  issuer.read = [];
  await tab().signIn();
  assert.deepEqual(issuer.read, [
    "/.well-known/oauth-authorization-server/tenant",
    "/.well-known/openid-configuration/tenant",
    "/tenant/.well-known/openid-configuration",
  ]);
  assert.equal(new URL(assigned.pop()).pathname, "/tenant/authorize");

  // A redirect within the issuer's origin, which the SDK alone would follow, is not.
  issuer.redirects = true;
  await assert.rejects(tab().signIn(), {
    name: "broker unreachable",
    message: new RegExp(
      `^${issuer.url} has no metadata that can be read: .*answered with a redirect, which is not followed`,
    ),
  });
  assert.deepEqual(assigned, []);
});

test("a page takes an access token only for the broker's address, of the issuer, at sign-in and at a renewal", async (t) => {
  const { deployment, issuer, storage, key, tab, signedIn, comesBack } =
    await ends(t);
  const broker = deployment.url;
  const refused = [
    [
      { aud: "https://elsewhere.example" },
      `names another audience than ${broker}`,
    ],
    [
      { aud: [broker, "https://elsewhere.example"] },
      `names another audience than ${broker}`,
    ],
    [{ aud: undefined }, "names no audience"],
    [
      { iss: "https://elsewhere.example" },
      `is of another issuer than ${issuer.url}`,
    ],
    [{ iss: undefined }, `is of another issuer than ${issuer.url}`],
  ];
  for (const [claims, why] of refused) {
    const signIn = tab();
    await signIn.signIn();
    await comesBack();
    issuer.claims = claims;
    await assert.rejects(
      signIn.complete(),
      { name: "sign-in needed", message: `the access token ${why}` },
      JSON.stringify(claims),
    );
    assert.equal(signIn.signedIn, false);
    assert.equal(storage.getItem(key), null);
    issuer.claims = {};
  }

  // At a renewal too: the token is refused, and nothing of it is held.
  for (const [claims, why] of refused) {
    await signedIn();
    issuer.claims = claims;
    const signIn = tab();
    await assert.rejects(
      Promise.resolve().then(signIn.accessToken),
      { name: "sign-in needed", message: `the access token ${why}` },
      JSON.stringify(claims),
    );
    issuer.claims = {};
  }

  // What a client does not read may be anything: its client, `token_use` and scope.
  issuer.claims = {
    aud: [broker],
    client_id: "another-client",
    token_use: "id",
    scope: "something else",
  };
  assert.equal((await signedIn()).signedIn, true);
});

test("a page takes no answer of another issuer, nor one with no `iss` from an issuer that says it sends one", async (t) => {
  const { issuer, tab, comesBack } = await ends(t);
  issuer.answersAs = "https://elsewhere.example";
  const signIn = tab();
  await signIn.signIn();
  await comesBack();

  await assert.rejects(signIn.complete(), {
    name: "sign-in needed",
    message: `the answer is of another issuer than ${issuer.url}`,
  });
  // The code went nowhere.
  assert.deepEqual(issuer.tokenRequests, []);
  assert.equal(signIn.signedIn, false);

  // RFC 9207, section 2.4: an issuer that says it sends `iss` must.
  issuer.answersAs = null;
  await signIn.signIn();
  await comesBack();
  await assert.rejects(signIn.complete(), {
    name: "sign-in needed",
    message: `the answer does not say that it is of ${issuer.url}, which says that it would`,
  });
  assert.deepEqual(issuer.tokenRequests, []);

  // One that does not say so is taken at its word.
  issuer.metadata = {
    authorization_response_iss_parameter_supported: undefined,
  };
  const again = tab();
  await again.signIn();
  await comesBack();
  assert.equal(await again.complete(), true);
});

test("an answer that comes back after the broker named another client is no sign-in, and its code goes nowhere", async (t) => {
  const { deployment, issuer, tab, comesBack } = await ends(t);
  await tab().signIn();
  // Meanwhile the broker's operator registers a client of their own.
  deployment.resource = (broker) => {
    const document = issuer.resource(broker);
    document.zae_tunnel.client_id = "the-operators-registration";
    return document;
  };
  await comesBack();

  // The page is loaded again, and finds the answer on its address.
  await assert.rejects(tab().complete(), {
    name: "sign-in needed",
    message: "the broker's sign-in is another one now",
  });
  assert.deepEqual(issuer.tokenRequests, []);
});

test("a person the issuer refuses is told why, in the issuer's words", async (t) => {
  const { issuer, tab, comesBack } = await ends(t);
  issuer.refuses = "octocat is not admitted to the broker; ask its operator";
  const signIn = tab();
  await signIn.signIn();
  await comesBack();

  await assert.rejects(signIn.complete(), {
    name: "sign-in needed",
    message:
      "access_denied: octocat is not admitted to the broker; ask its operator",
  });
  assert.equal(location.href, PAGE);
  assert.equal(signIn.signedIn, false);
  assert.deepEqual(issuer.tokenRequests, []);
});

test("a sign-in kept by 0.1.x, which names no issuer, is no sign-in", async (t) => {
  const { issuer, storage, key, tab } = await ends(t);
  storage.setItem(
    key,
    JSON.stringify({
      signedIn: {
        refreshToken: "refresh-of-0.1",
        tokenEndpoint: `${issuer.url}/token`,
        revocationEndpoint: `${issuer.url}/revoke`,
        clientId: CLIENT,
      },
    }),
  );
  const signIn = tab();

  assert.equal(signIn.signedIn, false);
  assert.equal(await signIn.complete(), false);
  await assert.rejects(Promise.resolve().then(signIn.accessToken), {
    name: "sign-in needed",
    message: "nobody is signed in on this tab",
  });
  assert.deepEqual(issuer.tokenRequests, []);
});

test("PageSignIn keeps the API it had: its members, and the one function a Client takes", async (t) => {
  const { tab } = await ends(t);
  // As release 0.1.x has them (spec #360, decision 46): a page's author changes nothing.
  assert.deepEqual(Object.getOwnPropertyNames(PageSignIn.prototype).sort(), [
    "complete",
    "constructor",
    "signIn",
    "signOut",
    "signedIn",
  ]);
  const signIn = tab();
  assert.deepEqual(Object.keys(signIn).sort(), [
    "accessToken",
    "broker",
    "redirect",
  ]);
  assert.equal(typeof signIn.accessToken, "function");
});

test("a page checks no signature of a token: the broker's side does", async (t) => {
  const { issuer, signedIn, tab } = await ends(t);
  await signedIn();
  // A header that names RS256, and a signature that is none at all.
  issuer.claims = {};
  const forged = issuer.accessToken.bind(issuer);
  issuer.accessToken = (...args) =>
    `${forged(...args)
      .split(".")
      .slice(0, 2)
      .join(".")}.not-a-signature`;

  const token = await tab().accessToken();

  assert.match(token, /\.not-a-signature$/);
});

test("a page's client document is an https URL", async (t) => {
  const { tab } = await ends(t);
  for (const clientDocument of [
    "http://page.example/client.json",
    "https://page.example/client.json#fragment",
    "not a URL",
  ]) {
    assert.throws(() => tab({ clientDocument }), {
      name: "sign-in needed",
      message: `${JSON.stringify(clientDocument)} is not the https URL of a client ID metadata document`,
    });
  }
});

test("in a page, the issuer is another origin: the sign-in, a renewal and the sign-out cross to it", async (t) => {
  const deployment = await Deployment.start();
  const issuer = await Issuer.start();
  const app = await TestApp.start();
  deployment.mapsTo("http", app.port);
  deployment.resource = (broker) => issuer.resource(broker);
  deployment.oldDocument = false;
  const origin = await servePage(t);
  deployment.pageOrigins.push(origin);
  t.after(async () => {
    await deployment.stop();
    await issuer.stop();
    await app.stop();
  });
  const page = await openPage(t, origin);
  const ends = {
    broker: deployment.url,
    clientDocument: `${origin}/client.json`,
  };

  await Promise.all([
    page.waitForURL((url) => url.searchParams.has("code")),
    page
      .evaluate(async ({ broker, clientDocument }) => {
        const { PageSignIn } = await import("@zeroae/zae-tunnel");
        await new PageSignIn(broker, { clientDocument }).signIn();
      }, ends)
      // The page goes away meanwhile.
      .catch(() => {}),
  ]);
  assert.equal(issuer.authorized[0].client_id, `${origin}/client.json`);
  assert.equal(issuer.authorized[0].redirect_uri, `${origin}/`);

  const seen = await page.evaluate(async ({ broker, clientDocument }) => {
    const { Client, PageSignIn } = await import("@zeroae/zae-tunnel");
    const signIn = new PageSignIn(broker, { clientDocument });
    const completed = await signIn.complete();
    const client = new Client(broker, signIn.accessToken);
    const response = await client.service("home", "http").fetch("/source/8");
    await response.arrayBuffer();
    await client.close();
    // As the page loaded again finds it: it renews, across origins.
    const again = new PageSignIn(broker, { clientDocument });
    const renewed = await again.accessToken();
    await again.signOut();
    return {
      completed,
      status: response.status,
      renewed: typeof renewed,
      signedIn: again.signedIn,
      kept: sessionStorage.length,
      address: location.href,
    };
  }, ends);

  assert.deepEqual(seen, {
    completed: true,
    status: 200,
    renewed: "string",
    signedIn: false,
    kept: 0,
    // The answer is off the address, and the sign-out went nowhere.
    address: `${origin}/`,
  });
  assert.deepEqual(
    issuer.tokenRequests.map((form) => form.grant_type),
    ["authorization_code", "refresh_token"],
  );
  assert.deepEqual(issuer.revoked, [
    { token: "refresh-2", client_id: `${origin}/client.json` },
  ]);
  assert.deepEqual(deployment.logouts, []);
});

test("in a page, a renewal reads the broker's document again, and not from the browser's cache", async (t) => {
  const deployment = await Deployment.start();
  const issuer = await Issuer.start();
  deployment.resource = (broker) => issuer.resource(broker);
  deployment.oldDocument = false;
  // As a proxy in front of a broker may serve it.
  deployment.cacheControl = "max-age=3600";
  issuer.lasts = 0;
  const origin = await servePage(t);
  deployment.pageOrigins.push(origin);
  t.after(async () => {
    await deployment.stop();
    await issuer.stop();
  });
  const page = await openPage(t, origin);
  const ends = {
    broker: deployment.url,
    clientDocument: `${origin}/client.json`,
  };

  await Promise.all([
    page.waitForURL((url) => url.searchParams.has("code")),
    page
      .evaluate(async ({ broker, clientDocument }) => {
        const { PageSignIn } = await import("@zeroae/zae-tunnel");
        await new PageSignIn(broker, { clientDocument }).signIn();
      }, ends)
      // The page goes away meanwhile.
      .catch(() => {}),
  ]);
  await page.evaluate(async ({ broker, clientDocument }) => {
    const { PageSignIn } = await import("@zeroae/zae-tunnel");
    window.signIn = new PageSignIn(broker, { clientDocument });
    await window.signIn.complete();
  }, ends);
  // The page stays open, and the broker's operator registers a client of their own.
  deployment.resource = (broker) => {
    const document = issuer.resource(broker);
    document.zae_tunnel.client_id = "the-operators-registration";
    return document;
  };

  const renewal = await page.evaluate(() =>
    window.signIn.accessToken().then(
      () => "renewed",
      (error) => error.message,
    ),
  );

  assert.equal(renewal, "the broker's sign-in is another one now");
  assert.deepEqual(
    issuer.tokenRequests.map((form) => form.grant_type),
    ["authorization_code"],
  );
});

test("in a page, a revocation that the page's origin may not call leaves the sign-out incomplete, and says so", async (t) => {
  const deployment = await Deployment.start();
  const issuer = await Issuer.start();
  deployment.resource = (broker) => issuer.resource(broker);
  deployment.oldDocument = false;
  const origin = await servePage(t);
  deployment.pageOrigins.push(origin);
  t.after(async () => {
    await deployment.stop();
    await issuer.stop();
  });
  const page = await openPage(t, origin);
  const ends = {
    broker: deployment.url,
    clientDocument: `${origin}/client.json`,
  };
  await Promise.all([
    page.waitForURL((url) => url.searchParams.has("code")),
    page
      .evaluate(async ({ broker, clientDocument }) => {
        const { PageSignIn } = await import("@zeroae/zae-tunnel");
        await new PageSignIn(broker, { clientDocument }).signIn();
      }, ends)
      .catch(() => {}),
  ]);

  assert.equal(
    await page.evaluate(async ({ broker, clientDocument }) => {
      const { PageSignIn } = await import("@zeroae/zae-tunnel");
      return new PageSignIn(broker, { clientDocument }).complete();
    }, ends),
    true,
  );
  // From here, the issuer gives the page's origin no CORS headers: a page cannot read
  // what it answers.
  issuer.closed = true;

  const seen = await page.evaluate(async ({ broker, clientDocument }) => {
    const { PageSignIn } = await import("@zeroae/zae-tunnel");
    const signIn = new PageSignIn(broker, { clientDocument });
    const error = await signIn.signOut().then(
      () => undefined,
      (error) => [error.name, error.message],
    );
    return {
      error,
      signedIn: signIn.signedIn,
      kept: sessionStorage.length,
      address: location.href,
    };
  }, ends);

  assert.equal(seen.error?.[0], "sign-out incomplete");
  assert.match(seen.error[1], new RegExp(`^${issuer.url}/revoke: `));
  assert.deepEqual(
    { ...seen, error: undefined },
    { error: undefined, signedIn: false, kept: 0, address: `${origin}/` },
  );
});
