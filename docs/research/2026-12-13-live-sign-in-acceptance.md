# GitHub team access and client compatibility in 0.2.0

On 13 December 2026 we ran [#384](https://github.com/zeroae/zae-tunnel/issues/384) against [6a769e4](https://github.com/zeroae/zae-tunnel/commit/6a769e4463b8df1183c807381803694216ca669b03aad946c0b39855d9f39454) on Linux arm64. We built the CLI, browser package, CDK constructs and Lambda packages from that commit. The old executable came from the published 0.1.1 Linux arm64 archive and matched the release checksum. All times below are UTC.

## What we deployed

We used isolated stacks in us-east-1, a private GitHub App with read-only organisation membership access, one test team and one consenting member. The CI deployment and the earlier proof were left alone. The shortened lifetimes for this run were two minutes for access tokens, two minutes for grants and twelve minutes for a sign-in.

1. We deployed the issuer without an App or brokers, along with a private bucket and CloudFront for the test page. At 05:46 both discovery documents and the public keys answered successfully. The issuer Lambda package hash matched the build.
2. The owner registered and installed the App. We supplied its IDs, client secret and signing key to the release wizard. It wrote a SecureString and verified an RS256 signature from KMS against the App's public key. [#418](https://github.com/zeroae/zae-tunnel/issues/418) led to the automated setup tested below.
3. We configured the issuer with the App. At 05:58 both discovery documents and the keys still answered at the same address. We then deployed two brokers with that issuer and no Cognito pool. A admitted the test team. B admitted nobody. At 06:00 both protected resource documents identified their own broker and the same issuer.
4. We served the shipping browser package on a separate origin. The published client document, HTML, JavaScript and WebAssembly matched the local files byte for byte. We added a temporary second hostname to A so the device could check another address. A device trusts its registered hostname without fetching a document for it.

## Sign-in and isolation

The 0.2.0 CLI started from A's hostname. The issuer logged admission at sign-in and again at the code exchange at 06:03:13. The CLI listed tunnels. The page signed in separately and the owner saw a successful tunnel list. Its exchange completed at 06:03:38.

The CLI used the [published client document](https://zeroae.github.io/zae-tunnel/oauth/cli.json). We checked the public file separately. The CLI request and the issued token both named that URL. The deployed issuer must fetch and validate that document before starting GitHub sign-in, as implemented in `crates/zae-tunnel-issuer/src/sign_in.rs` and `documents.rs` in the same directory. This is end-to-end evidence of the fetch. We had no access log from the hosting service.

At 06:03:14 the same access token sent to `GET /tunnels` returned HTTP 200 at A and HTTP 401 at B. This checks the audience boundary independently of B's admission policy.

## Client and device compatibility

- In a separate deployment with the construct's own Cognito pool, we created one disposable account with email delivery suppressed. Each CLI used a fresh browser session and configuration. At 05:56:14 the 0.1.1 CLI signed in and listed tunnels. At 05:56:15–16 the 0.2.0 CLI did the same. We deleted the account and confirmed its absence at 05:56:18.
- At A, the 0.1.1 CLI exited 1 before opening a browser. With the host redacted, it printed `broker unreachable: https://<broker-A>/.well-known/zae-tunnel answered 404`. The handbook tells operators to have users upgrade.
- The new CLI created a tunnel. The 0.1.1 executable registered it by one-use code in a separate device configuration, added a loopback echo service and ran the foreground agent. It logged `a newer zae-tunnel is needed: this one is 0.1.1, and its broker accepts 0.2.0 or newer` once. Its address file held only A's original hostname. A session from the new CLI through that hostname returned three different challenges intact at 06:03:38–40.
- We stopped the old agent and started the 0.2.0 agent on the same registration. It saved both addresses without an upgrade notice. Both names served the same list at `/.well-known/oauth-protected-resource`. The second name was freshly created and the system resolver had cached its earlier absence, so we used a separate resolver for the new agent. We left system DNS settings alone.

## How long a removed member could still use the tunnel

We opened one encrypted session from the 0.2.0 CLI to the 0.2.0 device agent. We sent a fresh random challenge about once a second on one TCP stream and compared the replies byte for byte. A separate process kept the access token from the last successful renewal in memory and called A with it about every two seconds. Neither client signed in again during this measurement.

| Time         | Observation                                                                                     |
| ------------ | ----------------------------------------------------------------------------------------------- |
| 06:04:14.943 | The session opened.                                                                             |
| 06:04:25.417 | Renewal succeeded and the access token returned HTTP 200.                                       |
| 06:04:25.824 | GitHub acknowledged removal. We used this as time zero and confirmed the membership was absent. |
| 06:04:26.722 | The next renewal failed with `sign-in needed` after 0.898 seconds. The issuer logged a refusal. |
| 06:04:26.847 | The previously issued token still returned HTTP 200.                                            |
| 06:06:06.918 | The first sampled HTTP 401 arrived about 101 seconds after removal.                             |
| 06:06:12.630 | The last valid echo arrived after 106.806 seconds. We verified 117 echoes in all.               |
| 06:06:18.635 | The next read timed out after five seconds. We stopped sending challenges.                      |
| 06:06:27.834 | We verified that GitHub had restored the same member to the original maintainer role.           |
| 06:07:13.647 | The CLI log recorded `refused: grant expired` about 168 seconds after removal.                  |

With these settings the upper bound was 240 seconds. Both the last successful response and the later grant refusal fell within it. The timeout alone cannot establish the instant the session ended. We measured one removal, so the first refused renewal is an observation, not a guaranteed propagation delay.

The foreground process kept listening locally after reporting the refusal. We stopped it and the agent manually at 06:08:30–32. We removed the temporary hostname, then verified that Route 53 and API Gateway no longer listed it, that A again advertised only its original address and that the stack outputs matched those from before the alias.

## Signing back in and signing out

After membership was restored, the owner signed the CLI back in at 06:09:03. The CLI listed tunnels successfully. Again the same token returned 200 at A and 401 at B. At 06:09:29 the CLI signed out and reported that the browser's sign-in was left alone. A subsequent CLI token request failed with `sign-in needed`.

In the same browser tab, the owner chose **Check access** and saw one tunnel. The issuer recorded a successful renewal at 06:10:45, seven minutes into the twelve-minute window that started with the first page exchange at 06:03:38.

At 06:16:10 the issuer refused that tab's next renewal and logged `the sign-in's life is over`. The intermediate renewal had not restarted the window.

The page reported `sign-in needed` but left **Sign in with GitHub** disabled. The owner reloaded the tab, signed in again and saw one tunnel. The issuer logged admission at 06:17:46 and a successful exchange at 06:17:47. The owner then signed out of the page. These observations cover the sign-out actions and their visible results. We did not replay a revoked browser credential or sign the person out of GitHub.

### Why the first build required a reload

The issuer refused the expired grant correctly. In the same `PageSignIn` instance, a refused renewal cleared the stored sign-in but left the previous access token in memory. The `signedIn` getter still returned true, so the page disabled its sign-in button. After a reload, the new instance correctly reported that the user was signed out.

We reproduced this with the issuer fixture. We gave the access token a one-second lifetime, completed sign-in, returned `invalid_grant` on renewal and checked `signedIn` on the same object. The first build returned true even with empty storage. Its refusal test used a fresh instance, which missed the retained token. Clearing the held token when the matching saved sign-in is discarded passed this check and all 27 tests from `packages/zae-tunnel/test/issuer.test.mjs` in an isolated experiment. The live run used the unchanged candidate.

[Bug #419](https://github.com/zeroae/zae-tunnel/issues/419) tracks this result. [PR #420](https://github.com/zeroae/zae-tunnel/pull/420) adds a regression test and clears the held token inside the existing check for a matching refresh token. We verified re-entry with the proposed fix in Chromium against fixtures. The package's 127 tests passed locally.

## The six release gates

The [proof's answer](https://github.com/zeroae/zae-tunnel/issues/352#issuecomment-7626715041) lists the gates. We used the scope agreed in [#384](https://github.com/zeroae/zae-tunnel/issues/384) for the live cases.

| Gate                                    | Result and evidence                                                                                                                                                                                                                                                                                                                                              |
| --------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1. A retry cannot bypass membership     | Met. The release checks a spent token that still carries a retry response. The removed-member replay test in `crates/zae-tunnel-issuer/tests/renewal.rs` passed locally, along with 25 other issuer tests across exchange, metadata, refusals and renewal. We did not replay a real credential.                                                                  |
| 2. Issuer first                         | Met. The staged deployment above served both discovery documents and public keys before either JWT authorizer existed.                                                                                                                                                                                                                                           |
| 3. Upgrade guidance and agent discovery | Met. The 0.1.1 executable results above match the guidance in `docs/sign-in/github.md`. The default agent floor check passed at 0.2.0. The new agent kept the second address. Its standard discovery document was available and the legacy path returned 404.                                                                                                    |
| 4. Security review coverage             | Met. The sign-in rule in `scripts/ci/security-paths.sh` covers the entire issuer crate, including the renewal check, client document fetch, GitHub callback with its cookie and state, and rejection of requests missing a resource.                                                                                                                             |
| 5. Live acceptance                      | Met across both runs. The first run covered the live cases. The follow-up confirmed that [#420](https://github.com/zeroae/zae-tunnel/pull/420) fixed re-entry after expiry and verified browser sign-out against the issuer's records.                                                                                                                           |
| 6. Accurate metadata                    | Met. The live OAuth and OpenID discovery documents agreed. They listed code and refresh grants, the code response type, public client authentication, S256, revocation and client document support. They advertised neither a device grant, client credentials, secret-based authentication nor a registration endpoint. The key set exposed one public RSA key. |

## Limits of the first run

For the first run, fixtures alone covered a person outside the organisation, an organisation member outside the team, a changed GitHub login, a renamed team, an unreachable GitHub API and a token signing failure. This run used one team, one person and one region. We later checked [access through a child team](#organisation-and-parent-team-access). We verified App key replacement in a separate [recovery test](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-github-app-key-rotation-run-sheet.md#live-results). Enterprise single sign-on remains untested. The run did not change a deployment's sign-in provider.

## Cleanup of the first deployment

We removed the test tunnel, deleted the page contents and the SSM parameter, and verified deletion of both acceptance stacks and the site bucket. All five test KMS keys entered pending deletion. The imported App key was scheduled for 20 December 2026 and the four stack keys for 12 January 2027. GitHub confirmed the original active maintainer role after cleanup. The owner later removed the test App.

## Follow-up on the merged setup and browser fixes

We ran a second, narrower check on [08a70ef](https://github.com/zeroae/zae-tunnel/commit/08a70ef6960cc009fc08896c1f5cc84676e12ceca558190fb82e28743b96e751) on 13 December 2026. This build includes the [browser fix](https://github.com/zeroae/zae-tunnel/pull/420) and [issuer-hosted App registration](https://github.com/zeroae/zae-tunnel/pull/421). The CLI, device, removal and broker isolation results above remain observations from the first build. We made no changes to team membership in this follow-up.

### Registering the App from a phone

We built the release packages from a clean source archive and deployed the issuer in setup mode in a new stack in us-east-1. The issuer used a single Lambda function and DynamoDB table. At 18:20:24–25 the two discovery documents agreed and the key set contained one public RSA key. The deployed Lambda package matched the local build. We checked that the App key was waiting for import, the secret parameter was absent and the role had the temporary import and write permissions.

The owner followed the wizard's one-time link on a phone, registered the private App and confirmed installation on the issuer's page. The issuer logged registration at 18:44:06. The recorded App and installation IDs matched GitHub's installation on the intended organisation. GitHub reported only read access to organisation members, selected repositories and no event subscriptions. The issuer imported the RSA signing key into KMS and created a standard SecureString in Parameter Store. We verified the key was enabled and the parameter was at version 1. The owner needed neither an SSH tunnel nor a manual handoff of the private key or client secret.

### Disabling setup

We updated the stack with the saved App configuration before creating the broker. The original Lambda, table, API and role kept their physical IDs. The same Lambda package served discovery and public keys at the original address at 18:46:29. Both `/setup/github` and `/setup/github/callback` returned HTTP 404. The deployed function had no setup settings. Its role had no inline policies, and the only KMS and SSM actions in its attached policy were `kms:GetPublicKey`, `kms:Sign` and `ssm:GetParameter`. We inspected the deployed policy without attempting a write. The imported key remained in KMS after it left the stack.

The owner saw a GitHub webhook ping return HTTP 404. [GitHub sends a ping when a webhook is created](https://docs.github.com/en/webhooks/webhook-events-and-payloads#ping). The [manifest](https://docs.github.com/en/apps/sharing-github-apps/registering-a-github-app-from-a-manifest) set `hook_attributes.active` to `false` and supplied a URL ending in `/github/webhook`. The tested issuer (`08a70ef`) had no handler at that path. In the [later run](2026-12-13-github-app-key-rotation-run-sheet.md#live-results), the issuer verified the initial ping and five redeliveries and returned HTTP 204 each time. Sign-in uses `/github/callback` and checks membership through GitHub's API. We did not verify the saved webhook switch or observe a regular event delivery.

### Browser sign-in after the update

We added one broker for the test team. The stack contained no Cognito resources. We verified broker discovery, the issuer's metadata and keys, and the absence of setup routes and grants again. The page, its client document, the JavaScript for sign-in and the WebAssembly file on CloudFront matched the local build byte for byte. The test page used two-minute access tokens and a four-minute sign-in window.

At 18:49:46 the issuer admitted the member at GitHub sign-in and at 18:49:47 it admitted the member again at the code exchange. The owner saw a successful request with zero tunnels, as expected on the new broker. This exercised the App's sign-in callback and client secret end to end.

The test page called the broker again automatically. The issuer logged an admitted renewal at 18:51:09. The four-minute window measured from the first exchange ended at 18:53:47.

After that window, the owner used the same tab to sign in again without reloading and saw zero tunnels. The issuer recorded admission at 19:38:40 and a new code exchange at 19:38:41. This confirms the fix for [#419](https://github.com/zeroae/zae-tunnel/issues/419) on a phone. The follow-up logs contain no explicit expiry refusal. The earlier run at 06:16:10 provides that evidence.

### Checking sign-out

At 19:40:02 the issuer admitted the test page's automatic renewal after the second sign-in. The owner confirmed that **Sign out** was still enabled. At 19:42:58 the issuer's table held two refresh records, both past their 19:42:42 expiry time, and no revocation marker for the token family.

The owner tapped **Sign out** and saw **Signed out of the tunnel**. The issuer handled a request at 19:43:13. At 19:43:36 a consistent read of the table showed a family revocation marker and no refresh records. We checked record counts and expiry times without reading or replaying the tokens. This verifies sign-out after expiry. To check revocation before expiry, we ran `node --test test/production-issuer.test.mjs` in `packages/zae-tunnel` at the same commit. All four tests passed in Chromium with the release issuer, a GitHub fixture and a local AWS emulator. The sign-out test verified that the issuer accepted the revocation and then refused the revoked refresh token.

### Cleanup of the follow-up deployment

At 19:47 we confirmed that CloudFormation had deleted the test stack and that the site bucket and secret parameter were gone. All three test KMS keys were pending deletion. The imported App key was scheduled for 20 December 2026 and the two stack keys for 12 January 2027. The owner removed all zae-tunnel Apps. We confirmed that the organisation listed no remaining zae-tunnel App installations.

## Organisation and parent-team access

On 13 December 2026 we ran [#424](https://github.com/zeroae/zae-tunnel/issues/424) and [#425](https://github.com/zeroae/zae-tunnel/issues/425) on the same `08a70ef` build, in a separate stack in us-east-1. We used the issuer-hosted setup with a new private GitHub App. It had read-only access to organisation members and no event subscriptions. The issuer had two policies, which we checked in the deployed Lambda configuration.

- Broker A admitted the whole organisation with `wholeOrganization: true` and no list of teams.
- Broker B admitted only the parent team. Its policy never named the child.

### How to repeat the check

Use two empty brokers and a consenting organisation member. Create a temporary parent team and one child with no repository grants. Check that the person is on neither team before adding them to the child alone. If the person created either team, remove the automatic membership first. Compare the parent team's direct and total membership counts. Use the App installation's token to check the organisation and both teams. Record only the status and membership state.

In one tab, sign in to each broker with the browser client and list tunnels. Create a fresh `PageSignIn` for the same broker in that tab and list tunnels again. This forces a renewal because the new instance has the saved refresh token but no in-memory access token. Check the issuer logs for admission at sign-in, code exchange and renewal. Remove only the child membership. Repeat the membership lookups and force another renewal for each broker before the sign-in window closes. Sign out, remove both test teams and clean up the deployment. Retire the disposable App separately.

### Membership checks

At 20:20:21 both team lookups returned 404. After we added the person to the child, GitHub reported one direct member in the child and zero in the parent. The parent's total membership was one.

At 20:25:08 the App installation saw HTTP 200 and `state: active` for the organisation and both teams. The issuer's `GET /organizations/{id}/memberships/{login}` returned the same result as [GitHub's documented route by organisation login](https://docs.github.com/en/rest/orgs/members#get-organization-membership-for-a-user). This confirms the numeric route worked for this installation. The [team lookup](https://docs.github.com/en/rest/teams/members#get-team-membership-for-a-user) used both numeric IDs.

### Sign-in and renewal

The owner used the phone page and the release browser package. Each broker returned zero tunnels, as expected. The issuer recorded these decisions in UTC.

| Broker                | Sign-in  | Code exchange | Renewal before removal | First renewal after removal |
| --------------------- | -------- | ------------- | ---------------------- | --------------------------- |
| A, whole organisation | 20:29:15 | 20:29:15      | 20:29:16 and 20:29:26  | Admitted at 20:30:07        |
| B, parent team        | 20:29:23 | 20:29:24      | 20:29:25               | Refused at 20:30:08         |

At 20:29:46 we removed the member from the child. The parent and child then both had zero members. At 20:29:50 the installation saw 404 for both team lookups and 200 with `active` for both organisation lookups. The owner tapped **Check both again** in the same tab. Broker A still returned zero tunnels. Broker B showed **Sign-in needed**. The owner signed out.

The first renewal we attempted after removal was refused for B. This run measured neither the earliest moment GitHub reflected the change nor the expiry of an existing access token. We used a single organisation owner, one parent and one child, and left organisation membership untouched throughout. A separate check above measures how long an existing session can continue.

### Local checks and limits

We ran the issuer's eight admission tests from `08a70ef` and two temporary tests against the GitHub fixture and AWS emulator. All ten passed. The [admission tests](https://github.com/zeroae/zae-tunnel/blob/08a70ef6960cc009fc08896c1f5cc84676e12ceca558190fb82e28743b96e751/crates/zae-tunnel-issuer/tests/admission.rs) cover active members, outsiders, broker isolation and missing or empty policies. In the temporary cases we made the organisation lookup return `pending` at sign-in and 404 after an admitted member left. We also replayed active and absent parent membership for a child-team member, including refusal of someone outside both teams. The issuer denied pending membership and returned `invalid_grant` at the first renewal after either membership ended.

These extra tests ran in a disposable copy. They are not part of the regression suite. The fixture supplied the effective parent membership directly. The live GitHub results above establish where that membership came from.

### Cleanup of the membership check

We deleted the two temporary teams and confirmed that neither was listed. At 20:34 we verified that CloudFormation had deleted the stack, the site bucket and secret parameter were gone and all four test KMS keys were pending deletion. We left retirement of the private GitHub App to the owner.
