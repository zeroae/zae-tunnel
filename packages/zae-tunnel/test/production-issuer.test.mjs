// The page that ships, in headless Chromium at an origin of its own, at the issuer that
// ships (ticket #378): the issuer of `crates/zae-tunnel-issuer` on AWS's emulator, the
// stand-in for GitHub, and brokers behind a stand-in for API Gateway's check, served by
// `crates/zae-tunnel/examples/issuer.rs` with no AWS. This is spec #360's decision 48 run
// again at the production issuer: what the page's trial showed at the pinned proof
// (`docs/research/2026-12-12-the-page-signs-in-through-the-mcp-sdk.md`, section 4), by the
// same steps.
//
// What rests on these tests, and what on the live run alone:
//
// - here: the issuer admits by team at sign-in and at each renewal, gives a token for the
//   one broker asked for, refuses a person of another broker's team, revokes at a
//   sign-out; the page keeps a sign-in for each broker and sends its refresh token for
//   that broker alone; and a broker's stand-in for API Gateway takes the token for its
//   own address alone, by the key the issuer publishes;
// - in the page's tests against stand-ins (`issuer.test.mjs`): that the page refuses a
//   token for another broker or of another issuer, which an issuer that works never gives;
// - on the live run alone: that API Gateway's own JWT authorizer refuses a token for one
//   broker at another before the broker's code acts. AWS's emulator verifies no signature
//   (spec #360, "The emulator's limit"), and the stand-in for it here is ours.
import assert from "node:assert/strict";
import { after, test } from "node:test";
import { closeBrowser, openPage, servePage } from "./browser.mjs";
import { cannotRun, ProductionIssuer } from "./production-issuer.mjs";

after(closeBrowser);

/** The page's own client document, which the issuer lists. */
const DOCUMENT = "https://page.example.test/client.json";

const claimsOf = (token) =>
  JSON.parse(Buffer.from(token.split(".")[1], "base64url"));

/**
 * The issuer, a broker at it that admits `team`, and a tab at a page of another origin
 * whose person is signed in at GitHub as `login`.
 */
async function ends(t, { team = "tunnel-people", login = "alice" } = {}) {
  const world = await ProductionIssuer.start();
  t.after(() => world.stop());
  const broker = await world.broker(team);
  const origin = await servePage(t);
  await world.document(DOCUMENT, `${origin}/`);
  await world.pageOrigin(origin);
  const page = await openPage(t, origin);
  await page.context().addCookies([world.signedInAtGitHub(login)]);
  return { world, broker, origin, page };
}

/**
 * What a call of the page's sign-in to `broker` gives, as a page loaded again makes it:
 * its value, or its error's name and message, and what the tab keeps.
 */
function inPage(page, broker, body) {
  return page.evaluate(
    async ({ broker, clientDocument, body }) => {
      const { Client, PageSignIn } = await import("@zeroae/zae-tunnel");
      const signIn = new PageSignIn(broker, { clientDocument });
      const kept = () =>
        JSON.parse(sessionStorage.getItem(`zae-tunnel sign-in ${broker}`));
      try {
        // biome-ignore lint/security/noGlobalEval: each test's own steps, in the page.
        const step = eval(`(async (signIn, Client) => { ${body} })`);
        const value = await step(signIn, Client);
        return {
          value,
          signedIn: signIn.signedIn,
          kept: kept(),
          at: location.href,
        };
      } catch (error) {
        return {
          error: [error.name, error.message],
          signedIn: signIn.signedIn,
          kept: kept(),
          at: location.href,
        };
      }
    },
    { broker, clientDocument: DOCUMENT, body },
  );
}

/** Signs in at `broker`: the page goes to the issuer, GitHub's stand-in and back. */
async function signIn(page, broker) {
  await Promise.all([
    page.waitForURL(
      (url) => url.searchParams.has("code") || url.searchParams.has("error"),
    ),
    // The page goes away meanwhile.
    inPage(page, broker, "await signIn.signIn();").catch(() => {}),
  ]);
  return inPage(page, broker, "return await signIn.complete();");
}

