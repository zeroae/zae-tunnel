---

status: accepted
date: 2026-12-12
supersedes: none
superseded-by: 0014, on 2026-12-13, in decisions 16 and 22 for a new App's key and credentials
---

# An issuer of ours admits a person to a broker by GitHub team

> Superseded in part on 2026-12-13 by [ADR 0014](0014-the-issuer-registers-a-new-github-app-in-setup-mode-on-its-first-deploy-and-the-operator-handles-neither-of-its-credentials.md): decision 16 where it says who supplies the App's key, and decision 22 where it has the operator of a new App type its client secret and download its key. That record gives the words that replace them. The rest stands, and what follows is as it was decided on 2026-12-12, and is not edited.

ADR 0012 lets a **deployment** choose its **sign-in provider**, and takes a provider that cannot issue the contract's token only behind an **issuer** that can. GitHub is such a provider: it signs a person in, and gives no token whose audience is a **broker**'s **address**. The first team this is built for keeps its people in a GitHub organisation, and wants removing a person from a team there to be all an operator does.

This record holds the issuer that zae-tunnel ships for that, which is part B of spec #360 (decisions 13 to 37). It binds the issuer's crate, its construct, the clients that sign in at it and the handbook's page for it. The coordinating agent decided it for the owner on 2026-12-11, in #351, #352, #357 and #358, under the delegation that #351 records. One point is in the owner's own words, quoted below: that the GitHub App's key is held in KMS. The owner also ruled out a new server that runs all month.

## Decision

