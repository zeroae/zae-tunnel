# What a session carries holds against a recorder, by a second encryption protocol that follows Noise's own extension

Status: Accepted

Date: 2026-12-10

Amended: 2026-12-11, consequences (sizes and time, and how the agent tells a client's protocol), by the review of #320 and the close-out audit of E3

Supersedes: [ADR 0003](https://github.com/zeroae/zae-tunnel/blob/16c0a714a7ef2da6c9bdee010f0838cb8d125fb88f01a28d1cb9d112f54ee683/docs/adr/0003-sessions-are-encrypted-end-to-end-between-client-and-agent-with-keys-the-broker-vouches-for.md), whole. That link is its last text: the file left the tree on 2026-12-14.

ADR 0003 encrypts every session between our client and our agent, so that AWS's session service, which carries it, cannot read it. Its one encryption protocol, `Noise_IK_25519_ChaChaPoly_SHA256`, rests on X25519 alone. Someone who keeps a session today and can break X25519 later reads all of it, and AWS's session service is where every session can be kept. TLS does nothing about that, because AWS is inside it. In December 2026 NIST told organisations to bring their post-quantum migrations forward, and Anthropic and OpenAI reported weaknesses, in algorithms they did not name, in the mathematics of some of today's cryptography. The owner decided on 2026-12-09 and 2026-12-10 that what a session carries is to hold against such a recorder, and how. This ADR restates ADR 0003 with that change, and takes its place. What was read and measured is in `docs/research/2026-12-09-post-quantum-key-exchange.md`.

## Decision

1. **Always on.** Every session that uses the tunnel layer is encrypted between the client and the agent. There is no switch to turn it off. A plain session is the only unencrypted path, and the agent refuses one unless the tunnel's owner allowed it (ADR-0001-001).
2. **The promise.** AWS's session service cannot read or alter what a tunnel carries, and a stolen session address and token are useless. In a session whose encryption protocol has a hybrid key exchange, what the tunnel carries also stays unreadable to someone who records the session and later breaks X25519, for as long as ML-KEM holds.
3. **Its limits.** We say each wherever we state the promise.
   - The promise does not hold against a compromised broker: the broker vouches for both ends' keys, so it could place itself in the middle.
   - A session with `Noise_IK_25519_ChaChaPoly_SHA256` has no more than X25519 against a recorder.
   - In a session with a hybrid key exchange, a recorder who later breaks X25519 still reads the client's first message: the client's key and the grant, which says who reached which service of which tunnel, and not what was sent.
   - Who is let in rests on today's algorithms alone: the keys of the two ends are X25519, and the grant's signature is ES256. Someone who could break those today, and not years later, is not who this decision is about.
4. **Each tunnel has its own encryption key pair,** an X25519 one, made at registration. The broker records the public half and gives it to a client with the grant.
5. **The grant is bound to the client's key.** A client makes a fresh X25519 key for each session and sends the public half to the broker. The grant is a signed token in a published format that names that key, using the `cnf` claim of RFC 7800. The agent accepts only the client that holds the key.
6. **There are two encryption protocols, both Noise, through the `snow` library.**
   - `Noise_IK_25519_ChaChaPoly_SHA256`, as before.
   - `Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256`: the same handshake with Noise's own extension for hybrid forward secrecy, which adds an ML-KEM-768 exchange between keys made for the session. The session's keys hold while either X25519 or ML-KEM does.

   Both send the client's key and the grant in the first message, so neither adds a round trip. Neither changes a tunnel's key, a client's key, the grant or anything the broker keeps.

7. **`snow` is taken as published, at exactly 0.10.3, with its feature `hfs`.** ML-KEM-768 comes from RustCrypto's `ml-kem`, in a resolver of the core's own, and draws its randomness from the core as everything else does. `snow` is not copied and not changed. Should the pin stop being tenable, `snow`'s source goes into a crate of this workspace then.
8. **The grant names the encryption protocol.** The broker takes the first protocol in the agent's order that the client also offers, and both ends refuse a grant for a protocol they do not speak. Nothing is negotiated outside the grant. This is how the second protocol is added, and how a third would be.
9. **A device can require the hybrid key exchange, for each tunnel.** The tunnel's agent then neither reports nor accepts the other protocol. The broker enforces nothing: it matches lists, so a compromised broker cannot lower what a device requires. A client has no setting of its own, and says which encryption protocol a session uses.
10. **The second protocol comes in two steps.** At first an agent lists it second, so a session uses it only where the tunnel requires it. An agent lists it first only after a written review of our own, as the first release had one, which includes the published test vectors for this handshake reproduced byte for byte, and a test of what each reader of a recorded session can open. No outside audit is a condition.
11. **The first protocol stays.** No date is set for its removal, and a new tunnel does not require the hybrid key exchange unless its device is told to. Both are looked at again at that review.
12. **What leaves a session for S3 stays inside the promise.** The sender encrypts the object with a key shared over the encrypted channel, so S3 holds only ciphertext, and that key is as safe from a recorder as the session's.

## Considered options

ADR 0003's own options stand as it gives them: leaving encryption to the app, encryption as an option, AWS's KMS encryption for sessions, HPKE or the SSH transport, a negotiation outside the grant, and trust that does not rest on the broker, which is still left for later. Those below are of this decision.

- **A handshake with a static ML-KEM key,** as the `clatter` library defines its hybrid `IK`, by extending `snow`. Built and measured (#298): it works, natively and in the browser, in 494 lines added to `snow`, and it hides the grant from a recorder and proves the agent to the client by more than X25519. Rejected: it is `clatter`'s design and not Noise's; every tunnel's key gains a second half, in the agent's report, the broker's record, the session's answer and the grant; a broker of 0.1.0 would grant the protocol and have no key to hand over; and `snow` would be a copy of ours to keep. What it adds is worth less than that. A recorder learns from a grant who reached what, and not what was sent. Proving the agent by ML-KEM matters only against someone who breaks X25519 today, who could forge a grant as well.
- **A copy of `snow` with ML-KEM-768 added to its list of KEMs.** Not needed: `snow` takes the protocol's full name and a KEM from the resolver, and four lines of parsing are all a copy would add. The handshake's bytes are the same either way (#306).
- **A pre-shared key,** which Noise has and `snow`'s maintainer points to for now. Rejected: the key would have to reach both ends by a post-quantum exchange of our own design, which is the thing we lack.
- **TLS 1.3 with raw public keys and X25519MLKEM768.** Not measured again. ADR 0003 set it aside for the browser build's size and for want of a provider fit for production there.
- **ML-KEM alone, without X25519.** Rejected: ML-KEM and its implementations are young, and a hybrid key exchange is no weaker than today's while X25519 holds.
- **Waiting for `snow` to settle its post-quantum support.** Rejected: there is no date, and sessions can be recorded in the meantime.
- **Requiring the hybrid key exchange at the broker, or for a whole deployment.** Rejected: a requirement the broker enforced would fail under the compromised broker that the promise already excludes.

## Consequences

- **`snow` may drop what this rests on.** Its maintainer opened a draft on 2026-12-09 that removes `hfs` to make way for another design ([mcginty/snow#226](https://github.com/mcginty/snow/pull/226)), while others ask for ML-KEM-768 in it under the name used here ([mcginty/snow#210](https://github.com/mcginty/snow/pull/210)). Hence the exact pin of decision 7. Whatever `snow` ships next would be a third encryption protocol, beside these two.
- **The extension is a draft:** revision 1 of 2018, which its authors mark unofficial and unstable, and which names no KEM. The name `MLKEM768` is the one other implementations use, libp2p's among them, whose test vectors the prototype reproduced byte for byte.
- **What has been reviewed, and what has not.** `snow` had a security review by Trail of Bits in March 2024, of the commit `009411d`, which does not say whether `hfs` was in its scope. ADR 0003 said `snow` had had no formal audit; that was wrong. `ml-kem` says of itself that it has never been audited. The review of decision 10 is ours and replaces neither.
- **Sizes and time.** A handshake's first message grows by 1,200 bytes and its second by 1,104. A small client for WebAssembly grew from 117,757 to 154,835 bytes (42,362 to 55,148 gzipped). The core's browser build grew from 1,289,241 to 1,353,235 bytes (376,965 to 396,996 with `gzip -9`), 5.0 %, more than the small client because it holds `ml-kem` with `alloc` and the agent's role. A handshake between two ends that list the second protocol first takes 586 µs against 544 µs for the first, natively, and 1,381 µs against 1,244 µs in a browser: about 8 % and 11 % more, well under a millisecond, against the round trips through AWS's session service that open a session. These are the review's of decision 10 (`docs/research/2026-12-10-security-review-of-the-hybrid-key-exchange.md`, "Size" and "Time"), each at a named commit.

  Amended on 2026-12-11. Before, this said that the core's own growth was not yet measured; the review measured it, and the time of a handshake, before an agent listed the second protocol first.

- **The core changes; the broker does not.** The core draws randomness more than once for a handshake, sizes a handshake message's buffer by the protocol, and ~~learns the protocol before it builds the agent's side~~ reads a client's first message with each protocol its tunnel accepts, the one it prefers first, and goes on with the one that opens it (spec #310, decision 6). A broker of 0.1.0 keeps a protocol's name it does not know and matches it, so any mix of old and new broker, agent and client opens a session, with the first protocol unless both ends have the second. Where a tunnel requires the hybrid key exchange and a client is too old, the broker refuses the session, as it does today where the two lists share no protocol.
- **A Noise message still carries at most 65,519 bytes of plaintext,** so the tunnel layer cuts the stream into chunks and frames them itself, and encryption is still not the limit on speed: ADR 0003's measurements of ChaCha20-Poly1305 stand.
- **"End to end" still means from our client library to our agent.** A visitor's plain browser on a public address, in the later modes, is not our client.
- **The broker's table holds each tunnel's public key and supported protocols,** as before. Replacing a tunnel's key is a change the broker must learn of before clients can connect again.
- **The handbook says it when it ships.** The architecture page states the limits of decision 3 in the release that has the second protocol, and what it says of `snow`'s audit is corrected then.
- **Left for later, each with an issue:** TLS on the connections to the broker and to AWS (#299), and the grant's signature (#300).
