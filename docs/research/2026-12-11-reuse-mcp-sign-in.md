# Reusing MCP sign-in code for the command line, a page and the broker (issue #356)

Issue #356 asked whether the first proof can reuse an MCP sign-in implementation that exists (its OAuth, discovery and client registration code, with GitHub signed in through on demand) for the command line, a page in a browser and the broker's routes as they are, in a Lambda with nothing that runs all month, or whether a thin issuer of ours is what is left. The owner's answer of 2026-12-11 sets the scope: "Reuse MCP sign-in; the existing tunnel CLI and browser are enough". No MCP endpoint, tool or registry listing is weighed here. This note holds what was read and tried on 2026-12-11, at `259ea9c` of `main`. The words are the glossary's: an **issuer** signs the tokens a broker takes, and an **address** is a broker's URL at a host of its own.

Every claim is marked. **Read** means read in the published package or the page named, at the version given. **Tried** means run on this machine on loopback on 2026-12-11, with no network beyond the package registry, no AWS and no GitHub. **Inferred** means it follows from what was read and was not run. Nothing was deployed, registered or changed anywhere, and no product code was changed.

Three kinds of reuse are kept apart throughout:

- **Adopting a standard**: our code speaks the protocol and no code is taken.
- **Calling a library**: a published package does the work through its documented interface.
- **Adapting an example**: code that the library's authors publish as a sample, copied and changed, which is ours to own from then on.

## Answer

**MCP's SDKs hold reusable sign-in code for a client and none for an issuer. The issuer's side is found in a general OAuth library, `oidc-provider`, which already implements every standard the map asks for and ran the contract's token on loopback. So reuse is possible on both sides, by two different libraries, and neither is bound to an MCP transport.**

1. **The client's side, Rust.** `rmcp` 3.13.0's `auth` feature is a sign-in state machine that takes a base URL and needs no MCP session. It reads RFC 9728's document, finds the issuer's metadata, sends `resource` on the authorization request, the code exchange and every renewal, checks `iss` on the redirect, and picks a client id in MCP's order. Read [R1] to [R6]. It is built on the `oauth2` crate at 5.0, which `zae-tunnel-client` already calls at 5.0.0 for the same grant. Read [R7], [Z1]. So in Rust the choice is between calling `rmcp` and adopting the same standards on the crate we already have.
2. **The client's side, a page.** `@modelcontextprotocol/client` 2.5.0 exports its sign-in as plain functions that take a URL and a `fetch`, usable with no transport. Read [T1], [T2]. `oauth4webapi` 3.8.9 covers the same standards and more (the device grant, revocation) in one file with no dependency. Read [W1]. Tried against the issuer below for discovery, PKCE, the `iss` check, the exchange and a renewal with `resource`.
3. **The issuer's side.** Neither MCP SDK supplies one. `rmcp` has only the client. The TypeScript SDK's version 2 server package has no authorization server at all, and version 1's is a set of Express routes around an interface whose every method (codes, tokens, signing, storage) the implementer writes. Read [T3], [T4]. `oidc-provider` 9.16.1 is a certified OpenID provider library, MIT, with three dependencies. It implements RFC 8414 and OpenID discovery, PKCE, RFC 8707 with a JWT access token whose `aud` is the `resource`, RFC 9207, the device grant, revocation, a loopback redirect at any port, a client ID metadata document (draft 03, marked experimental) and signing by a key held elsewhere such as KMS (marked experimental). Read [O1] to [O8].
4. **Tried on loopback.** With about 30 lines of configuration `oidc-provider` served both metadata documents with `client_id_metadata_document_supported: true`, took a public client at a loopback port it had not listed, issued an RS256 `at+jwt` whose `aud` was the address sent as `resource` and whose `sub` was the one our hook returned, renewed it, and answered `invalid_grant` at the next renewal once our hook said the person was gone. It refused a `resource` it was not told of. A stand-in for a KMS key signed RS256 through the external-key interface and the published key verified the token. Tried [L1], [L2].
5. **What it does not do, and what stays ours.** No library read asks GitHub about a team. `oidc-provider` gives the two places to do it (the sign-in pages, which the deployment writes, and `findAccount`, which it calls at every renewal). The sign-in through GitHub, the team check, a DynamoDB adapter, the Lambda's entry point and the cookie keys are ours, and none comes with the package. Read [O4], [O5], [O9].
6. **The other leads fall.** Cloudflare's provider is bound to Workers and its key-value store and gives opaque tokens. FastMCP's proxy signs with HS256, which API Gateway's JWT authorizer cannot check, binds its audience to the one MCP path it serves, and its GitHub provider asks only who the person is. Read [C1], [F1] to [F3].

