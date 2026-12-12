# The page signs in through the MCP SDK: the trial of #373

What the trial of spec #360's decision 48 found for the page, in ticket #373 ("A page signs in from the host alone, through the MCP SDK's helpers"): point by point, what the official MCP TypeScript SDK, `@modelcontextprotocol/client` 2.5.0, does in `PageSignIn`, what stays our code and why, what the browser build grows by, and the recipe and result of the run against the proof's own issuer at `59d1574`. Point 3 of the decision is `rmcp`'s, the command line's (#372), and is not the page's.

Everything here was run on 2026-12-12, on Linux arm64, with this branch's build of `packages/zae-tunnel`. No AWS was used; the only requests outside this machine were to the public OpenID Connect document of the test deployment's user pool, with no credentials (section 5).

## Summary

| Point of decision 48                                                                                                               | Result for the page                                                                                                                                                                                                                                                                                                                                               |
| ---------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1. Signs in, renews and signs out through the SDK's code, from the host alone, with its own client document                        | Passed, in headless Chromium with the issuer on another origin: against the proof's JS issuer fixture in every pull request's tests (`packages/zae-tunnel/test/issuer.test.mjs`), and once against the proof's Rust issuer and its GitHub fixture at `59d1574` (section 4). Revocation stays our code: the SDK has none.                                          |
| 2. Each check holds by a test that fails without it                                                                                | Passed: each check below was broken in the build once, and its tests failed (section 2).                                                                                                                                                                                                                                                                          |
| 4. `PageSignIn`'s API and what a tab keeps do not change; the bundle's growth is measured; the SDK is the first runtime dependency | `PageSignIn`'s methods are unchanged, and it takes one more option, `clientDocument`. What a tab keeps gains `issuer` and `addresses`, as decision 52 has it. The SDK is the package's one entry in `dependencies`, at exactly `2.5.0`. The browser build's JavaScript grows from 15.1 KB to 70.6 KB gzipped, and with the WebAssembly core by 13.3% (section 3). |

## 1. What the SDK does, and what stays ours

`PageSignIn` calls five of the SDK's lower-level operations, through `packages/zae-tunnel/src/mcp-oauth.ts`, and never `auth()`:

