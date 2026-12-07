# zae-tunnel

A tunnel that runs in your own AWS account: a client reaches a local port on a device behind NAT, carried over AWS Systems Manager's sessions. The device opens no port to the internet, and nothing but your own account and AWS's session service is on the way. You deploy a broker in your account, register a tunnel on the device, and reach its services from the command line, from a Rust, Node or Python program, or from a page in a browser. A client holds no AWS credentials: the broker signs its people in and grants each session.

Every session is encrypted between the client and the device's agent, so AWS's session service, which carries it, cannot read or alter what a tunnel carries. The promise does not hold against a compromised broker: the broker vouches for the keys of both ends, so it could place itself in the middle. [ADR 0003](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0003-sessions-are-encrypted-end-to-end-between-client-and-agent-with-keys-the-broker-vouches-for.md) has the decision and why.

## Where to start

| Your task                          | Guide                                          |
| ---------------------------------- | ---------------------------------------------- |
| Look up a command or an option     | [Reference: commands](reference/cli.md)        |
| Look up a setting of the construct | [Reference: construct](reference/construct.md) |
| Look up an error by its name       | [Reference: errors](reference/errors.md)       |
| Work on zae-tunnel                 | [Develop and release](develop.md)              |