const renewals = async (world) =>
  (await world.heard()).filter(
    (heard) => heard.form.grant_type === "refresh_token",
  );

test("in a page, a person signs in at the production issuer from the broker's host alone, lists their tunnels, renews and signs out", {
  skip: cannotRun,
}, async (t) => {
  const { world, broker, origin, page } = await ends(t);
  await world.tunnel(broker, "github:1001", "desk");

  const signedIn = await signIn(page, broker);
  assert.equal(signedIn.value, true, JSON.stringify(signedIn));
  assert.equal(signedIn.at, `${origin}/`);
  const listed = await inPage(
    page,
    broker,
    `const client = new Client(${JSON.stringify(broker)}, signIn.accessToken);
       const tunnels = await client.tunnels();
       await client.close();
       return { names: tunnels.map((tunnel) => tunnel.name), token: await signIn.accessToken() };`,
  );
  assert.deepEqual(listed.value?.names, ["desk"], JSON.stringify(listed));
  const claims = claimsOf(listed.value.token);
  assert.equal(claims.iss, world.issuer);
  assert.equal(claims.aud, broker);
  assert.equal(claims.sub, "github:1001");
  assert.equal(claims.client_id, DOCUMENT);
  const taken = (await world.calls(broker)).at(-1);
  assert.equal(taken.claims?.aud, broker, JSON.stringify(taken));

  // The page loaded again holds no access token, and renews at the issuer.
  const before = (await renewals(world)).length;
  const renewed = await inPage(
    page,
    broker,
    "return await signIn.accessToken();",
  );
  assert.equal(typeof renewed.value, "string", JSON.stringify(renewed));
  assert.equal(claimsOf(renewed.value).aud, broker);
  const after = (await renewals(world)).slice(before);
  assert.deepEqual(
    after.map((heard) => heard.status),
    [200],
  );

  // Signing out revokes the refresh token at the issuer, which refuses it from then on,
  // and leaves the browser's sign-in as it is: the page goes nowhere.
  const { refreshToken } = renewed.kept.signedIn;
  const signedOut = await inPage(page, broker, "await signIn.signOut();");
  assert.deepEqual(
    { ...signedOut, value: undefined },
    { value: undefined, signedIn: false, kept: null, at: `${origin}/` },
  );
  const revoked = (await world.heard()).filter(
    (heard) => heard.path === "/revoke",
  );
  assert.deepEqual(
    revoked.map((heard) => [heard.form.token, heard.status]),
    [[refreshToken, 200]],
  );
  const refused = await fetch(`${world.issuer}/token`, {
    method: "POST",
    body: new URLSearchParams({
      grant_type: "refresh_token",
      refresh_token: refreshToken,
      client_id: DOCUMENT,
    }),
  });
  assert.equal(refused.status, 400);
  assert.equal((await refused.json()).error, "invalid_grant");
});

test("in a page, a person the production issuer does not admit reads who they are and whom to ask", {
  skip: cannotRun,
}, async (t) => {
  const { world, broker, origin, page } = await ends(t, { login: "bob" });

  const refused = await signIn(page, broker);

  assert.deepEqual(refused, {
    error: [
      "sign-in needed",
      `access_denied: bob is not admitted to ${broker}; ask its operator`,
    ],
    signedIn: false,
    kept: null,
    at: `${origin}/`,
  });
  const given = (await world.heard()).filter(
    (heard) => heard.path === "/token",
  );
  assert.deepEqual(given, []);
});