| Step                              | The SDK's operation                                                               | Ours around it                                                                                                                                                                                               |
| --------------------------------- | --------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| RFC 9728's document at the broker | `discoverOAuthProtectedResourceMetadata`                                          | The answer that counts as the document (a `200` holding `resource`), the fallback to `/.well-known/zae-tunnel`, `resource` equal to the address asked at, exactly one issuer, `https` unless on this machine |
| The issuer's metadata             | `discoverAuthorizationServerMetadata`, in MCP's order, with its check of `issuer` | `issuer` exactly equal (the SDK also takes one with no slash where the broker's has one); the endpoints `https`; `S256`                                                                                      |
| The authorization request         | `startAuthorization`, with its PKCE challenge                                     | The client id's order; every scope of `scopes_supported`; `resource` as the broker's address, with no slash added                                                                                            |
| The code's exchange               | `exchangeAuthorization`, with RFC 9207's check of `iss`                           | The issuer the sign-in was sent to; the token's `aud` and `iss`                                                                                                                                              |
| A renewal                         | `refreshAuthorization`                                                            | The client id and issuer worked out again; the token's `aud` and `iss`; only `invalid_grant` is "sign-in needed", anything else keeps the sign-in                                                            |
| Signing out                       | none                                                                              | Revocation (RFC 7009) and the end of the browser's sign-in where the broker lists return addresses, as before                                                                                                |

Where the SDK differs from what our clients do, and how the page meets it:

- **It follows a redirect within one origin.** Its `fetch` wrapper follows a redirect that keeps the origin and the method. The `fetch` the page gives it refuses any redirect, so none is followed (decision 49, point 2).
- **Its OpenID Connect schema drops members it does not name.** `discoverAuthorizationServerMetadata` reads an OpenID Connect document with a `zod` object that strips `revocation_endpoint` and `end_session_endpoint`. The page reads those two from the same document as it came, which its `fetch` keeps.
- **It has no revocation.** The page keeps its own request to `revocation_endpoint`.
- **RFC 9207.** `exchangeAuthorization` refuses an answer with no `iss` from an issuer whose metadata says `authorization_response_iss_parameter_supported: true`, as the RFC's section 2.4 requires. The spec's decision 49, point 6, said only that an `iss` is checked where there is one. The page keeps the SDK's rule, which the chief of staff for E2 agreed to on 2026-12-12, and the command line's ticket, #372, is told so.
- **It would register a client, take the first of several issuers, and start a new sign-in when a renewal fails.** These are `auth()`'s, which the page does not call.

## 2. The checks, each red once

Each check was broken in the built `dist/sign-in.js`, one at a time, and the page's three sign-in suites were run (`test/sign-in.test.mjs`, `test/issuer.test.mjs`, `test/browser.test.mjs`). Every one failed at least one test, named here by its title:

| Check broken                                                   | Tests that failed                                                                                                                                             |
| -------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| The token's `aud`                                              | "a page takes an access token only for the broker's address, of the issuer, at sign-in and at a renewal" and two more                                         |
| The token's `iss`                                              | the same, and its own-pool twin                                                                                                                               |
| Exactly one issuer                                             | "a page signs in at no issuer that the broker's document does not name soundly"                                                                               |
| No registration request, where the issuer offers one           | the same                                                                                                                                                      |
| The old path where the standard path gives no document         | 11, all of the own pool's                                                                                                                                     |
| Never the old path where the standard path gives one           | 4, among them "at a broker of this release, the page reads RFC 9728's document and never the old one"                                                         |
| A renewal answered `503` or `500` keeps the sign-in            | "a renewal the issuer could not answer keeps the sign-in, starts none, and can be tried again; invalid_grant ends it"                                         |
| `invalid_grant` ends the sign-in                               | the same                                                                                                                                                      |
| A 0.1.x value is no sign-in                                    | "a sign-in kept by 0.1.x, which names no issuer, is no sign-in", and its own-pool twin                                                                        |
| No redirect followed                                           | "a page finds the issuer's metadata in MCP's order, and follows no redirect to it"                                                                            |
| The `iss` of the answer                                        | "a page takes no answer of another issuer, nor one with no `iss` from an issuer that says it sends one"                                                       |
| Every scope                                                    | "a page asks for every scope the broker lists, …"                                                                                                             |
| The client id's order                                          | "the broker's client id comes before the page's own document, even where the issuer takes documents"                                                          |
| `S256`, `resource` equal to the address, the endpoints `https` | "a page signs in at no issuer that the broker's document does not name soundly", and "an endpoint of the user pool that is not https is a broker unreachable" |
| `resource` sent                                                | 12                                                                                                                                                            |
| A revocation that fails says so                                | 3, among them "in a page, a revocation that the page's origin may not call leaves the sign-out incomplete, and says so"                                       |
| The tab is cleared first                                       | 8                                                                                                                                                             |
| A token's `exp` where the answer has no `expires_in`           | "a token whose answer has no expires_in is held until its exp"                                                                                                |
| `PageSignIn`'s members, as 0.1.x has them (a getter added)     | "PageSignIn keeps the API it had: its members, and the one function a Client takes"                                                                           |
| No signature checked (a check added)                           | "a page checks no signature of a token: the broker's side does"                                                                                               |

## 3. The browser build

Measured with esbuild 0.28.2, bundling `dist/browser.js` for the browser, minified, with `node:` modules left out, and with `gzip -9`. "Before" is `main` at `4eabef1`.

|                                     | Before    | After     | Growth     |
| ----------------------------------- | --------- | --------- | ---------- |
| JavaScript, minified                | 45,485 B  | 255,128 B | +209,643 B |
| JavaScript, gzipped                 | 15,134 B  | 70,571 B  | +55,437 B  |
| `core.wasm`, gzipped                | 400,962 B | 400,962 B | none       |
| JavaScript and `core.wasm`, gzipped | 416,096 B | 471,533 B | +13.3%     |

`dist/mcp-oauth.js`, the SDK's part as the package ships it, is 206,555 B minified and 54,773 B gzipped. About half of it is `zod`, which the SDK's discovery reads every document with. Its licences are beside it, in `dist/mcp-oauth.licenses.txt`: `@modelcontextprotocol/client` and `@modelcontextprotocol/core` under Apache-2.0, and `pkce-challenge` and `zod` under MIT.

How it ships: the build bundles `mcp-oauth.ts`, and the part of the SDK it reaches, in place of tsc's copy (`packages/zae-tunnel/bundle-sdk.mjs`), so a page with no bundler loads the package as before, with the one name in its import map. The SDK is in the package's `dependencies` at exactly `2.5.0`, which says which SDK the shipped code is, and installs it for a program in Node too, which does not use it. The chief of staff for E2 chose this on 2026-12-12.

## 4. The run against the proof's Rust issuer

**Recipe.** The proof's own test, `crates/zae-tunnel-issuer/tests/command_line.rs` at `59d1574`, starts the issuer behind axum, the GitHub fixture and AWS's emulator, and calls a Node program at each step, through its hook `ZAE_TUNNEL_PROOF_MCP_SDK`, with the broker's, the issuer's and GitHub's addresses. The trial gave the hook a driver of its own, which serves this branch's `dist` at a page origin of its own and drives it in headless Chromium.

1. `git archive 59d1574 | tar -x -C <snapshot>`: a disposable copy of the source, with no git and no change to this repository.
2. In the copy, change the test's wiring alone (Appendix A): list the page's client document at the issuer, with its exact redirect, and give the page's origin the CORS headers that API Gateway's setting would. The issuer, its admission and the GitHub fixture are as pinned.
3. With AWS's emulator installed (`scripts/install-aws-emulator.sh`, version 1.0.1020 at the pin and on `main`), and `pnpm --filter @zeroae/zae-tunnel build` run on this branch:

   ```sh
   cd <snapshot>
   ZAE_TUNNEL_PAGE_PACKAGE=<this branch>/packages/zae-tunnel \
   ZAE_TUNNEL_PROOF_MCP_SDK=<the driver of Appendix B> \
     cargo test --locked -p zae-tunnel-issuer --test command_line -- --nocapture
   ```

**Result.** It passed. The test's own command-line steps ran first, as at the pin; then the page's, each a process of its own while the test changed the GitHub fixture:

```text
page trial, sign-in: signed in from the broker's host alone through http://127.0.0.1:34259, as https://clients.example.test/documents/page.json: aud http://127.0.0.1:36857, sub github:1001
page trial, sign-in: renewed at the issuer through the SDK's refreshAuthorization: [{"path":"/token","grant":"refresh_token","status":200}], the same tokens, within the issuer's retry window
page trial, github-down: GitHub down: broker unreachable: http://127.0.0.1:34259 could not be asked at http://127.0.0.1:34259/token: temporarily_unavailable: membership could not be checked; try again; the sign-in is kept, and no sign-in started
page trial, renew: renewed once GitHub answered again, with the same sign-in
page trial, renew: signed out: the tab keeps nothing, the page stayed, and the issuer now refuses the refresh token: 400 invalid_grant
page trial, renew: signed in from the broker's host alone through http://127.0.0.1:34259, as https://clients.example.test/documents/page.json: aud http://127.0.0.1:36857, sub github:1001
page trial, removed: taken off the team: sign-in needed: invalid_grant: the sign-in has ended; sign in again; the tab is signed out
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 14.61s
```

So the page signed in from the broker's address alone at the Rust issuer, through GitHub's fixture, as its own client document; renewed; kept its sign-in and started none while GitHub could not be asked; signed out, after which the issuer refused the revoked refresh token; signed in again; and, taken off the team, was told that sign-in is needed. A renewal within the library's retry window of 30 seconds is answered with the tokens it gave last, as the proof found (`PROTOTYPE.md` at `59d1574`), so the trial checks that the refresh grant reached the issuer and was answered `200`, and not that the token is a new one.

The production issuer is #378's to run the same tests against.

## 5. Cognito's own metadata, from a page

At a 0.1.x broker, and at a broker of this release at the construct's own pool, the page reads the endpoints from the user pool's OpenID Connect document (decision 50). Asked on 2026-12-12 with no credentials, for the test deployment's pool, `https://cognito-idp.us-east-1.amazonaws.com/<pool id>/.well-known/openid-configuration`:

- answers `200`, with `access-control-allow-origin: *`, and its preflight allows the `mcp-protocol-version` header that the SDK sends;
- lists `end_session_endpoint`, the pool's `/logout`, and `revocation_endpoint`, `code_challenge_methods_supported: ["S256"]`, and `token_endpoint_auth_methods_supported` with only `client_secret_basic` and `client_secret_post`. A public client sends its `client_id` all the same: the SDK falls back to it with no secret;
- answers `400` at RFC 8414's two places for an issuer with a path, which the SDK passes over to the next.

Whether a renewal at the pool takes the `resource` that the token request now carries is not measured: RFC 6749 has a server ignore a parameter it does not know, and the live run of spec #360 covers the pool.

## Appendix A: the trial's wiring of the proof's test

```diff
--- a/crates/zae-tunnel-issuer/tests/command_line.rs
+++ b/crates/zae-tunnel-issuer/tests/command_line.rs
@@ -29,6 +29,11 @@
 };
 
 const CLI: &str = "https://clients.example.test/documents/cli.json";
+// TRIAL WIRING (#373): the page's own client document, and the origin it is served at.
+const PAGE_DOCUMENT: &str = "https://clients.example.test/documents/page.json";
+fn page_origin() -> String {
+    std::env::var("ZAE_TUNNEL_PROOF_PAGE_ORIGIN").unwrap_or_else(|_| "http://127.0.0.1:47613".to_owned())
+}
 const ALICE: u64 = 1001;
 const TEAM: u64 = 501;
 
@@ -36,6 +41,31 @@
 async fn issuer(
     State(issuer): State<Arc<Issuer>>,
     request: axum::extract::Request,
+) -> axum::response::Response {
+    // TRIAL WIRING (#373): what API Gateway's CORS setting gives the page's origin.
+    let page = page_origin();
+    if request.method() == http::Method::OPTIONS {
+        return (
+            StatusCode::NO_CONTENT,
+            [
+                ("access-control-allow-origin", page.as_str()),
+                ("access-control-allow-methods", "GET,POST"),
+                ("access-control-allow-headers", "content-type,accept,mcp-protocol-version"),
+            ],
+        )
+            .into_response();
+    }
+    let mut answer = issuer_answer(issuer, request).await.into_response();
+    answer.headers_mut().insert(
+        "access-control-allow-origin",
+        http::HeaderValue::from_str(&page).unwrap(),
+    );
+    answer
+}
+
+async fn issuer_answer(
+    issuer: Arc<Issuer>,
+    request: axum::extract::Request,
 ) -> impl IntoResponse {
     let (parts, body) = request.into_parts();
     let body = axum::body::to_bytes(body, 1 << 20).await.unwrap();
@@ -114,10 +144,30 @@
         at_browser: ALICE,
         app: app_public,
         proofs: 0,
-        documents: HashMap::from([(
-            "cli.json".to_owned(),
-            (200, "application/json".to_owned(), document.to_string()),
-        )]),
+        documents: HashMap::from([
+            (
+                "cli.json".to_owned(),
+                (200, "application/json".to_owned(), document.to_string()),
+            ),
+            // TRIAL WIRING (#373): the page's document, with its exact redirect.
+            (
+                "page.json".to_owned(),
+                (
+                    200,
+                    "application/json".to_owned(),
+                    json!({
+                        "client_id": PAGE_DOCUMENT,
+                        "client_name": "zae-tunnel page (trial)",
+                        "redirect_uris": [format!("{}/", page_origin())],
+                        "grant_types": ["authorization_code", "refresh_token"],
+                        "response_types": ["code"],
+                        "token_endpoint_auth_method": "none",
+                        "scope": "tunnels",
+                    })
+                    .to_string(),
+                ),
+            ),
+        ]),
         fetched: HashMap::new(),
     }));
     let github = world::serve(Arc::clone(&world)).await;
@@ -130,7 +180,7 @@
 
     let policy: Policy = serde_json::from_value(json!({
         "resources": [{"address": broker_address, "organization": "zae-proof", "teams": ["tunnel-a"]}],
-        "clients": {"documents": [CLI]},
+        "clients": {"documents": [CLI, PAGE_DOCUMENT]},
         // A minute and a second: the client renews a minute early, so a second later.
         "access_token_seconds": 61,
     }))
@@ -171,9 +221,13 @@
         "bearer_methods_supported": ["header"],
         "zae_tunnel": {"build": "stand-in", "addresses": [broker_address]},
     });
+    // TRIAL WIRING (#373): with the CORS header API Gateway gives the page's origin.
+    let page = page_origin();
     let router = Router::new().route(
         "/.well-known/oauth-protected-resource",
-        get(move || async move { Json(resource) }),
+        get(move || async move {
+            ([("access-control-allow-origin", page)], Json(resource))
+        }),
     );
     tokio::spawn(async move { axum::serve(broker_socket, router).await.unwrap() });
```

## Appendix B: the driver

```js
// The trial of #373 against the proof's own issuer (59d1574): run by the proof's
// `tests/command_line.rs` in place of its MCP SDK runner, through the same hook,
// ZAE_TUNNEL_PROOF_MCP_SDK. It drives a page in headless Chromium, at an origin of its
// own, that loads this branch's built package and signs in with `PageSignIn`. Each step
// is a process of its own; the state file carries the tab's sessionStorage between them
// while the Rust test changes the stand-in for GitHub.
import assert from "node:assert/strict";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { extname, join, normalize } from "node:path";

const PACKAGE = process.env.ZAE_TUNNEL_PAGE_PACKAGE;
const DIST = join(PACKAGE, "dist/");
const { chromium } = createRequire(join(PACKAGE, "package.json"))(
  "playwright-core",
);
const ORIGIN =
  process.env.ZAE_TUNNEL_PROOF_PAGE_ORIGIN ?? "http://127.0.0.1:47613";
const DOCUMENT = "https://clients.example.test/documents/page.json";

const [broker, issuer, github, mode, stateFile] = process.argv.slice(2);
const saved = existsSync(stateFile)
  ? JSON.parse(readFileSync(stateFile, "utf8"))
  : {};
const say = (line) => console.log(`page trial, ${mode}: ${line}`);

const PAGE = `<!doctype html><meta charset="utf-8"><title>trial</title>
<script type="importmap">{ "imports": { "@zeroae/zae-tunnel": "/dist/browser.js" } }</script>`;
const server = createServer(async (request, response) => {
  const { pathname } = new URL(request.url, ORIGIN);
  if (!pathname.startsWith("/dist/")) {
    response.writeHead(200, { "content-type": "text/html" });
    return response.end(PAGE);
  }
  const file = normalize(join(DIST, pathname.slice("/dist/".length)));
  try {
    if (!file.startsWith(DIST)) throw new Error("outside");
    const body = await readFile(file);
    const type =
      { ".js": "text/javascript", ".wasm": "application/wasm" }[
        extname(file)
      ] ?? "application/octet-stream";
    response.writeHead(200, { "content-type": type });
    response.end(body);
  } catch {
    response.writeHead(404);
    response.end();
  }
});
const { port } = new URL(ORIGIN);
await new Promise((resolve) =>
  server.listen(Number(port), "127.0.0.1", resolve),
);
const browser = await chromium.launch();
const page = await browser.newPage();
const errors = [];
page.on("pageerror", (error) => errors.push(error));
const visited = [];
// Each address the tab is sent to, redirects included.
page.on("request", (request) => {
  if (request.isNavigationRequest())
    visited.push(new URL(request.url()).origin);
});
// What the page asked the issuer's token and revocation endpoints, and how each answered.
const asked = [];
page.on("response", async (response) => {
  const request = response.request();
  const url = new URL(request.url());
  if (url.origin !== issuer || request.method() !== "POST") return;
  const form = Object.fromEntries(
    new URLSearchParams(request.postData() ?? ""),
  );
  asked.push({
    path: url.pathname,
    grant: form.grant_type,
    status: response.status(),
  });
});
await page.goto(`${ORIGIN}/`);
// The tab as the last step left it.
await page.evaluate((items) => {
  for (const [key, value] of Object.entries(items)) {
    sessionStorage.setItem(key, value);
  }
}, saved.session ?? {});

const ends = { broker, clientDocument: DOCUMENT };
const claimsOf = (token) =>
  JSON.parse(Buffer.from(token.split(".")[1], "base64url"));
/** What a call of the page gives: its value, or its error's name and message. */
const run = (body) =>
  page.evaluate(
    async ({ ends, body }) => {
      const { PageSignIn } = await import("@zeroae/zae-tunnel");
      const signIn = new PageSignIn(ends.broker, {
        clientDocument: ends.clientDocument,
      });
      try {
        // biome-ignore lint/security/noGlobalEval: the trial's own steps.
        const value = await eval(`(async (signIn) => { ${body} })`)(signIn);
        return { value, signedIn: signIn.signedIn };
      } catch (error) {
        return {
          error: [error.name, error.message],
          signedIn: signIn.signedIn,
        };
      }
    },
    { ends, body },
  );
const kept = () =>
  page.evaluate(() => Object.fromEntries(Object.entries(sessionStorage)));

/** Signs in: the page goes to the issuer, GitHub's stand-in and back, with a code. */
async function signIn() {
  visited.length = 0;
  await Promise.all([
    page.waitForURL((url) => url.searchParams.has("code"), { timeout: 20_000 }),
    run("await signIn.signIn();").catch(() => {}),
  ]);
  assert.ok(visited.includes(issuer), `the page went to ${issuer}: ${visited}`);
  assert.ok(
    visited.includes(new URL(github).origin),
    `the page went to GitHub's stand-in: ${visited}`,
  );
  const completed = await run(
    "return [await signIn.complete(), location.href];",
  );
  assert.deepEqual(
    completed.value,
    [true, `${ORIGIN}/`],
    JSON.stringify(completed),
  );
  const first = await run("return await signIn.accessToken();");
  const claims = claimsOf(first.value);
  assert.equal(claims.iss, issuer);
  assert.equal(claims.aud, broker);
  assert.equal(claims.sub, "github:1001");
  assert.equal(claims.client_id, DOCUMENT);
  say(
    `signed in from the broker's host alone through ${issuer}, as ${claims.client_id}: aud ${claims.aud}, sub ${claims.sub}`,
  );
  return first.value;
}