**The smallest thing the facts leave standing** is not one of the ticket's two ways alone. It is: the draft's Node Lambda (#233) keeps its place, its KMS key, its GitHub App and its team check, and the 473 lines that hand-write OAuth's server side are replaced by a call to `oidc-provider`. The clients change by adopting the standards, with one small library in the page if any. That is a statement of what the evidence allows. The choice is the owner's, in #351.

**The door.** Nothing recommended here closes it. `oidc-provider` takes many clients, decides the audience for each `resource` it is asked for, and names a subject apart from any resource, so a later MCP endpoint could be a second resource of the same issuer and a standard MCP client could bring its own client id. Two candidates would close it and are marked in the table: FastMCP's proxy (one audience, the MCP path) and the draft as written (one fixed client id).

## The client's side

### `rmcp` 3.13.0 (Rust), read

Published 2026-12-09, Apache-2.0, edition 2024, `rust-version` 1.88; the repository's toolchain is 1.99.0. [R0]

| Question | What the source says |
| --- | --- |
| Is it bound to an MCP transport? | No. The module is `rmcp::transport::auth`, behind the feature `auth`, which turns on `oauth2`, `reqwest`, `url` and `async-trait` and no transport feature. `AuthorizationManager::new(base_url)` takes a URL. Its only reach into MCP is one header name, `MCP-Protocol-Version`, sent on discovery requests. [R1] |
| How does it start from a host? | `resolve_metadata()` sends `GET` to the base URL and reads a `401`'s `resource_metadata` hint when there is one, then tries `/.well-known/oauth-protected-resource` (with the base URL's path inserted and at the root), then the issuer's metadata at RFC 8414's address and OpenID's. [R2] At a broker's address the first request is one extra `GET /` that answers without a `401`. Inferred. |
| Does it bind the broker's address? | Yes. It keeps the document's `resource`, refuses a document whose `resource` is not the base URL or a path prefix of it at the same origin, and adds `resource` to the authorization URL, the code exchange and the renewal. [R3] |
| PKCE, `iss` | Always an `S256` challenge. It refuses an issuer that lists methods without `S256` and goes on, with a warning, where the member is missing. It checks the redirect's `iss` against the metadata's issuer, and requires it where the issuer says it sends one. [R4] |
| The client id | `AuthorizationSession::new` takes MCP's order: a client id given beforehand, then the client's metadata document URL where the issuer's metadata holds `client_id_metadata_document_supported`, then dynamic registration. [R5] The third step is not what #344 decided (stop, and name the remedies). The lower calls `configure_client` and `get_authorization_url` are public, so a caller can do the first two steps itself and never register. Inferred. |
| What it falls back to | With no document anywhere it synthesises `/authorize`, `/token` and `/register` at the base URL, and says so in `AuthorizationMetadataSource::LegacyEndpointFallback`. A caller of ours must refuse that source. [R2] |
| Where tokens are kept | Behind two traits, `CredentialStore` and `StateStore`, with in-memory defaults. Our kept file would implement the first. The renewal refuses stored credentials whose client id is not the configured one. [R6] |
| What it lacks | No listener for the loopback redirect (the three `TcpListener` uses are in tests), no device authorization grant, no revocation. [R6] These stay ours: `sign_in/callback.rs` and the revocation in `sign_in/server.rs`. [Z1] |
| What it costs to take | Fourteen dependencies that are not optional, `tokio`, `futures`, `jiff` and `serde` among them, compiled whatever the features. [R0] Binary size and build time were not measured. |

