# A broker takes the tokens of one issuer, which a client finds from the broker's host by the standards

Status: Accepted

Date: 2026-12-12

Supersedes: [ADR 0005](https://github.com/zeroae/zae-tunnel/blob/16c0a714a7ef2da6c9bdee010f0838cb8d125fb88f01a28d1cb9d112f54ee683/docs/adr/0005-a-token-names-the-one-broker-it-is-for-and-a-broker-takes-no-other.md), whole (that link is its last text: the file left the tree on 2026-12-14), and of ADR-0001-002 decision 3 where it says that sign-in is a Cognito user pool and that the owner is the Cognito user id, decision 7, which it narrows to where the issuer offers the grant, and decision 8

ADR-0001-002 made sign-in a Cognito user pool, and ADR 0005 made a token name the one **broker** it is for. Release 0.1.0 is built on both: the only people who can sign in to a broker are those its operator adds by hand to the user pool the construct makes, and everything a client knows of signing in is Cognito's, from the document it reads to the claims it checks and the way it signs out. A **deployment** whose organisation keeps its people somewhere else, in a GitHub organisation, in Microsoft Entra ID or at an OpenID Connect issuer of its own, could not be signed in to at all, and nothing about signing in followed a standard that another program already speaks.

Epic E2 changes that: a deployment chooses its **sign-in provider**, and a person still types the broker's host and nothing else. This record holds the contract that every **issuer** meets, which is part A of spec #360 (decisions 1 to 12). ADR-0002-002 holds the first issuer that is not the construct's own pool.

The decisions were made on the map #284. The owner decided the audience (#290), the naming of an owner (#291) and a sign-in's life, signing out and removal (#302) on 2026-12-10, each in a grilling session. The coordinating agent answered #344, #346, #347, #348, #351, #352, #358 and #359 for the owner on 2026-12-11, under the delegation that #351 records. Each point below cites the ticket that made it, and who made it is in that ticket.

## Decision

1. **One contract, one issuer.** A broker takes the tokens of the one issuer its **discovery document** names. A provider that can issue the contract's token is taken directly, as the construct's own pool is. One that cannot, as GitHub cannot, signs people in behind an issuer that can. No client holds code for a provider. Each deployment's issuer is fixed when the deployment is set up, and with nothing set it is the construct's own pool, as in release 0.1.0 (#285, #286, #289).

2. **A person is proven by a token and by nothing else.** A device's agent goes on signing as its managed node. ADR-0001-002's rule stands: a client holds no AWS credentials (#287).

3. **The discovery document is RFC 9728's,** at `/.well-known/oauth-protected-resource`, served to anyone at every **address**. It holds `resource`, the address it was asked at; `authorization_servers`, exactly one issuer; and `scopes_supported`. It names no provider and nothing of an issuer but its URL. What is ours is in one member, `zae_tunnel`, every member of which is optional to a reader: the build, the broker's addresses, a client id only where the operator made a registration for our clients, the lowest client version only where a floor is set, and the addresses a browser may come back to only where signing out may end the browser's sign-in. A member is only ever added and never changes its meaning, and a reader ignores one it does not know (#292, #302, #344).

4. **A token names its one broker in `aud`,** as the broker's address and nothing else: a string, or a list of that one string. A client sends the address, `https://` and the host as the person gave it, as `resource` (RFC 8707) in the authorization request and in the token request. The claim is fixed in our code, and no document chooses it, because the document is the broker's and the broker is who the check distrusts. A client checks the claim at sign-in and at each renewal, and takes a token of another audience, or of none, for no sign-in. API Gateway's JWT authorizer checks it on every call, against the broker's addresses, before the broker's code runs. So a token for one broker is refused at every other, also where two brokers share one issuer. This is ADR 0005's rule, restated for any issuer. The rule is `aud` alone: a second clause that reads `scp`, which #290 kept for a version 2 token of Entra, is left to Entra's own effort (#290, #351).

5. **Neither a client nor a broker asks which client a token was given to.** `client_id` and `token_use` are checked nowhere, the construct's own pool included: a client id is public, and says nothing of which broker a token is for. No client checks a token's signature. The broker's side checks every call (#335).

6. **An owner is one subject of one issuer.** The **subject** is the token's `sub`. A later release may let an operator name another claim that keeps a subject's promise. A subject that is absent, not a string, empty or longer than 255 bytes signs nobody in. At the construct's own pool the owner's name stays `user:<id>`, so release 0.1.0's records are untouched. At an issuer outside the deployment it is `user:sha256.` and the lowercase hex of a SHA-256 digest over the issuer, the claim's name and the subject, each with its length before it as eight bytes. The claim's name in the digest is the literal `sub`. There are two forms of name for good. ADR-0001-002's decision 1 stands: an owner is a person, set at registration and never changed (#291).

7. **The table keeps who an owner is, in the clear.** For an owner at an outside issuer, one item holds the issuer, the claim's name and the subject, written when the broker first sees them, because a digest cannot be read backwards (#291).

8. **Ownership is scoped to the configured issuer.** Repeated sign-ins with the same subject at that issuer are the same owner. zae-tunnel never joins two subjects into one owner, and never links the logins of two providers. Replacing a deployment's provider, a cutover, a rollback and the transfer of existing owners or tunnels from one issuer to another are outside E2: nothing here builds, tests or promises them. #291 answered what a change of issuer does to a deployment with tunnels, and spec #360 takes that part of its answer out of this epic.

9. **Renewal, a sign-in's life and removal.** An issuer offers the refresh token grant with no secret, and may replace the refresh token at each renewal. It refuses a renewal with `invalid_grant`, which a client reads as "sign-in needed". Any other failure leaves the sign-in in place. A sign-in that comes with no refresh token is refused at `auth login`. The contract sets no longest life for a token or a sign-in, and promises a bound and no more: an issuer gives a removed person no new token, so they start nothing once their access token runs out and move nothing after that plus a grant's life (#302).

10. **Signing out.** It always clears what the machine or the tab keeps, whatever else fails. It revokes the refresh token at the issuer's `revocation_endpoint` where the issuer's own metadata lists one. An issuer that lists none is taken as it is: the sign-out says so once and is complete. It ends the browser's sign-in only where the discovery document lists return addresses, by one request to the issuer's `end_session_endpoint` with `client_id`, `state`, and the return address under two names, `post_logout_redirect_uri` and `logout_uri`, with no branch for a provider (#302).

11. **A machine with no browser** signs in by the device authorization grant (RFC 8628) where the issuer offers it, and in no other way. E2 builds none of the grant and leaves `auth login` as it is. It is #343 (#303).

12. **The door stays open.** Nothing is built for MCP beyond its way of signing in, and nothing is decided that would keep a later MCP client or another resource of a deployment out (#284):
    - a client brings its own identity, a **client document** where the issuer takes one, and no one client id is fixed for every client;
    - a client finds the issuer and the resource by the standards, with nothing that only our command line knows;
    - no rule of authorization is made for the command line alone;
    - the issuer, **admission** and the naming of an owner can serve another resource of a deployment, and are not written into the broker's routes;
    - every resource keeps its own audience, and no token is promised to pass from one to another;
    - no MCP endpoint, tool or transport is made, and no layer is added for the sake of one.

13. **The command line gains a fifth `auth` command.** `zae-tunnel auth token [BROKER]` prints a current access token for a program, for the default broker when none is named, so that a program in a language with no sign-in of ours holds no renewal code and reads no file of ours (#335; spec #360, decision 54). It stands beside the four of ADR-0001-006's decision 1, `auth login`, `auth logout`, `auth whoami` and `auth switch`, and changes none of them.

## What this record supersedes

ADR 0005 and three decisions of ADR-0001-002, which is left as it was written, with a pointer here.

- **ADR 0005, whole.** Its rule is decision 4 above, and its two halves hold as they did: the client asks for the audience, and the broker requires it. What changes is that the rule no longer rests on Cognito. ADR 0005's consequences that name Cognito (a resource server for each address, managed login, a sign-in that ends when its address is removed) are now true of the construct's own pool and are no part of the contract. Where ADR-0001-006's decision 2 cites ADR 0005, for a broker's several addresses and for the URL a client sends as `resource`, read this record.
- **ADR-0001-002, decision 3,** where it says "Sign-in is a Cognito user pool" and "The owner is the Cognito user id". Decisions 1 and 6 above replace the two sentences. The rest of that decision stands under every issuer: sign-in is OAuth 2.0 as published, there is no identity pool, nobody exchanges a token for AWS credentials, and we add no sign-in protocol of our own.
- **ADR-0001-002, decision 7,** narrowed. A command-line client and a page still sign in with the authorization code grant and PKCE. A machine with no browser signs in by the device authorization grant where the issuer offers it, by decision 11 above. So the question that decision left open, how the grant is provided at a Cognito user pool, is no longer one this project has to answer for every deployment.
- **ADR-0001-002, decision 8,** "Removal is immediate", replaced by these words, which are #302's point 9:

  > Removing a tunnel is immediate: the broker ends its open sessions and renews none. A person is removed at the sign-in provider. The issuer then gives them no new token, so they start nothing once their access token runs out and move nothing after that plus a grant's life. The broker ends nothing of theirs sooner until it is told to, which is later work.

Nothing else of ADR-0001-002 is superseded. Where its decision 4 and its consequences say "the Cognito token" and "a Cognito sign-in", read the token of the deployment's issuer and a sign-in at it.

## Considered options

- **A broker that takes the tokens of several issuers at once.** Rejected in #286: a deployment has one issuer, and the same person through two providers behind one issuer is two owners unless that issuer joins them.
- **Code in a client for each provider,** as the prototypes for Entra (#230) and for an existing OpenID Connect issuer (#231) had. Rejected in #285: a provider whose token does not meet the contract goes behind an issuer whose token does.
- **A discovery document of our own, at `/.well-known/zae-tunnel`,** that names the issuer's endpoints. Kept only at a broker of the construct's own pool, for 0.1.x clients. A broker telling a client how to speak to its issuer is the broker's word about someone else, and a program that follows the standards could not read it (#292).
- **The discovery document names the audience's claim,** which the owner proposed. Rejected in #290: a hostile broker names a real issuer and says its claim is `aud`, a real broker reads another claim, and one token then passes both checks.
- **A stand-in for the audience that each provider brings,** such as the Entra prototype's permission named for the host. Rejected in #290 with code for one provider in a client.
- **The subject alone as the owner's name,** as release 0.1.0 has it. Kept for the construct's own pool alone, whose records it leaves untouched. Elsewhere a subject is only one issuer's name for a person (#291).
- **One form of the owner's name everywhere.** Rejected in #291: it needs a migration of every partition, or every tunnel of release 0.1.0 registered again.
- **"At once" as what the contract promises of removal,** as ADR-0001-002 had it. Rejected in #302: no issuer that was read tells a broker of a removal in a way the others share, and a broker knows a person only by a token it checks offline.
- **A longest life in the contract, and `signInLife` for every issuer.** Rejected in #302: no one number fits, and issuers' lives differ in kind.
- **A revocation endpoint required of every issuer, and "sign-out incomplete" where there is none.** Rejected in #302: the first shuts out Entra taken directly, and the second is an error at every sign-out.
- **Ending the browser's sign-in wherever the issuer lists a sign-out page.** Rejected in #302: at a company's own issuer that sign-in is the person's whole working day.
- **A pairing flow of our own for a machine with no browser.** ADR-0001-002 rejected it, and it stays rejected (#303).

## What was seen, what a fixture holds, and what nobody verified

From spec #360's "Further Notes", which takes them from #359's scorecard and the proof of #352. The proof ran the prototype on `prototype/github-rust-sign-in` at `59d1574`, which is not merged. This record claims nothing as proven that the spec does not say was seen.

**Seen live,** on 2026-12-11, in the sandbox, at an issuer of ADR-0002-002's kind, for one organisation, one team and one person:

- a sign-in from the host alone, from the command line and from a page, each with its own client document;
- a token that API Gateway's JWT authorizer took, and the same token answered `200` at its own broker and `401` at another broker of the same issuer;
- a tunnel's record made, shown, listed and removed by the owner the token names;
- a request that names no resource, and one that names an unknown resource, refused with `invalid_target`.

Measured before E2, and still what the construct's own pool rests on: Cognito gives a custom scope only to a sign-in for the resource it belongs to (ADR 0005, 2026-12-03).

**Held by a fixture on loopback,** and not seen live: a discovery document that names other than one issuer is refused; a client signs in with a client id registered beforehand; the official TypeScript SDK signs in and renews.

**Not built or not run by the proof.** The item that holds an owner in the clear; the setting for another claim; `lowest_client_version`; `auth token`; a kept file's unknown members; `exp` where a response has no `expires_in`; a device's agent at the standard path; a new client at a 0.1.x broker, as decided; the decided shape of the construct's `issuer` setting; signing out, live; an attached device with traffic through it; a released client at the construct's own pool; and both clients on an SDK's sign-in code. The build of spec #360 has made several of these since, and its pull requests and the notes `docs/research/2026-12-12-the-command-line-signs-in-through-rmcp.md` and `docs/research/2026-12-12-the-page-signs-in-through-the-mcp-sdk.md` say what its tests hold. This record takes none of them as seen live: the spec lists the live runs it owes before the first release.

**Verified by nobody.**

- What an issuer promises of a subject (it names one person, is never given to another, survives a rename, and is the same for every client registration) is from each provider's documentation. zae-tunnel cannot detect an issuer that breaks it (#291).
- On the map, no issuer but Cognito and the issuer of ADR-0002-002 was signed in to. What Entra, Okta, Keycloak and Auth0 do at a renewal for a disabled person, and whether they ignore `logout_uri`, is from their pages or not said there (#302).
- A token whose `scp` names a broker was never issued by a real Entra tenant (#313).
- The project's AWS emulator verifies no signature in its JWT authorizer. That a token for one broker is refused at another before the broker's code acts rests on the live observation above, and is to be seen again whenever the authorizer, the token's format or that boundary changes.

## Consequences

- A deployment that sets nothing is as release 0.1.0 made it: its pool, its one client registration, its owners' records and its people's sign-ins stay, and it goes on serving `/.well-known/zae-tunnel` beside the new document.
- A 0.1.x client at a broker of an outside issuer is refused before a browser opens, with "broker unreachable", which is the wrong name for what happened. A 0.1.x agent there says once that a newer one is needed and runs on, on the address its device registered through.
- The bound on a removed person's access has a first number that is set at the issuer, which may be someone else's console. Nothing ends a removed person's sessions at once until #55 is built.
- At an issuer that cannot revoke, a copy of a refresh token holds until it runs out.
- An operator who is later let to name a claim in place of `sub` can name a bad one, and nothing but the handbook stops it. A subject may be personal data, and the table holds it in the clear.
- A deployment that moves to another issuer gets nothing from E2: its owners at the new issuer are other owners. An operator's way to list and remove the tunnels of an owner who can no longer sign in is #321.
- The glossary gains **Client document** and **Admission**, and its **Discovery document** no longer holds a client registration.
- What a later provider is held to before it is named as supported is spec #360's decision 66: the clients' and the broker's tests, a recorded run against the real provider, and a handbook page of what its operator must do.
