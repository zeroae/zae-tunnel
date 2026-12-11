# Issuers that admit by GitHub organisation and team (issue #349)

Issue #349 asked whether a deployment can admit people by GitHub organisation and team with an issuer that already exists, or must build one, and what each way costs. This note holds what was read on 2026-12-11, at `2b2532d` of `main`. The words are the glossary's: an **issuer** signs the tokens a broker takes, and an **address** is a broker's URL at a host of its own. "The contract" is what the map (#284) has decided so far of any issuer's token.

Every claim is marked. **Read** means read in the source named, at the commit or date given. **Tried** means run on 2026-12-11, read-only, and says against what. **Inferred** means it follows from code that was read and was not run. Nothing was deployed, registered or changed anywhere.

## Answer

No issuer that was read meets the contract as it comes. Each way fails a different part:

- **Dex** is the only one read that admits by organisation and team and asks GitHub again at each renewal, with configuration alone. Its access token is an RSA-signed JWT, but its audience is the client id and it ignores `resource`. It has no client ID metadata document and no dynamic registration.
- **Auth0** issues the contract's token (a JWT for an API registered beforehand, `resource` behind a setting) and has both registration ways. It does not check a team. An Action the operator writes would, at sign-in and at each renewal.
- **Keycloak** issues the token with experimental flags, and its GitHub provider has no organisation or team setting at all.
- **The draft (#233)** is the only one whose token is the contract's as written: `aud` is the `resource` the client sent, and the team is asked at each renewal. It has one fixed client id, no device grant, a sign-in that ends after eight hours, and it has never met GitHub.

So the choice in #351 is between configuring Dex and changing what stands around it (the token's audience, client registration), writing a small piece of an existing managed issuer (Auth0's Action), or finishing an issuer of ours. The facts rule out only Keycloak with its own GitHub provider, and GitHub taken directly.

GitHub's MCP registry and Copilot's allowlists admit or refuse nobody at a tunnel. The coordinating thread's answer holds: see [the registry and the allowlists](#githubs-mcp-registry-and-copilots-allowlists).

## The ways against (a) to (g)

|                                                                                                       | Dex 2.46.1                                                                                                                                                                                                                                                                                                                                                                                                                         | Auth0                                                                                                                                                                                                                                                                                                        | Keycloak 26.8.2                                                                                                                                                 | The draft, #233 at `d6bb5ee`                                                                                                                                                                                        |
| ----------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **(a)** Admits by organisation and team, and asks again at a renewal                                  | Yes, by configuration: `orgs` with `teams`. A renewal calls GitHub again and fails when the person is in none of them. Read [D1], [D2]. Only while Dex's experimental sessions are off, which is the default: with them on, a renewal uses the claims kept from the last sign-in. Read [D3].                                                                                                                                       | Not as it comes: the GitHub connection has no organisation or team setting. Read [A1]. A post-login Action runs at sign-in and when a refresh token is exchanged, so code of the operator's could ask GitHub there, with the person's GitHub token read from the Management API. Read [A2], [A3]. Not tried. | No. The GitHub provider asks for `user:email` and has no organisation or team setting. Read [K1]. Whether a renewal asks GitHub again: not read.                | Yes. Each team's membership endpoint is asked at sign-in and at every renewal; a `404` or `pending` refuses. Read [P1]. Fixtures alone.                                                                             |
| **(b)** RSA-signed JWT access token whose `aud` is the `resource` the client sent                     | No. The access token is a JWT, signed RS256 by default, built by the same function as the ID token. Its `aud` is the client id, with the ids named in `audience:server:client_id:` scopes added. No code reads `resource`. Read [D4], [D5]. It carries no `scope` claim. Read [D6].                                                                                                                                                | Yes for an API registered beforehand: a JWT with `aud`, `azp` and `scope`. `resource` is taken once the tenant's "Resource Parameter Compatibility Profile" is on. Read [A4], [A5]. The sample token's `aud` holds a second name, the tenant's `/userinfo`. Read [A4].                                       | With a flag: RFC 8707 is "Experimental", behind `--features=resource-indicators`. Without it Keycloak "does not recognize the `resource` parameter". Read [K2]. | Yes. RS256 by a KMS key, `aud` set to `resource`, which must be one of the deployment's addresses. Read [P1], [P2]. One deployment's addresses only: the issuer is the deployment's own.                            |
| **(c)** A public client: PKCE, loopback at any port, a page of another origin, renewal with no secret | Mostly. A public client has an empty secret and passes; PKCE is supported; `/token` answers the origins in `web.allowedOrigins`. Read [D7], [D8]. Loopback at any port holds only for a public client with **no** redirect URIs registered, so one client cannot be both the command line and a page. Read [D9]. The metadata lists `client_secret_basic` and `client_secret_post` alone. Read [D6]. Device grant: yes. Read [D6]. | Device grant: yes. Read [A6]. Loopback at any port, and a page of another origin: not read.                                                                                                                                                                                                                  | Not read here.                                                                                                                                                  | PKCE `S256` required; `http://127.0.0.1:<port>/callback` at any port; a page from a list the construct holds, with CORS; renewal by refresh token with no secret, which is not rotated. No device grant. Read [P1]. |
| **(d)** How a client gets a client id                                                                 | Only beforehand: `staticClients` in the configuration, or the gRPC API's `CreateClient`. No registration endpoint and no client ID metadata document anywhere in the source. Read [D10].                                                                                                                                                                                                                                           | Dynamic registration, off by default, open to anyone when on. Read [A7]. Client ID metadata documents, in Early Access. Read [A8].                                                                                                                                                                           | Dynamic registration "Supported"; client ID metadata documents "Experimental", behind `--features=cimd`. Read [K2].                                             | One id, fixed at deploy time. Read [P1].                                                                                                                                                                            |
| **(e)** `sub` is one person for good                                                                  | Yes while `useLoginAsID` is off (the default): `sub` encodes GitHub's numeric id and the connector's id. Changing the connector's id changes every `sub`. Read [D1], [D11].                                                                                                                                                                                                                                                        | Not read.                                                                                                                                                                                                                                                                                                    | Not read.                                                                                                                                                       | Yes: `github:<numeric id>`. Read [P1].                                                                                                                                                                              |
| **(f)** API Gateway's JWT authorizer can read it                                                      | Inferred yes for the issuer and signature: OpenID discovery, a `jwks_uri`, RS256. The audience it would check is a client id, and there is no scope to check. Not tried.                                                                                                                                                                                                                                                           | Inferred yes: RS256, `aud`, `scope`. Not tried.                                                                                                                                                                                                                                                              | Not tried.                                                                                                                                                      | The construct sets the authorizer to the issuer and the addresses. Read [P2]. Synthesised, never called.                                                                                                            |
| **(g)** Where it runs, cost, licence                                                                  | The operator's account: a long-running server, with storage in SQLite, Postgres, MySQL, etcd, Kubernetes or memory. No DynamoDB. Apache-2.0. Read [D12]. Not priced.                                                                                                                                                                                                                                                               | A service outside the account. Price and terms not read.                                                                                                                                                                                                                                                     | The operator runs it. Apache-2.0, by the file's header. Read [K1]. What it needs to run was not read, and it is not priced.                                     | The operator's account: a Lambda on a function URL, a DynamoDB table, an RSA KMS key and a secret. Read [P2]. About 590 lines of issuer and 170 of setup, before tests. Not priced.                                 |
| GitHub App or OAuth app                                                                               | Documented for an OAuth app, with `user:email` and `read:org`. Read [D2]. Since 2026-07-02 the connector also keeps and uses GitHub's refresh token, which only a GitHub App gives. Read [D1], [D13]. A GitHub App with Dex: not tried.                                                                                                                                                                                            | An OAuth app. Read [A1].                                                                                                                                                                                                                                                                                     | An OAuth app's scopes. Read [K1].                                                                                                                               | A GitHub App: it refuses a token that does not start `ghu_`. Read [P1].                                                                                                                                             |
| Browser and command line                                                                              | Both: the code grant, and the device grant for a machine with no browser. Read [D6].                                                                                                                                                                                                                                                                                                                                               | Both. Read [A6].                                                                                                                                                                                                                                                                                             | Not read here.                                                                                                                                                  | The code grant for both; no device grant. Read [P1].                                                                                                                                                                |

### What Dex's token would take to fit

Inferred from [D4], [D5] and [D9], and not tried:

- A Dex client's id is any string, so a client whose id **is** an address gets a token whose `aud` is that address. Two brokers on one Dex are then two clients.
- That client cannot be both the command line (no redirect URIs, any loopback port) and a page (a registered redirect URI). With two clients, the second can ask for the first's id with `audience:server:client_id:<id>`, and then `aud` holds two names and `azp` appears. The contract's rule that a token "holds that one name" ([#290](https://github.com/zeroae/zae-tunnel/issues/290)) would need to say whether that passes.
- `resource` is ignored either way, so a client that sends it gets no error and no binding from it.

### What the draft lacks

Read at `d6bb5ee` [P1], against the contract and (b) to (f):

- **A sign-in lasts at most eight hours.** The session's end is the GitHub user token's `expires_in`, and the draft never uses GitHub's refresh token. GitHub's user tokens last eight hours and their refresh tokens six months [G6].
- **No device grant**, though GitHub offers one to a GitHub App [G6].
- **One client id.** No registration endpoint and no client ID metadata document. What an MCP client needs here is [#350](https://github.com/zeroae/zae-tunnel/issues/350)'s to say, and it was open and unanswered when this was written.
- **Metadata at `/.well-known/openid-configuration` only**, not at RFC 8414's path.
- **The loopback redirect is `127.0.0.1` with the path `/callback`**, and no other.
- **The refresh token is not rotated.**
- **It has never met GitHub.** Every test runs against a fixture, so nothing below about GitHub's behaviour has been confirmed through it.

## What GitHub offers a server that admits by organisation and team

**How a server learns membership.** Read in GitHub's own data for each token type [G1] and its API description [G2]:

| Endpoint                                                   | OAuth app token              | GitHub App user token        | GitHub App installation token |
| ---------------------------------------------------------- | ---------------------------- | ---------------------------- | ----------------------------- |
| `GET /orgs/{org}/teams/{team_slug}/memberships/{username}` | reachable                    | "Members" read               | "Members" read                |
| `GET /orgs/{org}/members/{username}`                       | reachable                    | "Members" read               | "Members" read                |
| `GET /user/memberships/orgs/{org}`                         | reachable                    | "Members" read               | not offered                   |
| `GET /user/teams`                                          | `user`, `repo` or `read:org` | offered, no permission named | not offered                   |
| `GET /user/orgs`                                           | `user` or `read:org`         | offered, no permission named | not offered                   |

- An installation token reaches the team membership endpoint. So a server with a GitHub App installed in the organisation can ask whether a person is in a team **with no token of that person's**. Read [G1]. Not tried.
- The team endpoint answers only when "the team must be visible to the authenticated user". Read [G2].
- `GET /orgs/{org}/members/{username}` answers `204` for a member, `404` for a non-member when the requester is a member, and `302` when the requester is not a member. Read [G2].
- What `GET /user/teams` and `GET /user/orgs` return to a GitHub App's user token when the app is not installed in the organisation: GitHub's pages do not say. The MCP registry's own documentation reports that such tokens "cannot read organization memberships — GitHub returns an empty list" [M2]. That is another project's report, not GitHub's statement.

**What an owner must approve or install.**

- An OAuth app: where the organisation restricts OAuth apps, an unapproved app gets no "API access to private organization resources", and a member can only request approval from an owner. A new organisation has the restriction on by default. Read [G3]. Dex's page says the same from its side: without approval "the user will not be able to log in" [D2].
- A GitHub App: installed by an organisation owner. GitHub Apps "aren't subject to organization application policies". An app that needs organisation permissions, as "Members" is, needs the owner's approval. Read [G4].

**SAML single sign-on.** A person "must have an active SSO session each time you authorize an OAuth app or GitHub App in order to access an organization that uses or enforces SSO"; without one "the app will be unable to access that organization". The authorisation "is tied to the specific sign-in session with the app". Read [G5]. What the membership endpoints answer to a token without it (a `403`, or a `404` that looks like "not a member"): not read and not tried.

**Hidden membership.** `GET /orgs/{org}/members/{username}` checks membership "publicly or privately" when the requester is a member [G2]. Not tried with a hidden member.

**The id that names a person for good.** "always use the `id` of the user. This value will never change for the user or be used to point to a different user"; "Never use identifiers that can change over time, including user handles". Read [G7]. The team membership endpoint takes a login, not an id, so a server that keys on the id must still pass a login: the draft re-reads `/user` after the check to catch a rename in between [P1].

**Learning that a person left a team.** By asking again, or by webhook. The `membership` event's `removed` and the `organization` event's `member_removed` are offered to an organisation's webhooks and to a GitHub App. Read [G8]. An OAuth app "will not inform you when it loses access to a resource" [G4]. No issuer read here listens for either.

**The user token.** A GitHub App's user token lasts eight hours and its refresh token six months; using a refresh token ends it and the old user token. The code grant takes PKCE with `S256`. The device grant is offered once enabled in the app's settings, and a token it gave is renewed with no client secret. Read [G6]. GitHub warns that a public client is "trivially spoofable - anyone can reuse your app's client ID" [G7].

### Tried

With this machine's own GitHub CLI sign-in (an OAuth app's token, whose scopes include `admin:org`), read-only, on 2026-12-11:

- `GET /orgs/{org}/members/{username}` for a member, asked by that member: `204`.
- `GET /orgs/{org}/teams/{team}/memberships/{username}` for a member of the team: `200`, `state` `active`. For a team that does not exist: `404`.
- `GET /orgs/{org}/members/{username}` with no token: `302`.
- `GET /user/teams`: teams of three organisations in one answer.
- GitHub's metadata at `/.well-known/oauth-authorization-server/login/oauth`: as the ticket says, and it also lists `refresh_token`, `authorization_response_iss_parameter_supported` and one scope, `offline_access`.

Not tried: anything with a GitHub App's user or installation token, an organisation with SAML, an organisation that restricts OAuth apps, a hidden member, a person removed between two calls.

## GitHub's MCP registry and Copilot's allowlists

Three different things, and only the third is a server's decision.

**The public catalogue.** GitHub's MCP Registry is "a curated list of MCP servers from partners and the community", in public preview [R1]. GitHub said in 2025 that servers published to the open MCP registry "will automatically appear" in it [R2]; whether that holds today was not checked. The open registry asks of a remote server a `server.json` with its URL, which "MUST be publicly accessible". It verifies the namespace of the name (a GitHub account or organisation, or a domain) and "does **not** verify that you control the remote URL" [M1]. Publishing under an organisation's namespace needs an owner [M2]. Nothing in a listing says who may use the server.

**An organisation's policy.** Three controls, all on Copilot's own clients [R3], [R4], [R5]:

- "MCP servers in Copilot" turns MCP servers on or off for Copilot clients.
- An allowlist and denylist in the enterprise's `managed-settings.json` match a server "by name, server URL, or specific commands". It is generally available and enterprise-wide. It does not apply to servers named in a repository's custom agent profiles.
- A registry of the organisation's own with "Registry only": public preview, "not prioritized for development", matched "on name or ID only", and "Users can bypass the restriction by editing configuration files". Not enforced for Copilot in the cloud. It is "tied to the organization or enterprise that assigns the GitHub Copilot seat".

Each of these is the **client** deciding which servers it will start or connect to. None sends the server anything: no page read describes a header, token or claim that tells a server the caller's organisation, or that a policy allowed the call. A client that is not Copilot is bound by none of them.

**Membership asked through the API**, as in the section above, is the only one of the three by which the server, or its issuer, admits or refuses a person.

So the coordinating thread's answer holds. A listing helps people find a server; a policy restricts what an organisation's Copilot clients may use; neither admits or refuses a person at the tunnel. A tunnel open only to a team also sits badly with the open registry's rule that a remote server be publicly accessible, though that rule is about reaching the URL and not about signing in.

## Not read, and gaps

- **Other candidates.** oauth2-proxy, Pomerium, Cloudflare Access, Teleport, authentik, ZITADEL, Ory and Cognito with a Lambda trigger were not read. None is ruled out or in by this note.
- **Compositions.** Cognito in front of Dex (Cognito issuing the token, as [#289](https://github.com/zeroae/zae-tunnel/issues/289) found it can, and Dex signing people in through GitHub), or any issuer with a renewal hook that asks GitHub with an installation token: not read. Whether Cognito asks an upstream provider again at a renewal was not read.
- **[#350](https://github.com/zeroae/zae-tunnel/issues/350)** was open and unanswered, so no way here is compared with what an MCP client needs beyond (d).
- **Dex**: nothing was run. Whether it works with a GitHub App's user token, what a refused renewal returns to the client (at 2.46.1 the code answers `invalid_request` with status 500 [D3]; two later commits on `master` change the connector's errors [D13]), and its behaviour behind API Gateway are all untried.
- **Auth0**: `sub`'s form, the redirect rules, the GitHub connection's permission list beyond the two the page names, price and plan limits. The Action was not written.
- **Keycloak**: only its GitHub provider and its MCP guide were read.
- **Prices**: none was read. [#288](https://github.com/zeroae/zae-tunnel/issues/288) holds the one priced part, a Lambda authorizer.

## Sources

Dex, `dexidp/dex` at `v2.46.1` (`75eb192`), unless said:

- [D1] [`connector/github/github.go`](https://github.com/dexidp/dex/blob/v2.46.1/connector/github/github.go): `Config`, `HandleCallback`, `Refresh`, `groupsForOrgs`, `userInOrg`, `teamsForOrg`.
- [D2] [Authentication Through GitHub](https://dexidp.io/docs/connectors/github/), source at `dexidp/website` `1adca06`.
- [D3] [`server/grants/refresh.go`](https://github.com/dexidp/dex/blob/v2.46.1/server/grants/refresh.go); the flag's default in [`pkg/featureflags/set.go`](https://github.com/dexidp/dex/blob/v2.46.1/pkg/featureflags/set.go).
- [D4] [`server/tokens/issuer.go`](https://github.com/dexidp/dex/blob/v2.46.1/server/tokens/issuer.go): `SignAccessToken` calls `SignIDToken`.
- [D5] [`server/tokens/claims.go`](https://github.com/dexidp/dex/blob/v2.46.1/server/tokens/claims.go): `GetAudience`, `IDTokenClaims`. A search of `server/` and `cmd/` for `"resource"` finds nothing.
- [D6] [`server/discovery/discovery.go`](https://github.com/dexidp/dex/blob/v2.46.1/server/discovery/discovery.go).
- [D7] [`server/grants/grants.go`](https://github.com/dexidp/dex/blob/v2.46.1/server/grants/grants.go), `authenticateClient`; [`server/grants/pkce.go`](https://github.com/dexidp/dex/blob/v2.46.1/server/grants/pkce.go).
- [D8] [`server/router/router.go`](https://github.com/dexidp/dex/blob/v2.46.1/server/router/router.go), `HandleCORS`.
- [D9] [`server/authflow/request.go`](https://github.com/dexidp/dex/blob/v2.46.1/server/authflow/request.go), `validateRedirectURI`.
- [D10] [`api/v2/api.proto`](https://github.com/dexidp/dex/blob/v2.46.1/api/v2/api.proto). A search of `server/` and `cmd/` for `registration_endpoint`, `client_id_metadata` and `oauth-authorization-server` finds nothing.
- [D11] `GenSubject` in [D5].
- [D12] [`cmd/dex/config.go`](https://github.com/dexidp/dex/blob/v2.46.1/cmd/dex/config.go), `storages`; [`LICENSE`](https://github.com/dexidp/dex/blob/v2.46.1/LICENSE).
- [D13] The connector's history: `e8aaa98b9` (2026-07-02, "Implement support for refresh tokens"), and on `master` after the release `02ad0f828` and `4e4d22b12`.

GitHub, `github/docs` at `1d14ee3`, unless said:

- [G1] `src/github-apps/data/fpt-2026-03-10/`: `user-to-server-rest.json`, `server-to-server-rest.json`, `server-to-server-permissions.json`.
- [G2] `github/rest-api-description` at `601d38e`, `descriptions/api.github.com/api.github.com.json`.
- [G3] [About OAuth app access restrictions](https://docs.github.com/en/organizations/managing-oauth-access-to-your-organizations-data/about-oauth-app-access-restrictions).
- [G4] [Differences between GitHub Apps and OAuth apps](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/differences-between-github-apps-and-oauth-apps).
- [G5] [About authentication with single sign-on](https://docs.github.com/en/enterprise-cloud@latest/authentication/authenticating-with-single-sign-on/about-authentication-with-single-sign-on); [SAML and GitHub Apps](https://docs.github.com/en/enterprise-cloud@latest/apps/using-github-apps/saml-and-github-apps).
- [G6] [Generating a user access token for a GitHub App](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app); [Refreshing user access tokens](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/refreshing-user-access-tokens).
- [G7] [Best practices for creating a GitHub App](https://docs.github.com/en/apps/creating-github-apps/about-creating-github-apps/best-practices-for-creating-a-github-app).
- [G8] `src/webhooks/data/fpt/membership.json` and `organization.json`.
- [R1] [About MCP](https://docs.github.com/en/copilot/concepts/customizations/mcp), "About the GitHub MCP Registry".
- [R2] [Meet the GitHub MCP Registry](https://github.blog/ai-and-ml/github-copilot/meet-the-github-mcp-registry-the-fastest-way-to-discover-mcp-servers/), 2025-09-16.
- [R3] [MCP server usage in your company](https://docs.github.com/en/copilot/concepts/enterprise/mcp-management).
- [R4] [Configuring an MCP server allowlist for your enterprise](https://docs.github.com/en/copilot/how-tos/administer-copilot/manage-mcp-usage/configure-enterprise-allowlist).
- [R5] [MCP private registry enforcement](https://docs.github.com/en/copilot/reference/enterprise-administrators/mcp-private-registry-enforcement); [Restrict MCP server access to a custom registry](https://docs.github.com/en/copilot/how-tos/administer-copilot/manage-mcp-usage/restrict-based-on-registry).

The MCP registry, `modelcontextprotocol/registry` at `c7bf04b`:

- [M1] `docs/modelcontextprotocol-io/remote-servers.mdx`.
- [M2] `docs/modelcontextprotocol-io/authentication.mdx`.

Auth0's documentation, read on 2026-12-11:

- [A1] [Add GitHub Login to Your App](https://auth0.com/docs/authenticate/identity-providers/social-identity-providers/github).
- [A2] [Login trigger](https://auth0.com/docs/customize/actions/explore-triggers/signup-and-login-triggers/login-trigger).
- [A3] [Identity Provider Access Tokens](https://auth0.com/docs/secure/tokens/access-tokens/identity-provider-access-tokens).
- [A4] [Access Tokens](https://auth0.com/docs/secure/tokens/access-tokens).
- [A5] [Call First-Party APIs on a User's Behalf](https://auth0.com/ai/docs/mcp/get-started/call-your-apis-on-users-behalf), step 2.
- [A6] [Device Authorization Flow](https://auth0.com/docs/get-started/authentication-and-authorization-flow/device-authorization-flow).
- [A7] [Dynamic Client Registration](https://auth0.com/docs/get-started/applications/dynamic-client-registration).
- [A8] [Register Applications with CIMD](https://auth0.com/docs/get-started/auth0-overview/create-applications/register-applications-with-cimd).

Keycloak, `keycloak/keycloak` at `26.8.2`:

- [K1] [`GitHubIdentityProvider.java`](https://github.com/keycloak/keycloak/blob/26.8.2/services/src/main/java/org/keycloak/social/github/GitHubIdentityProvider.java).
- [K2] [`docs/guides/securing-apps/mcp-authz-server.adoc`](https://github.com/keycloak/keycloak/blob/26.8.2/docs/guides/securing-apps/mcp-authz-server.adoc).

The draft, [#233](https://github.com/zeroae/zae-tunnel/pull/233) at `d6bb5ee`:

- [P1] `packages/zae-tunnel-cdk/github/oauth.mjs`.
- [P2] `packages/zae-tunnel-cdk/github/index.mjs` and `packages/zae-tunnel-cdk/src/broker.ts`.
