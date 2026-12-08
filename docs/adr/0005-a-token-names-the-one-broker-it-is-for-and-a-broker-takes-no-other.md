---

status: accepted
date: 2026-12-03
supersedes: none
---

# A token names the one broker it is for, and a broker takes no other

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

## Microsoft Entra v2

Entra v2 puts the API application's GUID in `aud`. GUIDs from discovery are public, so they cannot bind a token to the hostname the person entered. Each deployment has a dedicated API registration exposing only delegated permissions for its own origins. The native client and browser helper derive the required permission from the entered HTTPS origin and requests it from the single-tenant Microsoft endpoints. On both sign-in and renewal each verifies Microsoft's signature, issuer, tenant, API audience and public client, and requires that origin's permission as the only API permission in the signed `scp`. The broker checks the same binding against the domain through which API Gateway received the request. Even if a hostile broker copies a legitimate registration, the token its hostname requires cannot authorize a call to the legitimate broker. Applications supplying their own callback bind it to a trusted broker and scope. [Entra deployment and client setup](../reference/construct.md#entra)

The registered single-page application redirect also names the broker permission in a reserved `zae_entra` query parameter. The helper derives it before navigation. It binds the exact redirect, state, verifier and selected authorization server to the tab’s pending request. A page reached by a callback for another broker or provider must reject it before exchanging the code.
