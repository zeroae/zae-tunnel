# A visitor signs in at many public names through one issuer

What the published standards, the vendors' own pages and this repository's code say about signing a **visitor**'s plain browser in at many **public names** when a **deployment** has one **issuer**, for ticket [#458](https://github.com/zeroae/zae-tunnel/issues/458) of the map [#453](https://github.com/zeroae/zae-tunnel/issues/453). It does not decide the design: it lays out the flows, the attacks each must stop and what each asks of the issuer. The ticket that waits for it is [#463](https://github.com/zeroae/zae-tunnel/issues/463).

Every page below was read on 2026-12-15, over HTTPS, with no credentials. Nothing was created in AWS and nothing was signed in to. **Fact** marks what a source says or what the code does; **Inference** marks what I conclude from facts; **Not settled** marks what no source I read settles; **Test** marks what only a run can settle. Section numbers cite the standard; `file:line` cites the repository at `c8bb056`.

## Short answer

1. **No standard covers one browser signing in at many hosts through one issuer.** What exists is the authorization code grant with PKCE for one client at a time, and RFC 10017 (August 2026), whose backend-for-frontend (BFF) pattern is written for one application. Two ways stay inside the standards: each public name is its own client with its own exact callback; or the edge is the issuer's one client with one callback, and the standards say nothing of how that callback hands the sign-in on to each name. The second leaves the standards at exactly that hand-over, which Cloudflare and ngrok each solve in a way of their own.
2. **A wildcard callback is out everywhere.** RFC 9700 §4.1.3 requires exact matching, Cognito matches exactly (loopback ports aside), and this repository's issuer lists each client exactly (ADR-0002-002, decision 13).
3. **Our issuer takes public clients only** (`crates/zae-tunnel-issuer/src/lib.rs:221`, `:291`), so an edge that signs visitors in at it cannot be the confidential client that RFC 10017 §6.1.3.1 says a BFF MUST be. Cognito's client documents are public as well; its registered app clients may hold a secret.
4. **The cookie is host-only for each public name, with the `__Host-` prefix.** `SameSite` does not separate names under one parent domain, and the public suffix list is not within a small deployment's reach, by its own admission rules. So the edge strips its cookie from what it forwards, and checks `Origin` itself.
5. **A `fetch`, a POST and a WebSocket handshake cannot follow a redirect to a sign-in page.** The WebSocket handshake never follows one in a browser. The standards leave to the edge what these get; a non-redirect answer is a design choice, and the edge cannot tell them apart from a navigation without headers I did not read.
6. **How soon a removed person is out is the edge's re-check interval**, bounded above by the issuer's. At our issuer, from its code: an access token's five minutes plus a grant's life, since each renewal asks GitHub and refuses a removed person. The eight-hour sign-in window bounds only a person who withdraws consent at GitHub and stays a member (ADR-0002-002, decision 12). Nothing ends an open WebSocket by itself.

## What the ticket asked, and where each part is

| Part of the ticket                                          | Section |
| ----------------------------------------------------------- | ------- |
| The flow, and the hand-over kept from theft and replay      | 2, 3    |
| What each issuer takes, and what would change in ours       | 4       |
| The cookie, and the public suffix list                      | 5       |
| Requests that cannot be redirected                          | 6       |
| Ending it                                                   | 7       |
| Where a flow leaves the standards; what only a test settles | 8, 9    |

## 1. What the project already holds

- **Fact.** A broker takes the tokens of one issuer; a token names its broker in `aud` as the address the client sent as `resource` (RFC 8707); an owner is one subject of one issuer (ADR-0002-001, decisions 1, 4 and 6; `docs/adr/0002-001-broker-takes-tokens-of-one-issuer.md`). A client brings its own identity, a client document where the issuer takes one (decision 12).
- **Fact.** Our issuer takes only clients its operator lists, each by exact id with its redirects, or by the exact address of a client document, "no prefix, no pattern" (ADR-0002-002, decision 13; `lib.rs:104`). It fetches the document at each authorization request and refuses one whose redirect is neither its own origin nor loopback (decision 14; `crates/zae-tunnel-issuer/src/documents.rs:121-127`).
- **Fact.** An edge is a **client**, a visitor is not (`GLOSSARY.md`, "Public names"). The map's fixed ground: the edge gets every session and grant from the broker, and a visitor signs in through the deployment's issuer as the tunnel's owner alone (map #453, Notes).
- **Fact.** A visitor's browser holds at most a cookie (ticket #458). The apps are unmodified (map #453, "The proof").

