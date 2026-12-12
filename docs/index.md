<h1 id="zae-tunnel"><img src="assets/brand/wordmark.svg#gh-light-mode-only" alt="zae-tunnel" class="wordmark"><img src="assets/brand/wordmark-dark.svg#gh-dark-mode-only" alt="zae-tunnel" class="wordmark"></h1>

A tunnel that runs in your own AWS account: a client reaches a local port on a device behind NAT, carried over AWS Systems Manager's sessions. The device opens no port to the internet, and nothing but your own account and AWS's session service is on the way. You deploy a broker in your account, register a tunnel on the device, and reach its services from the command line, from a Rust, Node or Python program, or from a page in a browser. A client holds no AWS credentials: the broker signs its people in and grants each session.

Every session is encrypted between the client and the device's agent, so AWS's session service, which carries it, cannot read or alter what a tunnel carries. The one exception is a plain session, which has no tunnel layer and so no encryption: a device takes one only for a service whose [plain access](command-line.md#plain-access) a person at it turned on. In a session with a hybrid key exchange, what the tunnel carries also stays unreadable to someone who records the session and later breaks X25519. That has limits: a session without one has X25519 alone against a recorder, a recorder who later breaks X25519 still reads a hybrid session's first message, who is let in rests on today's algorithms, and the promise does not hold against a compromised broker. [Architecture and trust](architecture.md#what-the-hybrid-key-exchange-does-not-protect) says each, and [ADR 0011](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0011-what-a-session-carries-holds-against-a-recorder-by-a-second-encryption-protocol-that-follows-noise-s-own-extension.md) has the decision and why.

## How the parts fit

![A client on its machine sends its streams, encrypted, through AWS's session service to the agent on the device, which passes them on to a service on the device's loopback. Dashed lines: the client signs in and asks the broker in your AWS account for a session; the broker starts the session with AWS's session service; the agent reports the tunnel's key to the broker.](assets/diagrams/architecture.svg#gh-light-mode-only)![A client on its machine sends its streams, encrypted, through AWS's session service to the agent on the device, which passes them on to a service on the device's loopback. Dashed lines: the client signs in and asks the broker in your AWS account for a session; the broker starts the session with AWS's session service; the agent reports the tunnel's key to the broker.](assets/diagrams/architecture-dark.svg#gh-dark-mode-only)

The solid lines carry a tunnel's traffic. A client, which is the command line, a program or a page in a browser, sends its streams to AWS's session service, which carries them to the device's agent; the streams are encrypted between the client and the agent, and the agent passes each on, in plain, to a service that listens on the device's `127.0.0.1`. The device opens no port: its agent reaches out to the session service.

The dashed lines carry sign-in and grants. The client signs a person in at the broker's issuer, which each deployment chooses ([Choose who signs in](sign-in.md)), and asks the broker's HTTP API for a session. The broker's Lambda starts the session with AWS's session service, and answers with the tunnel's key and a grant for the session, which the agent checks before it passes a stream on. The agent reports the tunnel's key to the broker once the device is online.

## Where to start

| Your task                                         | Guide                                               |
| ------------------------------------------------- | --------------------------------------------------- |
| Go from nothing to a working tunnel               | [Your first tunnel](try.md)                         |
| Work with tunnels day to day, at either end       | [Use the command line](command-line.md)             |
| Reach a tunnel from code or a page                | [Write a client](client.md)                         |
| Run a deployment                                  | [Self-host and operate](operate.md)                 |
| Decide who may sign in, and what that promises    | [Choose who signs in](sign-in.md)                   |
| Set up a deployment that admits by GitHub team    | [Admit by GitHub team](sign-in/github.md)           |
| Decide whether to trust it                        | [Architecture and trust](architecture.md)           |
| Look up a command or an option                    | [Reference: commands](reference/cli.md)             |
| Look up a setting of the construct                | [Reference: construct](reference/construct.md)      |
| Look up a file or an environment variable         | [Reference: configuration](reference/config.md)     |
| Look up an error by its name                      | [Reference: errors](reference/errors.md)            |
| Check that it runs for you, and what is not there | [Reference: tested platforms](reference/support.md) |
| Work on zae-tunnel                                | [Develop and release](develop.md)                   |
