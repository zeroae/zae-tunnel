<h1><img alt="zae-tunnel" src="docs/assets/brand/wordmark.svg#gh-light-mode-only" width="360"><img alt="zae-tunnel" src="docs/assets/brand/wordmark-dark.svg#gh-dark-mode-only" width="360"></h1>

Reach a service on a device behind NAT without opening an inbound port. For example, you can run a web server on a lab machine and open it from your laptop. The device connects out to AWS Systems Manager. You run the broker in your own AWS account.

**Already have a broker address?** [Install the CLI](https://zeroae.github.io/zae-tunnel/command-line/#install), replace `tunnel.example.com` with your broker’s hostname and sign in on a machine with a browser.

```sh
zae-tunnel auth login tunnel.example.com
zae-tunnel list tunnel.example.com
```

**Setting up a broker?** [Your first tunnel](https://zeroae.github.io/zae-tunnel/try/) uses the default Amazon Cognito user pool. With 0.2.0 you can also create a deployment to [grant access by GitHub team](docs/sign-in/github.md) or [use a compatible issuer you already run](docs/sign-in/existing.md). Choose once at setup. Existing Cognito deployments keep their pool when you upgrade.

## How the parts fit

![A client on its machine sends its streams, encrypted, through AWS's session service to the agent on the device, which passes them on to a service on the device's loopback. Dashed lines: the client signs in and asks the broker in your AWS account for a session; the broker starts the session with AWS's session service; the agent reports the tunnel's key to the broker.](docs/assets/diagrams/architecture.svg#gh-light-mode-only)![A client on its machine sends its streams, encrypted, through AWS's session service to the agent on the device, which passes them on to a service on the device's loopback. Dashed lines: the client signs in and asks the broker in your AWS account for a session; the broker starts the session with AWS's session service; the agent reports the tunnel's key to the broker.](docs/assets/diagrams/architecture-dark.svg#gh-dark-mode-only)

**Dashed lines show who grants access.** You sign in through the [issuer your deployment trusts](docs/sign-in.md). The broker checks your access token and issues a short-lived grant for a specific service. The agent on the device checks the grant. You don’t need AWS credentials on your laptop.

**Solid lines show where data travels.** AWS Session Manager carries encrypted traffic between the client and the agent. The agent forwards it to the service. The broker vouches for both ends, so a compromised broker could intercept traffic. If someone at the device enables [plain access](https://zeroae.github.io/zae-tunnel/command-line/#plain-access) for a service, a plain session bypasses tunnel encryption. See [Architecture and trust](https://zeroae.github.io/zae-tunnel/architecture/#what-the-hybrid-key-exchange-does-not-protect) for the limits of the hybrid key exchange.

## Install

Install the same CLI on your computer and on the device. With Rust 1.99 or later, run the following command.

```sh
cargo install zae-tunnel --locked
```

If you don’t have Rust, [download a prebuilt binary](https://zeroae.github.io/zae-tunnel/command-line/#install) for your platform.

Install the JavaScript client for Node or the browser from npm, or install the Python client from PyPI.

```sh
npm install @zeroae/zae-tunnel
pip install zae-tunnel
```

For Rust, add the client to the dependencies in `Cargo.toml`. Replace `X.Y.Z` with the release version.

```toml
zae-tunnel-client = "X.Y.Z"
```

The construct that deploys a broker in your AWS account comes from the public npm registry:

```sh
npm install @zeroae/zae-tunnel-cdk
```

A pre-release is one on every registry, so a plain install never takes it. [Use the command line](https://zeroae.github.io/zae-tunnel/command-line/#install) and [Write a client](https://zeroae.github.io/zae-tunnel/client/#install) say how to install one, and how to build each part from a checkout for a change that no release has yet.

## Where to start

The published handbook defaults to the latest stable release. For features on `main`, use the [handbook in this repository](docs/index.md).

| I want to…                                                              | Start here                                                                  |
| ----------------------------------------------------------------------- | --------------------------------------------------------------------------- |
| Try a complete setup and clean up afterwards                            | [Your first tunnel](https://zeroae.github.io/zae-tunnel/try/)               |
| Register a device or connect to a service                               | [Use the command line](https://zeroae.github.io/zae-tunnel/command-line/)   |
| Connect from Rust, Node, Python or a browser                            | [Write a client](https://zeroae.github.io/zae-tunnel/client/)               |
| Estimate costs, deploy a broker or update a stack                       | [Self-host and operate](https://zeroae.github.io/zae-tunnel/operate/)       |
| Compare sign-in options and understand what happens when someone leaves | [Choose who signs in](docs/sign-in.md)                                      |
| Give a GitHub team access                                               | [Set up GitHub team access](docs/sign-in/github.md)                         |
| Check whether our identity service will work                            | [Use an existing issuer](docs/sign-in/existing.md)                          |
| Understand what AWS and the broker can see                              | [Architecture and trust](https://zeroae.github.io/zae-tunnel/architecture/) |
| Look up a command or flag                                               | [Commands](https://zeroae.github.io/zae-tunnel/reference/cli/)              |
| Configure a broker or issuer                                            | [CDK constructs](https://zeroae.github.io/zae-tunnel/reference/construct/)  |
| Find a file or environment variable                                     | [Configuration](https://zeroae.github.io/zae-tunnel/reference/config/)      |
| Troubleshoot an error                                                   | [Errors](https://zeroae.github.io/zae-tunnel/reference/errors/)             |
| Check platform support and known limitations                            | [Tested platforms](https://zeroae.github.io/zae-tunnel/reference/support/)  |
| Build, test or publish a release                                        | [Develop and release](https://zeroae.github.io/zae-tunnel/develop/)         |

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
