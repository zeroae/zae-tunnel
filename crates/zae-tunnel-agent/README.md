# zae-tunnel-agent

The agent: what runs a device's tunnels, registers them with a broker and passes each stream on to a service on the device's loopback.

This crate is a part of [zae-tunnel](https://zeroae.github.io/zae-tunnel/), a tunnel that runs in your own AWS account: a client reaches a local port on a device behind NAT, carried over AWS Systems Manager's sessions. It makes no promise about its own interface, which may change in any release. What zae-tunnel offers a program is the client, `zae-tunnel-client`, and a person the program, `zae-tunnel`; the program asks for this crate at exactly its own version, so a release's crates are only ever built together.

Cargo takes it from crates.io for the program, which is the agent on a device. To run an agent, install the program: `cargo install zae-tunnel --locked`, then [The agent of a machine](https://zeroae.github.io/zae-tunnel/command-line/#the-agent-of-a-machine).

## Read on

- [The handbook](https://zeroae.github.io/zae-tunnel/): a page for each task, from your first tunnel to running a deployment.
- [Architecture and trust](https://zeroae.github.io/zae-tunnel/architecture/): the parts, who holds what and who sees what.

## Licence

MIT, in the crate's `LICENSE`. Copyright (c) 2026 Zero A.E., LLC.