## 2. What the standards say of the flow

### 2.1 Facts

- **Redirects match exactly.** RFC 9700 §4.1.3: "the authorization server MUST ensure that the two URIs are equal", except a native app's loopback port (RFC 8252 §7.3). RFC 6749 §3.1.2.2: public clients MUST register their redirection endpoint, and the server SHOULD require the complete URI, or at least scheme, authority and path; it MAY allow several.
- **Code injection and CSRF at the callback.** RFC 9700 §2.1.1: public clients MUST use PKCE; the challenge "MUST be transaction-specific and securely bound to the client and the user agent in which the transaction was started". §4.7.1: PKCE, or `state` bound to the browser, is the CSRF defence; where `state` carries application state its integrity MUST be protected. RFC 6749 §10.12: the client MUST protect its redirection URI from CSRF.
- **No open redirector.** RFC 9700 §4.11.1: "Clients MUST NOT expose open redirectors" and "should only redirect if the target URLs are allowed or if the origin and integrity of a request can be authenticated". The text names "redirect users back to a URL they were intending to visit before being interrupted, e.g., by a login prompt" as the usual source.
- **Mix-up.** RFC 9700 §4.4 and RFC 9207: `iss` in the authorization response. It matters where a client talks to several issuers; ours has one per deployment (ADR-0002-001, decision 1), and our issuer already says `authorization_response_iss_parameter_supported` (`lib.rs:178`).
- **307.** RFC 9700 §4.12: a redirect of a request that may hold credentials MUST NOT be a 307, and SHOULD be a 303.
- **The BFF.** RFC 10017 §6.1: a backend that is "a confidential OAuth client", holds the tokens, keeps the browser in "a cookie-based session" and forwards requests with the token added. §6.1.3.1: it MUST be a confidential client and MUST use the authorization code grant. §6.1.2.2: its session lifetime should equal the refresh token's, and it should end the session when the refresh token is refused. §6.1.2.1: it has a "check session" endpoint that the page calls, and a login endpoint that the page navigates to. The pattern describes one application. It says nothing of many origins fronted by one BFF.
- **Same-site is not same-origin.** RFC 10017 §6.1.3.3.1: `SameSite=Strict` fails when other applications share the site, defined as the eTLD+1; "a subdomain-takeover attack against b.example.com can enable CSRF attacks against the BFF of a.example.com".
- **Client documents.** The client ID metadata document draft (draft-ietf-oauth-client-id-metadata-document-03, 2 November 2026, expires 6 May 2027): a client's id is an HTTPS URL that holds its document; §4.1 forbids shared secrets in it; §10.2 says a server may restrict `redirect_uris` to the document's origin, and that without it a client can impersonate a better-known one. It stays a draft.
- **Cookies.** Section 5.

### 2.2 How others solve it (facts, from their own pages)