`zae-tunnel-client` today: 1,396 lines of sign-in across four files, on `oauth2` 5.0.0, already sending `resource` and reading `/.well-known/zae-tunnel`. [Z1] `rmcp`'s 11,466-line `auth.rs` (about 4,560 of it before the tests) is on the same crate. [R7]

### `@modelcontextprotocol/client` 2.5.0 (TypeScript), read

Published 2026-12-08, Apache-2.0. [T0]

- **Standalone functions.** `discoverOAuthProtectedResourceMetadata(serverUrl, opts, fetchFn)`, `discoverAuthorizationServerMetadata`, `discoverOAuthServerInfo`, `startAuthorization(issuer, { metadata, clientInformation, redirectUrl, scope, state, resource })`, `exchangeAuthorization`, `refreshAuthorization`, `validateAuthorizationResponseIssuer`, `selectResourceURL` and `checkResourceAllowed` are exported from the package root and take URLs and a `fetch`. None takes a transport or a `Client`. [T1]
- **One orchestrator.** `auth(provider, { serverUrl, authorizationCode, iss, scope })` drives them through an `OAuthClientProvider` that the caller implements: where tokens, the client information and the PKCE verifier are kept, and how the browser is sent away. [T2]
- **The client id.** With no stored client information, `auth()` uses `provider.clientMetadataUrl` as the client id where the issuer's metadata says it takes one, and otherwise registers dynamically, or throws if the provider cannot save a registration. A provider that returns a client id from `clientInformation()` is the registration made beforehand. [T2] As in `rmcp`, #344's "stop" is reached by not implementing `saveClientInformation`.
- **In a browser.** The package has a `browser` condition for its shims and one root entry. It depends on `@modelcontextprotocol/core`, `zod`, `jose`, `pkce-challenge`, `eventsource`, `eventsource-parser`, `cross-spawn` and `@opentelemetry/api`. [T0] `@zeroae/zae-tunnel` has no runtime dependency today and is built by `tsc` alone, with no bundler. [Z2] So taking this package gives a page eight dependencies and a need for a bundler that drops the rest. Inferred; nothing was bundled.
- **What it lacks.** No device authorization grant and no revocation call was found among the exports. [T1]

### `oauth4webapi` 3.8.9 (TypeScript), read and tried

Published 2026-11-20, MIT, no dependency, one 100 KB module. [W1] It is the library by the author of `jose` and `oidc-provider`, and is not MCP's. It has `resourceDiscoveryRequest` and `processResourceDiscoveryResponse` (RFC 9728), `discoveryRequest` with `algorithm: 'oauth2'` or OpenID's, PKCE helpers, `validateAuthResponse` (which checks `iss`), the code, refresh and device grants, revocation and dynamic registration. `resource` goes in `additionalParameters`; it is not sent for the caller. [W1] Tried: discovery, a PKCE sign-in, the `iss` check, the exchange and two renewals, all with `resource`, against the issuer below. [L1] The protected resource functions were read and not tried.

### What a client of ours changes, whichever is taken

The Rust client and the page already do the code grant with PKCE and send `resource`. [Z1], [Z2] What the map's decisions add is the same under every option: read `/.well-known/oauth-protected-resource` in place of the old path (#292), look for the issuer's metadata at RFC 8414's address first (#344, point 9), check `iss` on the redirect (#350, difference 5), and choose the client id in #344's order. Python reads what `auth login` left and changes with the kept file alone.

## The issuer's side

