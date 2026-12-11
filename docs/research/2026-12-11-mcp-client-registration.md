# What an MCP client's standards ask of a client that starts from a hostname, and which issuers support each part

Evidence for ticket #350, under the map #284. It answers four things: what the standards an MCP client follows say today, what a client ID metadata document means for our clients, which issuers support each part, and where all of this differs from what #292 and #335 decided. It recommends nothing.

**How to read the marks.** Everything was gathered on 2026-12-11.

- **read**: taken from a specification, a vendor's documentation page or a project's source, fetched whole that day. No search summary is used anywhere.
- **tried**: one request sent to a public endpoint with no account: a `GET` of a metadata document, or a CORS preflight (`OPTIONS`) of a token endpoint, each with `Origin: https://example.com`. Nothing here signed in, registered a client, or touched a deployment, a pool, a tenant or a realm of ours.
- **carried**: measured or read by an earlier ticket and not repeated; the ticket is named.
- **not established**: looked for and not found, or not looked for; section 6 lists them.

**Words.** The standards' "authorization server" is the deployment's **issuer**, and their "protected resource" is the **broker** at one of its **addresses** (`GLOSSARY.md`). "CIMD" is the standards' own short name for a client ID metadata document, and "DCR" for dynamic client registration (RFC 7591). The earlier note is `docs/research/2026-12-10-oauth-protected-resource-metadata.md` on the branch `research/oauth-protected-resource-metadata`; its facts stand unless a row below replaces them.

## 1. The standards' text today

### Which revision

- **MCP's current revision is `2026-07-28`** (tried: `https://modelcontextprotocol.io/specification/latest` redirects to `/specification/2026-07-28`). The specification's repository holds the folders `2024-11-05`, `2025-03-26`, `2025-06-18`, `2025-11-25`, `2026-07-28` and `draft` (read). The authorization pages of `2026-07-28` were last changed on 2026-11-24, by commit `2bbace557b`, "fix small errors" (read). Everything below quotes those pages at that commit: [authorization](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization), [authorization server discovery](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/authorization-server-discovery), [client registration](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/client-registration), [security considerations](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/security-considerations).
- **The client ID metadata document is an Internet-Draft, not an RFC.** `draft-ietf-oauth-client-id-metadata-document` is at revision **03**, of 2026-11-02, an active working-group document of the IETF's OAuth group, with no intended status recorded and an expiry of 2027-05-06 (tried: [datatracker](https://datatracker.ietf.org/doc/draft-ietf-oauth-client-id-metadata-document/)'s API). **MCP `2026-07-28` cites revision 00** in every link (read). Revision 03 differs from 00 in ways section 2 names.
- **Dynamic registration is RFC 7591**, of July 2015. MCP deprecates it: "deprecated as of protocol version `2026-07-28`", it "remains in the specification for at least twelve months after that revision's release before it becomes eligible for removal", and it stays "for backwards compatibility with authorization servers that do not support Client ID Metadata Documents" (read). RFC 7591's own standing at the IETF was not re-read.
- MCP says authorization as a whole is "**OPTIONAL**", and that an HTTP implementation "**SHOULD** conform" (read).

### What MCP requires, part by part (all read)