- **ngrok.** One callback for every endpoint: "the callback URL is always `https://idp.ngrok.com/oauth2/callback`". The action keeps two cookies, `session` and `nonce`, and sends the person back to the path they asked for. `/ngrok/logout` "clears the ngrok session cookie" and "doesn't end the Google/IdP session". A refresh runs "on the interval set by `userinfo_refresh_interval`" and a person who is no longer authorized "shows them an error" (https://ngrok.com/docs/traffic-policy/actions/oauth/). The page does not say how the callback reaches a person's own host: **Not settled** from it.
- **Cloudflare Access.** Two tokens: a global session token in a cookie at the team domain, and "an application token ... generated for each application", a cookie on the protected domain. For "multi-domain applications" Access "can preemptively set the cookie for every domain through a series of redirects", and cannot for wildcarded subdomains "because Access does not know which concrete subdomain to redirect to" (https://developers.cloudflare.com/cloudflare-one/identity/authorization-cookie/). The page gives no message format for those redirects. Session durations are set globally, by policy and by application (`.../access-settings/session-management/`).
- **oauth2-proxy.** One `--redirect-url` for a proxy, `--cookie-domain` to force cookies to a parent domain, and `--whitelist-domain` for the hosts a person may be sent back to after sign-in (https://oauth2-proxy.github.io/oauth2-proxy/configuration/overview/). That is a parent-domain cookie (flow D below).

### 2.3 The flows

The edge is the client in each. "Issuer" is the deployment's. Attacks that every flow must stop, from §2.1: code injection, CSRF at each callback, an open redirector, a mix-up (none here, with one issuer), and a 307.

**A. A callback for each public name.** The edge registers, or the issuer fetches, one client for each name, whose redirect is that name's `https://<name>/<callback>`. The code grant runs between the browser, the name and the issuer. PKCE and `state` live at the name.

- Within the standards entirely: RFC 6749, RFC 7636, RFC 9700, and the client ID metadata draft or RFC 7591 for how the issuer learns of the client.
- Attacks it must stop: a name's callback taking another name's code (distinct redirect URIs, RFC 9700 §4.4.2.2 and exact matching, already stop it); a name that is gone and is taken by someone else while the issuer still lists it (**Inference**: the client's lifetime must follow the name's); an app at one name sending the browser into the flow for another name, which gives that name a session the person can have anyway (**Inference**), and is stopped from landing a stranger's code by PKCE bound to a cookie of the name that began it.
- Costs, as facts in section 4: a registration for each name at Cognito, up to 100 callback URLs for an app client; at our issuer, the operator lists each document address.

**B. One callback host, then a hand-over to each name.** The edge is one client with one registered callback, on a host of its own (as ngrok's `idp.ngrok.com`). After the code exchange the callback host knows who the visitor is, and has to give the name that began the sign-in a session of its own.

- The code grant is within the standards. The **hand-over is not**: RFC 10017 and RFC 9700 describe one client, one origin, and no standard I read says how a session is passed from one origin to another. See 2.2 for the two vendors' designs. This note does not invent one.
- Attacks the hand-over must stop, each in the vocabulary of RFC 9700 applied by **Inference**: _theft_ (the one-time value in a URL is in history, Referer and logs: RFC 9700 §4.2, §4.3 apply to a ticket as to a code); _replay_ (a ticket used twice, or by another browser than the one that began it: the binding RFC 9700 §4.5.3 and §2.1.1 ask of a code applies); _an open redirector_ (the return address `return_to`, §4.11.1: only an allowed name); _confusion between names_ (a ticket for name A redeemed at name B: audience-bound); _session fixation_ (a name that accepts a session an attacker made, §4.7); and a 307 (use 303).
- Where the callback host holds a cookie of its own (Cloudflare's global token, ngrok's `session`), it is a second place where a removal must be noticed (section 7).

**C. The same, with the callback host as an authorization server.** The callback host issues each name an authorization code over the standard grant with PKCE, as an issuer of its own that the names are clients of. **Inference:** every part is a published standard, so it stays within them; the cost is a second authorization server in the deployment, beside the broker's issuer. ADR-0002-001 decision 1 ("one issuer") is about what the broker takes, and the broker would take nothing from it; whether a second server is acceptable is not for a research note.

**D. One cookie for the parent domain.** After one sign-in the edge sets `Domain=<parent>` and every name receives it. Allowed by the cookie mechanism; RFC 10017 §6.1.3.2 says the BFF SHOULD NOT set `Domain`. Attacks it invites: any app under the parent can set a cookie of the same name for the parent (draft cookies §8.6, "weak integrity") and any name receives it; the browser sends the cookie to every app, and an app is the owner's own code or another owner's (section 5). This repository's note on a related case, a Cognito cookie, is in `docs/research/2026-12-05-ending-a-cognito-browser-session.md` §9.

**E. Page-side sign-in in the app's own JavaScript** (RFC 10017 §6.2 and §6.3, the token-mediating backend and the browser-based client). Needs code in the app. The proof uses apps unmodified (map #453), so it is outside this ticket.

## 3. How the hand-over is kept from being stolen or replayed

This section is **Inference** throughout, because no source specifies a hand-over; each point rests on the standard it names.

- The hand-over value is single-use, short-lived and bound to the browser that began the sign-in, as a code is (RFC 9700 §2.1.1, §4.5.1). The repository's issuer already does this for its own sign-in: a random state kept in the table for ten minutes, spent on first read "whatever comes of it", tied to the browser by a per-sign-in cookie (`crates/zae-tunnel-issuer/src/sign_in.rs:31`, `:133-157`, `:200-217`). That is a pattern in the repository, not a standard.
- It names the one public name it is for, and the redeeming name checks it (RFC 8707's idea of an audience applied to a ticket: **Inference**).
- It travels by a 303 redirect (RFC 9700 §4.12), is not in a path or fragment that leaks (§4.2, §4.3), and the page that receives it does not load third-party resources before it removes it from the URL. The last clause is **Test**: Referer behaviour depends on the browser's default referrer policy, which I did not read.
- The return address is not a free parameter (RFC 9700 §4.11.1): the name that began the flow is the name it ends at, and a path on it, nothing else.
- `state` and PKCE stay where they are, at the callback of the flow that began them (§4.7.1).

## 4. What each issuer takes

### 4.1 Amazon Cognito (facts; the deployment's own pool)

- **Callbacks.** Exact match, absolute, no fragment, HTTPS except loopback (any port for loopback), "pre-registered with a client" ([app clients](https://docs.aws.amazon.com/cognito/latest/developerguide/user-pool-settings-client-apps.html)). **100** callback URLs per app client, and 100 sign-out URLs ([quotas](https://docs.aws.amazon.com/cognito/latest/developerguide/quotas.html)). No wildcard.
- **Secret.** An app client is public (no secret) or confidential (a secret) (app clients page). Flow B with a confidential edge is therefore possible at the construct's pool, and RFC 10017 §6.1.3.1 is met there.
- **Registering clients at run time.** Dynamic client registration (RFC 7591) at `/oauth2/register`, on the Essentials or Plus plan, 10,000 app clients per pool counted with ordinary ones, open or authenticated ([page](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-dynamic-client-registration.html)). Client ID metadata documents: a policy maps URL patterns with at most one `*` to one app client, so `https://*.tunnels.example.com/...` could match every name; at most 10 policies; the document is fetched at runtime for a wildcard pattern, with a one-second timeout, cached one day to one year; redirect URIs come from the document; **"CIMD clients are public clients ... Amazon Cognito doesn't support confidential CIMD clients"** ([page](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-client-id-metadata.html)). So flow A through a pattern is public with PKCE only. Whether a dynamically registered client can hold a secret: **Not settled** by the page I read; **Test** or a second read.
- **Tokens.** `resource` (RFC 8707) sets the access token's `aud`; `aud` is "present only if your application requested a resource binding", and `client_id` is the app client ([access token](https://docs.aws.amazon.com/cognito/latest/developerguide/amazon-cognito-user-pools-using-the-access-token.html), [authorize](https://docs.aws.amazon.com/cognito/latest/developerguide/authorization-endpoint.html)). The subject is the pool's user id; the owner's name is `user:<id>` (ADR-0002-001, decision 6).
- **Silent sign-in.** `prompt=none` "silently continues authentication for users who have a valid authenticated session", "between different app clients in your user pool", and answers `login_required` otherwise (authorize page). The session is the one-hour managed login cookie (`docs/research/2026-12-05-ending-a-cognito-browser-session.md` §9). A second name's sign-in is silent within the hour after the person's last interactive sign-in, and asks again after it. The documentation also says that cookies "don't expire automatically" on one page of the same guide; that inconsistency is recorded in that note, and stays **Not settled**.
- **Measured here.** The own pool's access token lives 3,600 s; renewal is refused for a disabled or deleted person; a held token is accepted until its `exp` (`docs/research/2026-12-14-cognito-renewal-run-sheet.md`, "Live results").

### 4.2 Our issuer (`crates/zae-tunnel-issuer`)

- **Public clients only.** `token_endpoint_auth_methods_supported` is `["none"]` (`lib.rs:221`), and every client is made `ClientAuth::Public` (`lib.rs:291`). Metadata offers no registration endpoint (ADR-0002-002, decisions 3 and 19). **Inference:** the edge is a public client with PKCE at our issuer, and cannot be the confidential one that RFC 10017 §6.1.3.1 asks of a BFF.
- **How a client is known.** By exact registration, or by a document at an address the operator lists (`lib.rs:104-112`, `sign_in.rs:113-128`). The document is fetched at every authorization request, never cached, never from a private address (`documents.rs:30-37`, `:110-129`).
- **Redirects.** A document may name only redirects "on its own origin or loopback" (`documents.rs:121-127`). So: **one document at the edge's callback host naming one callback** passes unchanged; **one document naming a callback for each public name** is refused, because those hosts are not its own origin; **a document for each public name** passes, and each address must be listed by the operator.
- **What it signs.** An `at+jwt` with `iss`, `aud` the one `resource`, `sub = github:<numeric id>`, `client_id`, `scope`, `jti`, `iat`, `exp` (ADR-0002-002, decisions 4 and 5). A request that names no resource, or a resource that is not a broker address the issuer admits to, is refused with `invalid_target` (`sign_in.rs:178-186`; `lib.rs:277`). **No ID token and no `openid` scope**: the only scope is `tunnels` (`lib.rs:36`, `:268`), and the string `id_token` occurs nowhere in the crate. **Inference:** a visitor's identity for the edge is the access token's `sub`, and its `aud` is the broker's address, the same token that calls the broker.
- **Admission.** Decided for each resource and checked at sign-in, and again before each renewal (`sign_in.rs:243`; `admission.rs:26-55`; ADR-0002-002, decisions 6 and 9).
- **Lives.** A sign-in ends eight hours after the sign-in at GitHub whatever was renewed; an access token lasts five minutes (`lib.rs:81-82`, `:279-282`; decision 12).
- **Ending.** `/revoke` exists (`lib.rs:405`); no end-session endpoint and no return addresses (decision 19). The issuer keeps no session of its own for a browser: its only cookie is the ten-minute one of a sign-in in progress (`sign_in.rs:150-153`). **Inference:** each name's sign-in goes to GitHub; whether GitHub asks the person again is GitHub's, and a **Test**. Whether the issuer ignores `prompt=none` or answers it is **Not settled** without reading the library (`oauth-as` 1.2.0) which I did not.

**What would have to change in the issuer, by flow**

| Flow                                            | Change                                                                                                                                                                                                                                           | Why                                  |
| ----------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------ |
| A (a callback for each name)                    | None to the code, if each name serves a document at its own origin and the operator lists each address. A way to list names without a line of configuration each (a pattern) is a change to decision 13 of ADR-0002-002, "no prefix, no pattern" | `documents.rs:121-127`; `lib.rs:104` |
| A with one document for all names               | The redirect rule would have to admit other origins, which ADR-0002-002 decision 14 and the client document draft's §10.2 reasoning set against                                                                                                  | `documents.rs:121-127`               |
| B or C (one callback host)                      | None for sign-in: one client, one callback. A confidential client, if wanted for RFC 10017 §6.1.3.1, is new code in a security control (`scripts/ci/security-paths.sh` lists the crate)                                                          | `lib.rs:221`, `:291`                 |
| Any, to hand the person a name or an identity   | An ID token, or the edge reads `sub` from the access token                                                                                                                                                                                       | no `openid` scope today              |
| Any, to end the browser's sign-in at the issuer | An `end_session_endpoint`: none today; GitHub's own session is outside it                                                                                                                                                                        | decision 19                          |

### 4.3 A general OpenID Connect issuer

- **Facts.** OpenID Connect Core: an ID token's `aud` "MUST be or include the RP's Client ID", and `azp` is optional ([Core §2, §3.1.3.7](https://openid.net/specs/openid-connect-core-1_0.html)). Registration, redirects, secret or key and the number of clients are each the issuer's own: this repository has tested no issuer but its own and the construct's pool (`docs/sign-in/existing.md`, "What we tested").
- **What our contract adds** (ADR-0002-001, `docs/sign-in/existing.md`): an access token whose only audience is the broker's address, from the `resource` the client sends; a stable `sub` "that identifies the same person across client registrations". **Inference:** flow A multiplies client registrations at the issuer, and so multiplies the places that last promise, which ADR-0002-001 records as "verified by nobody", has to hold. Flow B uses one.
- **Not settled:** how Entra, Okta, Keycloak and Auth0 take a registration for each name, a pattern, or a confidential edge. No page of theirs was read.

## 5. The cookie

### 5.1 Facts

- A cookie without a `Domain` attribute is host-only (draft-ietf-httpbis-rfc6265bis-22, §5.7; the draft is not yet an RFC: its datatracker revision is 22, expired 4 June 2026). A `Domain` attribute spans subdomains (§4.1.2.3).
- `__Host-` ("§4.1.3.2"): the cookie has `Secure`, `Path=/` and no `Domain`, "locking the cookie to a particular host, rather than allowing it to span subdomains". A browser rejects a `__Host-` cookie set otherwise (§5.7). Ports are not isolated (§8.5).
- "Cookies do not provide integrity guarantees for sibling domains": `foo.site.example` can set a cookie of `Domain=site.example` that `bar.site.example` then receives (§8.6, "weak integrity").
- A user agent rejects a `Domain` that is a public suffix (§5.7 and §8.9), and takes the list "such as the one maintained by the Mozilla project" as the boundary of a registrable domain.
- `__Host-Http-`, which RFC 10017 §6.1.3.2 recommends, is cited from "[COOKIES]". The `-22` text I read does not contain `__Http-` or `__Host-Http-`: **Not settled** which draft defines it, and whether browsers take it.
- RFC 10017 §6.1.3.2: `Secure`, `HttpOnly`, `SameSite=Strict` (SHOULD), `Path=/` (SHOULD), no `Domain` (SHOULD), `__Host-Http-` (SHOULD); `SameSite` does not help among names of one site (§6.1.3.3.1); CORS and a custom header are the defence there (§6.1.3.3.2).

### 5.2 The public suffix list

- **Fact.** The private section is for "owners of privately-registered domains who themselves issue subdomains to mutually-untrusting parties" ([guidelines](https://github.com/publicsuffix/list/wiki/Guidelines)). A pull request needs a `_psl` TXT record in the zone; a domain needs at least two years of registration left; "projects that are smaller in scale or are temporary or seasonal ... private-use, sandbox, test, lab, beta ... will likely be declined" and "projects not serving more than thousands of users are quite likely to be declined"; and "modifications take time to reach software that uses the PSL".
- **Inference.** A self-hosted deployment of one team, and our own at `dev.zeroae.com`, are what those lines call likely declined, and a change would not reach browsers on any date the operator sets. A deployment that issues names to people who distrust each other (the deployment's several owners) is the case the private section describes, and a deployment run by a company for its own people is not. The list is a remedy for an operator who qualifies, not a part of a design that every deployment meets.
- **Test.** What a browser does with `Domain=<names' parent>` under the list's rules is browser behaviour: unread here.

### 5.3 What this means for "which host it is for" (Inference)

- A host-only `__Host-` cookie for each public name keeps the cookie of name A out of name B's requests: no `Domain`, no sibling write over it (a `__Host-` name set with `Domain` is rejected, §5.7). An app at B cannot read A's in script, because cookies belong to a host.
- The edge receives each request and forwards it to the app. **Unless the edge removes its own cookie** (and removes any `Set-Cookie` of that name from the app's reply), the app sees the edge's session cookie in `Cookie`, and an app is code that anyone can have written. This is the one point at which "every app under the same parent domain is somebody's own code" reaches the edge's cookie, because the app is behind the edge.
- An app can still set a cookie of the same name for the parent with `Domain`, which the browser sends to every name. With `__Host-` that name is rejected; with another name it reaches the edge as a second cookie of the same name (**Inference**, from §8.6): the edge must take one cookie of its own name, as `__Host-` assures, and none other.
- Flow D cannot hold this separation. Flow A gives each name a cookie of its own by construction. Flow B gives each name one by its hand-over.

## 6. Requests that cannot be redirected

### 6.1 Facts

- `fetch` has three redirect modes, `follow`, `error`, `manual` ([Fetch Standard](https://fetch.spec.whatwg.org/), the request's "redirect mode"). The default is `follow`.
- A browser's WebSocket handshake is made with "credentials mode `include`" and "redirect mode `error`", because following a redirect "could introduce serious security problems": an open redirector at the server would let any script that holds a WebSocket URL be sent anywhere ([WHATWG WebSockets Standard](https://websockets.spec.whatwg.org/), the handshake). RFC 6455 §4.1 says the server "might redirect the client using a 3xx status code (but clients are not required to follow them)". So a cookie reaches a WebSocket handshake, and a redirect answer to it is a failed connection.
- RFC 6455 §10.2: a server that is not for any web page SHOULD verify `Origin` and answer 403 for an origin it does not expect.
- RFC 10017 §6.1.2.1: the BFF's pattern for a page that learns its session ended is a "check session" call it makes itself, and a navigation to login. It asks the page to do it.
- RFC 9700 §4.12: use a 303 for a redirect of a request that may carry credentials.

### 6.2 Inference

- Only a **navigation** (a top-level GET) can be sent to a sign-in. The edge needs to tell a navigation from the rest. The headers that carry this (`Sec-Fetch-Mode`, `Sec-Fetch-Dest`) are in the Fetch Metadata specification, which I did not read: **Not settled** here, **Test**.
- For everything else, a response that is not a redirect: a 401, or a 403, with no `Location`. The app that made the request is unmodified and will not handle it: that is the app's failure, shown as it is. No source says what the visitor sees.
- A POST with a lapsed session: the edge cannot keep the body for the person's return. A 303 to sign-in drops it by design (RFC 9700 §4.12). Nothing in any source I read keeps a body across a sign-in; a form's data is lost.
- A WebSocket handshake is refused with no redirect; the app's client sees a failed connection. A page that has opened its WebSockets and loses its session while open is a different case (section 7).
- Origin: the edge must check `Origin` on handshakes and on state-changing requests (RFC 6455 §10.2; RFC 10017 §6.1.3.3), since `SameSite` does not separate names of one parent (§5).

## 7. Ending it

### 7.1 Facts

- **Our issuer.** A removed person gets no new token: renewal asks GitHub every time and answers `invalid_grant` (ADR-0002-002, decision 9; `admission.rs:26-55`; `renewal.rs`, retry window `renewal.rs:22`). The bound is "an access token's life plus a grant's" (ADR-0002-001 decision 9; ADR-0002-002 consequences): five minutes plus a grant's life, an hour by default (`grantLife`, `docs/reference/construct.md`). The sign-in's eight-hour window is not part of it. It was seen live that removal from the team was refused at the next renewal; what an open session does after removal was not run (ADR-0002-002, "What was seen").
- **Cognito.** The same bound is two hours by default: 3,600 s plus the configured grant (`docs/research/2026-12-14-cognito-renewal-run-sheet.md`, "Computed"). The browser's cookie at the pool survives a revocation; only `/logout` clears it (`docs/research/2026-12-05-ending-a-cognito-browser-session.md` §3, §6).
- **The standards.** RFC 7009 revokes a refresh token. OpenID's RP-Initiated Logout 1.0: the end-session request takes `post_logout_redirect_uri`, which "MUST have been previously registered", and `id_token_hint` (§2). Back-Channel Logout 1.0 has the issuer call the relying party's registered URI to end its session; its text says its logout URI "must be reachable from all the OPs used" ([§1](https://openid.net/specs/openid-connect-backchannel-1_0.html)). Our issuer offers neither (decision 19); Cognito's documented sign-out is its own `/logout` with `logout_uri` (that note, §3, §8).
- **BFF.** RFC 10017 §6.1.2.2: the session should end when the refresh token is refused. §6.1.2.3: with a client-side session, "it suffices to revoke the user's access token and/or refresh token to prevent ongoing access".
- **Vendors.** ngrok: `/ngrok/logout` clears the endpoint's cookie, not the IdP session; Cloudflare: a global session and an application session each with a duration of its own (2.2).

### 7.2 Inference

- **How a visitor signs out.** The edge clears its cookie for the name, and revokes the refresh token it holds at `/revoke` where the issuer has one (ADR-0002-001, decision 10: "always clears what the machine or the tab keeps ... revokes ... where the issuer's own metadata lists one"). Ending the browser's own sign-in at the issuer is only where the issuer lists one; at our issuer, there is none, and GitHub's session is the person's own.
- **Many names, one person.** Signing out at one name ends that name's cookie. Under flow A every name holds a refresh token of its own, and each needs a revoke; under B the callback host holds one, and a sign-out names every name that was handed a session. A person who signs out at one name stays signed in at the others unless the edge keeps a record of which names it handed the session to.
- **How soon a person removed at the issuer loses access** is the edge's interval of asking the issuer, not the issuer's alone: if the edge renews only when its cookie's session ends, the bound is the session; if at each access token's expiry (five minutes at our issuer, an hour at Cognito's default), it is that, plus one refusal.
- **Open WebSockets.** Nothing I read ties a WebSocket to the session that opened it. Closing one when the session is refused is a thing the edge does, and a **Test**.

## 8. Where a flow leaves the published standards

| Flow                                            | Leaves the standards at                                                                                                                                      | Standard shape that is nearest                                                                          |
| ----------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------- |
| A, a callback for each name                     | Nowhere, if the issuer takes the clients. RFC 10017's BFF is a confidential client, which at our issuer and in Cognito's client documents the edge cannot be | RFC 6749, RFC 7636, RFC 9700, the client document draft or RFC 7591                                     |
| B, one callback host and a hand-over            | The hand-over of a session to another origin: not in RFC 6749, RFC 9700 or RFC 10017                                                                         | Cloudflare's "series of redirects" and ngrok's single callback, each described without a message format |
| C, the callback host as an authorization server | Nowhere in the protocol; it adds an authorization server                                                                                                     | The code grant with PKCE                                                                                |
| D, a parent-domain cookie                       | It is mechanism-legal, against RFC 10017 §6.1.3.2's SHOULD NOT                                                                                               | Cookies                                                                                                 |
| Non-redirectable requests                       | The standards give no answer: a 401 with no redirect is a choice                                                                                             | Fetch and WebSockets say only that redirects are not followed                                           |

The ticket's rule holds: this project invents no sign-in protocol. Flow B's hand-over is the one place a design would have to be written down by us, and it should be written as a use of the standard grant if it is to stay inside them (flow C).

## 9. What only a test settles, and what no source settles

**No source I read settles:**

- how ngrok's and Cloudflare's hand-overs work, in message terms;
- whether a dynamically registered Cognito client can hold a secret;
- what Entra, Okta, Keycloak and Auth0 take in registration (no page read);
- whether `prompt=none` or `openid` is ignored, answered or refused by our issuer's library;
- which draft defines `__Host-Http-`;
- the Fetch Metadata headers' exact values, and which a browser sends on a WebSocket handshake;
- how a held access token behaves at the broker for an open WebSocket after removal (not run: ADR-0002-002, "Not built or not run by the proof").

**Only a test settles:**

- that a browser rejects a `__Host-` cookie a sibling sets, and what it does with a same-named parent-domain cookie, in each browser the proof uses (Chromium alone, per the E4 map);
- whether a page's `fetch` and a WebSocket from an unmodified app fail visibly or silently when the session lapses, and what T3 Code's web client does then;
- the Referer and history exposure of a hand-over URL in the proof's browser;
- whether GitHub asks the person again at each name's sign-in, and Cognito's silent sign-in for a second name within the hour;
- the time from removal to loss of access at the edge, with an open WebSocket.

## 10. New questions for the map

1. Is the edge a public client at our issuer, as the issuer's code makes it, or does the deployment want a confidential client there, which is new code in a security control? RFC 10017 §6.1.3.1 asks for it; no fixed ground forbids either.
2. Does the edge keep the visitor's token (it can then call the broker as the owner) or only read `sub` and drop it? The token is the broker's (`aud` is the broker's address, §4.2).
3. Is a name under a parent domain that holds several owners' names a deployment the proof must serve? That decides how much §5.2 matters.
4. Who removes a name's client from the issuer when the name goes?

## Sources

- RFC 6749, 6455, 7009, 7636, 8252, 8707, 9207, 9449 (not relied on), 9700: https://www.rfc-editor.org/rfc/rfcNNNN
- RFC 10017, OAuth 2.0 for Browser-Based Applications, BCP 212, August 2026: https://www.rfc-editor.org/rfc/rfc10017
- draft-ietf-httpbis-rfc6265bis-22: https://datatracker.ietf.org/doc/draft-ietf-httpbis-rfc6265bis/
- draft-ietf-oauth-client-id-metadata-document-03: https://datatracker.ietf.org/doc/draft-ietf-oauth-client-id-metadata-document/
- Fetch Standard https://fetch.spec.whatwg.org/ ; WebSockets Standard https://websockets.spec.whatwg.org/
- OpenID Connect Core 1.0, RP-Initiated Logout 1.0, Back-Channel Logout 1.0: https://openid.net/specs/
- Public Suffix List: https://publicsuffix.org/learn/ and https://github.com/publicsuffix/list/wiki/Guidelines
- Amazon Cognito developer guide: app clients, quotas, authorization endpoint, access token, dynamic client registration, client ID metadata documents (https://docs.aws.amazon.com/cognito/latest/developerguide/)
- Cloudflare Access authorization cookie; ngrok OAuth action; oauth2-proxy configuration (URLs in 2.2)
- This repository: `docs/adr/0002-001-broker-takes-tokens-of-one-issuer.md`, `docs/adr/0002-002-issuer-admits-by-github-team.md`, `docs/sign-in/existing.md`, `docs/research/2026-12-05-ending-a-cognito-browser-session.md`, `docs/research/2026-12-14-cognito-renewal-run-sheet.md`, `crates/zae-tunnel-issuer/src/{lib,sign_in,documents,admission,renewal}.rs`