`rmcp` has no authorization server: the only files that name an authorization endpoint are the client's. Read [R8].

| | MCP TypeScript SDK | `oidc-provider` 9.16.1 | Cloudflare `workers-oauth-provider` 1.4.2 | FastMCP 4.2.8, proxy and GitHub provider | The draft, #233 at `d6bb5ee` |
| --- | --- | --- | --- | --- | --- |
| **1. In a Lambda** | Version 2.5.0's server package: no authorization server, only a bearer check. Version 1.32.2: Express routes; state is whatever the implementer keeps. Read [T3], [T4]. | A Koa application in Node, one request and one answer, no stream. State through an adapter the deployment supplies; the default is memory and is refused for production. No DynamoDB adapter in the package; one is in the project's archive for version 8. Read [O1], [O9]. Imported in 105 ms and constructed in 3 ms on this machine. Tried [L1]. A Lambda's cold start was not measured, and nothing was run behind API Gateway. | Workers alone: it needs a KV namespace bound as `OAUTH_KV`. Read [C1]. A port is a rewrite of its storage and runtime, not sized here. | Python 3.11 or later, Starlette routes; state in a pluggable key-value store, a file tree by default. Read [F1]. Not run. | A Node Lambda already: `github/index.mjs` (119 lines) and `github/oauth.mjs` (473). Read [P1]. |
| **2. The token** | Whatever the implementer's `exchangeAuthorizationCode` returns; `resource` is passed to it. Read [T4]. | A signed JWT (`typ` `at+jwt`) or opaque, chosen for each resource by `getResourceServerInfo`. `aud` is the `resource` unless that function names another. RS256 among the algorithms. Read [O2]. Tried: `aud` was `https://tunnel.example.test`, `alg` RS256. [L1] The key may be an `ExternalSigningKey`, whose `sign(data)` calls out; the project's own guide does it with AWS KMS for PS256, ES256 and Ed25519. Read [O6], [O7]. Tried with RS256 and a stand-in for KMS. [L2] | Opaque; tokens are stored only as hashes. Read [C1]. API Gateway's JWT authorizer cannot check it. | A JWT signed with HS256 by a key the proxy derives. Read [F2]. API Gateway's JWT authorizer takes RSA keys from a JWKS (#288), so it cannot check it. Inferred. | A JWT signed by an RSA 2048 key in KMS with `RSASSA_PKCS1_V1_5_SHA_256`; `aud` is the `resource`. Read [P1], and #349. |
| **3. GitHub team** | Not there. | Not there. The sign-in pages are the deployment's own (`interactions`), where a person is sent to GitHub and the team is asked. `findAccount` is called with the refresh token at every renewal, and returning nothing ends the grant. Read [O4], [O5]. Tried: `invalid_grant` after our hook said no. [L1] What the hook does when GitHub's own token is past eight hours is ours to write (a GitHub App's installation token needs no token of the person's, #349). | Not read. | No. `GitHubTokenVerifier` calls `GET /user` and, for scopes, `/user/repos`; no organisation or team. Read [F3]. | Yes, at sign-in and at every renewal. Read, #349. |
| **4. The subject** | The implementer's. | The `accountId` our code gives at sign-in. Read [O5]. Tried: `github:12345` came back as `sub`. [L1] | The deployment's `userId`. Read [C1]. | GitHub's numeric id as a string. Read [F3]. | `github:<numeric id>`. Read, #349. |
| **5. The client id** | Version 1: dynamic registration and a store of the implementer's; no client ID metadata document in its server code. Read [T4]. | All three: clients configured beforehand, a client ID metadata document (draft 03, experimental, off by default, with `allowFetch` and `allowClient` hooks for an operator's policy), and dynamic registration (off by default). A native client's loopback redirect is matched without its port. Read [O3], [O8]. Tried: metadata advertised the document, registration was absent, and a redirect at port 53999 was taken for a client that listed none. [L1] A document was not fetched: it needs a public `https` URL. | Beforehand, a metadata document, and dynamic registration. Read [C1]. | Dynamic registration at the proxy, and a metadata document (`cimd.py`). Read [F1]. | One fixed id. Read, #349. |
| **6. With no MCP server** | Version 1's router mounts on any Express application. | Yes: it knows nothing of MCP. | Its server side wraps a Worker's handler. | No: `get_routes(mcp_path)` sets the token's audience from the MCP path it serves. Read [F2]. | Yes. |
| **7. What it adds** | An interface to implement in full: nothing is saved over the draft. | One package and three dependencies (`koa`, `jose`, `debug`). Ours to write: the adapter, the sign-in pages with the GitHub exchange and the team check, the KMS key class, the entry point and the configuration. A new security control: the issuer's configuration and those files. | Not applicable. | Not applicable. | 592 lines of ours that implement OAuth's server side, all a security control. |
| **8. Idle cost** | n/a | The same parts as the draft: a Lambda, a table, one KMS key. Cookie signing needs keys (`cookies.keys`) kept somewhere; where is not decided and is the one new thing to price. Read [O9]. | Outside the account. | n/a | A KMS key and a secret, priced on the map. |
| **Ruled out by** | Version 2: nothing to use. Version 1: none of the lines, but it is a frame and not an issuer. | None. | The first line: another platform, no port sized. | The second line (no key API Gateway can check) and the sixth (bound to its MCP path). | None. |
| **Closes the door?** | No. | No. Many clients; an audience for each resource; a subject apart from any resource. | n/a | Yes: one audience, its MCP path. | As written, yes for clients: one fixed id. Its token and subject do not. |

### What "experimental" means at `oidc-provider`

Two of the features the route needs are marked experimental: the client ID metadata document (`draft-03`) and external signing (`experimental-01`). The project says a change to an experimental feature may come in a minor release, and asks a deployment to pin with `~` or to acknowledge the feature's version so that a change fails at start. Read [O1]. The first proof needs neither to hold: a client configured beforehand and a key in the Lambda's memory would run, at the cost of where that key is kept. The KMS key is what the owner accepted, so external signing is the one the route leans on.

## The loopback tries

Both ran under Node 26.14.0 with `oidc-provider` 9.16.1 and `oauth4webapi` 3.8.9, installed in a scratch folder. The scripts are not kept in the repository; what they did is below.

**[L1]** One provider at `http://localhost:38471`, with the package's development sign-in pages and its in-memory adapter and development keys. Configuration of ours: one public native client `cli` with the redirect `http://127.0.0.1/callback`; `clientIdMetadataDocument` on; `getResourceServerInfo` that takes `https://tunnel.example.test` alone and asks for a JWT signed RS256; `findAccount` that answers until a flag is cleared; `issueRefreshToken` that says yes for a client allowed the grant.

- Both `/.well-known/oauth-authorization-server` and `/.well-known/openid-configuration` answered `200` with the same issuer, `client_id_metadata_document_supported: true`, `code_challenge_methods_supported: ["S256"]`, `authorization_response_iss_parameter_supported: true`, a `jwks_uri` and no `registration_endpoint`.
- A sign-in with `redirect_uri=http://127.0.0.1:53999/callback`, an `S256` challenge and `resource=https://tunnel.example.test` ended at that redirect with `code`, `state` and `iss`.
- The access token's header was `{"alg":"RS256","typ":"at+jwt"}` and its claims held `sub: "github:12345"`, `scope: "tunnels"`, `client_id: "cli"`, the issuer, and `aud: "https://tunnel.example.test"`, with a refresh token beside it.
- A renewal with `resource` gave the same `aud` and `sub` and a new refresh token.
- With the flag cleared, the next renewal answered `400` `invalid_grant`. `findAccount` had been called with the authorization code once and with a refresh token at each renewal.
- An authorization request with `resource=https://other.example.test` was redirected back with `error=invalid_target`.

**[L2]** A second provider whose only key was a subclass of `ExternalSigningKey` with `alg` RS256, `keyObject()` returning a public key and `sign(data)` signing elsewhere (a local key standing in for `kms:Sign`). A token for the same resource carried that key's `kid`, the JWKS held no private member, the published key verified the signature, and `sign` was called once.

## Not verified

- **API Gateway's JWT authorizer and `typ: at+jwt`.** Nothing was run behind API Gateway. Whether its authorizer takes a token whose header says `at+jwt`, and PS256 if a KMS key were used that way, was not read or tried. RS256 is what the draft signs with and what [L2] produced.
- **A client ID metadata document fetched by `oidc-provider`.** Only its advertisement and its hooks were seen. The fetch, its cache and its refusal of private addresses were not tried.
- **`oidc-provider` in a Lambda.** No adapter for Lambda's event was tried (the package gives `provider.callback()` for Node's HTTP server and a Koa application), no DynamoDB adapter was run, and the version 8 adapter in the project's archive was not read against version 9's rules for `consume` and replay detection. Cold start and bundle size in a Lambda are unknown.
- **The device authorization grant, revocation and sign-out** in `oidc-provider` were read in its list of features and not tried.
- **`rmcp` and `@modelcontextprotocol/client` were read and not run.** In particular `rmcp`'s first `GET` to a broker's address, and the TypeScript package in a browser bundle.
- **Sizes of the reuse route.** The lines of ours that would replace the draft's 592 were not written, so "smaller" in the answer is a judgement from what each side must hold, not a count.
- **Not read at all:** any Rust authorization server library (`oxide-auth` 0.6.1 was last published in 2024-06 and was not opened), Better Auth's provider plugins, `@node-oauth/oauth2-server`, and FastMCP's and Cloudflare's documentation beyond the files cited.

