---

status: accepted
date: 2026-12-02
supersedes: none
---

# A device runs an agent of our own, with a tunnel layer inside AWS's session protocol

zae-tunnel reaches a local port on a device through AWS Systems Manager sessions. A machine normally takes part in those by running AWS's agent, `amazon-ssm-agent`. We do not install it. A device runs an **agent** of our own, and our client and agent speak a **tunnel layer** of our own inside each session. The owner decided this on 2026-12-02, after the tests below.

Three requirements drove it. The AWS account must be able to open only `Port` sessions to a device, never a shell or a command. Nothing on a device may depend on a container, because devices include Windows. And bulk transfers may leave the session for S3, which both ends have to arrange between themselves.

What the tests showed:

- AWS's agent, run as an unprivileged user with a Session document that fixes the port and an IAM policy that names only that document, is confined against a client. It is not confined against a privileged principal in the account: Run Command, a State Manager association, an Automation step, a shell session and an interactive command all ran arbitrary commands as the agent's user, which can read the node's private key. Those requests reach the agent over the same channel as sessions, so no policy on the device's role blocks them. Only the agent can refuse them.
- AWS's service accepted an agent of ours at every step: registration with a hybrid activation, credentials, the heartbeat, the control channel and a `Port` session carried from AWS's own client. It ran as an ordinary process with no root and no container. The service checks signatures and the agent version it is told; it ignores the agent's name.

## Decision

1. **Our agent is the only thing zae-tunnel installs on a device, from the first release.** Installing AWS's agent is not supported.
2. **There is no fallback to AWS's agent.** If AWS shuts our agent out, devices stop until we adapt.
3. **Two layers.** The **session layer** is wire-compatible with AWS's Session Manager protocol, because AWS's service sits between the two ends. The **tunnel layer** is carried inside a session and spoken only by our client and our agent. It is where a handoff to S3 lives, and end-to-end encryption if we add it.
4. **The agent refuses a plain session by default.** A **plain session** has no tunnel layer; it is what AWS's own client opens. The device's owner can turn plain access on for a port.
5. **The agent is the enforcement point.** It serves only `Port` sessions to ports the device's owner allowed, whatever the AWS account asks for. A Session document with the port fixed and an IAM policy naming it are a second layer of protection.
6. **The agent reports an agent version in AWS's numbering, under its own name.** The service refuses port forwarding to a version it considers too old.

## Considered options

- **AWS's agent as an ordinary install on each operating system.** Rejected: it cannot refuse what a privileged principal sends, it needs a root step to install, and it cannot take part in the tunnel layer.
- **AWS's agent in a container, rootless or not.** Rejected: devices include Windows, and the owner ruled out any container on a device.
- **Our agent, with AWS's agent as the fallback if AWS refuses ours.** Rejected: AWS's agent could not do the S3 handoff, and it fails the first requirement, so it was never an equivalent.
- **Our agent accepting AWS's own client by default.** Rejected: a plain session skips everything the tunnel layer adds, so accepting it silently would be a way around encryption or any client check added there.

## Consequences

- The agent and the client speak private AWS APIs that carry no compatibility promise. A workflow watches AWS's releases, compares what crosses the wire and tests our session layer against AWS's client and agent, and opens a pull request when something drifts. It cannot see a change on AWS's side that ships with no client or agent release; a weekly run against the real service bounds that.
- The session layer has to work without the tunnel layer, because those tests pair it with AWS's client and AWS's agent. That is the use of the plain-access switch.
- Reaching a device with only the AWS CLI works only where the device's owner allowed plain access.
- Everything AWS's agent does for a session becomes ours to build on every operating system: registration and its key, credential refresh, the heartbeat, reconnecting without losing a session's state, resending and flow control.
- When the agent refuses a request, the protocol gives the caller little: AWS's client exits with no reason, and a refused command stays pending. What a caller sees is ours to design.
- With AWS's client or AWS's agent as the sender, a session carries about 0.7 to 0.8 MB/s. With our own code at both ends it carried at least 40 MB/s in tests. We do not design around the higher figure: pushing AWS's session service hard may get it locked down.
