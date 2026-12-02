# How a Cognito user pool can give a browserless machine the OAuth device grant

Research for issue #33 (slug `oauth-device-grant-with-cognito`), written 2026-12-02. Every source below was read on that date unless another date is given. Sources are primary: AWS documentation, the RFCs, and the code of `aws-samples/cognito-device-grant-flow`.

## Short answer

- **Does Cognito have the device grant today?** No. The user pool "OAuth 2.0 grants" page lists exactly three grants (authorization code, implicit, client credentials) plus the refresh-token grant. The token endpoint documents only `authorization_code`, `client_credentials` and `refresh_token`. "What's new in Amazon Cognito" lists entries from February 2025 to 20 November 2026 and none is a device grant. The newest relevant additions (client ID metadata documents, dynamic client registration, both 19 November 2026) do not add it.
- **The one way I recommend:** host a small RFC 8628 authorization server of our own, as part of the broker, in front of Cognito. The device talks RFC 8628 to our endpoints. The verification page signs the person in with Cognito's authorization code grant and PKCE. We then hand the device a Cognito **access token only**, on a dedicated app client with one custom scope. We do not use AWS's sample as is: it fails several RFC 8628 requirements (see "What the AWS sample does").
- **What we would host:** four routes (device authorization, token, verification page with its callback, discovery metadata) as Lambda handlers behind the broker's existing API Gateway, with one DynamoDB table for pending requests. API Gateway's JWT authorizer checks the Cognito token on every other broker route.
- **Idle cost:** nothing for Lambda, API Gateway and DynamoDB on demand. The sample's Application Load Balancer is the part that bills while idle, and we would not use it.
- **Owner stays the Cognito `sub`:** yes, because the token the device receives is a Cognito token for the person who signed in at the verification page.
- **Main risk:** remote phishing and session fixation (RFC 8628 section 5.4). An attacker starts a device request and sends the victim the link; if the page approves without making the person confirm the code and the device, the attacker's device gets the victim's token. The mitigations are in this note, and they are the part most worth a security review. A close second: this is security-critical code we own and must keep correct.
- **Cognito cannot withhold the refresh token** (details below), so the withholding happens in our token endpoint. We must never call Cognito's revoke endpoint on it, because that also kills the access token we hand out.

## Cognito today

| Claim | Source |
|---|---|
| The user pool authorization server "issues tokens in response to three types of OAuth 2.0 authorization grants"; the page describes authorization code (with PKCE), implicit, client credentials, and the refresh-token grant. No device grant. Page last modified 2026-12-01. | <https://docs.aws.amazon.com/cognito/latest/developerguide/federation-endpoints-oauth-grants.html> |
| The token endpoint's `grant_type` examples are `authorization_code`, `client_credentials` and `refresh_token`; its errors list `unsupported_grant_type`. | <https://docs.aws.amazon.com/cognito/latest/developerguide/token-endpoint.html> |
| "What's new in Amazon Cognito" runs from February 2025 to November 2026. Nothing in it concerns a device authorization grant. Related 2026 entries: client ID metadata documents (19 Nov), dynamic client registration RFC 7591 (19 Nov), authentication level and method claims (17 Nov). | <https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-whats-new.html> |
| A search for a device-grant announcement found none. | web search, 2026-12-02 |

Limit of this evidence: a missing announcement proves nothing by itself, so the claim rests on the grants page and the token endpoint page, which both enumerate what exists. I did not read the PDF edition of the guide or run `/.well-known/openid-configuration` on a pool (that needs a pool; the ticket forbids creating one).

The thread digest's row (section 4) said "Cognito user pools don't support it natively". That holds on 2026-12-02.

## What the AWS sample does, and where it falls short

