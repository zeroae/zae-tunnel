# Ending a Cognito browser session, from AWS's documentation

What AWS's documentation says about the ways a sign-out can end the Cognito session that managed login leaves in the person's browser, for ticket #98 ("Signing out ends the browser's sign-in too"). Every claim names its source by URL, from AWS's developer guide and API reference or from the standards. What the pages do not say is marked **not documented**, and nothing here fills such a gap by guessing.

Every AWS page below was read on 2026-12-05. No AWS API was called and no AWS credentials were used; the only request to AWS was the public discovery document of the docs' example pool (fact 8). The pages change, so before building on a fact, read its page again.

## Summary

What each way ends, as the documentation states it. "Browser session" is Cognito's own session cookie at the user pool's domain.

| Way                                                                                 | This browser's session                                                                                                                                                            | This refresh token                                       | The person's other sign-ins                                                                                                                       |
| ----------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| `/oauth2/revoke` (our sign-out today), `revoke_associated_sessions` unset or `NONE` | Not ended                                                                                                                                                                         | Ended, with the access tokens it issued                  | Not touched: the person's other refresh tokens stay valid                                                                                         |
| `/oauth2/revoke` with `revoke_associated_sessions=LINKED`                           | Ends the "SSO session" that the token came through, but only when the pool has session tracking turned on. Whether that also makes the browser's cookie useless is not documented | Ended                                                    | Other refresh tokens stay valid, and so do the other token sessions of that same SSO session; other SSO sessions (other browsers) are not touched |
| `GET /logout` opened in the browser                                                 | Ended: the cookie is cleared, and with session tracking on, the SSO session is removed from the server                                                                            | Not ended: no token is revoked                           | Not touched                                                                                                                                       |
| `GlobalSignOut` (with the person's access token)                                    | Not ended (the cookie is not cleared), unless session tracking is on, when the person's SSO sessions are revoked as well                                                          | Ended, and so is every other refresh token of the person | All the person's refresh tokens end, on every device and app client                                                                               |
| `AdminUserGlobalSignOut` (IAM credentials)                                          | The same as `GlobalSignOut`                                                                                                                                                       | The same                                                 | The same                                                                                                                                          |

In short: only the logout endpoint is documented to clear the browser's cookie. Revoking a token ends one token and, at most, one SSO session. The two global sign-outs end everything of the person's but the cookie.

## 1. `/oauth2/revoke` revokes one refresh token and what came from it

The endpoint "revokes a user's access token that Amazon Cognito initially issued with the refresh token that you provide", the refresh token itself "and all subsequent access and identity tokens from the same refresh token". Requests to it "don't affect any of the user's other refresh tokens or the ID- and access-token children of those other refresh tokens". It also revokes the initial access token from interactive sign-in.

Sources: [the token revocation endpoint](https://docs.aws.amazon.com/cognito/latest/developerguide/revocation-endpoint.html); [Ending user sessions with token revocation](https://docs.aws.amazon.com/cognito/latest/developerguide/token-revocation.html). Read 2026-12-05.

Its request: POST, `application/x-www-form-urlencoded`, `token` (required, the refresh token), `client_id` (required for a public client, which has no secret), and a Basic `Authorization` header for a client with a secret. A revoked or invalid token draws HTTP 200; a token that is not a refresh token draws 400 `unsupported_token_type`; a client with revocation disabled draws 400 `invalid_request` (same page). Revoking needs the app client's token revocation turned on (`EnableTokenRevocation`; on by default for new clients) (token-revocation page).

This matches [RFC 7009 section 2](https://www.rfc-editor.org/rfc/rfc7009.html): a server must support revoking refresh tokens, should invalidate the access tokens of the same grant, and "may" revoke more, as its policy says.

## 2. The ticket's `revoke_associated_sessions` exists: it is a parameter of the revoke call, and it needs session tracking

The name is real, in two spellings for the same feature:

- On the endpoint, a request body parameter `revoke_associated_sessions`: "(Optional) Whether to also revoke the single sign-on (SSO) session that the refresh token was created through. Valid values are `LINKED` and `NONE`. The default is `NONE`." Source: [the token revocation endpoint](https://docs.aws.amazon.com/cognito/latest/developerguide/revocation-endpoint.html), with an example request that sends `revoke_associated_sessions=LINKED`.
- On the API, `RevokeAssociatedSessions` in [RevokeToken](https://docs.aws.amazon.com/cognito-user-identity-pools/latest/APIReference/API_RevokeToken.html), the same two values. `NONE` "revokes only the token session that is associated with the refresh token"; `LINKED` "also revokes the parent SSO session that the token session came through; the other token sessions that came through that SSO session aren't revoked. `LINKED` has no effect when session tracking is disabled or when the token session has no parent SSO session."

It is neither an app client setting nor part of refresh token rotation. It rests on a user pool feature, **session tracking**, described in [Managing user sessions](https://docs.aws.amazon.com/cognito/latest/developerguide/managing-user-sessions.html):

- It is "an opt-in feature that you turn on at the user pool level", off by default, turned on with the `SetUserPoolSessionConfiguration` operation (`UserSessionTracking`), and it "requires the user pool to be in the Essentials or Plus feature plan".
- Two kinds of session: an SSO session is "a server-side session created when a user signs in through managed login... backed by a browser cookie and scoped to a single browser or device"; a token session tracks "the lifecycle of a refresh token issued to a specific app client".
- The cascade table: from a token session, `LINKED` "also revokes the parent SSO session the token session came through. The other token sessions under that SSO session are not revoked."
- "When session tracking is off, Amazon Cognito does not store server-side session records".

So on a pool without session tracking, `revoke_associated_sessions=LINKED` does nothing. Whether the pool `zae-tunnel-test` has it on is a fact about our deployment, not about the documentation.

**Not documented:** whether revoking the SSO session makes the browser's `cognito` cookie stop signing the person in, or only the server-side record. The documentation says the SSO session is "backed by a browser cookie", and the logout page says `/logout` removes the SSO session "in addition to clearing the browser cookie", which treats them as two things. Only a measurement against the test pool would settle it.

**Other sign-ins.** The revocation pages say the other refresh tokens of the person are not affected (fact 1), and the `LINKED` row says the other token sessions of that SSO session stay. Nothing in the documentation says `LINKED` ends sign-ins on other devices, so the ticket's worry (that it "may end the person's sign-ins on their other devices") is not borne out by the documentation: other devices have their own SSO sessions (a session is "scoped to a single browser or device") and their own refresh tokens. Another app client on the same browser shares this browser's SSO session ("an SSO session lets the user access other app clients in the same user pool without re-authenticating"), and that session would end.

## 3. The logout endpoint: the one documented way to clear the browser's cookie

[The managed login sign-out endpoint](https://docs.aws.amazon.com/cognito/latest/developerguide/logout-endpoint.html), read 2026-12-05:

- `GET https://<domain>/logout`, "only supports `HTTPS GET`", made "through the system browser". "Your app must invoke this and other managed login endpoints in your users' browsers."
- It "signs out the user and redirects either to an authorized sign-out URL for your app client, or to the `/login` endpoint".
- Parameters: `client_id` (required), and one of `logout_uri` or `redirect_uri`. `logout_uri`: "Use `logout_uri` only with a `client_id` parameter"; its value must be one of the app client's **Allowed sign-out URLs**, and then Cognito redirects there, "ignoring all other request parameters". `redirect_uri` (with `response_type`, `state`, `scope`, `nonce`): the sign-out is followed by a redirect to `/login`, which after the next sign-in redirects to that `redirect_uri`, an **Allowed callback URL**, not a sign-out URL. With both, `logout_uri` wins.
- What it clears: "When session tracking is turned on for the user pool, the `/logout` endpoint also removes the user's single sign-on (SSO) session from the server, in addition to clearing the browser cookie." The [refresh token page](https://docs.aws.amazon.com/cognito/latest/developerguide/amazon-cognito-user-pools-using-the-refresh-token.html) says: "redirect them to the Logout endpoint, where Amazon Cognito clears their session cookie."
- What it does not do: "This doesn't revoke any tokens that were created from the SSO session; those remain valid until they expire or are revoked." So it neither revokes the refresh token nor ends any other sign-in. It also "doesn't sign users out of OIDC or social identity providers", which the person's IdP may still hold; whether a person who signed in through such a provider is asked for nothing again at the IdP is that provider's behaviour.
- `GlobalSignOut` does the opposite: it "doesn't clear the managed login session cookie", and its page points to this endpoint ([GlobalSignOut](https://docs.aws.amazon.com/cognito-user-identity-pools/latest/APIReference/API_GlobalSignOut.html)).

### Allowed sign-out URLs and a loopback `logout_uri`

**Not documented.** The pages on sign-out URLs say only this: "A sign-out URL indicates where your user is to be redirected after signing out" ([app client terms](https://docs.aws.amazon.com/cognito/latest/developerguide/user-pool-settings-client-apps.html)), and `logout_uri` must be "one of the **Allowed sign-out URLs**" (logout page). Neither says whether `http://localhost` or `http://127.0.0.1` are accepted for them, or whether any port is.

What is documented is for callback URLs only: Cognito "requires `HTTPS` over `HTTP` except for `http://localhost`, `http://127.0.0.1`, and `http://[::1]` for testing purposes only", and "for loopback hosts, Amazon Cognito accepts any port at runtime": a registered `http://localhost:3000/redirect` also accepts `http://localhost:124/redirect`; "other hosts require an exact match" (the same app client page; the same text is under `redirect_uri` on [the authorize endpoint](https://docs.aws.amazon.com/cognito/latest/developerguide/authorization-endpoint.html)). The text is headed "Allowed callback URLs" and speaks of `redirect_uri` and "a registered callback URL". Reading it as covering sign-out URLs would be a guess.

[OpenID Connect RP-Initiated Logout 1.0](https://openid.net/specs/openid-connect-rpinitiated-1_0.html) (which Cognito's endpoint resembles but is not stated to implement, with `logout_uri` and not `post_logout_redirect_uri`) says its redirect URI "MUST have been previously registered", and the OP must not redirect to a URI that does not exactly match a registered value. That is the standard's rule, not Cognito's documented behaviour.

If a loopback sign-out URL is not accepted, the redirect after sign-out has nowhere to land. The logout still clears the cookie before it redirects (the documentation gives no order, but "signs out the user and redirects"), and what the browser shows on a rejected `logout_uri` is **not documented**: the page has no error response section.

### Managed login and the classic hosted UI

The two do not differ here as far as the documentation goes. The `/logout` page is titled for managed login and says nothing separate for the classic UI, and [the endpoints page](https://docs.aws.amazon.com/cognito/latest/developerguide/managed-login-endpoints.html) says "The difference between managed login and the hosted UI is visible, not functional. Except for `/passkeys/add`, all paths are shared between the two versions of managed login branding." A domain uses one or the other ([managed login](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-managed-login.html)). The documentation does differ for `prompt` (fact 7): it is "available in the managed login branding version only, not in the classic hosted UI".

## 4. `GlobalSignOut` and `AdminUserGlobalSignOut`: all of the person's tokens, on every device, not the cookie

Both "invalidate the identity, access, and refresh tokens that Amazon Cognito issued to a user": the access tokens stop working for token-authorized operations, the ID token is refused by an identity pool with `ServerSideTokenCheck`, and the refresh tokens "no longer" work for refresh requests. Both say: "This operation doesn't clear the managed login session cookie. To clear the session for a user who signed in with managed login or the classic hosted UI, direct their browser session to the logout endpoint." Sources: [GlobalSignOut](https://docs.aws.amazon.com/cognito-user-identity-pools/latest/APIReference/API_GlobalSignOut.html), [AdminUserGlobalSignOut](https://docs.aws.amazon.com/cognito-user-identity-pools/latest/APIReference/API_AdminUserGlobalSignOut.html). Read 2026-12-05.

"All of the person's", "every device": [Ending user sessions](https://docs.aws.amazon.com/cognito/latest/developerguide/token-revocation.html) says each "revokes all of the requesting user's [or target user's] refresh, ID, and access tokens", and [Refresh tokens](https://docs.aws.amazon.com/cognito/latest/developerguide/amazon-cognito-user-pools-using-the-refresh-token.html) says "To sign users out from all current signed-in sessions, revoke all of their tokens with GlobalSignOut or AdminUserGlobalSignOut", offering "Sign out from all devices". With session tracking on, both "also revoke all of the user's token sessions and SSO sessions" ([Managing user sessions](https://docs.aws.amazon.com/cognito/latest/developerguide/managing-user-sessions.html)); that revokes the person's SSO sessions in all browsers, though whether it also clears this browser's cookie is **not documented**.

What each needs:

- `GlobalSignOut`: "a signed-in user's access token. It must include the scope `aws.cognito.signin.user.admin`". "Amazon Cognito doesn't evaluate IAM policies" for it: no IAM credentials. A token without that scope is not stated to work, and the page says the access token is the only input. Our sign-in would have to ask for that scope, and the app client to allow it (the app client terms page lists it among the OpenID Connect scopes).
- `AdminUserGlobalSignOut`: "you must use IAM credentials to authorize requests", with `UserPoolId` and `Username`. It could sign out any user in the pool, so a command-line program on a person's machine should not hold such credentials (a judgement, not the documentation's).

Both are broader than the ticket asks: they end the person's sign-ins on other devices, which the ticket says is the owner's choice.

## 5. Refresh token rotation has no part in ending a session

[Refresh tokens](https://docs.aws.amazon.com/cognito/latest/developerguide/amazon-cognito-user-pools-using-the-refresh-token.html), "Refresh token rotation": rotation reissues a refresh token on each refresh, invalidates the original (after an optional grace period of up to 60 seconds), and keeps the original validity window. Nothing on it ends a browser session, and it has no `revoke_associated_sessions` setting. It matters only in that, with rotation on, the refresh token the program holds is the latest one, and that is the one it must send to `/oauth2/revoke`.

## 6. Does revoking a refresh token end the browser's session? Not by itself

For the revoke without `LINKED`, the documentation says nothing of the browser. The strongest statements are the negative ones: the refresh token page says, of a user who was signed out with the global calls: "Because managed login session cookies don't expire automatically, your user can re-authenticate with a session cookie, with no additional prompt for credentials", and sends the app to the logout endpoint. The managed login page says: "With this cookie, users can sign in again with the same authentication method for one hour" and "Changes to user attributes or authentication factors have no effect on their ability to sign in again with their browser cookie" ([things to know](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-managed-login.html)). Revoking a refresh token is not among the things it lists as ending the cookie.

## 7. `prompt=login` makes the next sign-in ask again, without ending the session

An alternative the ticket does not name. [The authorize endpoint](https://docs.aws.amazon.com/cognito/latest/developerguide/authorization-endpoint.html): `prompt=login` "requires users to re-authenticate even if they have an existing session... Authenticated users who have an existing session can return to sign-in without invalidating that session. When a user who has an existing session signs in again, Amazon Cognito assigns them a new session cookie." It is "available in the managed login branding version only, not in the classic hosted UI". Without `prompt`, "users must sign in unless their browser has a valid managed login session cookie". This changes the next sign-in (asked again), not the sign-out, and leaves the old session where it is. A program that sets it on every sign-in would never reuse a browser session, which is a different behaviour from "sign-out ends the browser's session".

## 8. The discovery document: the docs do not name an `end_session_endpoint`

[Identity provider and relying party endpoints](https://docs.aws.amazon.com/cognito/latest/developerguide/federation-endpoints.html), read 2026-12-05: `https://cognito-idp.<Region>.amazonaws.com/<pool id>/.well-known/openid-configuration` is "a directory of the OIDC architecture of your user pool", where applications "can discover the authorization, token, and userInfo endpoints". The page's table of endpoints lists `/oauth2/authorize`, `/oauth2/token`, `/oauth2/userInfo`, `/oauth2/revoke`, `/oauth2/register`, the two `.well-known` documents, `/oauth2/idpresponse`, `/saml2/idpresponse` and `/saml2/logout`; the `/logout` page is documented separately under managed login. The document "might be updated at any time", and clients must ignore members they do not know.

**Not documented:** whether the document has an `end_session_endpoint`. None of the pages read here (federation endpoints, the endpoints reference, the logout page, [the OIDC IdP page](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-oidc-idp.html)) contains the name. The only public document I could ask for was the docs' example pool, `us-east-1_EXAMPLE`, which answers HTTP 404 `User pool us-east-1_EXAMPLE does not exist.`; the docs name no real pool whose document is public. Reading our own pool's document would settle what it lists, and needs no credentials (it is public), but it is a measurement, not documentation. Even if it were present, the documentation of `/logout` takes `logout_uri` and not the standard's `post_logout_redirect_uri` and `id_token_hint`, so a client built on the discovery standard would need Cognito's own parameters.

## 9. The cookie's lifetime: one hour, and one page says otherwise

- [Managed login, "The one-hour managed login and hosted UI session cookie"](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-managed-login.html): "Amazon Cognito sets a cookie in their browser. With this cookie, users can sign in again with the same authentication method for one hour." "Authentication with the session cookie doesn't reset the cookie duration to an additional hour. Users must sign in again if they attempt to access your sign-in pages more than an hour after their most recent successful interactive authentication." It is the `cognito` cookie, "preserves successful sign-in attempts for an hour", scoped to the pool's endpoints.
- [Refresh tokens](https://docs.aws.amazon.com/cognito/latest/developerguide/amazon-cognito-user-pools-using-the-refresh-token.html): "sessions are set in a browser cookie and are valid for one hour"; a token refresh "doesn't renew the managed login session cookie". [SAML session initiation](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-SAML-session-initiation.html): "Managed login maintains user sessions in a browser cookie that's valid for 1 hour."
- The same refresh token page also says, in its sign-out paragraph, "managed login session cookies don't expire automatically". That contradicts the one hour on the same page. **The documentation is inconsistent here**; three pages say one hour, and one sentence says it does not expire.
- With session tracking on, the SSO session has its own lifetime: per app client `SSOSession.MaxValidityMinutes`, 0 to 129,600 minutes (90 days), default 60; "every SSO session expires 90 days after the user's last fresh authentication, unless it is revoked earlier"; silently reusing it does not reset it ([Managing user sessions](https://docs.aws.amazon.com/cognito/latest/developerguide/managing-user-sessions.html)). How this relates to the one-hour cookie page is **not documented**: both describe reuse of a browser sign-in without a password.

So, for the ticket's premise: after our sign-out, the next sign-in from that browser asks for no password for up to one hour after the person's last interactive sign-in, by the managed login page, and for longer if the pool has session tracking and a longer `MaxValidityMinutes`.

## Not documented, in one list

- Whether `LINKED` (a revoked SSO session) makes the browser's cookie stop working (fact 2); and whether the global sign-outs, with session tracking, clear this browser's cookie (fact 4).
- Whether Allowed sign-out URLs accept `http://localhost`, `http://127.0.0.1` or `http://[::1]`, and whether any port is then accepted (fact 3). The any-port rule is written for callback URLs only.
- What `/logout` does with a `logout_uri` that is not registered (no error response is documented).
- Whether the discovery document names an `end_session_endpoint` (fact 8).
- Whether the one-hour cookie is the same thing as the SSO session with `MaxValidityMinutes` (fact 9), and which of "one hour" and "don't expire automatically" is right.

## Sources, in one list

All read on 2026-12-05.

- https://docs.aws.amazon.com/cognito/latest/developerguide/revocation-endpoint.html
- https://docs.aws.amazon.com/cognito/latest/developerguide/token-revocation.html
- https://docs.aws.amazon.com/cognito/latest/developerguide/managing-user-sessions.html
- https://docs.aws.amazon.com/cognito/latest/developerguide/logout-endpoint.html
- https://docs.aws.amazon.com/cognito/latest/developerguide/authorization-endpoint.html
- https://docs.aws.amazon.com/cognito/latest/developerguide/user-pool-settings-client-apps.html
- https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-managed-login.html
- https://docs.aws.amazon.com/cognito/latest/developerguide/managed-login-endpoints.html
- https://docs.aws.amazon.com/cognito/latest/developerguide/amazon-cognito-user-pools-using-the-refresh-token.html
- https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-SAML-session-initiation.html
- https://docs.aws.amazon.com/cognito/latest/developerguide/federation-endpoints.html
- https://docs.aws.amazon.com/cognito-user-identity-pools/latest/APIReference/API_RevokeToken.html
- https://docs.aws.amazon.com/cognito-user-identity-pools/latest/APIReference/API_GlobalSignOut.html
- https://docs.aws.amazon.com/cognito-user-identity-pools/latest/APIReference/API_AdminUserGlobalSignOut.html
- https://www.rfc-editor.org/rfc/rfc7009.html
- https://openid.net/specs/openid-connect-rpinitiated-1_0.html

## Measured on the test deployment, 2026-12-05

After the documentation was read, one of its gaps was measured on `zae-tunnel-test` (managed login's newer version), with `curl`, with no cookie and no sign-in. The app client had one Allowed sign-out URL, `http://127.0.0.1/signed-out`, which CloudFormation took.

| `logout_uri` sent to `GET /logout` with the app client's `client_id`                                                                                  | Cognito's answer                                                                                                           |
| ----------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- |
| `http://127.0.0.1/signed-out`, exactly as registered                                                                                                  | 302 to `http://127.0.0.1/signed-out`, with nothing added                                                                   |
| `http://127.0.0.1:54321/signed-out`, `http://127.0.0.1:61234/signed-out`                                                                              | 302 to `/login?client_id=…&logout_uri=…`, which answers 400 with "Invalid request. Please check your input and try again." |
| `http://127.0.0.1:54321/signed-out?state=abc`, `http://127.0.0.1:54321/other`, `http://localhost:54321/signed-out`, `https://evil.example/signed-out` | the same                                                                                                                   |

So an Allowed sign-out URL on a loopback address is accepted when registered, but **only as it is registered, port and all**: the rule that takes any port on a loopback address holds for callback URLs alone. A program that listens on a port the system picks cannot be sent back to.

Then, with this branch deployed and the three sign-out URLs registered, one HTTP client with one cookie jar stood in for one browser, signing in as the test pool's examples user through `zae-tunnel sign-in`:

1. The first sign-in showed the password form. Afterwards the jar held `cognito`, `XSRF-TOKEN`, `lang` and `post-auth`.
2. A second sign-in was sent straight back to the command line with a code, and asked nothing: the session the documentation describes (section 9).
3. `zae-tunnel sign-out`'s address cleared every cookie but `lang` and sent the browser back to `http://127.0.0.1:21894/signed-out`, and the command line said "Signed out".
4. The next sign-in showed the password form again.

With port 21894 taken, the sign-out sent the browser back to `http://127.0.0.1:26631/signed-out`.

## What was decided

The owner, 2026-12-05, on #98: a sign-out opens the logout endpoint in the browser after it revokes the refresh token (section 3), and so ends only that browser's session, leaving the person's other sign-ins as they are. After the measurement above: the app client registers three fixed loopback sign-out URLs, and the command line listens on the first whose port is free.
