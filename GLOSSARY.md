# zae-tunnel

A tunnel that runs in your own AWS account: a client reaches a local port on a box behind NAT, carried over AWS Systems Manager sessions. These are the words the project uses for its own parts.

## Language

### On the box

**Box**:
The machine whose local port a client reaches through zae-tunnel.
_Avoid_: host, node, target, server

**Agent**:
zae-tunnel's own program on a box, which serves sessions to the ports the box's owner allowed.
_Avoid_: daemon, connector, SSM agent

**AWS's agent**:
`amazon-ssm-agent`, the program AWS ships for its managed nodes. zae-tunnel does not install it.
_Avoid_: the agent, SSM agent

### Layers

**Session layer**:
The part of zae-tunnel that speaks AWS's Session Manager protocol, as AWS's own client and agent do.
_Avoid_: SSM layer, transport

**Tunnel layer**:
zae-tunnel's own protocol, carried inside a session and spoken only by its client and its agent.
_Avoid_: inner protocol, zae layer

**Plain session**:
A session that carries an app's bytes with no tunnel layer, as AWS's own client opens one.
_Avoid_: raw session, compatible mode