Sources: `aws-samples/cognito-device-grant-flow`, branch `main`, commit `0e5af82cb7ca5848cc05d3c0adcadaf876462cfa` (2024-02-02, "typo in link"; the repository's last push is that date). Its README says it demonstrates RFC 8628 "using Cognito, Lambda, and DynamoDB" and points to an AWS Security Blog post (I read the README and code, not the blog). Licence MIT-0. Paths below are relative to that repository.

**Shape.** An Application Load Balancer fronts one Lambda. `/device` sits behind the ALB's `authenticate-cognito` rule (`template/CFT-DeviceGrantFlowDemo-latest.yml:652`). A DynamoDB table (provisioned, 5 read and 5 write units on each of two indexes) holds the pending requests. After approval, the Lambda redirects the browser to Cognito's `/oauth2/authorize` (authorization code, PKCE, `identity_provider=COGNITO`; `Modules/authorization-path.js:62-95`). Cognito redirects to the sample's `/callback`, which stores the authorization code in DynamoDB (`Modules/callback-path.js`). When the device polls, the sample redeems that code at Cognito's token endpoint (`Modules/token-path.js:330-420`).

Against RFC 8628 (sections 3 and 5), RFC 9700 and the digest's list:

| Requirement | What the sample does | Evidence |
|---|---|---|
| Codes from a cryptographic generator (RFC 8628 section 5.1 asks for enough entropy; section 5.2 a "very high entropy" device code) | Codes, `state` and the PKCE verifier come from `Math.random()`, which is not a cryptographic generator. The ALB cookie helper also uses it. | `Modules/common.js:58`, `:69`; `Modules/authorization-path.js:57-62` |
| User code entropy (section 5.1; base-20 8-character example, section 6.1) | Default user code: 8 characters from digits plus consonants (`#B`, about 30 symbols), selectable down to numeric-only. With `Math.random` the entropy figure does not hold. | `template/…yml:82-100`; `Modules/token-path.js:143` |
| Rate limit user-code attempts (section 5.1) | None. `/device` looks the code up in a DynamoDB index on every request and answers "expired" on a miss. Nothing counts failures per code, per person or per source address. | `Modules/device-path.js:50-70` |
| Short user-code lifetime (section 5.4) | `expires_in` is 1800 or 3600 seconds (parameter `ZCodeExpiration`). Expiry is checked on use and a sweep rule deletes old rows on a schedule; there is no DynamoDB TTL attribute. | `template/…yml:30-35`, `:694-703`; `Modules/token-path.js:249` |
| Approval must resist remote phishing (section 5.4: tell the user they are authorizing a device and have them confirm it is theirs; display device information) | `verification_uri_complete` is `…/device?code=<code>&authorize=true`. Opening that link in a signed-in browser approves the request with a **GET**, with no confirmation page, no device description, no code to compare, and no CSRF token. | `Modules/token-path.js:156`; `Modules/device-path.js:131-160` |
| CSRF and login CSRF on the sign-in leg (RFC 9700 section 4.7) | `state` is a random value stored with the request, but the `/callback` route looks the request up by `state` alone. It does not check that the browser that returns is the browser that started the approval (no session cookie binding). | `Modules/callback-path.js:62-95` |
| One-time use of the device code | After the tokens are issued the row is set to `expired`. The check-then-write is not a conditional write, so two concurrent polls can both redeem. | `Modules/token-path.js:366-385` |
| Token endpoint format (section 3.4: form-encoded POST body with `grant_type`, `device_code`, `client_id`) | `client_id`, `device_code` and `grant_type` are read from the **query string**, which reaches logs and proxies. Codes are requested with `POST /token` with no `grant_type`, a non-standard replacement for the device authorization endpoint (section 3.1). | `Modules/token-path.js:80-125`, `:142-160` |
| Errors (section 3.5: `authorization_pending`, `slow_down`, `access_denied`, `expired_token`) | A denied request returns the string `denied`, not `access_denied`. `slow_down` is returned, but the interval is never increased by 5 seconds as section 3.5 requires. | `Modules/token-path.js:347`; `Modules/common.js:173-180` |
| Public clients | The public-client branch tests `HeaderClientAppId`, a variable declared only in the confidential-client branch. It looks as if public clients always get `401`. I did not run it. | `Modules/token-path.js:76`, `:117` |
| Which tokens reach the device (RFC 9700 section 2.2.2 and section 4.14: decide whether to issue refresh tokens by risk assessment) | `RESULT_TOKEN_SET` defaults to `ACCESS+REFRESH`, so the device gets a refresh token by default. | `index.js:39`; `template/…yml:17-24` |
| What is stored and how | The table holds the device code, user code, the PKCE verifier, `state` and the Cognito authorization code in plain attributes. Encryption with a customer key is off (`SSEEnabled: false`); point-in-time recovery is on, so the secrets also sit in backups. | `template/…yml:741-747` |
| Idle cost | An ALB, two subnets and a VPC bill while idle. | `template/…yml:359`, `:104-176` |

Conclusion: the sample is a demonstration of the shape (Lambda, DynamoDB, authorization code and PKCE for the sign-in leg). It is not a base to build on. The shape is worth keeping; the code is not.

## What a conforming implementation hosted by us must do

Endpoint by endpoint. "§" is the RFC section.

**1. Discovery.** Publish authorization server metadata with `device_authorization_endpoint`, `token_endpoint`, and `urn:ietf:params:oauth:grant-type:device_code` in `grant_types_supported` (RFC 8628 §4, RFC 8414). A client library can then discover where to go.

**2. `POST /device_authorization`** (RFC 8628 §3.1, §3.2). Form-encoded body with `client_id` and `scope`. Reject any `client_id` that is not our device client and any scope that is not the one allowed scope. Return JSON with `Cache-Control: no-store`: `device_code`, `user_code`, `verification_uri`, `verification_uri_complete`, `expires_in`, `interval`.
- `device_code`: at least 128 bits from a cryptographic generator (§5.2 asks for "very high entropy").
- `user_code`: base-20 `BCDFGHJKLMNPQRSTVWXZ`, 8 characters, shown with a dash (§6.1; about 34.5 bits). Draw by rejection sampling from a cryptographic generator, not by modulo.
- Lifetime short: minutes, not the sample's 30 to 60 (§5.4). Choose one value, for example 10 minutes (an owner choice below).
- Store only a keyed hash (HMAC-SHA-256) of each code, never the code itself. The device has the device code; the person typed the user code; the table needs neither in the clear.
- Set a DynamoDB TTL attribute on the row.
- Attach nothing the device says about itself as a trusted fact. The agent may send a label such as a hostname; the page shows it marked "reported by the device".

**3. Verification page** `GET /device` and `POST /device` (RFC 8628 §3.3, §5.1, §5.4).
- Enter the code: normalise as §6.1 says (uppercase, strip dashes). Rate-limit: count failed lookups per source address and per signed-in person, and throttle the route in API Gateway. §5.1 gives the arithmetic: with 34.5 bits, allowing about 5 attempts per code lifetime gives a 2^-32 chance.
- Make approval a **POST** protected by a CSRF token tied to a cookie, with the cookie `HttpOnly; Secure; SameSite=Lax`. Never approve on a GET, and ignore any `authorize=` parameter on `verification_uri_complete`.
- Before approval the page must say plainly that the person is authorizing a device, show the user code and the device label, and ask "is this code on your screen?" (§5.4). With `verification_uri_complete`, this check matters most.
- Sign-in: after confirmation, redirect to Cognito `/oauth2/authorize` with `response_type=code`, PKCE `S256`, a random `state`, and `prompt=login` so a stale managed-login session (valid for one hour per Cognito's token documentation) cannot approve silently. Bind `state` and the PKCE verifier to the browser by a second cookie (RFC 9700 §4.7), and reject a callback without it.
- The sign-in client should be a **confidential** app client, because the code exchange runs on our server, which can hold a secret.

**4. `GET /device/callback`.** Check `state` against the cookie, exchange the code at Cognito's `/oauth2/token` with the PKCE verifier, and keep the resulting **access token's `sub`**, not the tokens. Mark the request `approved` with a conditional write so a code can be approved once.

**5. `POST /token`** (RFC 8628 §3.4, §3.5). Form-encoded body: `grant_type=urn:ietf:params:oauth:grant-type:device_code`, `device_code`, `client_id`.
- Errors: `authorization_pending`; `slow_down` (and add 5 seconds to the stored interval for this and every later poll); `access_denied`; `expired_token`; `invalid_grant` for an unknown or used code.
- Poll check: compare the time of the last poll with the interval before anything else, and return `slow_down` when the client is early.
- Success is issued once, by a conditional write that moves `approved` to `consumed` before the response is built. A second poll gets `invalid_grant`.
- Token content: see the next section.

**6. After issue.** Delete the row, or keep a minimal audit record without the codes. The broker's own table, not this one, records tunnels and owners (ADR 0002).

### Which tokens the device ends up with

- Give the device **the access token only**: no ID token, no refresh token (RFC 9700 §4.14.2 lets the authorization server decide not to issue one, and then "the client MAY obtain a new access token by utilizing other grant types").
- Cognito itself returns a refresh token whenever the grant is `authorization_code`; the `offline_access` scope "has no effect, and omitting it does not suppress the refresh token" (token endpoint page). So **Cognito cannot withhold it per app client; our token endpoint withholds it by never passing it on**.
- Do **not** revoke it: `/oauth2/revoke` "also revokes … all access tokens that Amazon Cognito issued with this refresh token" (revocation endpoint page), which would kill the token we issued. Instead, set the device app client's refresh-token validity to its minimum, 60 minutes ("any value between 60 minutes and 10 years", refresh-token page). An unissued refresh token held by nobody expires on its own.
- Access-token lifetime is settable "between 5 minutes and 1 day … per app client" (access-token page). Use a short value on the device client. A device that needs another token runs the flow again; for an agent registering a tunnel that is the registration step, once.

## Scopes and lifetimes

- Resource servers define custom scopes (scopes, M2M and resource servers page). A scope can be allowed per app client, so a dedicated **device app client** can allow only `tunnel/register` (the name is a placeholder). The token then carries that scope.
- API Gateway's JWT authorizer (HTTP API) validates the signature, `iss`, `aud` or `client_id` ("validates `client_id` only if `aud` is not present"), `exp`, `nbf`, and that the token carries at least one of the route's scopes (`scope` or `scp`). It does not check a person's group, per-tunnel quotas or one-use limits; the broker does that. Source: <https://docs.aws.amazon.com/apigateway/latest/developerguide/http-api-jwt-authorizer.html>, page last modified 2026-12-01. Cognito pools are the documented issuer example.
- `client_id` pinning means a token from the device client is accepted on the registration route only if that route's authorizer lists the device client as audience, so a CLI token and a device token can be told apart.
- **What Cognito scopes cannot do:** name a single tunnel. "Register one tunnel" and "request grants" have no per-object form in a scope, so the narrowing happens in the broker (a registration code is one-use and counted per owner, ADR 0002) plus the short access-token lifetime.
- Resource binding (RFC 8707): a `resource` parameter sets the access token's `aud`, but "this feature is exclusive to managed login authentication", is available for the authorization-code and implicit grants from the authorize endpoint, and takes one resource per request (resource servers page). Our callback uses managed login, so it works, and it would give the token an audience of the broker. Optional; `client_id` pinning already separates device tokens.

## Alternatives that already speak the grant

**IAM Identity Center OIDC (`sso-oauth`).**
- The API has `RegisterClient`, `StartDeviceAuthorization` and `CreateToken`, with grant types authorization code, device code and refresh token. (API reference pages `API_RegisterClient`, `API_StartDeviceAuthorization`, `API_CreateToken`.)
- It cannot sign people in to our API. The Welcome page says the service "currently implements only the portions of the OAuth 2.0 Device Authorization Grant standard … that are necessary to enable single sign-on authentication with the AWS CLI", and that "the access tokens provided by this service grant access to all AWS account entitlements assigned to an IAM Identity Center user, not just a particular application". The IAM Identity Center user guide adds: "OAuth 2.0 grant flows are only available through AWS managed applications that support the flows." `CreateToken`'s `scope` parameter "has no effect; the access token will always include all scopes configured during client registration".
- The token is an Identity Center token for AWS services. Its subject is an Identity Center user id, not a Cognito `sub`, and API Gateway's JWT authorizer would need that service's issuer to publish keys we can use; I did not verify that it does. **Not an option.**
- Sources: <https://docs.aws.amazon.com/singlesignon/latest/OIDCAPIReference/Welcome.html>, `API_RegisterClient.html`, `API_CreateToken.html`, and <https://docs.aws.amazon.com/singlesignon/latest/userguide/customermanagedapps-saml2-oauth2.html>.

**Other identity providers with a native device grant.** Keycloak (`/realms/{realm}/protocol/openid-connect/auth/device`; <https://www.keycloak.org/securing-apps/oidc-layers>), Auth0 (<https://auth0.com/docs/get-started/authentication-and-authorization-flow/device-authorization-flow>), Okta (<https://developer.okta.com/docs/guides/device-authorization-grant/main/>), Microsoft Entra (<https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-device-code>), Google (limited-input devices only, <https://developers.google.com/identity/protocols/oauth2/limited-input-device>). I read the opening of each page to confirm the grant exists; I did not evaluate their scopes or pricing.

Can one of them keep the Cognito `sub` as the owner?
- **Federated in front of Cognito** (the other IdP is a user-pool IdP): the person signs in at the pool through that IdP, and Cognito "creates a user profile for your federated user in its own directory" (federation page), so the Cognito `sub` is the owner. But the device flow would run against the *other* IdP and the device would hold *that* IdP's token, whose subject is the IdP's id. Cognito's token endpoint has no token-exchange grant (it documents three grants), so that token cannot be turned into a Cognito token. The broker would have to map the IdP subject to the Cognito `sub` itself (Cognito stores the link in the `identities` attribute, populated by sign-in or `AdminLinkProviderForUser`), which is an identity lookup of our own and not the "Cognito `sub` straight from the token".
- **In place of Cognito:** a different user pool, a different owner id, and ADR 0002 decision 3 reopened. Only worth it if the owner wants to drop Cognito.

## The other half: authorization code with PKCE

- **Loopback redirects (RFC 8252 §7.3 says the server "MUST allow any port"):** Cognito's app-client page: "Amazon Cognito requires HTTPS over HTTP except for `http://localhost`, `http://127.0.0.1`, and `http://[::1]` for testing purposes only. For loopback hosts, Amazon Cognito accepts any port at runtime… if you register `http://localhost:3000/redirect`, Amazon Cognito also accepts `http://localhost:124/redirect` at runtime." So a CLI can use an ephemeral port with one registered loopback URL. Source: <https://docs.aws.amazon.com/cognito/latest/developerguide/user-pool-settings-client-apps.html> (same text on the authorize-endpoint page).
- **What the RFC and Cognito differ on:** Cognito says the loopback exception is "for testing purposes only" in the same sentence, yet applies it at runtime; RFC 8252 §7.3 recommends the IP literal over `localhost`. Register the `127.0.0.1` and `[::1]` forms. The path must still match what is registered; only the port is free.
- **PKCE** is supported in authorization code grants (grants page). The authorize-endpoint page has an "authorization code grant with PKCE" example; a public app client (no secret) is the documented client type for apps "in a browser or on a mobile device" (app client page).
- **A page in a browser:** use the same grant on a public client with an HTTPS callback; the implicit grant is "a legacy authorization grant" (grants page) and should stay off. The refresh token still arrives (token endpoint page), so a page should hold tokens in memory and treat the refresh token as the sensitive item (RFC 9700 §2.2.2: public-client refresh tokens must be sender-constrained or rotated). Cognito offers rotation as an app-client setting (refresh-token page).
- **Cognito-specific requirements the RFCs do not have:** a user pool domain for the authorize and token endpoints; callback URLs must be pre-registered, absolute, and without a fragment; the client credentials grant cannot share an app client with the code grant; the refresh token is always issued on the code grant.

## Choices left for the owner

1. **Host our own RFC 8628 endpoints in the broker (recommended), or drop Cognito.** The alternatives that "speak the grant" either cannot issue tokens for our API (IAM Identity Center) or change the owner id (Keycloak, Auth0 and the others).
2. **Code lifetime and attempt budget.** For example 10 minutes and 5 failed attempts per code. The RFC example (§5.1) ties these two numbers together with the code's 34.5 bits.
3. **How strict the approval page is.** Recommended: confirm the code and the device label on the page, always, including through `verification_uri_complete`. This costs one click and is the only defence against remote phishing the RFC describes.
4. **Access-token lifetime for the device client.** Recommended: as short as Cognito allows (5 minutes); the agent uses it once to obtain a registration code.
5. **Whether the device client is also what the agent uses for later reconnects.** If an agent needs to act again without a person, it needs a longer credential, and that is a separate decision (ADR 0002 lists clients that connect with nobody present as later work).
6. **A review gate.** This is about 4 routes of security-sensitive code. I suggest a security review (`foresight:review` with the Security heading) before it ships, and an end-to-end test that replays the sample's failures: brute-forced user codes, a GET approval, a double redeem, an early poll.

## Open points I could not settle from documentation

- Whether API Gateway's JWT authorizer can use the Cognito token's `client_id` claim for audience when `aud` is also present from resource binding: the page says `aud` wins "when both … are present". If we use resource binding, the authorizer's audience must be the resource URI, not the client id.
- The exact idle price of the sample's load balancer: not looked up; the point is only that it bills by the hour while idle.
- Whether Cognito will add the device grant: no roadmap statement in any source I read.
