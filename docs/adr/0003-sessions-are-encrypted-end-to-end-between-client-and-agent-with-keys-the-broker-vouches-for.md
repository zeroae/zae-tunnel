---

status: accepted
date: 2026-12-02
supersedes: none
---

# Sessions are encrypted end to end between client and agent, with keys the broker vouches for

A tunnel's bytes pass through AWS's session service, which sits between the client and the agent and can read them. AWS offers KMS encryption for sessions, but a test showed it is not applied to port forwarding: a shell session with a key set was encrypted and a `Port` session was not. Many apps a tunnel points at speak plain HTTP on a local port, so the app often adds nothing either. We encrypt in the **tunnel layer**, between our client and our agent. The owner decided this on 2026-12-02.

## Decision

1. **Always on.** Every session that uses the tunnel layer is encrypted between the client and the agent. There is no switch to turn it off. A plain session is the only unencrypted path, and the agent refuses one unless the tunnel's owner allowed it (ADR 0001).
2. **The promise, and its limit.** AWS's session service cannot read or alter what a tunnel carries, and a stolen session address and token are useless. The promise does not hold against a compromised broker: the broker vouches for both ends' keys, so it could place itself in the middle. We say so wherever we state the promise.
3. **Each tunnel has its own encryption key pair,** made at registration. The broker records the public half and gives it to a client with the grant.
4. **The grant is bound to the client's key.** A client makes a fresh key for each session and sends the public half to the broker. The grant is a signed token in a published format that names that key, using the `cnf` claim of RFC 7800. The agent accepts only the client that holds the key.
5. **The protocol is Noise, for now:** `Noise_IK_25519_ChaChaPoly_SHA256`, through the `snow` library. The client already knows the tunnel's key, and sends its own key and the grant in the first message, so the handshake adds no round trip.
6. **The grant names the protocol.** The broker picks it from what the tunnel's agent registered as supported and what the client offers. Both ends refuse anything else. This is how another protocol is added later.
7. **What leaves a session for S3 stays inside the promise.** The sender encrypts the object with a key shared over the encrypted channel, so S3 holds only ciphertext.

## Considered options

- **Leave it to the app.** Rejected: many local apps speak plain HTTP, and the product's claim is that AWS relays bytes it cannot read.
- **Encryption as an option.** Rejected: two paths to test, and a setting people get wrong.
- **AWS's KMS encryption for sessions.** Not available: the agent does not apply it to `Port` sessions, and its key lives in the AWS account in any case.
- **TLS 1.3 with raw public keys (RFC 7250), through `rustls`.** Not chosen for now. It works natively with mutual authentication by pinned key. For the browser build it compiled only with a crypto provider whose own README says not to use it in production, and it added about 1.29 MB (405 KB gzipped) against about 129 KB (45 KB gzipped) for Noise, where the whole core today is 141 KB. Decision 6 keeps the door open.
- **HPKE, the SSH transport, or something built into the browser.** Rejected: HPKE encrypts single messages, not a long stream; no SSH library fit the browser build; the browser offers ciphers but no handshake.
- **Negotiating the protocol in the first messages, outside the grant.** Rejected: an unsigned negotiation lets whoever sits in the middle push both ends to the weakest choice.
- **Trust that does not rest on the broker,** such as a client remembering a tunnel's key from its first connection. Left for later: it is what would close the limit in decision 2.

## Consequences

- The `snow` library has had no formal audit, and this code guards every tunnel. A security review comes before any release.
- A Noise message carries at most 65,519 bytes of plaintext, so the tunnel layer cuts the stream into chunks and frames them itself.
- Encryption is not the limit on speed: ChaCha20-Poly1305 measured about 695 MB/s natively on arm64 and 519 MB/s in WebAssembly, against 40 to 100 MB/s per session. AES-GCM in WebAssembly measured 76 MB/s and would be, which is why the cipher is ChaCha.
- "End to end" means from our client library to our agent. A visitor's plain browser on a public address, in the later modes, is not our client, so this promise will not cover that leg.
- The broker's table holds each tunnel's public key and supported protocols. Replacing a tunnel's key is a change the broker must learn of before clients can connect again.
