<h1><img alt="zae-tunnel" src="docs/assets/brand/wordmark.svg#gh-light-mode-only" width="360"><img alt="zae-tunnel" src="docs/assets/brand/wordmark-dark.svg#gh-dark-mode-only" width="360"></h1>

A tunnel that runs in your own AWS account: a client reaches a local port on a device behind NAT, carried over AWS Systems Manager's sessions. The device opens no port to the internet, and nothing but your own account and AWS's session service is on the way. You deploy a broker in your account, register a tunnel on the device, and reach its services from the command line, from a Rust, Node or Python program, or from a page in a browser. A client holds no AWS credentials: the broker signs its people in and grants each session.

Every session is encrypted between the client and the device's agent, so AWS's session service, which carries it, cannot read or alter what a tunnel carries. The one exception is a plain session, which has no tunnel layer and so no encryption: a device takes one only for a service whose [plain access](https://zeroae.github.io/zae-tunnel/command-line/#plain-access) a person at it turned on. The promise does not hold against a compromised broker: the broker vouches for the keys of both ends, so it could place itself in the middle. [Architecture and trust](https://zeroae.github.io/zae-tunnel/architecture/) says who holds what and who sees what, and where the promise ends.

## How the parts fit

![A client on its machine sends its streams, encrypted, through AWS's session service to the agent on the device, which passes them on to a service on the device's loopback. Dashed lines: the client signs in and asks the broker in your AWS account for a session; the broker starts the session with AWS's session service; the agent reports the tunnel's key to the broker.](docs/assets/diagrams/architecture.svg#gh-light-mode-only)![A client on its machine sends its streams, encrypted, through AWS's session service to the agent on the device, which passes them on to a service on the device's loopback. Dashed lines: the client signs in and asks the broker in your AWS account for a session; the broker starts the session with AWS's session service; the agent reports the tunnel's key to the broker.](docs/assets/diagrams/architecture-dark.svg#gh-dark-mode-only)

The solid lines carry a tunnel's traffic, encrypted between the client and the agent, which passes each stream on, in plain, to a service on the device's `127.0.0.1`. The dashed lines carry sign-in and grants: the client signs its person in with the broker and asks it for a session, and the agent checks the broker's grant before it passes a stream on.

## Install

A release publishes every part at one version, each to the registry of its language. The program, which is the command line at both ends, comes from crates.io, with Rust 1.99 or later:

```sh
cargo install zae-tunnel --locked
```

A release also puts the program's binary for each platform it is built for on its GitHub release, for a machine with no Rust: [Use the command line](https://zeroae.github.io/zae-tunnel/command-line/#install) says how to install it from there.

The client for Node and a page comes from the public npm registry, with no token, and the client for Python from PyPI:

```sh
npm install @zeroae/zae-tunnel
pip install zae-tunnel
```

The client for Rust comes from crates.io, at the release's version, `X.Y.Z`, in your `Cargo.toml`:

```toml
zae-tunnel-client = "X.Y.Z"
```

The construct that deploys a broker in your AWS account comes from the public npm registry:

```sh
npm install @zeroae/zae-tunnel-cdk
```

A pre-release is one on every registry, so a plain install never takes it. [Use the command line](https://zeroae.github.io/zae-tunnel/command-line/#install) and [Write a client](https://zeroae.github.io/zae-tunnel/client/#install) say how to install one, and how to build each part from a checkout for a change that no release has yet.

## Where to start

The handbook has a page for each task. Its addresses are the site's, which GitHub Pages serves: one handbook for each release, and `main`'s as `dev`. An address with no version opens the newest stable release's, or `main`'s until the first stable release.

| Your task                                         | Guide                                                                                 |
| ------------------------------------------------- | ------------------------------------------------------------------------------------- |
| Go from nothing to a working tunnel               | [Your first tunnel](https://zeroae.github.io/zae-tunnel/try/)                         |
| Work with tunnels day to day, at either end       | [Use the command line](https://zeroae.github.io/zae-tunnel/command-line/)             |
| Reach a tunnel from code or a page                | [Write a client](https://zeroae.github.io/zae-tunnel/client/)                         |
| Run a deployment                                  | [Self-host and operate](https://zeroae.github.io/zae-tunnel/operate/)                 |
| Decide whether to trust it                        | [Architecture and trust](https://zeroae.github.io/zae-tunnel/architecture/)           |
| Look up a command or an option                    | [Reference: commands](https://zeroae.github.io/zae-tunnel/reference/cli/)             |
| Look up a setting of the construct                | [Reference: construct](https://zeroae.github.io/zae-tunnel/reference/construct/)      |
| Look up a file or an environment variable         | [Reference: configuration](https://zeroae.github.io/zae-tunnel/reference/config/)     |
| Look up an error by its name                      | [Reference: errors](https://zeroae.github.io/zae-tunnel/reference/errors/)            |
| Check that it runs for you, and what is not there | [Reference: tested platforms](https://zeroae.github.io/zae-tunnel/reference/support/) |
| Work on zae-tunnel                                | [Develop and release](https://zeroae.github.io/zae-tunnel/develop/)                   |

## Read the handbook from a checkout

The handbook is the Markdown under [`docs/`](docs/), and GitHub shows each page as it is: start at [`docs/index.md`](docs/index.md). To read it as the site, build it with Python 3, as a pull request does:

```sh
scripts/build-handbook.sh
```

The script installs the pinned MkDocs in `target/handbook/venv` and writes the site to `target/handbook/site`. To read the pages as you edit them, serve them from that environment and open the address it prints:

```sh
target/handbook/venv/bin/python -m mkdocs serve
```

A pull request's run also keeps the built site as its artifact, `zae-tunnel-handbook`. [Develop and release](https://zeroae.github.io/zae-tunnel/develop/#preview-and-edit-the-handbook) says more.

## Licence

zae-tunnel is under the MIT licence, in [`LICENSE`](LICENSE). Copyright (c) 2026 Zero A.E., LLC.
