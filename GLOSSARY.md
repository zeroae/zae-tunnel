# zae-tunnel

A tunnel that runs in your own AWS account: a client reaches a tunnel to a local port on a box behind NAT, carried over AWS Systems Manager sessions. These are the words the project uses for its own parts.

## Language

### Tunnels and access

**Tunnel**:
A named route to one local target on a box, registered by its owner.
_Avoid_: forward, mapping, endpoint

**Owner**:
The person who registered a tunnel.
_Avoid_: user, account, principal

**Broker**:
zae-tunnel's service in an AWS account that registers tunnels and grants sessions.
_Avoid_: relay, control plane, API

**Grant**:
The broker's signed permission for one session to one tunnel.
_Avoid_: token, ticket, lease

**Pairing**:
Approving a tunnel's registration in a browser, using a code the agent shows.
_Avoid_: device login, activation, enrollment

### On the box

**Box**:
The machine an agent runs on.
_Avoid_: host, node, server

**Agent**:
zae-tunnel's own program on a box, which runs the tunnels registered there.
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
