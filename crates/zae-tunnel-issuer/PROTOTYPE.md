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

- **The command line's** is the build-time value `ZAE_TUNNEL_PROOF_CLIENT_DOCUMENT`, and the run-time variable of the same name wins over it. Its redirect is `http://127.0.0.1:1/callback`: `oauth-as` takes any port in place of a port that is written, and none where no port is written.
- **The page's** is told to `PageSignIn` by the page, and its redirect is the page's own exact URL.

## Shortcuts

Each is a place where this branch does less than the decisions ask, or does it another way.

**Against "the door stays open" (issue #284's notes): none that closes it.** No client id is fixed for every client, no rule is made for the command line alone, and each resource has its own audience. Two things to know:

- A token asked for with no `resource` is refused by the issuer's own code. The library would sign one for its default audience, which here is an address no broker has.
- The issuer's list of resources is the deployment's and not each client's: any client it takes may ask for any resource it knows. Who gets a token is still decided by admitting the person.

**The issuer**

- The device grant is not there: its five storage methods answer an error, and no client of the proof has the grant.
- Deleting a client records its barrier and removes the client, and does not hunt down the client's tokens. Nothing in the proof deletes a client.
- A client's document is fetched at every authorization request, with no cache.
- A whole organisation cannot be admitted, and a resource has no aliases. Issue #351 allows both; the proof needs neither.
- A team's ids are kept in the issuer's table the first time its name resolves. Nothing removes them: an operator who means another team by the same name must delete the item.
- Rate limiting, and the library's sweep of expired records, are left to DynamoDB's time to live.
- `tracing` logs the person's GitHub id and login at each admission and refusal.

**The broker**

- The item that holds an owner's issuer, claim and subject in the clear (issue #291, point 6) is not written. The owner's name is `user:sha256.<digest>` of the issuer, the claim's name and the subject.
- The claim that holds the subject is `sub`, with no setting for another.
- `lowest_client_version` is not served or read.
- A device's agent confirms a broker's other addresses at the old path alone (issue #345's change is not built), so at a broker of an outside issuer every address but the one it registered through is left out. The proof's brokers have one address each.

**The clients**

- At a 0.1.x broker a client goes on exactly as release 0.1.x does: it takes the endpoints from the old document, and not from the issuer's metadata as issue #292's point 8 has it.
- In the new mode the broker's addresses are the one address asked at: no other address is confirmed.
- `auth whoami`'s order of names applies under both modes, since the command line cannot tell the mode from a token.
- The page reads the document once for each `PageSignIn`, so it works its client id out again at each load and not at each renewal. A fetch that throws also falls back to the old path, because a page cannot see a `404` that carries no CORS headers.
- The page's `client.json` lists `<origin>/index.html` beside `<origin>/`.
- `exp` as a stand-in for a missing `expires_in`, and carrying a kept file's unknown members over a renewal (issue #335), are not built.

**The stack**

- The construct's `issuer` setting is one string, and the issuer is a second construct in the same package. What the construct's one setting for a sign-in provider is, is issue #346's.
- The issuer's roles, its table and its keys are removed with the stack.
