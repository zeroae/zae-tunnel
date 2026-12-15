# The edge is one program of our own

Status: Proposed

The first conversation proposed Caddy with a session client beside it. A prototype carried the test app and T3 Code both ways, through Caddy before a listener and through a small Rust program ([Do the test app and T3 Code work, unmodified, through a reverse proxy that is a client of the tunnel?](https://github.com/zeroae/zae-tunnel/issues/459)). Since then the **edge** was given work that no proxy has ready: the **sign-in host**, sign-ins that only a visitor's cookie unlocks, the refusal of calls from other hosts' pages, and an end to a removed person's open WebSocket ([ADR-0005-004](0005-004-visitor-signs-in-once-at-one-host.md)). The owner decided on 2026-12-15 ([Is the edge's proxy a program of our own, or one that exists beside our client?](https://github.com/zeroae/zae-tunnel/issues/470)).

## Decision

1. **One program of ours, in one process,** takes a visitor's request, checks it, and opens a stream to the device as a **client**. The sign-in host is part of it. No check is made in one program and relied on in another.
2. **A crate of its own,** `zae-tunnel-edge`, built for arm64 Linux and carried by the CDK package, as the broker's and the issuer's programs are. The `zae-tunnel` command that runs on devices holds none of it.
3. **The edge knows no list of names.** It gives the **broker** the host that a visitor asked for, and the broker says which tunnel and **service** it is and to whom it is published, or refuses.
4. **It parses no HTTP with code of ours.** A library does that. Whether it is `hyper` or Cloudflare's Pingora is open until [a prototype of both](https://github.com/zeroae/zae-tunnel/issues/473) is judged.
5. **It is a security control:** its code goes into the table of `scripts/ci/security-paths.sh`, so a change to it goes to council.
6. **Its tests send hostile requests:** malformed and ambiguous ones, one hidden in another, forged headers and cookies. They hold that none reaches a device that should not. No review by somebody outside the project is asked for before the first release, and the handbook says that there was none.

## Considered options

- **Caddy before our program.** Rejected: our program is needed behind it for the sign-in, the checks and the tunnel. So there would be two programs to keep up to date, about 40 MB at rest in place of 5, and a port between them that any program on the machine can use past the checks. CloudFront already gives browsers HTTP/2 and TLS.
- **A command of `zae-tunnel`.** Rejected: every device would carry a web server and a sign-in server, and a flaw in the edge would call for an update of every device.
- **An outside review before the first release.** Not asked for. It can come before the edge is called stable.

## Consequences

- We answer for the part that faces the internet: its limits, its timeouts and its logs are ours.
- One more crate goes to crates.io with each release, and its name has to be reserved there first, as the issuer's had.
- CloudFront stands in front and refuses some malformed requests, but the tests do not count on it.