1. **It is ours, small, and runs on demand.** A Rust Lambda in the workspace, in a crate of its own (`zae-tunnel-issuer`), behind an HTTP API with an address of its own, with one DynamoDB table billed by request. Nothing runs all month, there is no Node service, and no library is forked (#351, #358).

2. **OAuth's server side is a library's.** `oauth-as`, pinned at exactly `=1.2.0` in the workspace's manifest and nowhere else. A test of ours holds each behaviour the issuer relies on, so a bump is a reviewed change. It always runs with its list of allowed resources set (#357, #358).

3. **What it serves, and what its metadata says.** `/.well-known/oauth-authorization-server` and `/.well-known/openid-configuration` with the same metadata, `/authorize`, `/token`, `/revoke`, `/jwks` and `/github/callback`. The OpenID Connect discovery route is ours to write, because API Gateway's JWT authorizer reads that one. The metadata says only what is served: the authorization code and refresh token grants, `S256`, no client secret, `client_id_metadata_document_supported: true`, the revocation endpoint, and `iss` on the authorization response. It lists no registration endpoint, no device authorization endpoint and no grant the issuer refuses (#352, #357, #358).

4. **The token.** An `at+jwt` signed RS256 by a KMS key of the issuer's own: `iss` the issuer, `aud` the one `resource` asked for, `sub`, `client_id`, `scope`, `jti`, `iat` and `exp`. A request that names no resource, or one outside the issuer's list, is refused with `invalid_target`. The first refusal is our own code's, since the library would sign for its default audience (#352).

5. **The subject is `github:<numeric user id>`,** for good. GitHub's documentation says of that id that it never changes and is never given to another person. The login is shown and names nobody, so a person who changes their login keeps their tunnels (#351).

6. **Admission is the issuer's, for each resource.** Each broker, with every address it has, is one resource with a policy of its own: one organisation and at least one team. A person on any of the teams is admitted. A whole organisation is admitted only where the policy says so in as many words. A resource with no policy, or with an empty list of teams, admits nobody. Two brokers share no **admission** because they share an issuer. The policy is the issuer's configuration: no new storage, and no product for enrolling deployments (#351).

7. **A team is written by name and enforced by id.** The issuer resolves the organisation and the team to GitHub's ids, keeps them, and asks GitHub by id. So a renamed team keeps its members, and a deleted team's name, taken by another team, admits nobody new. A person who is no member is refused. A team that is missing or written wrongly refuses everyone, and the operator's log says which. An operator has a documented way to point a policy at another team of the same name (#351).

8. **Whose token asks GitHub.** The GitHub App's installation token, under the one permission "Members" read, asks about membership. Who the person is comes from a sign-in at GitHub that the person authorises. The issuer stores no GitHub token of the person's (#351).

9. **When membership is asked.** At sign-in and before every renewal. A removed member's renewal is `invalid_grant`, and the family of tokens is revoked. Put back on the team, the old refresh token stays dead and a new sign-in has the same subject, so the person is the same owner (#351, #352).

10. **When GitHub cannot be asked, or signing fails.** No token is issued and the refresh token is not spent: the renewal answers `503 temporarily_unavailable` or `500`, and the same refresh token renews afterwards. A sign-in meanwhile comes back with `temporarily_unavailable` (#351, #352).

11. **The retry window is thirty seconds,** fixed in the implementation and no setting. Within it the library hands a stored answer back for a spent refresh token, so our check asks GitHub again before that answer is given, and a removed member gets nothing. A test holds it and fails without the check (#352, #358).

12. **Lives.** A sign-in ends eight hours after the sign-in at GitHub by default, whatever was renewed in between, and an operator may set that window. An access token lasts five minutes by default. So a removed person is out within an access token's life plus a grant's. A person who only withdraws consent to the App at GitHub may keep their sign-in until the window ends (#351, #358).

13. **Which clients it takes.** Only those its operator lists: by exact client id with its redirects, for a registration made beforehand, or by the exact address of a **client document**. No prefix, no pattern and no implied privilege. A client of another party is listed by the same rule as ours, and a person is admitted apart from the client (#344, #351).

14. **A client document is fetched by our code.** The library validates and does not fetch. The issuer fetches only a listed `https` address, never a private one, at each authorization request, bounded in time and size. It refuses, with `invalid_client` and no redirect: an address that is not listed, which is not fetched at all; a document that is missing or not JSON; one whose `client_id` is another address; and one whose redirect is neither its own origin nor a loopback address. A loopback redirect is taken at any port on `127.0.0.1` and `[::1]`, and a page's redirect exactly. There is no cache: an operator whose issuer must not depend on a document's host registers the client beforehand (#352, #357).

15. **The sign-in at GitHub is ours:** the redirect to GitHub, the callback, the cookie that ties the callback to the browser, and the one-time state. A refused person is sent back to the client's redirect with `error=access_denied` and a sentence a person can read: "<login> is not admitted to <address>; ask its operator" (#352).

16. **Its keys.** Two KMS keys, both RSA 2048, for signing alone. The token key is made by the construct. The App's key holds the GitHub App's private key as imported material, is supplied by the operator or the setup script, and reaches the issuer as an ARN. The Lambda's role may sign with each and read the public half of the token key, and can read neither private key. With the broker's own key for grants (ADR 0002), an idle deployment with an issuer of its own has three keys. The App's client secret is a standard `SecureString` parameter, given by reference, with no plaintext in a template (#351, #358). The owner, on the App's key: "KMS key cost is negligible if it makes the stack safer. So using it to store a key from GitHub is valid."

17. **Rotating the App's key is a written procedure:** import and validate a new key, switch the ARN, check a real read with the installation's token, and retire the old key after an overlap, which is priced by the day while both keys bill. Nothing claims that it needs no downtime (#358).

18. **A page's origin** that may read the metadata and call the token and revocation endpoints is a setting of the issuer (#352).

19. **What it does not offer.** No device authorization grant, no dynamic registration (RFC 7591) and no return addresses for signing out, so signing out at it leaves the browser's sign-in at GitHub alone. A later opt-in to each stays possible (#303, #346, #359).

20. **What it logs.** Each admission and refusal, with the person's GitHub id and login and the reason an operator needs. No key, token or secret.

21. **The construct is `Issuer`,** a construct of its own in the existing CDK package. A broker takes the issuer's URL and never the construct, and holds nothing of GitHub. Several brokers may name one issuer, and each must be admitted there by a policy of its own. The issuer's URL is a durable identifier within a deployment: it is in the signed `iss`, in the broker's configuration, in every owner's name (ADR 0012, decision 6) and in the GitHub App's callback. Keeping the keys and the table does not bring a lost URL back (#346, #358).

22. **A deployment comes up in stages.** The issuer first, serving its metadata and keys with no App configured and refusing every sign-in. Then the App, registered once the issuer's address is known, since its callback is that address. Then the brokers. A setup script walks the operator through what only they can do: the App's ids, the client secret typed at the terminal into the parameter, and the import of the downloaded PEM into the key, after which the PEM is deleted. No secret passes through a chat, an issue or a log (#352, #358).

## What it costs

An idle deployment with an issuer of its own has three customer managed KMS keys: the broker's, the issuer's token key and the App's key. That is about $3.00 a month at list price in `us-east-1`, computed from the deployed resources and not measured. Each further broker on the same issuer adds its own key and nothing for the issuer. Everything else bills by use: one person who signs in daily and renews through eight hours was computed at about $0.03 a month (#355). The owner's goal is about $1 a month idle, as an aim and not a ceiling, with the two keys for GitHub accepted on top of it.

## Considered options

- **Team membership checked by the broker.** Not taken (#351): under ADR 0012's contract a broker holds nothing of a provider, and an issuer that admits can admit for another resource of a deployment later.
- **A new Keycloak that runs all month as a Fargate task.** Ruled out by the owner for what it costs idle (#351).
- **A Node issuer on `oidc-provider`.** Not taken: the Rust library was enough, and Node here would be a change of stack, which is the owner's to approve (#357, #358).
- **The GitHub App draft (#233),** an issuer written in Node inside the construct's package. It stays open until spec #360 is built and then closes unmerged (#293).
- **A fork of `oauth-as`.** Not taken (#358): what the issuer needs beyond the library is code of ours around it, as decisions 4 and 11 have it. Telling the library's maintainer of the two faults the proof found is a follow-up under responsible disclosure, and no release waits on it.
- **The App's private key held where the issuer's code could read it.** The owner chose a KMS key that only signs, at the price of a third key (#351).
- **Clients taken by a prefix or a pattern, or by registering themselves.** Rejected: an operator lists each client exactly, so no pattern admits a program the operator never saw (#344, #351).
- **A cache of client documents.** Not added: the proof had none, and a registration made beforehand is the remedy for an operator who cannot depend on a document's host (#352).
- **A team enforced by its name.** Rejected: a deleted team's name can be taken by another team (#351).

## What was seen, what a fixture holds, and what nobody verified

From spec #360's "Further Notes", which takes them from #359's scorecard and the proof of #352, and from the list of what fixtures hold in its "Testing Decisions". What ran was the prototype on `prototype/github-rust-sign-in` at `59d1574`, which is not merged, with the fix of decision 11. The issuer of the workspace is built from these decisions, and what its own tests hold is its pull requests' to say. This record claims nothing as proven that the spec does not say was seen.

**Seen live,** on 2026-12-11, in the sandbox, for one organisation, one team and one person:

- a sign-in at GitHub from the host alone, from the command line and from a page, each with its own client document;
- an `at+jwt` RS256 token that API Gateway's JWT authorizer took, answered `200` at its own broker and `401` at the other;
- removal from the team refused at the next renewal;
- KMS signing as the GitHub App, with a key of imported material, and the client secret read from a parameter;
- `invalid_client` for a client document that is not listed, and `invalid_target` for an unknown and for an omitted resource;
- the deployment coming up in stages, and a deploy of everything at once rolling back, because API Gateway reads the issuer's OpenID configuration when a JWT authorizer that names it is made.

The sandbox's deployed code was checked by its digest. The behaviour of the fix of decision 11 rests on its regression test and was not seen live.

**Held by a fixture on loopback,** and not seen live: a person outside the organisation; a member outside the team; a person on another broker's team alone; a login's rename; a team's rename; a deleted team; GitHub unreachable; the token key failing; a sign-in's window ending; the retry within the window after removal; and a client id registered beforehand.

**Not built or not run by the proof.** A whole organisation admitted; a broker with two addresses as one resource at the issuer; the way to point a policy at another team of the same name; the issuer fetching the published document of the command line; signing out, live; an open session and an issued access token after removal from the team; a sign-in's whole window ending, live; and a table and keys kept when the stack goes. The spec lists the live runs it owes before the first release.

**Verified by nobody.**

- Whether a child team's members count, and what a person meets where the organisation enforces SAML single sign-on. Neither is claimed anywhere.
- Rotating the App's key. That GitHub lets an App hold two private keys at once, which the overlap relies on, is from GitHub's documentation, and the procedure was never run.
- A single deploy of the issuer and a broker with a dependency between them. It stays optional until it is shown on a fresh stack.
- `oauth-as` itself: it is four months old, with one maintainer and no outside audit. Its own tests were not run, and its source was read in the files the research cites, not whole.
- The cost, which is computed from list prices.

## Consequences

- Removing a person from the team at GitHub is all an operator does. The person is out within an access token's life plus a grant's, five minutes plus the grant's by default, and nothing ends their open sessions sooner (ADR 0012, decision 9).
- With GitHub down, people lose access within an access token's life, since each renewal asks. Their sign-ins are kept, and renew when GitHub answers again.
- Every sign-in with a client document depends on the host that serves it. For the command line that is `zeroae.github.io`, less a registration made beforehand.
- The security of every deployment with this issuer rests in part on one young library at one pinned version. The whole crate, the pin and the issuer's construct are security controls (`scripts/ci/security-paths.sh`), and four things inside the crate are ours and decide access: the check before a renewal, the fetch of a client document, the sign-in at GitHub with its cookie and one-time state, and the refusal of a request that names no resource.
- An operator sets up a GitHub App by hand, once for an issuer, and holds its key and secret in their own account.
- A 0.1.x client cannot sign in at a broker of this issuer, and the handbook's page for it names the lowest release at its top.
- An issuer's URL cannot change under a deployment with tunnels: every owner's name holds it.
