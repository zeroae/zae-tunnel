# The edge is one program of our own

Status: Proposed

The first conversation proposed Caddy with a session client beside it. A prototype carried the test app and T3 Code both ways, through Caddy before a listener and through a small Rust program ([Do the test app and T3 Code work, unmodified, through a reverse proxy that is a client of the tunnel?](https://github.com/zeroae/zae-tunnel/issues/459)). Since then the **edge** was given work that no proxy has ready: the **sign-in host**, sign-ins that only a visitor's cookie unlocks, the refusal of calls from other hosts' pages, and an end to a removed person's open WebSocket ([ADR-0005-004](0005-004-visitor-signs-in-once-at-one-host.md)). The owner decided on 2026-12-15 ([Is the edge's proxy a program of our own, or one that exists beside our client?](https://github.com/zeroae/zae-tunnel/issues/470)).

## Decision

1. **One program of ours, in one process,** takes a visitor's request, checks it, and opens a stream to the device as a **client**. The sign-in host is part of it. No check is made in one program and relied on in another.
2. **A crate of its own,** `zae-tunnel-edge`, built for arm64 Linux and carried by the CDK package, as the broker's and the issuer's programs are. The `zae-tunnel` command that runs on devices holds none of it.
3. **The edge knows no list of names.** It gives the **broker** the host that a visitor asked for, and the broker says which tunnel and **service** it is and to whom it is published, or refuses.
4. **It parses no HTTP with code of ours.** `hyper` does that, on both sides, as it does in our client already. The timeouts and the limits toward the app are ours to write, and one for the app's answer must not cut an upload that is slow and honest.
5. **It is a security control:** its code goes into the table of `scripts/ci/security-paths.sh`, so a change to it goes to council.
6. **Its tests send hostile requests:** malformed and ambiguous ones, one hidden in another, forged headers and cookies. They hold that none reaches a device that should not. No review by somebody outside the project is asked for before the first release, and the handbook says that there was none.

## Considered options

- **Caddy before our program.** Rejected: our program is needed behind it for the sign-in, the checks and the tunnel. So there would be two programs to keep up to date, about 40 MB at rest in place of 5, and a port between them that any program on the machine can use past the checks. CloudFront already gives browsers HTTP/2 and TLS.
- **Pingora, Cloudflare's toolkit for proxies.** Not taken, after the same small edge was built on both ([Does the edge's proxy stand on hyper or on Pingora?](https://github.com/zeroae/zae-tunnel/issues/473), [its figures](https://github.com/zeroae/zae-tunnel/blob/3ef3320/prototypes/473-hyper-or-pingora/README.md)). Both carried the unmodified apps. Of 106 raw requests `hyper` failed none. Pingora failed four until guards of ours stopped them: it passed on a `Content-Length` that the app read otherwise, and three heads or targets past our limit, since its own is fixed at 1 MB. It took 181 lines of ours where `hyper` took 96, and 96 more packages where `hyper` took none. It used less processor time, and its waits toward the app came ready.
- **A command of `zae-tunnel`.** Rejected: every device would carry a web server and a sign-in server, and a flaw in the edge would call for an update of every device.
- **An outside review before the first release.** Not asked for. It can come before the edge is called stable.

## Consequences

- We answer for the part that faces the internet: its limits, its timeouts and its logs are ours.
- To end a visit, the edge fails the visit's stream to the device. In the prototype that closed an open WebSocket within milliseconds and left other visitors' alone.
- The edge passes an upload on as it comes, so an app may see the beginning of a request whose framing turns out bad, and then a closed stream. It sees no whole request, and none hidden in it.
- One more crate goes to crates.io with each release, and its name has to be reserved there first, as the issuer's had.
- CloudFront stands in front and refuses some malformed requests, but the tests do not count on it.
