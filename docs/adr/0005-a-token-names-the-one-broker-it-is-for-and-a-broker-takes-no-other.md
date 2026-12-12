---

status: superseded
date: 2026-12-03
supersedes: none
superseded-by: 0012, on 2026-12-12
---

# A token names the one broker it is for, and a broker takes no other

> Superseded on 2026-12-12 by [ADR 0012](0012-a-broker-takes-the-tokens-of-one-issuer-which-a-client-finds-from-the-broker-s-host-by-the-standards.md), which restates this rule for any issuer as its decision 4. What follows is as it was decided on 2026-12-03, and is not edited.

ADR 0002 decides that a person signs in to a Cognito user pool through OAuth 2.0 as published, and leaves open which broker a token is for. A client learns where to sign in from the broker it is given, so a hostile broker can name another deployment's sign-in, and then use the token it is given there. The owner decided this on 2026-12-03.

## Decision

A token names the one broker it is for, as its audience (RFC 8707), and a broker takes no other.

1. **The client asks for it.** It sends the broker's URL, as it was given it, as `resource`, and takes a token of another audience, or of none, for no sign-in.
2. **The broker requires it.** It takes only a token whose audience is one of its own addresses. API Gateway checks that before the Lambda runs.

This narrows ADR 0002's third decision: where it says sign-in is OAuth 2.0 as published, read RFC 8707's resource indicators as part of it.

## Considered options

- **A token that names its client and its scope alone.** Rejected: the client id and the scope are public, so a hostile broker can give them as its own.

## Consequences

- Every client sends `resource`, a page in a browser included.
- Cognito gives a custom scope only to a sign-in for the resource it belongs to (measured on 2026-12-03), so each address of a broker is a resource server whose identifier is its URL.
- Cognito needs managed login for it, so the user pool is on it.
- A sign-in made through one address of a broker ends when that address is removed.