test("in a page, a renewal while GitHub does not answer keeps the sign-in and is tried again, and off the team sign-in is needed", {
  skip: cannotRun,
}, async (t) => {
  const { world, broker, origin, page } = await ends(t);
  const signedIn = await signIn(page, broker);
  assert.equal(signedIn.value, true, JSON.stringify(signedIn));

  // GitHub cannot be asked: the renewal fails as the issuer could not answer it, the
  // sign-in is kept, and the page goes nowhere.
  await world.githubAnswers("silent");
  const waiting = await inPage(
    page,
    broker,
    "return await signIn.accessToken();",
  );
  assert.equal(
    waiting.error?.[0],
    "broker unreachable",
    JSON.stringify(waiting),
  );
  assert.ok(
    waiting.error[1].startsWith(`${world.issuer} could not be asked`),
    waiting.error[1],
  );
  assert.deepEqual(
    { signedIn: waiting.signedIn, kept: waiting.kept, at: waiting.at },
    { signedIn: true, kept: signedIn.kept, at: `${origin}/` },
  );

  // It tries again once GitHub answers, with the same sign-in.
  await world.githubAnswers("as-github");
  const renewed = await inPage(
    page,
    broker,
    "return await signIn.accessToken();",
  );
  assert.equal(typeof renewed.value, "string", JSON.stringify(renewed));

  // Taken off the team at GitHub: the next renewal is refused, and sign-in is needed.
  await world.takeOff("tunnel-people", "alice");
  const removed = await inPage(
    page,
    broker,
    "return await signIn.accessToken();",
  );
  assert.equal(removed.error?.[0], "sign-in needed", JSON.stringify(removed));
  assert.deepEqual(
    { signedIn: removed.signedIn, kept: removed.kept, at: removed.at },
    { signedIn: false, kept: null, at: `${origin}/` },
  );

  // Put back, they sign in again from the host alone.
  await world.putOn("tunnel-people", "alice");
  const again = await signIn(page, broker);
  assert.equal(again.value, true, JSON.stringify(again));
});

test("in a page, two brokers on one issuer admit their own teams, and each sign-in is for its own broker", {
  skip: cannotRun,
}, async (t) => {
  const { world, broker: first, page } = await ends(t, { login: "alice" });
  const second = await world.broker("lab-people");

  // A member of the first broker's team alone gets no token for the second.
  const refused = await signIn(page, second);
  assert.deepEqual(refused.error, [
    "sign-in needed",
    `access_denied: alice is not admitted to ${second}; ask its operator`,
  ]);

  // A member of both teams signs in to each, in one tab: two sign-ins.
  await page.context().addCookies([world.signedInAtGitHub("dana")]);
  for (const broker of [first, second]) {
    const signedIn = await signIn(page, broker);
    assert.equal(signedIn.value, true, JSON.stringify(signedIn));
  }
  const held = async (broker) =>
    (await inPage(page, broker, "return null;")).kept.signedIn.refreshToken;
  assert.notEqual(await held(first), await held(second));

  // Each token the page takes for a broker names that broker, and the refresh token it
  // sends for one broker is that broker's own.
  for (const [broker, other] of [
    [first, second],
    [second, first],
  ]) {
    const own = await held(broker);
    const others = await held(other);
    const before = (await renewals(world)).length;
    const token = await inPage(
      page,
      broker,
      "return await signIn.accessToken();",
    );
    assert.equal(claimsOf(token.value).aud, broker, JSON.stringify(token));
    const sent = (await renewals(world))
      .slice(before)
      .map((heard) => heard.form.refresh_token);
    assert.deepEqual(sent, [own]);
    assert.ok(!sent.includes(others));
  }

  // The stand-in for API Gateway at the second broker takes no token of the first's.
  // That API Gateway itself refuses it rests on the live run (this file's header).
  const firsts = await inPage(
    page,
    first,
    "return await signIn.accessToken();",
  );
  const atSecond = await fetch(`${second}/tunnels`, {
    headers: { authorization: `Bearer ${firsts.value}` },
  });
  assert.equal(atSecond.status, 401);
});