| Part | Of a client | Of a server (the broker's place) or an issuer |
| --- | --- | --- |
| The protected resource's document (RFC 9728) | "**MUST** use" it to find the issuer. "**MUST** support both discovery mechanisms and use the resource metadata URL from the parsed `WWW-Authenticate` headers when present; otherwise, they **MUST** fall back" to the well-known address at the server's path, then at the root. | "**MUST** implement" RFC 9728; the document "**MUST** include the `authorization_servers` field containing at least one authorization server". It "**MUST** implement one of" two: `resource_metadata` in the `WWW-Authenticate` of a `401`, or the well-known address. The hint is therefore not required where the well-known address is served. |
| Several issuers | "The responsibility for selecting which authorization server to use lies with the MCP client". It keeps "separate registration state (client credentials, tokens) per authorization server". | — |
| The issuer's metadata | "**MUST** attempt multiple well-known endpoints". For an issuer with a path, "in the following priority order": RFC 8414's inserted form (`/.well-known/oauth-authorization-server/<path>`), Discovery's inserted form (`/.well-known/openid-configuration/<path>`), Discovery's appended form (`<issuer>/.well-known/openid-configuration`). With no path: RFC 8414's, then Discovery's. The document's `issuer` "**MUST** be identical to the issuer identifier used to construct the well-known URL", or the client "**MUST NOT** use the metadata". | An issuer "**MUST** provide at least one of" RFC 8414 metadata and OpenID Connect Discovery. |
| `resource` (RFC 8707) | "**MUST** be included in both authorization requests and token requests", naming the server by its canonical URI, "regardless of whether authorization servers support it". Implementations "**SHOULD** consistently use the form without the trailing slash". | The server "**MUST** validate that access tokens were issued specifically for them as the intended audience". MCP does not say which claim holds it. An issuer binds the audience "**when the Authorization Server supports the capability**". |
| PKCE | "**MUST** implement PKCE", "**MUST** use the `S256` code challenge method when technically capable", and "**MUST** verify PKCE support": "If `code_challenge_methods_supported` is absent, the authorization server does not support PKCE and MCP clients **MUST** refuse to proceed", under RFC 8414 metadata and under Discovery alike. | An issuer serving Discovery "**MUST** include `code_challenge_methods_supported`". |
| The issuer in the answer (RFC 9207) | Records the validated `issuer` beside the PKCE verifier, and "**MUST**" check the response's `iss` before it sends the code anywhere: compared as plain strings when present, and a response without it rejected when the metadata says `authorization_response_iss_parameter_supported: true`. | "**SHOULD** include the `iss` parameter"; a later revision "is expected to upgrade" this to **MUST**. |
| Scopes | "**SHOULD**" ask for the `scope` of the `401`'s `WWW-Authenticate` when there is one, and otherwise for "all scopes defined in `scopes_supported`" of the resource's document. "**MAY** add `offline_access`" when the *issuer's* metadata lists it. "**MUST NOT** assume refresh tokens will be issued". | A server "**SHOULD NOT** include `offline_access` in `WWW-Authenticate` scope or Protected Resource Metadata `scopes_supported`". |
| A client id | "**MUST** obtain a client ID through one of three registration mechanisms". A client that supports all "**SHOULD** use the following priority order": (1) "pre-registered client information for the server if the client has it available"; (2) a client ID metadata document "if the Authorization Server indicates that it supports them (via `client_id_metadata_document_supported`…)"; (3) dynamic registration "as a fallback if the Authorization Server supports it (via `registration_endpoint`…)"; (4) "Prompt the user to enter the client information". | Issuers and clients "**SHOULD** support" client ID metadata documents and "**MAY** support" dynamic registration. |
| A registration made beforehand | "**SHOULD** support an option for static client credentials": "Hardcode a client ID … specifically for the MCP client to use when interacting with that authorization server", or "Present a UI to users that allows them to enter these details". | — |
| Which issuer a client id belongs to | Credentials that were registered beforehand or by dynamic registration "**MUST**" be kept "keyed by the authorization server's `issuer` identifier", and never reused at another issuer. "Client IDs based on Client ID Metadata Documents are portable across authorization servers". | — |
| Dynamic registration's application type | "**MUST** specify an appropriate `application_type`"; a command line "**SHOULD** use `application_type: "native"`". | — |

RFC 9728 itself still carries no client id: "The way in which the client identifier is established at the authorization server is out of scope" (§5.3; carried from the earlier note, read there).

## 2. A client ID metadata document for our clients

Quotes are from revision 03 of the draft ([text](https://www.ietf.org/archive/id/draft-ietf-oauth-client-id-metadata-document-03.txt), read), by section.

### What the document is and must hold

- **The client id is a URL** (§3). It "MUST use the https URL scheme", "MUST contain a path component other than /", "MUST NOT contain a fragment", "SHOULD NOT contain a query", and is compared as a plain string, so `https://example.com/client` and `https://example.com:443/client` are two clients. The rule against the root path is new in 03.
- **The document** (§4) is JSON, served with `200`, and "MUST contain a `client_id` property whose value MUST match the Client Identifier URL". Its other members are RFC 7591's client metadata. The draft requires no other member. MCP adds: it "**MUST** include at least … `client_id`, `client_name`, `redirect_uris`".
- **No secret** (§4.1, §5): `client_secret` "MUST NOT be used", nor any method built on one. A public client says so with `token_endpoint_auth_methods_supported: ["none"]`. Revision 03 calls the singular `token_endpoint_auth_method`, which MCP's own example uses, "NOT RECOMMENDED", and says a document with neither member means `none`.
- **The issuer's side** (§6): it "SHOULD automatically fetch" the document, "MUST NOT automatically follow HTTP redirects", and keeps only the grant types both sides list. §7: with such a client "The authorization response MUST include the `iss` parameter". §8: it advertises support with `client_id_metadata_document_supported`.
- **Changing the URL is changing the client** (§10.4): "a brand new client with no relationship to the previous one", and operators "should plan for the URL to remain resolvable and under their control indefinitely".

### A loopback redirect at any port

- The draft, §4.2 (new in 03): redirects must match exactly, and "An exception is made for redirect URIs on the loopback network interface, which allow for randomly assigned ports."
- RFC 8252 §7.3: "The authorization server MUST allow any port to be specified at the time of the request for loopback IP redirect URIs" (read). RFC 9700 §4.1.3 repeats it for "native apps using a localhost URI" (read).
- So the document lists one loopback redirect with no port, and the client asks at whatever port it got. MCP: "All redirect URIs **MUST** be either `localhost` or use HTTPS", and an issuer "**SHOULD** display additional warnings for `localhost`-only redirect URIs", because "Client ID Metadata Documents cannot prevent `localhost` URL impersonation by themselves".
- Per issuer, section 3: Cognito documents it; Keycloak's redirect check allows it; Entra's page says only "exact redirect matching"; Auth0's was not read.

### Who hosts it

- **The client's publisher.** MCP: "Clients **MUST** host their metadata document at an HTTPS URL". The URL is compiled into a command line, so one document serves every copy of it at every issuer: MCP's "portable across authorization servers".
- **Every sign-in at such an issuer then depends on that host**, as far as the issuer's cache does not cover it. The draft (§6.1): a failed fetch "SHOULD abort the authorization request", and a transient failure "SHOULD NOT by itself invalidate … outstanding refresh tokens" or cached metadata. Cognito caches for a day at least, a year at most; Keycloak for five minutes to three days by default (section 3).
- **A deployment that must not depend on a host of ZeroAE's** has two ways in the standards' text. It can host a copy at a URL of its own, which is a different client id (§10.4) that the client must then be told. MCP's name for a client id that a client is told is "pre-registered client information", first in its order. Or its issuer can hold the registration itself, as the next point says.
- **An issuer that cannot reach the internet.** The draft does not require the fetch: "An authorization server MAY instead associate a Client Identifier URL with client metadata through other means, such as by pre-registering the URL" (§6), and §9.2: this "is expected to be common in enterprise environments … There is no obligation to support dynamic client onboarding". An issuer that does fetch "MUST NOT fetch a Client ID Metadata Document URL … that resolve[s] to special-use IP addresses" (§10.7), which is every private address. Of the issuers read, only Auth0's manual mode and Entra's "An administrator can instead add the CIMD client in advance" are a registration of the URL beforehand, and neither page says the fetch is skipped. Keycloak fetches from wherever its own host can reach, within its "Trusted domains".

### A page at an operator's own site

- A page's redirect is an `https` URL at the operator's site, and the issuer "MUST ensure that the redirect URL in an authorization request is an exact match" (§4.2). One document cannot list every operator's page, so **such a page needs a document of its own**, at a URL of its own, which is its client id. An issuer "MAY impose restrictions … such as restricting the `redirect_uris` to the same origin as the `client_id`" (§4.4, §10.2); Keycloak's "Restrict same domain" is that restriction.
- **On `localhost`.** No issuer may fetch a document from a loopback address in production (§10.7: only "development or testing" issuers that themselves run on loopback). The draft's stand-in is a "CIMD Service" (§10.13, Appendix A, not normative): the issuer offers developers "a stable Client Identifier URL" for a client under development. None of the issuers read documents offering one. What does work by the text: a public document that lists a `localhost` redirect. Cognito says so: "The restriction on localhost applies to the `client_id` URL and the policy's URL patterns, not to redirect URIs."
- The document is not derived from the request: "Clients MUST NOT derive the contents of a Client ID Metadata Document from untrusted external input", the URL's own path and query included (§4.5). A single service that answers a document for any operator's page named in the URL is what this forbids.

### An issuer that takes only the client ids its operator allows

- The draft leaves it to the issuer: it "may choose to have its own heuristics and policies around the trust of domain names used as client IDs", and "may also maintain allowlists of trusted domain patterns" (§10.8). MCP: issuers "**MAY** implement domain-based trust policies".
- A refusal on policy is a "terminal failure"; the issuer "MUST NOT redirect the user agent to the client … and SHOULD inform the user of the error" (§6.1). The client gets no answer, so it cannot tell the person why.
- Every issuer read that has the feature has such a list, and none is open by default: Cognito's URL patterns (a bare wildcard is refused), Keycloak's trusted domains ("If empty, all domains are denied"), Entra's consent policy, Auth0's choice of manual or dynamic mode.

## 3. Which issuers support each part

Dex and Keycloak are here as candidates of #349, which is open and has named none yet; Cognito is the construct's own pool.

### Client ID metadata document, and dynamic registration

| Issuer | `client_id_metadata_document_supported` | `registration_endpoint`, and whether open |
| --- | --- | --- |
| **Cognito** | **Yes, by a "CIMD policy"** that maps up to 5 URL patterns to "exactly one existing user pool app client"; up to 10 policies a pool. The member is in the pool's metadata "only when the user pool has at least one CIMD policy". Public clients only (`none`); the code and implicit grants. "Amazon Cognito takes redirect URIs from the CIMD metadata document, not from the associated app client"; scopes come from the app client. Fetch: 5 KiB, 1 second, 3 tries. "CIMD doesn't replace app clients." (read: [CIMD](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-client-id-metadata.html)) | **Yes**: open, or with an initial access token; "available with the Essentials and Plus feature plans"; every domain must use managed login; registered clients "count toward the app client quota" (read: [DCR](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-dynamic-client-registration.html)). Off unless turned on. |
| **Dex** (source at `v2.46.1`, the latest release, of 2026-10-21, and at `master` `2139517`) | **No.** The metadata's members are fixed in `server/discovery/discovery.go` and hold neither this nor `registration_endpoint`. No code or issue names the draft (read; tried: GitHub's code search, 0 results). | **No.** Clients come from the configuration file or the gRPC API. Open and unmerged: [#4988](https://github.com/dexidp/dex/pull/4988), "add OAuth 2.0 dynamic registration", and its design proposal [#5171](https://github.com/dexidp/dex/pull/5171) (read: their titles and state only). |
| **Keycloak** (`26.8.2`, the latest release, of 2026-11-05) | **Experimental**: "It may introduce breaking changes in future versions"; needs `--features=cimd` and a client policy whose "Trusted domains" are filled (read: [the MCP guide](https://www.keycloak.org/securing-apps/mcp-authz-server); `Profile.java` at `26.8.2` has `CIMD(…, Type.EXPERIMENTAL)`). A public instance of Red Hat's build answers `client_id_metadata_document_supported: false` (tried). | **Yes.** Anonymous registration is governed by policies: "Trusted Hosts", "Allowed Client Scopes", "Allowed Registration Web Origins" (read: the same guide). The public instance lists a `registration_endpoint` (tried); whether it takes an anonymous request was not tried. |
| **Entra** | **Public preview**: "without a service-level agreement and isn't recommended for production workloads". Public clients only; a client becomes an "agent identity" in each tenant; the tenant's consent policy decides who may add one. "Implementers should always prefer pre-registration of a client with Entra when possible." (read: [Entra's page](https://learn.microsoft.com/en-us/entra/agent-id/client-id-metadata-documents)). The `common` metadata does not hold the member (tried). The page does not say where a tenant's metadata advertises it. | **No** `registration_endpoint` (tried). |
| **Auth0** | **Yes**, in two modes: "manual registration", where an administrator imports the URL, and "dynamic registration", where "The application registers itself via its CIMD URL at runtime". Such a client is always a third-party application in "strict" mode, has "OpenID Connect disabled by default", and "login flows for CIMD clients fail if your tenant has active Rules" (read: [Auth0's page](https://auth0.com/docs/get-started/auth0-overview/create-applications/cimd-overview)). Auth0's own tenant answers `true` (tried). | Not in Auth0's own tenant's metadata (tried). Auth0's registration page was not read. |
| **Okta** | Okta's own organisation answers `true` (tried: `okta.okta.com`). No page of Okta's documentation on it was found. | `registration_endpoint` is `/oauth2/v1/clients` (tried). Whether it is open was not established. |
| **Google** | Absent (tried) | Absent (tried) |
| **GitHub** | Absent (tried; as #349 says) | Absent (tried) |

### The other parts

| Issuer | `resource` becomes `aud`, with nothing registered for the address | A public client: loopback redirect at any port, renewal with no secret | A page of another origin | Device authorization grant |
| --- | --- | --- | --- | --- |
| **Cognito** | "Amazon Cognito sets the requested URI as the audience in the `aud` claim of the access token", with managed login alone, one resource a request. But "Custom scopes in the request must belong to the resource server whose identifier matches the value of `resource` exactly" (read: [resource binding](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-define-resource-servers.html)). The construct registers a resource server for each address (`packages/zae-tunnel-cdk/src/broker.ts`, line 604 on). | "for loopback hosts, Amazon Cognito accepts any port at runtime", for app clients, registered clients and CIMD alike (read). Renewal with no secret: release 0.1.0 does it (carried, #292). | Metadata answers `Access-Control-Allow-Origin: *` (carried, #292, measured). Release 0.1.0's page calls the token endpoint (carried). | None (carried: #289, and #292's measurement) |
| **Dex** | **No.** The token endpoint reads `resource` for token exchange alone (`server/grants/grants.go`, `idjag.go`). An access token's `aud` is the client's own id, plus each client named by a scope `audience:server:client_id:<id>` that trusts the asker (`server/tokens/claims.go`, `GetAudience`) (read). Whether a client id may be a URL was not read. | A client marked public, with no redirect listed, may use any `http` redirect whose host is `localhost` or a loopback address, at any port (`server/authflow/request.go`) (read). The secret sent is compared with the one stored, with nothing more asked of a public client (`server/grants/clientauth.go`) (read; a renewal was not traced or tried). | The metadata, the keys and the token endpoint are served with CORS for the origins in the configuration's `allowedOrigins` (`HandleCORS` in `server/discovery`, `server/grants`) (read) | Yes: `device_authorization_endpoint` is always in the metadata (read) |
| **Keycloak** | **Experimental** (`--features=resource-indicators`), and only for an address set up first: "Keycloak checks whether the value of the `resource` parameter is configured as a resource URI … If it is not, Keycloak rejects" it. With CIMD, the executor's "Resource indicator allow list" holds the addresses. Without the feature, "Keycloak does not recognize the `resource` parameter", and the audience comes from a mapper on a scope (read) | A redirect of `http` on `localhost`, `127.0.0.1` or `[::1]` is matched again with the port removed (`RedirectUtils.java` at `26.8.2`, lines 50 and 134 to 136) (read). Renewal with no secret was not read. | The public instance's metadata and its token endpoint's preflight answer with the origin sent (tried). What a realm's client must list was not read. | Yes: `DEVICE_FLOW` is a default feature (read), and the public instance lists the endpoint (tried) |
| **Entra** | Only an audience set up beforehand (carried, #289). Under CIMD it "issues an audience-restricted access token", and how the audience is chosen is not on the page. | Under CIMD: refresh tokens and PKCE "Supported"; "Exact redirect matching: The redirect URI in an authorization request must exactly match a URI in the document" (read). Whether a loopback port is excepted was not established. | Metadata and the token endpoint's preflight answer `*` (tried). Entra's rule for which redirects may redeem a code from a page was not read. | Yes, and "Supported" for a CIMD client (read; endpoint tried) |
| **Auth0** | Only an audience set up beforehand (carried, #289) | Lists `none` (tried). Loopback under CIMD was not read. | Metadata and the preflight answer `*` (tried) | Yes (tried) |
| **Okta** | Only an audience set up beforehand (carried, #289) | Lists `none` (tried). Not read further. | Metadata and the preflight answer with the origin sent (tried) | Yes (tried) |
| **Google** | Names no audience of ours (carried, #289) | Lists no `none` (tried) | Metadata `*`; the preflight answers the origin sent (tried) | Yes (tried) |
| **GitHub** | Opaque token (carried, #285) | — | Metadata `*`; the token endpoint's preflight answers `404` (tried) | Yes (tried) |

### Which metadata address answers, and PKCE and `iss` in it (tried, except Dex)

| Issuer | RFC 8414's form | Discovery's appended form | `code_challenge_methods_supported` | `authorization_response_iss_parameter_supported` |
| --- | --- | --- | --- | --- |
| Cognito | not established | yes (carried) | `S256` (carried) | not established |
| Dex (read) | no route | yes | present | not a member |
| Keycloak (Red Hat's instance) | yes, inserted and appended | yes | `plain`, `S256` | `true` |
| Entra (`common`, version 2) | `404` | yes | **absent** | absent |
| Auth0's tenant | yes | yes | `S256`, `plain` | `true` |
| Okta's organisation | yes | yes | `S256` | not read |
| Google | carried (yes) | yes | `plain`, `S256` | `true` |
| GitHub | yes | not tried | `S256` | `true` |

### Cognito from CloudFormation and the CDK, for release 0.1.0's deployments

- **CloudFormation has both.** `AWS::Cognito::CIMDPolicy` takes `UserPoolId`, `ClientId` (the existing app client), `PolicyName`, `URLPatterns` (1 to 5) and `CacheDuration` (read: [the resource's page](https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-resource-cognito-cimdpolicy.html)). `AWS::Cognito::UserPool` has `DcrConfiguration`, with `EnableStatus`, `OpenDcrEnabled`, `OpenDcrGrantTypes`, `AuthenticatedGrantTypes` and `AllowedScopes`, every description "not available" (read: [the property's page](https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-properties-cognito-userpool-dcrconfiguration.html)).
- **The CDK has neither as a class.** `aws-cdk-lib` `2.278.0`, of 2026-11-20, is both what this repository pins and the latest on npm (tried). Its `aws-cognito` types hold no `CfnCIMDPolicy` and no `dcrConfiguration` (read: `cognito.generated.d.ts` of that version). Declaring a resource type the CDK has no class for was not read or tried today.
- **The construct's pool meets what both features ask**: the Essentials plan and the newer managed login (`broker.ts`, lines 583 and 595) (read). Cognito's CIMD page names no plan.
- **A policy sits beside the app client and maps to it**, so the app client id that 0.1.0's clients use is untouched by the text. Not on the page: what `client_id` a token holds when the client came by a document (the URL, or the app client's id), and what a renewal sends. Release 0.1.0's broker requires the token's `client_id` to be its own (carried, #292).

## 4. Against what is decided

Differences between section 1 and the answers of #292 and #335, and nothing else. Where a decision already says it leaves MCP, that is noted.

**#292**

1. **One address for the issuer's metadata** (point 2: `<issuer>/.well-known/openid-configuration`). MCP has a client try two or three in a fixed order, RFC 8414's first. The appended form is the only one that Dex serves and the only one found for Entra and Cognito; GitHub's own issuer was read only at RFC 8414's.
2. **The client id is published in the discovery document** (point 5). No standard document carries one. In MCP's order a client id the client is told is "pre-registered client information", tried first; after it the client id is the client's own URL where the issuer says `client_id_metadata_document_supported`, then one the client gets itself at `registration_endpoint`. Neither of those two is in the broker's document, and the second differs for each machine that registers.
3. **PKCE** (point 11). Unchanged in the current text: MCP refuses an issuer whose metadata lacks `code_challenge_methods_supported`. #292 already leaves MCP here, and Entra's metadata still lacks the member (tried today).
4. **`offline_access` in `scopes_supported`** (point 10). MCP: a server "**SHOULD NOT**" list it there, and a client "**MAY**" add it when the issuer's own metadata lists it.
5. **The issuer in the answer.** MCP requires a client to check the authorization response's `iss` (RFC 9207), and the draft requires an issuer to send it to a client that came by a document. #292's four checks do not include it.
6. **`resource` in both requests.** MCP requires it in the authorization request and in the token request. #292 and #290 say the client "asks for a token for the address" and do not say in which requests.
7. **Several issuers.** MCP leaves the choice to the client; #292 point 3 refuses a list that is not of one. Already known to #292.
8. **The hint on a refusal.** MCP requires a client to use `resource_metadata` when a `401` holds it. #292 left it open, measured that API Gateway sends none, and MCP requires of a server only one of the two ways. A difference for a client alone, and only at a broker that sends the hint.

**#335**

9. **The client id compared at a renewal** (point 6: the kept `client_id` must "equal the discovery document's"). With a client ID metadata document or dynamic registration, the discovery document holds no client id to compare with. MCP's rule is on the other member: a client id that was registered beforehand or dynamically is kept "keyed by the authorization server's `issuer`" and never used at another; one that is a document's URL is "portable".
10. **"The issuer … gives a token for a broker's address and scope only to a registration the operator admitted"** (point 1). At an issuer that takes documents or open registration, what the operator admits is a pattern of URLs, a domain or a consent policy, and not one registration: section 3's first table.
11. **A person's `sub` is the same in every token given to one registration** (point 4). With dynamic registration each machine is a registration of its own. Entra's `sub` is "pairwise … unique to a particular application ID" (carried, #335), and under CIMD Entra "derives a stable app ID from the canonical document URL" (read), so one document is one registration there.
12. **A refresh token is kept** (point 6). MCP: a client "**MUST NOT** assume refresh tokens will be issued". No difference in what is kept; a difference in what may be counted on.

Nothing in section 1 differs from #335's points 2, 3, 5 and 7 to 12: MCP says nothing of what a client reads of a token, of a signature check by a client, or of a kept file.

## 5. Which facts weigh on a first deployment without Cognito

Facts only, gathered from the tables.

- **Dex issues no token for an address a client names.** Its `aud` is a client id, it ignores `resource` in the code grant, and it has neither a client ID metadata document nor registration. A client there has a registration made beforehand and nothing else.
- **Keycloak has every part, two of them experimental** (`cimd`, `resource-indicators`), and both ask the operator to list first: the domains of client ids, and the addresses.
- **Cognito has every part but the device authorization grant**, as generally available features that its documentation calls "MCP auth".
- **Entra's client ID metadata document is a preview** that Microsoft's own page advises against where a registration can be made beforehand.
- **A client id told to the client beforehand is first in MCP's order**, and a registration made beforehand is the one way every issuer in the tables has. The other two ways exist at some.

## 6. Not established

- **Cognito.** What a pool's metadata holds once a policy exists, read from a pool (`authorization_response_iss_parameter_supported`, RFC 8414's address, the member itself); the `client_id` claim of a token got through a document, and what a renewal sends; whether the feature needs a plan; whether the CDK can declare the two CloudFormation types today; whether Cognito can fetch a document from a host that is not on the public internet (its page speaks only of "can't reach").
- **Dex.** Whether a client id may be a URL, so that `aud` could be an address; a renewal by a public client; whether the two open pull requests for registration will merge. Nothing was run.
- **Keycloak.** A realm with `cimd` and `resource-indicators` on: its metadata, whether the document's loopback redirect is matched at any port by the same code as a registered client's, renewal with no secret, and what a page's origin needs. The public instance is Red Hat's build, of a version it does not say.
- **Entra.** Where a tenant's metadata says it takes a client ID metadata document; whether a loopback redirect's port is excepted from "exact redirect matching"; how the audience of a token for such a client is chosen; which redirects may redeem a code from a page.
- **Okta.** Any documentation of its client ID metadata documents; whether `/oauth2/v1/clients` is open; its custom authorization servers' metadata (the organisation's own was tried, not one of a customer's).
- **Auth0.** The prerequisites page: loopback redirects under a document, and which client types a document may describe (the page shows a public client and also says "Asymmetric keys only"); its registration endpoint.
- **RFC 7591's standing** at the IETF, and whether the MCP `draft` folder already cites a later revision of the draft than 00.
- **Other issuers that sign people in through GitHub.** #349 has named none; only Dex and Keycloak were read for it.

## Sources

- MCP `2026-07-28`, at commit `2bbace557b` of `modelcontextprotocol/modelcontextprotocol`, `docs/specification/2026-07-28/basic/authorization/`: `index.mdx`, `authorization-server-discovery.mdx`, `client-registration.mdx`, `security-considerations.mdx`.
- OAuth Client ID Metadata Document, revision 03: <https://www.ietf.org/archive/id/draft-ietf-oauth-client-id-metadata-document-03.txt>; its standing: <https://datatracker.ietf.org/doc/draft-ietf-oauth-client-id-metadata-document/>.
- RFC 8252 §7.3: <https://www.rfc-editor.org/rfc/rfc8252>. RFC 9700 §4.1.3: <https://www.rfc-editor.org/rfc/rfc9700>.
- Amazon Cognito: [CIMD](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-client-id-metadata.html), [dynamic client registration](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-dynamic-client-registration.html), [resource binding](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-define-resource-servers.html); CloudFormation's [`AWS::Cognito::CIMDPolicy`](https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-resource-cognito-cimdpolicy.html) and [`DcrConfiguration`](https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-properties-cognito-userpool-dcrconfiguration.html); `aws-cdk-lib@2.278.0`, `aws-cognito/lib/cognito.generated.d.ts`.
- Dex: <https://github.com/dexidp/dex> at `master` `2139517`, with the first three files also at `v2.46.1`: `server/discovery/discovery.go`, `server/authflow/request.go`, `server/tokens/claims.go`, `server/grants/grants.go`, `server/grants/clientauth.go`, `server/router/router.go`, `connector/github/github.go`.
- Keycloak: [Integrating with Model Context Protocol](https://www.keycloak.org/securing-apps/mcp-authz-server); `common/src/main/java/org/keycloak/common/Profile.java` and `services/src/main/java/org/keycloak/protocol/oidc/utils/RedirectUtils.java` at `26.8.2`.
- Microsoft Entra: <https://learn.microsoft.com/en-us/entra/agent-id/client-id-metadata-documents>.
- Auth0: <https://auth0.com/docs/get-started/auth0-overview/create-applications/cimd-overview>.
- Tried on 2026-12-11, each with one `GET` and, for a token endpoint, one `OPTIONS`:
  - `https://accounts.google.com/.well-known/openid-configuration`, `https://oauth2.googleapis.com/token`
  - `https://login.microsoftonline.com/common/v2.0/.well-known/openid-configuration`, the same host's `…/v2.0/.well-known/oauth-authorization-server` and `…/oauth2/v2.0/token`
  - `https://github.com/.well-known/oauth-authorization-server/login/oauth`, `https://github.com/login/oauth/access_token`
  - `https://sso.redhat.com/auth/realms/redhat-external/.well-known/openid-configuration`, its two RFC 8414 forms and its token endpoint
  - `https://auth0.auth0.com/.well-known/openid-configuration`, `…/.well-known/oauth-authorization-server`, `…/oauth/token`
  - `https://okta.okta.com/.well-known/openid-configuration`, `…/.well-known/oauth-authorization-server`, `…/oauth2/v1/token`
- Earlier notes and answers this one builds on: `docs/research/2026-12-10-oauth-protected-resource-metadata.md` (branch `research/oauth-protected-resource-metadata`), and the answers on #289, #292 and #335.
