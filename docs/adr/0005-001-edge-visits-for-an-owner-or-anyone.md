# The edge reaches a service for its signed-in owner, or for anyone where it is published to all

Status: Proposed

The **edge** is a **client** with no person at it: it takes requests from the internet and asks the **broker** for sessions on behalf of **visitors**. Until now a person's access token stood behind every session, and a grant could not say that anyone but the owner's own client asked. The owner decided on 2026-12-15 that the edge gets a session for a visitor in two cases alone, each with a proof that the broker checks, and that the device's agent checks the grant against its own list ([Who is the edge to the broker, and what does a grant for it name?](https://github.com/zeroae/zae-tunnel/issues/460)). The edge's word is never enough, because whoever breaks into the edge has its word.

## Decision

1. **The owner signed in.** The edge signs the visitor in at the deployment's **issuer** and asks for a token for visits alone, as a resource of its own (RFC 8707), in the ordinary authorization code flow with PKCE. This is the **visitor token**. The edge holds no broader token, and no secret of its own. The broker takes a visitor token for a visit to a service that its owner's device published, and for nothing else: not to list, register, remove or change a tunnel, nor to reach a service that is private. No other call of the broker's takes one.
2. **The service is published to all.** The edge signs its call with the AWS role that it runs as, as a device's agent signs as its managed node, and the broker takes that one role, for such services alone. The role may make that call and do nothing at Systems Manager. Nothing is stored for it.
3. **The grant says what it is for.** It names the owner of the tunnel as before, the edge as who acts for them, in the actor claim of RFC 8693 (`act`), and which of the two cases it is. It is marked so that an agent from before this decision refuses it and does not read it as the owner's own: such an agent refuses a grant whose header has `crit` (RFC 7515) already.
4. **The device's agent enforces it.** It serves a grant for the edge only to a service that a person at the device published, and one for anyone only to a service that they published to all ([ADR-0005-003](0005-003-publish-at-the-device-narrow-anywhere.md)). The broker refuses the same from what the device last reported, before it starts a session.
5. **One session for each tunnel,** while the edge has one open, carries every visitor and every published service of that tunnel, each service under its own grant (ADR-0001-004, decision 6).
6. **The edge's sessions are counted apart,** for each owner, from those that the owner's own clients start. They count toward the deployment's cap as every start does.

The same holds for a Lambda in the edge's place: it has a role and can hold a visitor token.

This narrows ADR-0002-001, decision 2, which repeats ADR-0001-002's rule that a client holds no AWS credentials: read "a client that a person runs". ADR-0001-002's decision 1 stands for a visitor who signs in, and a service published to all is the one exception to it, made at the device.

## Considered options

- **The edge signs every call with its role, for a signed-in owner too.** A stolen visitor token would then be of no use without the role. Not taken: the broker would check two proofs on one call, which API Gateway does not do, so a token's signature would be checked by new code of ours.
- **A key of the edge's own.** Rejected: it has to be kept, copied to each new edge and replaced, where the role needs none of that.
- **The owner's ordinary access token, passed on.** Rejected: it does all that the owner can, and a broken-into edge would collect one from each owner who visits.
- **The edge's word that the owner signed in.** Rejected: whoever breaks into the edge would reach every published service of the deployment at any time.
- **Token exchange at the issuer (RFC 8693).** It is the standard for a service that is handed a token made for another client. Nobody hands the edge one: it is the client that signs the visitor in, so it asks for the narrow token at once. An exchange only narrows, so the edge would hold the broader token first; it would need a secret at the issuer we ship; and edge mode would work only where the issuer offers the exchange. Amazon Cognito does since 2026-11-12.
- **A visitor token for each public name.** Rejected: a stolen one would reach one service in place of an owner's published ones, but the issuer would have to be told of every name.
- **A grant for a service published to all, to whoever asks.** Rejected: a stranger could start sessions at the broker past the edge, and each start is paid for.
- **The broker alone checks that a service is published.** Rejected: what the device decided would rest on the broker being right and up to date.
- **A session for each service, or each visitor.** Rejected for what each start costs.

## Consequences

- Whoever breaks into the edge sees in plain what passes through it. They reach every service published to all in the tunnels it serves, and the published services of each owner whose visitor token it holds, until that token and the last grant run out. They reach no service that its device did not publish.
- A visitor token is a bearer token, as the owner's own is. The broker takes one from the address of the edge's machine alone, so a stolen one is of no use elsewhere ([ADR-0005-012](0005-012-broken-into-edge-is-confined-and-shut-off.md)).
- The agent's check holds against the edge and against the broker's mistakes. A compromised broker can still sign a grant as if for the owner's own client, as ADR-0001-002 says.
- Every issuer that serves edge mode has to give tokens for one more resource. What that takes at each is in [the note](../research/2026-12-15-visitor-tokens-and-usernames-at-each-issuer.md), and [ADR-0005-004](0005-004-visitor-signs-in-once-at-one-host.md) says which it asks.
- The edge, a program that signs people in for a browser, is a public client. RFC 10017 asks for a confidential one, which the issuer we ship does not take.
