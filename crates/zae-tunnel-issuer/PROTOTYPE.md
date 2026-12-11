# PROTOTYPE: sign-in from the host alone, with an issuer of ours (issue #352)

Throwaway. This branch, `prototype/github-rust-sign-in`, never merges. It is the proof that issue #352 asks for, and the decisions it builds are in the answers of issues #292, #290, #291, #335, #344 and #351. Where the prototype takes a shortcut against one of them, "Shortcuts" below says so.

## The contract between the pieces

### The broker's discovery document

`GET <address>/.well-known/oauth-protected-resource`, with no token. RFC 9728's document:

```json
{
  "resource": "https://a1b2c3.execute-api.us-east-1.amazonaws.com",
  "authorization_servers": ["https://d4e5f6.execute-api.us-east-1.amazonaws.com"],
  "scopes_supported": ["tunnels"],
  "bearer_methods_supported": ["header"],
  "zae_tunnel": {
    "build": "<the build>",
    "addresses": ["https://a1b2c3.execute-api.us-east-1.amazonaws.com"],
    "client_id": "<only where the operator made a registration for our clients>",
    "lowest_client_version": "<only where the operator set a floor>"
  }
}
```

- `resource` is the address the document was asked at.
- `authorization_servers` holds exactly one issuer.
- `zae_tunnel` is the one member that is ours. Every member of it is optional to a reader.
- A broker whose issuer is the construct's own pool serves this document too, with `client_id`, and goes on serving `/.well-known/zae-tunnel` as release 0.1.0 has it. A broker whose issuer is outside the deployment serves nothing at the old path.

### What a client of ours does (the command line and the page alike)

1. **Reads the document** at `/.well-known/oauth-protected-resource`. An answer that is `200` and a JSON object with a `resource` is the document. Any other answer means a 0.1.x broker: the client reads `/.well-known/zae-tunnel` and goes on exactly as release 0.1.x does.
2. **Checks it.** `resource` equals the address the client asked at, or nothing of the document is used. `authorization_servers` holds exactly one issuer. Every URL is `https`, unless the broker is on this machine. No redirect is followed.
3. **Reads the issuer's metadata,** in MCP's order, and takes the first document that answers `200` and whose `issuer` equals the one the broker named:
   1. `<origin>/.well-known/oauth-authorization-server<path>` (RFC 8414);
   2. `<origin>/.well-known/openid-configuration<path>`, only where the issuer has a path;
   3. `<issuer>/.well-known/openid-configuration`.
4. **Gets its client id,** in this order:
   1. `zae_tunnel.client_id`, where the document has one;
   2. the URL of the client's own client ID metadata document, where the issuer's metadata holds `client_id_metadata_document_supported: true`;
   3. otherwise it stops before a browser opens and names both remedies. It never registers itself.
5. **Asks** for every scope in `scopes_supported` and no other, with the broker's address as `resource` (RFC 8707) and an `S256` challenge. It refuses only an issuer whose `code_challenge_methods_supported` is there without `S256`.
6. **Reads four things of the access token** and checks no signature, client id, `token_use` or scope: `aud` is the broker's address and nothing else (a string, or a list of that one string); `iss` is the issuer; `sub`; and a name to show.
7. **Keeps** the issuer, the client id, the token endpoint, the refresh token and the addresses. At a renewal it works the client id out again by 4 and requires it to equal the kept one, or says "the broker's sign-in is another one now" and sends nothing.
8. **Signs out** by clearing what it kept and revoking the refresh token at the metadata's `revocation_endpoint`, where there is one. It opens no browser unless the document lists return addresses, and under this issuer none are listed.

### The issuer (this crate)

- `GET /.well-known/oauth-authorization-server` and `GET /.well-known/openid-configuration`: the same metadata, with `client_id_metadata_document_supported: true`.
- `GET /authorize`, `POST /token`, `POST /revoke`, `GET /jwks`: OAuth's, from `oauth-as` 1.2.0.
- `GET /github/callback`: where GitHub sends the person back.
- The access token is an `at+jwt`, RS256: `iss` the issuer, `aud` the one `resource` asked for, `sub` `github:<numeric user id>`, `scope` `tunnels`.
- A refused person is sent back to the client's redirect with `error=access_denied` and an `error_description` a person can read.
- A renewal that GitHub refuses is `400 invalid_grant`. A renewal while GitHub cannot be asked is `503 temporarily_unavailable`, and spends nothing.

### The proof's client ID metadata documents

Static files. Each client's client id is the `https` URL of its own document.

- **The command line's** is the build-time value `ZAE_TUNNEL_PROOF_CLIENT_DOCUMENT`, and the run-time variable of the same name wins over it. Its redirect is `http://127.0.0.1/callback`, at any port.
- **The page's** is told to `PageSignIn` by the page, and its redirect is the page's own exact URL.

## Shortcuts

Filled in as the pieces are written.
