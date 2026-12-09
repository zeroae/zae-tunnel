# zae-tunnel-pairing

Our session layer as a client in a plain session, for the pairings with AWS's own agent: a test program, which zae-tunnel runs against AWS every week and never ships.

This crate is a part of [zae-tunnel](https://zeroae.github.io/zae-tunnel/), a tunnel that runs in your own AWS account: a client reaches a local port on a device behind NAT, carried over AWS Systems Manager's sessions. It makes no promise about its own interface, which may change in any release. What zae-tunnel offers a program is the client, `zae-tunnel-client`, and a person the program, `zae-tunnel`; each asks for this crate at exactly its own version, so a release's crates are only ever built together.

Nobody needs this crate from crates.io. It is published so that its name there is zae-tunnel's own, with the code of each release. It is a test program, of no use outside zae-tunnel's own checks: [Reference: tested platforms](https://zeroae.github.io/zae-tunnel/reference/support/) says what the pairings have run.

## Read on

- [The handbook](https://zeroae.github.io/zae-tunnel/): a page for each task, from your first tunnel to running a deployment.
- [Architecture and trust](https://zeroae.github.io/zae-tunnel/architecture/): the parts, who holds what and who sees what.

## Licence

MIT, in the crate's `LICENSE`. Copyright (c) 2026 Zero A.E., LLC.
