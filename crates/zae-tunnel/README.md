# zae-tunnel

The one program of [zae-tunnel](https://zeroae.github.io/zae-tunnel/), a tunnel that runs in your own AWS account: a client reaches a local port on a device behind NAT, carried over AWS Systems Manager's sessions. On a device the program is the agent, which keeps the device's tunnels; anywhere else it is the command-line client, which reaches their services. It holds no AWS credentials: a broker that you deploy in your account signs its people in and grants each session.

## Install

With the Rust toolchain 1.99 or later:

```sh
cargo install zae-tunnel --locked
```

`--locked` builds it with the versions of its dependencies that the release was tested with.

A release also puts the program's binary, one for each platform it is built for, on its GitHub release, for a machine with no Rust: [Use the command line](https://zeroae.github.io/zae-tunnel/command-line/#install) says how to install it from there.

## An example

Sign in to your deployment's broker, then `connect` opens a port of this machine for each service of a tunnel, all in one session, until it is stopped:

```console
$ zae-tunnel auth login tunnel.example.com
$ zae-tunnel connect desk web ssh:2222
127.0.0.1:40123  web
127.0.0.1:2222  ssh
```

Point a program at a port: `ssh -p 2222 127.0.0.1`, or `http://127.0.0.1:40123/` in a browser.

## Read on

- [Your first tunnel](https://zeroae.github.io/zae-tunnel/try/): a deployment and a tunnel to reach, from nothing.
- [Use the command line](https://zeroae.github.io/zae-tunnel/command-line/): tunnels day to day, at either end, and the agent of a machine.
- [Reference: commands](https://zeroae.github.io/zae-tunnel/reference/cli/): each command and its options.
- [Architecture and trust](https://zeroae.github.io/zae-tunnel/architecture/): who holds what and who sees what, and where the promise of the encryption ends.

## Licence

MIT, in the crate's `LICENSE`. Copyright (c) 2026 Zero A.E., LLC.
