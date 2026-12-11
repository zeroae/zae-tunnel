# Protected resource metadata as the discovery document

Could OAuth 2.0 Protected Resource Metadata ([RFC 9728](https://www.rfc-editor.org/rfc/rfc9728)), served at `/.well-known/oauth-protected-resource`, replace the discovery document `/.well-known/zae-tunnel`? It could do so alone, or together with the issuer's own metadata ([RFC 8414](https://www.rfc-editor.org/rfc/rfc8414), [OpenID Connect Discovery 1.0](https://openid.net/specs/openid-connect-discovery-1_0.html)). This note is evidence for ticket #292, under the map #284. It sets out what the standards say, what our code needs, and what each of three shapes costs. It recommends nothing.

**How it was read.** Everything here was read on 2026-12-10. The RFCs are cited by section, from the RFC Editor's text. The Model Context Protocol (MCP) specification is the version that its `latest` address served that day, `2026-07-28`. Providers' pages were read in their own documentation. Where a provider publishes a discovery document openly, it was fetched with one `GET`, and the note marks it **read live**. A few facts come only from a search engine's summary of a provider's documentation, and those are marked **search summary**. Nothing was tried against a deployment, a user pool or a tenant. **Measured** appears nowhere below.

**Words.** The standards say "authorization server" and "protected resource". In this repository's words, the first is the deployment's **issuer** and the second is the **broker**, at one of its **addresses** (`GLOSSARY.md`). The standards' words are kept only where they name a field or quote a passage.

## 1. What the discovery document is today

`GET /.well-known/zae-tunnel` needs no token. The broker answers it at each of its addresses, and only there. The answer is that address's own: its `scope` is `<the address asked>/<scope>`. It is built in `crates/zae-tunnel-broker/src/lib.rs` (the module's documentation, and `metadata`, about line 883). The construct routes the document with no authorizer (`packages/zae-tunnel-cdk/src/broker.ts`, around line 533). Every other `GET` falls to `/{proxy+}`, which takes the JWT authorizer.

| Field | Who reads it, and what for |
| --- | --- |
| `build` | `infra/check-build.ts`: a deploy and a release check that the Lambda answering is the one deployed. No client reads it. |
| `client_id` | The Rust client (`crates/zae-tunnel-client/src/sign_in/server.rs`, `Document`) and the browser page (`packages/zae-tunnel/src/sign-in.ts`, `readServer`). It is the public app client used for the code grant with PKCE, and the client id sent to revoke a token. Both refuse an empty value, or one with whitespace in it. |
| `scope` | Both clients. It is the scope they ask for, and it is the address's own. |
| `addresses` | The Rust client keeps a broker's addresses with its sign-in. The agent keeps them at registration and at each report. Both keep only an address whose own document lists the broker back (`crates/zae-tunnel-native/src/confirm.rs`, `confirmed` and `lists`, from spec #151, decision 11, as #160 narrows it; ADR 0006, decision 2). The browser page does not read it. |
| `post_logout_redirect_uris` | The Rust client. It is where the browser comes back to once `/logout` has ended the user pool's session. Each must be `http://127.0.0.1` with a port. |
| `authorization_server.issuer` | The Rust client. It checks that the issuer is `https` with no query, that `jwks_uri` sits below it, and that a token's `iss` equals it. The machine keeps it for each broker. |
| `authorization_server.authorization_endpoint`, `token_endpoint` | Both clients. They must share one origin, and the first may carry no query. |
| `authorization_server.revocation_endpoint` | Both clients, at sign-out (RFC 7009). It must be of the token endpoint's origin. |
| `authorization_server.logout_endpoint` | Both clients, at sign-out. It is a field of ours: Cognito's `/logout`, which takes `client_id` and `logout_uri` (`docs/research/2026-12-05-ending-a-cognito-browser-session.md`). |
| `authorization_server.jwks_uri` | The Rust client checks with it the signature of the access token it is given. |
| `authorization_server.response_types_supported`, `token_endpoint_auth_methods_supported`, `code_challenge_methods_supported` | Both clients refuse a server that does not list `code`, `none` and `S256`. |
| `authorization_server.scopes_supported`, `grant_types_supported`, `revocation_endpoint_auth_methods_supported` | No client reads them. |

**When it is read.** The Rust client reads it at sign-in, at every renewal, and at sign-out (`crates/zae-tunnel-client/src/sign_in/mod.rs`, the three calls of `Server::read`). Release 0.1.0 does the same: the tag `v0.1.0` has the same three calls. Python has no reader of its own and goes through the Rust client (`crates/zae-tunnel-python/src/lib.rs`). This session did not trace how Node renews from the file that `auth login` leaves (#284's notes say that it does).

**Unknown members.** "A client ignores a member it does not know, so the document can grow" (`lib.rs`). The Rust `Document` and `Metadata` structures do not refuse unknown fields.

**Why the path is ours.** `lib.rs` already says why the document is not at `/.well-known/oauth-authorization-server`. At that path, RFC 8414 section 3.3 wants `issuer` to be the broker's own URL, and the issuer of every token is the user pool.

## 2. What the standards say

### RFC 9728, Protected Resource Metadata

- **The fields** (§2). `resource` is **REQUIRED**: the resource identifier, "a URL that uses the https scheme and has no fragment component" (§1.2). The other fields are optional.
  - `authorization_servers` is optional: a "JSON array containing a list of OAuth authorization server issuer identifiers, as defined in [RFC8414]". A resource "MAY choose not to advertise some".
  - `jwks_uri` is optional: the keys "belonging to the protected resource, such as signing key(s) that the resource server uses to sign resource responses". These are the broker's own keys, not the issuer's.
  - `scopes_supported` is recommended. `resource_name` is recommended too.
  - The rest are optional: `bearer_methods_supported`, `resource_signing_alg_values_supported`, `resource_documentation`, `resource_policy_uri`, `resource_tos_uri`, `tls_client_certificate_bound_access_tokens`, `authorization_details_types_supported`, `dpop_signing_alg_values_supported`, `dpop_bound_access_tokens_required`, and `signed_metadata` (§2.2).
- **Fields of our own.** "Additional protected resource metadata parameters MAY also be used" (§2). In a response, "Additional metadata parameters MAY be defined and used; any metadata parameters that are not understood MUST be ignored" (§3.2).
- **The registry.** §8.1 sets up the "OAuth Protected Resource Metadata" registry. It is Specification Required, and its experts look for names that are "likely generally applicable, as opposed to being used for a single application" (§8). Nothing requires a field to be registered before it is used.
- **The address of the document** (§3, §3.1). It is formed "by inserting a well-known URI string into the protected resource's resource identifier between the host component and the path and/or query components". For a resource with no path, the document is `GET /.well-known/oauth-protected-resource` at the host. For `https://resource.example.com/resource1` it is `/.well-known/oauth-protected-resource/resource1`.
- **An application's own address** (§3). Applications "MAY define and register different well-known URI path suffixes", for instance `/.well-known/example-protected-resource` "if … there are Example-specific metadata values that it needs to publish". The same resource "MAY choose to publish its metadata at multiple well-known locations". The suffix "MUST be registered in the 'Well-Known URIs' registry". This session did not check whether `zae-tunnel` is registered there, and nothing in the repository says that it is.
- **The resource must match where the document was fetched** (§3.3). "The resource value returned MUST be identical to the protected resource's resource identifier value into which the well-known URI path suffix was inserted … If these values are not identical, the data contained in the response MUST NOT be used." Comparison is code point by code point, with no normalisation (§6). §7.3 gives the reason: impersonation.
- **`WWW-Authenticate`** (§5.1). A protected resource "MAY" add `resource_metadata="<URL of its metadata>"` to a `401`. A client "SHOULD" fetch the document again when a new challenge names it (§5.2).
- **Client registration is out of scope.** "The way in which the client identifier is established at the authorization server is out of scope for this specification." It names Dynamic Client Registration (RFC 7591), and says that "Future OAuth extensions might define alternatives, such as using URLs to identify clients" (§5.3).
- **Signed metadata** (§2.2, §7.9). It is a JWT with an `iss`, and its values "MUST take precedence". A consumer "MAY ignore" it.
- **Security considerations.**
  - Audience-restricted tokens (§7.4): if a client talks to several resources it "SHOULD request audience-restricted access tokens using [RFC8707]". Without them, "a malicious resource server (RS1) may be able to … get a client to request an access token with a scope used by a legitimate resource server (RS2) … then RS1 could reuse the access token at RS2".
  - Which issuers to trust (§7.6): "Secure determination of appropriate authorization servers to use with a protected resource for all use cases is out of scope for this specification." It is "application dependent".
  - Also: SSRF when the client fetches an issuer the document names (§7.7), phishing (§7.8), and HTTP caching (§7.10).
- **The issuer's side** (§4). An issuer's own metadata may list `protected_resources`, and the two lists "should be cross-checked" when both are used.

### RFC 8414 and OpenID Connect Discovery, which `authorization_servers` points to

- **RFC 8414** (§3, §3.1). An issuer's metadata is at `/.well-known/oauth-authorization-server`, inserted before the issuer's path, as in `https://example.com/.well-known/oauth-authorization-server/issuer1`. §3.3: "The 'issuer' value returned MUST be identical to the authorization server's issuer identifier".
  - Fields (§2): `issuer`, `authorization_endpoint`, `token_endpoint`, `jwks_uri`, `registration_endpoint`, `scopes_supported`, `response_types_supported`, `grant_types_supported`, `token_endpoint_auth_methods_supported`, `revocation_endpoint`, `revocation_endpoint_auth_methods_supported`, `introspection_endpoint`, `code_challenge_methods_supported`, and others.
  - `device_authorization_endpoint` is added by RFC 8628 §4.
- **OpenID Connect Discovery** (§4). The document is at the issuer *followed by* `/.well-known/openid-configuration`, and `issuer` "MUST be identical to the Issuer URL that was used as the prefix".
  - It requires `issuer`, `authorization_endpoint`, `jwks_uri`, `response_types_supported`, `subject_types_supported` and `id_token_signing_alg_values_supported`. `token_endpoint` is required unless only the implicit grant is used.
  - `revocation_endpoint` and `code_challenge_methods_supported` are not among the fields Discovery itself defines.
  - `end_session_endpoint` comes from OpenID Connect RP-Initiated Logout. In that specification, `post_logout_redirect_uris` is a field of a *client's* registration, not of a provider's metadata.
- **The two addresses differ** for an issuer with a path (RFC 8414 §5). Clients "should first apply the transformation defined in this specification … only if the retrieval from that location fails should they fall back" to Discovery's.

### RFC 8707, and how RFC 9728 uses it

- **What `resource` must be** (RFC 8707 §2). "MUST be an absolute URI … MUST NOT include a fragment component." The client "SHOULD use the base URI of the API". Its example has a trailing slash: `https://api.example.com/`.
- **The trailing slash.** RFC 9728's own example identifier has no slash (`https://resource.example.com`, §3.1). The MCP specification makes the same choice: implementations "SHOULD consistently use the form without the trailing slash". Our clients send the address with no slash (ADR 0005; `server.rs`, `authorize`). So the `resource` they send, the `resource` a 9728 document would hold, and the `aud` ADR 0005 checks would be one string.
- **What RFC 9728 adds.** It names RFC 8707 as the remedy for the reuse it describes (§7.4). It adds nothing to how `resource` is sent.

## 3. Field by field

| Field today | Standard field that would carry it | In which document, fetched from where |
| --- | --- | --- |
| `build` | none | — |
| `client_id` | none | No metadata document carries a client id. The standard ways to get one are pre-registration, RFC 7591 registration (`registration_endpoint` in the issuer's metadata), or a Client ID Metadata Document (the issuer's `client_id_metadata_document_supported`). See section 4. |
| `scope` | `scopes_supported` | RFC 9728, from the broker. RFC 9728 §7.2 says the list "is not meant to indicate that an OAuth client should request all scopes in the list". MCP has a client ask for all of them when a `401` names no scope (section 5). |
| `addresses` | none | RFC 9728 has one `resource`, which must equal the address the document was fetched from. RFC 9728 §4 `protected_resources` lists resources, but in the *issuer's* metadata, which a broker of Cognito does not write. |
| `post_logout_redirect_uris` | none in either metadata document | In OpenID's RP-Initiated Logout it is a field of a client's registration. It would sit in a Client ID Metadata Document, or in an RFC 7591 registration request. |
| `authorization_server.issuer` | `authorization_servers`, as an array | RFC 9728, from the broker. |
| `authorization_endpoint`, `token_endpoint`, `jwks_uri`, `scopes_supported`, `response_types_supported`, `grant_types_supported`, `token_endpoint_auth_methods_supported` | the same names | RFC 8414 or OpenID Connect Discovery, from the **issuer**. |
| `revocation_endpoint`, `revocation_endpoint_auth_methods_supported`, `code_challenge_methods_supported` | the same names | RFC 8414, from the issuer. Discovery does not define them, and a provider may leave them out (section 4). |
| `logout_endpoint` | `end_session_endpoint` is the nearest | OpenID RP-Initiated Logout, from the issuer. Cognito's `/logout` takes Cognito's own parameters. The documentation read on 2026-12-05 does not say that Cognito's discovery document lists `end_session_endpoint` (that note, section 8). |
| the broker's grant key set, `/.well-known/jwks.json` (not in today's document) | `jwks_uri` | RFC 9728, from the broker. Its meaning, "signing key(s) that the resource server uses to sign resource responses", is close to what grants are, though a grant is not a response. Today's `authorization_server.jwks_uri` is the *issuer's*. The two `jwks_uri` would mean different things in the two documents. |

**Where the endpoints come from.** In every standard shape, the endpoints come from the issuer's own host. The client checks `issuer` against the address it fetched from (RFC 8414 §3.3; OpenID Discovery §4.3). Today the broker hands them over, and the client checks only that they share one origin and that `jwks_uri` sits below the issuer (`server.rs`, `read`).

## 4. What no standard document carries, and the providers

### The client id

RFC 9728 leaves the client id out of scope (§5.3). Two standard ways give a client one at an issuer it has never seen.

- **Dynamic Client Registration** ([RFC 7591](https://www.rfc-editor.org/rfc/rfc7591)). The client `POST`s its metadata and gets a `client_id`. MCP's current specification **deprecates** it, as of `2026-07-28`, and keeps it "for at least twelve months" ([client registration](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/client-registration)).
- **OAuth Client ID Metadata Document**, an Internet-Draft (`draft-ietf-oauth-client-id-metadata-document`, revision 03 of 2026-11-02, by [datatracker](https://datatracker.ietf.org/doc/draft-ietf-oauth-client-id-metadata-document/)).
  - The `client_id` is an `https` URL with a path. At that URL the client publishes its metadata, `redirect_uris` among it, and the issuer fetches it.
  - Loopback redirects keep "randomly assigned ports" (§4.2).
  - An issuer advertises it with `client_id_metadata_document_supported`.
  - MCP says clients and issuers "SHOULD support" it.

For zae-tunnel, either way would replace a field the broker publishes with something the client does at the issuer. The rows below are what each provider documents.

| Provider | Discovery address a client could follow | Registration (RFC 7591) | Client ID Metadata Document | Fields our clients require today that its metadata lacks |
| --- | --- | --- | --- | --- |
| **Cognito** | `<issuer>/.well-known/openid-configuration`, Discovery's appended form, for the issuer `https://cognito-idp.<Region>.amazonaws.com/<pool id>` (or `https://issuer-cognito-idp.…` for the "updated issuer"). No RFC 8414 address is documented. ([endpoints](https://docs.aws.amazon.com/cognito/latest/developerguide/federation-endpoints.html)) | **Yes.** `https://<pool domain>/oauth2/register`, with the Essentials or Plus plan. It is open, or needs an initial access token. Every domain must use managed login. The discovery document then lists `registration_endpoint`. Registered clients count toward a quota of 10,000 app clients ([dynamic client registration](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-dynamic-client-registration.html)) | **Yes.** It works through a "CIMD policy" that maps up to 10 URL patterns to one existing app client, for public clients only. `client_id_metadata_document_supported` is in the discovery document only when a policy exists. Redirect URIs come from the client's document, and loopback ports are free ([client ID metadata documents](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-client-id-metadata.html)) | Not documented field by field. The document "might be updated at any time". Whether it lists `revocation_endpoint`, `code_challenge_methods_supported`, or `none` among the auth methods was not read (no public pool could be fetched; see the 2026-12-05 note, section 8). |
| **Entra ID** | `https://login.microsoftonline.com/<tenant>/v2.0/.well-known/openid-configuration` (read live, for a tenant id that is public). The RFC 8414 inserted form, the Discovery inserted form and `…/v2.0/.well-known/oauth-authorization-server` each answered `404` (read live). | No `registration_endpoint` in the document (read live) | No `client_id_metadata_document_supported` in the document (read live) | `code_challenge_methods_supported` and `revocation_endpoint` are absent. `token_endpoint_auth_methods_supported` has no `none` (read live, `common` and tenant documents). So today's check in `server.rs` and `sign-in.ts` would refuse Entra's own metadata. |
| **Okta** (custom authorization server) | `https://<org>/.well-known/oauth-authorization-server/oauth2/<server id>`, the RFC 8414 form, and the older appended form (**search summary** of [Okta's API reference](https://developer.okta.com/docs/api/openapi/okta-oauth/oauth/customas)) | Yes. `registration_endpoint` is `https://<org>/oauth2/v1/clients` (search summary) | Not found | Not read |
| **Auth0** | `https://<tenant domain>/.well-known/openid-configuration` (the earlier note's JWKS page names the domain; the discovery address itself was not read) | Not read in this session | **Yes**, behind tenant settings `client_id_metadata_document_supported` and `client_id_metadata_document_dynamic_registration_supported` (**search summary** of [Auth0's CIMD page](https://auth0.com/docs/get-started/auth0-overview/create-applications/cimd-overview)) | Not read |
| **Keycloak** | `https://<host>/realms/<realm>/.well-known/openid-configuration` (Keycloak's documentation, as cited in the 2026-12-09 note) | Not read in this session | **Experimental**, behind `--features=cimd` and a client policy (**search summary** of [Keycloak's MCP guide](https://www.keycloak.org/securing-apps/mcp-authz-server)) | Not read |
| **PingFederate** | `https://<host>/.well-known/openid-configuration`, and an "OAuth authorization server metadata endpoint" in 13.1 (search summary of [Ping's reference](https://docs.pingidentity.com/pingfederate/13.1/developers_reference_guide/pf_oauth_authorization_server_metadata_endpoint.html)) | Yes. `/as/clients.oauth2`, off by default (search summary) | Not found | Not read |
| **Google** | `https://accounts.google.com/.well-known/oauth-authorization-server` and `/.well-known/openid-configuration` both answer (read live) | No `registration_endpoint` (read live) | No | `token_endpoint_auth_methods_supported` is only `client_secret_post` and `client_secret_basic`. It names no `none` (read live). Its access tokens name no audience of ours (2026-12-09 note). |
| **GitHub** | `https://github.com/.well-known/oauth-authorization-server/login/oauth`, the RFC 8414 form for the issuer `https://github.com/login/oauth` (read live) | No | No | No `jwks_uri`, no `revocation_endpoint`, no `token_endpoint_auth_methods_supported` (read live). Its tokens are opaque (2026-12-09 note). Under #285 it sits behind an issuer of ours anyway. |

### The other fields

- **`addresses`.** No standard field lists a resource's other identifiers. RFC 9728 does the opposite: one document, one `resource`, and that `resource` equals where it was fetched (§3.3). The confirmation in `confirm.rs` (an address is the broker's only where its own document lists the broker back) has no standard counterpart.
- **`build`.** RFC 9728 has no field for a version, a build or a capability. RFC 8414 has none either.
- **`logout_endpoint` and `post_logout_redirect_uris`.** These are covered above. The standard counterparts sit with the issuer (`end_session_endpoint`) and with the client's registration (`post_logout_redirect_uris`). Cognito's `/logout` takes neither standard's parameters.
- **The broker's API address.** It does not differ from the host today. Every address is both the resource and the API (`lib.rs`). RFC 9728 has no field for an API address apart from `resource`.

## 5. Who uses RFC 9728

- **MCP, version `2026-07-28`** ([authorization](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization), [authorization server discovery](https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/authorization-server-discovery)).
  - "MCP servers **MUST** implement OAuth 2.0 Protected Resource Metadata" and "MCP clients **MUST** use" it. The document "**MUST** include the `authorization_servers` field containing at least one authorization server". When there are several, "The responsibility for selecting which authorization server to use lies with the MCP client".
  - **Finding the resource's document.** A client takes `resource_metadata` from a `401`'s `WWW-Authenticate` when it is there. Otherwise it tries the well-known address at the server's path, then at the root.
  - **Finding the issuer's metadata.** For an issuer with a path, the client tries the RFC 8414 inserted form, then the Discovery inserted form, then the Discovery appended form. It checks `issuer` and refuses a mismatch.
  - **The client id.** The client gets one by pre-registration ("Hardcode a client ID" or "Present a UI to users"), by a Client ID Metadata Document, or by RFC 7591 registration, which is deprecated.
  - **`resource`.** The client "**MUST**" send it "in both authorization requests and token requests", and it is the resource identifier of RFC 9728.
  - **The issuer in the answer.** The client checks the `iss` that RFC 9207 puts in the authorization response against the issuer it recorded.
  - Nothing in MCP names a provider. An MCP client holds no code for any one of them.
- **GitHub's own MCP server.**
  - `https://api.githubcopilot.com/.well-known/oauth-protected-resource/mcp/` answers `{"resource": "https://api.githubcopilot.com/mcp/", "authorization_servers": ["https://github.com/login/oauth"], "scopes_supported": [...], "resource_name": "GitHub MCP Server", "bearer_methods_supported": ["header"]}` (read live). Its root address answers `404`.
  - That is an adopter with a path, and with a trailing slash in `resource`.
- **Issuers that document it for MCP.**
  - Cognito's registration page has a section "Using dynamic client registration with MCP clients". There, the resource server's identifier is the MCP server's URL and "the audience (`aud`) of the access token is the requested resource" ([dynamic client registration](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-dynamic-client-registration.html)). Its console groups these settings under "MCP auth".
  - Keycloak and Auth0 have MCP guides (search summaries, above).

## 6. API Gateway, and a broker named by its host

- **A route at the root is what the construct already does.** The HTTP API serves `GET /.well-known/zae-tunnel` and `GET /.well-known/jwks.json` at the root of each address, with `HttpNoneAuthorizer` (`broker.ts`). A route `GET /.well-known/oauth-protected-resource` would be one more entry in the same loop.
  - AWS's pages read this session give no character rules for an HTTP API's route path. That a `.well-known` path works rests on the construct's existing routes, which release 0.1.0's deployments serve.
  - **Without such a route**, a `GET` to that path falls to `/{proxy+}` and its JWT authorizer, so a client with no token would get `401`. That is read from `broker.ts` and was not tried.
- **The well-known rule fits a broker named by its host.** ADR 0006 names a broker by its host, and ADR 0005 has the client send `https://<host>` with no path or slash.
  - Under RFC 9728 §3.1 that identifier's document is `https://<host>/.well-known/oauth-protected-resource`, and its `resource` is `https://<host>`.
  - The broker already answers per address, so each address would serve a document whose `resource` is itself, as §3.3 needs.
  - No conflict was found. One thing is left for the spec: whether a host typed in another case, or with `:443`, reaches the document as the same code points (`Broker::parse` was not read for it).
- **`WWW-Authenticate` with `resource_metadata` (RFC 9728 §5).** When the JWT authorizer refuses a call, API Gateway answers `401` with its own `www-authenticate` (2026-12-09 API Gateway note, section 1). This session read no page that says an HTTP API can add a parameter to that header. So the broker may be unable to point a client at its document from a refusal, and only the well-known address would find it. Not established.

## 7. Three shapes

What a client does today is **one** `GET` of the broker's document, then the sign-in. The Rust client also does one `GET` of the issuer's `jwks_uri` when it checks a token, and one `GET` of each other address's document to confirm it.

### (a) The standard document replaces ours

The broker serves `{resource, authorization_servers: [issuer], scopes_supported}` and nothing else.

- **Requests.** One for the broker's document. Then one to three for the issuer's metadata.
  - For Cognito's issuer, which has a path, MCP's order tries two addresses that AWS does not document before the appended form it does document. Whether those two answer `404` was not tried.
  - On top of that comes getting a client id: an RFC 7591 `POST` at sign-in, or nothing more under a Client ID Metadata Document.
- **Code.** Every client gains:
  - fetching the issuer's metadata, with the RFC 8414 or Discovery issuer check;
  - SSRF care for an issuer the broker names (RFC 9728 §7.7);
  - one of the registration ways, which is new code in four clients.

  The checks of `server.rs` and `sign-in.ts` that refuse a server without `S256` and `none` would refuse Entra's and Google's metadata as published.
- **What breaks.**
  - `client_id`. Cognito would need registration (open, or with a token the construct holds) or a CIMD policy, and today's construct makes one app client.
  - A Client ID Metadata Document is published at a URL that zae-tunnel (the project) controls, so every deployment's issuer would fetch it. For a browser page the redirect is the page's own site, which no one document can list for every operator's page. How Cognito's CIMD treats that was not read.
  - `addresses` and their confirmation (ADR 0006, decision 2; spec #151, decision 11).
  - `post_logout_redirect_uris` and `logout_endpoint`: signing out of the browser (#98, #139).
  - `build`: the deploy and release checks.
  - Every released client (section 8).
  - **The browser page.** It would now fetch the issuer's metadata across origins. Whether Cognito's, Entra's or the others' discovery documents send CORS headers was not read.
- **What is gained.**
  - A document that MCP-shaped tooling recognises.
  - Endpoints that the issuer's own host vouches for (RFC 8414 §6.2), in place of the broker's word.
  - Nothing to name for a provider: the issuer's standard metadata is all a client reads, which is the shape #285 chose.

### (b) The standard document, with fields of our own in it

Two variants:

- **(b1)** The broker serves `/.well-known/oauth-protected-resource` with `resource`, `authorization_servers` and `scopes_supported`, plus `client_id`, `addresses`, `post_logout_redirect_uris`, `build` and anything else of ours, and possibly the issuer's metadata copied in as today.
- **(b2)** Today's document at `/.well-known/zae-tunnel` gains `resource` and `authorization_servers`. That makes it an RFC 9728 document under an application-specific suffix, which §3 allows. The suffix "MUST be registered" with IANA, and that was not checked.

- **The standard allows both.** Extra fields are allowed and must be ignored by those who do not know them (§2, §3.2). Registering them is optional, and the registry's experts look for names that apply generally (§8). Names of ours would be unregistered, so a prefix would keep them clear of later standard names.
- **Requests and code.** If the issuer's fields stay copied in, it is one request, as today, with `resource` checked by §3.3. That check is one comparison, and our clients already know the address.

  If clients instead follow `authorization_servers` to the issuer, it costs as (a), less registration. The issuer-side gaps in the table above (Entra, Google) then apply.
- **What breaks.**
  - Under (b2), nothing breaks for a released client, since it ignores the new members.
  - Under (b1), a released client breaks unless `/.well-known/zae-tunnel` is still served, which is (c).
  - One field changes shape. `authorization_servers` is an array where #286 decided a single value (section 9).

### (c) Ours stays, and the standard document is beside it or nowhere

- **Beside it.** The construct adds one route with no authorizer, and the broker adds one handler that answers `{resource, authorization_servers, scopes_supported}` at each address. No client of ours changes or reads it.
  - What it serves: a tool that speaks RFC 9728, such as an MCP client, could learn the issuer. No such tool can use the broker's API, which carries tunnels and no MCP, so this repository has no reader of it.
  - What it costs: a second document that must say the same as the first, and a test that keeps them equal.
- **Nowhere.** Nothing changes. Ticket #292 is then settled within today's document.

## 8. What a released client does at a broker that serves only the standard document

What follows is read from the tag `v0.1.0` and from `main`, and was not tried. In it, "a broker serving only the standard document" means a broker whose `/.well-known/zae-tunnel` route is gone.

- **Which answer it gets.** Without its own route, `GET /.well-known/zae-tunnel` falls to `/{proxy+}`, which needs a token. So API Gateway answers `401` to a client that sends none. If the route stayed and the Lambda answered `not_found`, the status would be that error's status.
- **The Rust command line, and Python through it.**
  - `Http::get` turns any status but `200` into `"<url> answered <status>"` (`crates/zae-tunnel-client/src/http.rs`, line 25). `Server::read` gives it as **"broker unreachable"**.
  - `auth login` therefore fails with "broker unreachable: https://<host>/.well-known/zae-tunnel answered 401".
  - A sign-in already on the machine fails at its next renewal, which reads the document again (`sign_in/mod.rs`). So every command that needs a token fails the same way once the access token runs out.
  - `auth logout` cannot read the revocation endpoint. That points to "sign-out incomplete" (line 260 onwards). The exact wording was not traced.
- **The browser page** (`packages/zae-tunnel`, `readServer`). The page throws `TunnelError("broker unreachable", "<url>: answered 401")`.
- **A device's agent of 0.1.x.** It reads the document only to confirm addresses (`confirm.rs`).
  - An address whose document cannot be read "is left out, and nothing fails". The broker's own URL is always kept.
  - So a device goes on reporting and checking grants (`/.well-known/jwks.json` is untouched), and loses any other addresses it had confirmed.
- **What the person is told.** Nothing in any released client says "this broker is newer than this program". The message names the document's URL and a status.

## 9. Bearing on what is already decided

- **#285, one contract; discovery names one issuer.** A fit.
  - RFC 9728 names issuers by "issuer identifiers, as defined in [RFC8414]" (§2), and the issuer's metadata is the same for every provider.
  - Under shape (a), or under (b) with the issuer followed, no client holds code for a provider, which #285 decided. MCP is a working example of exactly that.
  - The rows for Entra and Google show where today's client checks, rather than the standard, would refuse a provider's own metadata.
- **#286, one issuer as a single value, "no list and no room kept for one".** A **conflict** for the standard field.
  - `authorization_servers` is a JSON array (§2). MCP says that when there are several, choosing "lies with the MCP client".
  - A one-element array is what #286 rejected as "a single value shaped to become one", whose stated reason was that "Every released client would have to choose among them".
  - Whether a client that refuses any array of length other than one meets #286 is for the owner to say.
  - Under (b2) and (c), today's single `authorization_server.issuer` can stay as it is.
- **#290, the claim is fixed in our code, and no field of the document chooses it.** A fit.
  - RFC 9728 has no field that names a claim to check.
  - Its §7.4 recommends what #290 requires: tokens "audience-restricted … using [RFC8707]".
  - Its §3.3 check (the document's `resource` equals the address it was fetched from) is a check on the document, not on the token. It holds the same string #290 has the token name. It adds to #290's rule and does not replace it, because a hostile broker serves its own document with its own `resource`.
  - RFC 9728 §7.6 leaves which issuers to trust "out of scope". That is the gap #290's two-sided check covers.
- **#291, an owner's name.** No bearing. Nothing in RFC 9728, RFC 8414 or Discovery speaks of the subject.
- **#287, a token alone proves a person.** No bearing. RFC 9728 describes bearer tokens and DPoP, and nothing else.
- **ADR 0005 and ADR 0006.** A fit.
  - RFC 9728's resource identifier for a host-only resource is `https://<host>`, the URL ADR 0005 has a client send, at the root ADR 0006 names.
  - ADR 0006's other addresses have no standard field (section 4).
- **The map's constraint**, that the document can name a sign-in service outside the deployment and a client registration the deployment does not own.
  - `authorization_servers` can name any issuer.
  - The registration the deployment does not own has no field in RFC 9728. The standard's answer is the Client ID Metadata Document, which Cognito and Auth0 document, Keycloak has as experimental, and Entra's metadata does not advertise.
  - A registration made once and used by every deployment, as the owner has in mind for Entra, has a client id that no standard metadata document carries.

## 10. Not established, and what would settle it

- **What Cognito's own `openid-configuration` lists.** In particular: `revocation_endpoint`, `code_challenge_methods_supported`, `token_endpoint_auth_methods_supported`, `end_session_endpoint`, and whether an RFC 8414 address answers. A `GET` of the test deployment's pool document would settle it. It needs no credentials.
- **Whether a CIMD policy, or registration, can be set from the CDK construct.** CloudFormation's support for `DcrConfiguration` and `CreateCIMDPolicy` was not read. Nor was how Cognito's CIMD handles a browser page's redirect on an operator's own site.
- **CORS.** Whether each issuer's discovery document answers a browser page from another origin. That needs a fetch from a page, per provider.
- **API Gateway's 401.** Whether an HTTP API can put `resource_metadata` in the `WWW-Authenticate` of a refusal by its JWT authorizer. It needs AWS's pages on HTTP API responses, or a test deployment.
- **The well-known suffix.** Whether `zae-tunnel` is, or should be, registered in IANA's Well-Known URIs registry, as RFC 9728 §3 and RFC 8615 ask of an application-specific suffix.
- **Status codes.** The status a 0.1.0 client actually gets at a broker without the route (`401` by reading `broker.ts`). A test deployment would show it.
- **The other providers.** Okta's, PingFederate's and Auth0's metadata contents, and their registration and CIMD support, beyond the search summaries above. Keycloak's metadata in a realm with CIMD on.
- **Node's renewal from the file** `auth login` leaves, which was not traced.

## Sources

- RFC 9728, OAuth 2.0 Protected Resource Metadata: <https://www.rfc-editor.org/rfc/rfc9728>
- RFC 8414, OAuth 2.0 Authorization Server Metadata: <https://www.rfc-editor.org/rfc/rfc8414>
- RFC 8707, Resource Indicators for OAuth 2.0: <https://www.rfc-editor.org/rfc/rfc8707>
- RFC 8628, OAuth 2.0 Device Authorization Grant, §4: <https://www.rfc-editor.org/rfc/rfc8628>
- RFC 7591, OAuth 2.0 Dynamic Client Registration: <https://www.rfc-editor.org/rfc/rfc7591>
- OpenID Connect Discovery 1.0: <https://openid.net/specs/openid-connect-discovery-1_0.html>
- OAuth Client ID Metadata Document, draft 03: <https://www.ietf.org/archive/id/draft-ietf-oauth-client-id-metadata-document-03.txt>, and its status: <https://datatracker.ietf.org/doc/draft-ietf-oauth-client-id-metadata-document/>
- MCP, version 2026-07-28:
  - <https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization>
  - <https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/authorization-server-discovery>
  - <https://modelcontextprotocol.io/specification/2026-07-28/basic/authorization/client-registration>
- Amazon Cognito:
  - <https://docs.aws.amazon.com/cognito/latest/developerguide/federation-endpoints.html>
  - <https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-dynamic-client-registration.html>
  - <https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-client-id-metadata.html>
- Read live on 2026-12-10:
  - <https://login.microsoftonline.com/common/v2.0/.well-known/openid-configuration>, and the same for a public tenant id, with the three other addresses tried
  - <https://accounts.google.com/.well-known/oauth-authorization-server>
  - <https://github.com/.well-known/oauth-authorization-server/login/oauth>
  - <https://api.githubcopilot.com/.well-known/oauth-protected-resource/mcp/>
- Search summaries only: Okta's custom authorization server reference, Auth0's CIMD overview, Keycloak's MCP guide, and PingFederate's registration and metadata endpoints, linked in section 4.
- Earlier notes this one builds on:
  - `docs/research/2026-12-09-sign-in-providers-audience.md` (branch `research/sign-in-providers-audience`)
  - `docs/research/2026-12-09-api-gateway-authorizers.md` (branch `research/api-gateway-authorizers`)
  - `docs/research/2026-12-05-ending-a-cognito-browser-session.md`