## Sources

Packages were fetched from their registries on 2026-12-11 and read unpacked.

- **[R0]** `rmcp` 3.13.0, `Cargo.toml` (features, dependencies, `rust-version`); <https://crates.io/crates/rmcp>. The repository's `rust-toolchain.toml`.
- **[R1]** `rmcp` 3.13.0, `src/transport.rs` lines 132 to 144 (the module and its exports), `src/transport/auth.rs` lines 1 to 31 and 1513 to 1588 (the constructors), 3386 to 3393 (the header).
- **[R2]** the same file, lines 1736 to 1818 (`resolve_metadata`, the three sources), 3125 to 3234 (the probe and the well-known candidates), 1849 to 1862 (the synthesised endpoints), 755 to 786 (`AuthorizationMetadataSource`).
- **[R3]** the same file, lines 3058 to 3118 (`validate_resource_metadata_resource`, `is_resource_identifier_valid`), 2094, 2463 and 2637 to 2638 (`resource` on the three requests), 2132 to 2138.
- **[R4]** the same file, lines 1929 to 1960 (PKCE), 2100 to 2124 and 2400 to 2448 (the stored issuer and the check).
- **[R5]** the same file, lines 3962 to 4098 (`AuthorizationSession::new`), 2067 to 2080.
- **[R6]** the same file, lines 340 to 386 (`CredentialStore`), 517 to 547 (`StateStore`), 2603 to 2625 (the renewal's client id check); no `device` or `revoc` grant code in the file.
- **[R7]** the same file, lines 11 to 18 (the `oauth2` types it uses); `rmcp`'s `Cargo.toml`, `[dependencies.oauth2]`, version "5.0".
- **[R8]** `rmcp` 3.13.0, a search of `src` for `authorization_endpoint` and `fn authorize`: `transport/auth.rs`, `transport/auth/enterprise.rs` and `transport/common/auth/streamable_http_client.rs` alone.
- **[T0]** `@modelcontextprotocol/client` 2.5.0, `package.json` (exports, dependencies); <https://www.npmjs.com/package/@modelcontextprotocol/client>.
- **[T1]** the same package, `dist/index.d.mts`, the declarations at lines 726 to 1250 and the export list.
- **[T2]** the same file, lines 431 to 560 (`OAuthClientProvider`) and 840 to 891 (`AuthOptions`, `auth`); `dist/public-CDeESV79.mjs` lines 746 to 770 (the client id's order).
- **[T3]** `@modelcontextprotocol/server` 2.5.0, `dist/index.d.mts`: `requireBearerAuth`, `verifyBearerToken` and `OAuthTokenVerifier`; no `mcpAuthRouter`, `OAuthServerProvider` or `ProxyOAuthServerProvider`.
- **[T4]** `@modelcontextprotocol/sdk` 1.32.2, `dist/esm/server/auth/provider.d.ts`, `router.js`, `handlers/token.js` and `providers/proxyProvider.js`; no `client_id_metadata_document` under `server/auth`.
- **[W1]** `oauth4webapi` 3.8.9, `package.json` and `build/index.d.ts` (the exported functions at lines 1127 to 3045).
- **[O1]** `oidc-provider` 9.16.1, `package.json` and `README.md` ("Implemented specs & features", the experimental list and its versioning note); <https://www.npmjs.com/package/oidc-provider>.
- **[O2]** its documentation at the release tag, <https://github.com/panva/node-oidc-provider/blob/v9.16.1/docs/README.md>, "features.resourceIndicators".
- **[O3]** the same page, "features.clientIdMetadataDocument"; `lib/helpers/features.js` (`draft-03`); `lib/actions/discovery.js` line 160.
- **[O4]** the same page, "interactions" and "interactions.url".
- **[O5]** the same page, "findAccount"; `lib/actions/grants/refresh_token.js` line 96 and `lib/helpers/grant_common.js` lines 29 to 37.
- **[O6]** the same page, "features.externalSigningSupport"; `lib/helpers/keystore.js` (`ExternalSigningKey`) and `lib/helpers/jwt.js` lines 44 to 52.
- **[O7]** "KMS integration with AWS Key Management Service", by the library's author, <https://github.com/panva/node-oidc-provider/discussions/1316>.
- **[O8]** `lib/models/client.js` lines 484 to 499 (the loopback port) and `lib/helpers/client_schema.js` lines 650 to 690 (native clients).
- **[O9]** the documentation, "adapter", "cookies.keys" and "Mounting oidc-provider"; "Contributed Adapters Archive", <https://github.com/panva/node-oidc-provider/discussions/1311>.
- **[C1]** `@cloudflare/workers-oauth-provider` 1.4.2, `README.md` and `dist/oauth-provider.d.ts`.
- **[F1]** `fastmcp` 4.2.8 (sdist), `fastmcp_slim/fastmcp/server/auth/oauth_proxy/proxy.py` lines 1 to 60 and 636 to 668, and `cimd.py`.
- **[F2]** the same package, `server/auth/jwt_issuer.py` lines 80 to 139 (HS256) and `oauth_proxy/proxy.py` lines 877 to 899 and 2770 to 2782 (the audience set from the MCP path).
- **[F3]** the same package, `server/auth/providers/github.py` lines 122 to 265.
- **[P1]** this repository at `d6bb5ee`, `packages/zae-tunnel-cdk/github/index.mjs` and `oauth.mjs`, and `packages/zae-tunnel-cdk/src/broker.ts` lines 638 to 674.
- **[Z1]** this repository at `259ea9c`, `crates/zae-tunnel-client/Cargo.toml` and `crates/zae-tunnel-client/src/sign_in/` (`mod.rs`, `server.rs`, `callback.rs`, `store.rs`).
- **[Z2]** this repository at `259ea9c`, `packages/zae-tunnel/package.json` and `packages/zae-tunnel/src/sign-in.ts`.
