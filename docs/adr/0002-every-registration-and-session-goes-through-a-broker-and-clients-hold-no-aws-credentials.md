---

status: accepted
date: 2026-12-02
supersedes: none
superseded-by: 0012, on 2026-12-12, in decisions 3 and 8, with decision 7 narrowed
---

# Every registration and session goes through a broker, and clients hold no AWS credentials

> Superseded in part on 2026-12-12 by [ADR 0012](0012-a-broker-takes-the-tokens-of-one-issuer-which-a-client-finds-from-the-broker-s-host-by-the-standards.md): decision 3 where it says that sign-in is a Cognito user pool and that the owner is the Cognito user id, decision 8, and decision 7, which it narrows: a machine with no browser signs in by the device authorization grant where the issuer offers it. That record gives the words that replace them. The rest stands, and what follows is as it was decided on 2026-12-02, and is not edited.

AWS Systems Manager can decide by itself who may open a session to a managed node: an IAM policy can match a tag on the node against a tag on the caller's credentials. We do not rely on that. A **broker** of ours registers every **tunnel** and grants every session, and a client never holds AWS credentials. The owner decided this on 2026-12-02.

What drove it:

- The **owner** of a tunnel has to be a person. AWS credentials name a person only under single sign-on; otherwise they name a role, which several people may share.
- AWS's permissions leave gaps a multi-person deployment falls into. Listing managed nodes cannot be scoped, so anyone who may list sees every node. Nothing limits how many nodes one registration code registers or how long it lives. Nothing counts what a person has registered or opened, and a session to a machine outside EC2 is billed.
- A registration code and a session's stream address with its token are already bearer grants for one use. Something that checks and counts first can hand them out, and then the caller needs no AWS permission at all.

## Decision

1. **The rule.** Only a tunnel's owner may reach it. The owner is a person, set at registration and never changed.
2. **A tunnel is what is registered,** not a machine. A tunnel is one registration with AWS, and it carries one or more **services**: named local targets, each a host and a port, added or removed over time without registering again. An agent can run several tunnels.
3. **Sign-in is a Cognito user pool, through OAuth 2.0 as published.** The owner is the Cognito user id. There is no identity pool: nobody exchanges a token for AWS credentials. We add no sign-in protocol of our own.
4. **The broker does every registration, connect and reconnect.** It is a Lambda behind API Gateway, which checks the Cognito token before the Lambda runs. For a registration it returns a one-use **registration code**. For a connection it starts or resumes the session and returns the session's stream address and token. For a further service in a session that is already open it issues a grant and starts nothing.
5. **Grants are signed, and the agent checks them.** The broker signs a **grant** for each service a client reaches in a session, with a KMS key that never leaves AWS. A grant names the tunnel and the one service it is for. The agent refuses a session that does not open with a valid grant, and a stream to a service the session holds no valid grant for or the tunnel does not have.
6. **One DynamoDB table,** single-table design, is the record of tunnels, owners and grants. Tags on a registration are a copy.
7. **A device signs in with the authorization code grant and PKCE when it has a browser, and with the device authorization grant (RFC 8628) when it does not.** That covers a command-line client, a page in a browser, and an agent registering a tunnel on a machine reached only over SSH. Cognito user pools have not offered the device authorization grant, so how it is provided is still open; whatever provides it follows the RFC.
8. **Removal is immediate.** When a tunnel is deleted or a person removed, the broker ends their live sessions and refuses to renew them.
9. **In AWS's own permissions, only the broker's role may start a session to a tunnel.** This is the second layer behind the signed grant.
10. **The device decides its services.** Adding, changing or removing a service is a local command on the device by default. The owner may add a service remotely, through the broker, only for targets the device has opted in to locally: an allow-list kept on the device, empty unless someone at the device fills it, as with SSH's `PermitOpen`. The broker's table holds a copy of the services for display and lookup; the agent's own list is the one that counts.

This narrows ADR 0001's wording: where it says the agent serves "ports the device's owner allowed", read "the services of each tunnel". The plain-access switch is per service, and is set only on the device.

## Considered options

- **AWS permissions alone:** a tag on the registration naming its owner, a matching tag on the caller's credentials, and a policy that allows a session when they match. Rejected: it cannot always name a person, it cannot cap or count, and it leaves listing unscoped. It would also need every client to sign AWS requests.
- **A Lambda function URL called with AWS credentials.** Rejected: one hop shorter, but the caller is a role wherever single sign-on is not in use.
- **A Cognito identity pool, exchanging the token for AWS credentials.** Rejected: it is the web identity federation the owner wanted to avoid, and the broker makes it unnecessary.
- **IAM Roles Anywhere with certificates from `zae-zcm` or AWS Private CA.** Not in this epic: a `zae-zcm` certificate names a role, not a person, and goes to a caller that already holds AWS credentials. It may return for clients that connect with nobody present.
- **The broker for registration only, with clients connecting directly.** Rejected by the owner: every connect goes through the broker, so sessions are counted and granted in one place.
- **A pairing flow of our own for machines without a browser:** the agent shows a code, the person approves it in a browser, and the agent receives a registration code. Rejected by the owner: it reinvents the device authorization grant.
- **One grant for a whole session,** with a session reaching one service. This ADR first said so; corrected on 2026-12-02, before anything was built, because a session carries streams to several services (ADR 0004) and each session is billed.
- **One local target per tunnel,** with another tunnel registered for each further port. This ADR first said so; corrected on 2026-12-02, before anything was built, because the owner wants to add services to a tunnel that is already up.
- **The owner adding a service for any port remotely.** Rejected: whoever controls the broker, or steals the owner's sign-in, could then reach every service on the machine. cloudflared's centrally managed tunnels work this way.
- **Services set only on the device, never remotely.** Rejected: the owner wants to add a service from elsewhere once a tunnel is up, and the allow-list gives that without opening the machine.
- **Tags as the only record.** Rejected: a table makes a tunnel's name unique per owner, counts exactly and can cap sessions per person.
- **No check of the grant by the agent.** Rejected: the rule would then live only in the broker, and anyone in the AWS account who may start sessions could go around it.

## Consequences

- The broker is in the path of every connect and reconnect, though never of the data. If it is down, nothing new connects and a dropped session cannot resume.
- The broker is trusted: its role can start a session to any tunnel, and its key signs every grant. AWS's audit log shows the broker as the caller; who asked is in the broker's own record.
- Library mode has a fixed cost of about one dollar a month, for the signing key. Everything else bills per use.
- A client needs a Cognito sign-in and nothing from AWS: no request signing in any language, including a browser.
- AWS's permissions cannot tell one service from another, so which service a session may reach is enforced by the grant and the agent alone. A compromised broker can reach the services a tunnel has and any target on the device's allow-list, and nothing else on the machine.
- A tunnel owned by a group, and a client that connects with nobody present, are later work. Both need an identity that is not one person, so the table and the grant must leave room for one.
- The first release's infrastructure creates its own user pool. Taking an existing pool, with membership of a named group as the gate, is later and must not be blocked.
