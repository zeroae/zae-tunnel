// PROTOTYPE (issue #352): the page's sign-in at a broker that names an issuer outside
// the deployment, as "What a client of ours does" has it
// (crates/zae-tunnel-issuer/PROTOTYPE.md): in Node against stand-ins for the broker and
// the issuer, and once in headless Chromium, where the issuer is another origin.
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
  return {
    deployment,
    issuer,
    assigned,
    storage,
    /** What the tab keeps. */
    kept: () => JSON.parse(storage.getItem(key)),
    /** The page's sign-in, as each load of the page makes it. */
    tab: (options) =>
      new PageSignIn(deployment.url, {
        redirect: PAGE,
        clientDocument: CLIENT,
        storage,
        ...options,
      }),
    /** The issuer signs the person in at once, and the page comes back. */
    async comesBack() {
      const back = await fetch(assigned.pop(), { redirect: "manual" });
      location.href = back.headers.get("location");
    },
  };
}

const claimsOf = (token) =>
  JSON.parse(Buffer.from(token.split(".")[1], "base64url"));

test("a page signs in at the issuer the broker names, as the client its own document names", async (t) => {
  const { deployment, issuer, assigned, tab, comesBack, kept } = await ends(t);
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
  assert.match(asked.code_challenge, /^[\w-]{43}$/);
  // RFC 8414's place answered, so no other was asked.
  assert.deepEqual(issuer.read, ["/.well-known/oauth-authorization-server"]);

  assert.equal(await signIn.complete(), true);

  // The answer is taken off the page's address, its `iss` too.
  assert.equal(location.href, PAGE);
  const [exchanged] = issuer.tokenRequests;
  assert.equal(exchanged.grant_type, "authorization_code");
  assert.equal(exchanged.client_id, CLIENT);
  assert.equal(exchanged.client_secret, undefined);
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
  // The token has no `token_use`, and neither that nor its client or scope is asked.
  const claims = claimsOf(await signIn.accessToken());
  assert.equal(claims.aud, deployment.url);
  assert.equal(claims.token_use, undefined);
  assert.deepEqual(signIn.person, { sub: "github:1", name: "octocat" });
  // The stand-in broker serves nothing at the 0.1.x path, and nothing asked it to.
  assert.deepEqual(deployment.authorized, []);
});

test("a page renews at the token endpoint it kept, as the client it works out again", async (t) => {
  const { issuer, tab, comesBack, kept } = await ends(t);
  const first = tab();
  await first.signIn();
  await comesBack();
  await first.complete();

  // The page is loaded again: it holds no access token, and renews.
  const again = tab();
  assert.equal(again.signedIn, true);
  const token = await again.accessToken();

  assert.equal(claimsOf(token).iss, issuer.url);
  assert.deepEqual(issuer.tokenRequests[1], {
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

test("a page that signs out revokes its refresh token at the issuer, and goes nowhere", async (t) => {
  const { issuer, assigned, storage, tab, comesBack } = await ends(t);
  const signIn = tab();
  await signIn.signIn();
  await comesBack();
  await signIn.complete();

  await signIn.signOut();

  assert.deepEqual(issuer.revoked, [{ token: "refresh-1", client_id: CLIENT }]);
  assert.deepEqual(assigned, []);
  assert.equal(signIn.signedIn, false);
  assert.equal(signIn.person, undefined);
  assert.equal(storage.getItem(`zae-tunnel sign-in ${signIn.broker}`), null);
  await assert.rejects(Promise.resolve().then(signIn.accessToken), {
    name: "sign-in needed",
  });
  assert.equal(await tab().complete(), false);

  // An issuer with no revocation endpoint: the tab is cleared, and that is all.
  issuer.metadata = { revocation_endpoint: undefined };
  const second = tab();
  await second.signIn();
  await comesBack();
  await second.complete();
  await second.signOut();
  assert.equal(second.signedIn, false);
  assert.equal(issuer.revoked.length, 1);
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
      "metadata whose issuer differs",
      { metadata: { issuer: "https://elsewhere.example" } },
      "broker unreachable",
      /has no metadata that names it: .*oauth-authorization-server is of another issuer/,
    ],
    [
      "an issuer that takes other challenges than S256",
      { metadata: { code_challenge_methods_supported: ["plain"] } },
      "broker unreachable",
      /code_challenge_methods_supported has no S256/,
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
    issuer.metadata = metadata ?? {};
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
  // Each stopped before the page went anywhere.
  assert.deepEqual(assigned, []);
  assert.deepEqual(issuer.authorized, []);
});

test("a page signs in as the client the broker's document names, where it names one", async (t) => {
  const { deployment, issuer, tab, comesBack } = await ends(t);
  deployment.resource = (broker) => {
    const document = issuer.resource(broker);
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
  assert.equal(issuer.authorized[0].code_challenge_method, "S256");
});

test("a page finds the issuer's metadata in MCP's order, and takes the first that names the issuer", async (t) => {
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
});

test("a page takes an access token only for the broker's address, of the issuer", async (t) => {
  const { deployment, issuer, storage, tab, comesBack } = await ends(t);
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
    assert.equal(storage.getItem(`zae-tunnel sign-in ${broker}`), null);
  }

  // What a client does not read may be anything.
  issuer.claims = {
    aud: [broker],
    client_id: "another-client",
    token_use: "id",
    scope: "something else",
  };
  const signIn = tab();
  await signIn.signIn();
  await comesBack();
  assert.equal(await signIn.complete(), true);
});

test("a page takes no answer that says it is of another issuer, and one that does not say", async (t) => {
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

  issuer.answersAs = null;
  await signIn.signIn();
  await comesBack();
  assert.equal(await signIn.complete(), true);
});

test("a person the issuer refuses is told why, in the issuer's words", async (t) => {
  const { issuer, tab, comesBack } = await ends(t);
  issuer.refuses = "octocat is in no team that this broker admits";
  const signIn = tab();
  await signIn.signIn();
  await comesBack();

  await assert.rejects(signIn.complete(), {
    name: "sign-in needed",
    message: "access_denied: octocat is in no team that this broker admits",
  });
  assert.equal(location.href, PAGE);
  assert.equal(signIn.signedIn, false);
  assert.deepEqual(issuer.tokenRequests, []);
});

test("in a page, the issuer is another origin: the sign-in, a renewal and the sign-out cross to it", async (t) => {
  const deployment = await Deployment.start();
  const issuer = await Issuer.start();
  const app = await TestApp.start();
  deployment.mapsTo("http", app.port);
  deployment.resource = (broker) => issuer.resource(broker);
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
      person: signIn.person,
      renewed: typeof renewed,
      signedIn: again.signedIn,
      kept: sessionStorage.length,
      address: location.href,
    };
  }, ends);

  assert.deepEqual(seen, {
    completed: true,
    status: 200,
    person: { sub: "github:1", name: "octocat" },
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
