<h1 id="zae-tunnel"><img src="assets/brand/wordmark.svg#gh-light-mode-only" alt="zae-tunnel" class="wordmark"><img src="assets/brand/wordmark-dark.svg#gh-dark-mode-only" alt="zae-tunnel" class="wordmark"></h1>

Reach a service on a device behind NAT without opening an inbound port. For example, you can run a web server on a lab machine and open it from your laptop. The device connects out to AWS Systems Manager. You run the broker in your own AWS account.

**Already have a broker address?** [Install the CLI](command-line.md#install), replace `tunnel.example.com` with your broker’s hostname and sign in on a machine with a browser.

```sh
zae-tunnel auth login tunnel.example.com
zae-tunnel list tunnel.example.com
```

**Setting up a broker?** [Your first tunnel](try.md) uses the default Amazon Cognito user pool. For a new deployment you can instead [grant access by GitHub team](sign-in/github.md) or [use a compatible issuer you already run](sign-in/existing.md). Choose once at setup. Existing Cognito deployments keep their pool when you upgrade.

## Where to start

| I want to…                                                              | Start here                                     |
| ----------------------------------------------------------------------- | ---------------------------------------------- |
| Try a complete setup and clean up afterwards                            | [Your first tunnel](try.md)                    |
| Register a device or connect to a service                               | [Use the command line](command-line.md)        |
| Connect from Rust, Node, Python or a browser                            | [Write a client](client.md)                    |
| Estimate costs, deploy a broker or update a stack                       | [Self-host and operate](operate.md)            |
| Compare sign-in options and understand what happens when someone leaves | [Choose who signs in](sign-in.md)              |
| Give a GitHub team access                                               | [Set up GitHub team access](sign-in/github.md) |
| Check whether our identity service will work                            | [Use an existing issuer](sign-in/existing.md)  |
| Understand what AWS and the broker can see                              | [Architecture and trust](architecture.md)      |
| Look up a command or flag                                               | [Commands](reference/cli.md)                   |
| Configure a broker or issuer                                            | [CDK constructs](reference/construct.md)       |
| Find a file or environment variable                                     | [Configuration](reference/config.md)           |
| Troubleshoot an error                                                   | [Errors](reference/errors.md)                  |
| Check platform support and known limitations                            | [Tested platforms](reference/support.md)       |
| Build, test or publish a release                                        | [Develop and release](develop.md)              |

## How the parts fit

![A client on its machine sends its streams, encrypted, through AWS's session service to the agent on the device, which passes them on to a service on the device's loopback. Dashed lines: the client signs in and asks the broker in your AWS account for a session; the broker starts the session with AWS's session service; the agent reports the tunnel's key to the broker.](assets/diagrams/architecture.svg#gh-light-mode-only)![A client on its machine sends its streams, encrypted, through AWS's session service to the agent on the device, which passes them on to a service on the device's loopback. Dashed lines: the client signs in and asks the broker in your AWS account for a session; the broker starts the session with AWS's session service; the agent reports the tunnel's key to the broker.](assets/diagrams/architecture-dark.svg#gh-dark-mode-only)

**Dashed lines show who grants access.** You sign in through the [issuer your deployment trusts](sign-in.md). The broker checks your access token and issues a short-lived grant for a specific service. The agent on the device checks the grant. You don’t need AWS credentials on your laptop.

**Solid lines show where data travels.** AWS Session Manager carries encrypted traffic between the client and the agent. The agent forwards it to the service. The broker vouches for both ends, so a compromised broker could intercept traffic. If someone at the device enables [plain access](command-line.md#plain-access) for a service, a plain session bypasses tunnel encryption. See [Architecture and trust](architecture.md#what-the-hybrid-key-exchange-does-not-protect) for the limits of the hybrid key exchange.