const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
try {
  if (mode === "sign-in") {
    const first = await signIn();
    // The token lasts 61 seconds, and is renewed a minute early.
    await pause(1500);
    asked.length = 0;
    const renewed = await run("return await signIn.accessToken();");
    assert.equal(typeof renewed.value, "string", JSON.stringify(renewed));
    assert.equal(claimsOf(renewed.value).aud, broker);
    assert.deepEqual(asked, [
      { path: "/token", grant: "refresh_token", status: 200 },
    ]);
    // Within its retry window of 30 seconds the library answers with what it gave last.
    say(
      `renewed at the issuer through the SDK's refreshAuthorization: ${JSON.stringify(asked)}, ${renewed.value === first ? "the same tokens, within the issuer's retry window" : "a new token"}`,
    );
  } else if (mode === "github-down") {
    const before = await kept();
    const waiting = await run("return await signIn.accessToken();");
    assert.equal(
      waiting.error?.[0],
      "broker unreachable",
      JSON.stringify(waiting),
    );
    assert.equal(waiting.signedIn, true);
    assert.deepEqual(await kept(), before, "the sign-in is kept as it was");
    assert.equal(new URL(page.url()).origin, ORIGIN, "no sign-in was started");
    say(
      `GitHub down: ${waiting.error.join(": ")}; the sign-in is kept, and no sign-in started`,
    );
  } else if (mode === "renew") {
    const back = await run("return await signIn.accessToken();");
    assert.equal(typeof back.value, "string", JSON.stringify(back));
    say("renewed once GitHub answered again, with the same sign-in");
    // Signing out revokes the refresh token at the issuer, and the page stays.
    const [key] = Object.keys(await kept());
    const { refreshToken } = JSON.parse((await kept())[key]).signedIn;
    asked.length = 0;
    const out = await run("await signIn.signOut(); return location.href;");
    assert.deepEqual(asked, [
      { path: "/revoke", grant: undefined, status: 200 },
    ]);
    assert.deepEqual(
      out,
      { value: `${ORIGIN}/`, signedIn: false },
      JSON.stringify(out),
    );
    assert.deepEqual(await kept(), {});
    const reuse = await fetch(`${issuer}/token`, {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({
        grant_type: "refresh_token",
        refresh_token: refreshToken,
        client_id: DOCUMENT,
        resource: broker,
      }),
    });
    const refused = await reuse.json();
    assert.equal(reuse.status, 400, JSON.stringify(refused));
    say(
      `signed out: the tab keeps nothing, the page stayed, and the issuer now refuses the refresh token: ${reuse.status} ${refused.error}`,
    );
    // Signed in again, for the next step.
    await signIn();
  } else if (mode === "removed") {
    await pause(1500);
    const refused = await run("return await signIn.accessToken();");
    assert.equal(refused.error?.[0], "sign-in needed", JSON.stringify(refused));
    assert.equal(refused.signedIn, false);
    say(
      `taken off the team: ${refused.error.join(": ")}; the tab is signed out`,
    );
  } else {
    assert.fail(`no mode ${mode}`);
  }
  assert.deepEqual(errors, []);
  saved.session = await kept();
  writeFileSync(stateFile, JSON.stringify(saved), { mode: 0o600 });
} finally {
  await browser.close();
  server.closeAllConnections();
  server.close();
}
```
