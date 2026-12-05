# zae-tunnel

A tunnel that runs in your own AWS account: a client reaches a tunnel to a local port on a box behind NAT, carried over AWS Systems Manager sessions. These are the words the project uses for its own parts.

## Language

### Tunnels and access

**Tunnel**:
A named route to a box, carrying one or more mappings, registered by its owner.
_Avoid_: connection, endpoint

**Mapping**:
One named local target that a tunnel leads to.
_Avoid_: forward, port forward, ingress rule, route

**Owner**:
The person who registered a tunnel.
_Avoid_: user, account, principal

**Broker**:
zae-tunnel's service in an AWS account that registers tunnels and grants sessions.
_Avoid_: relay, control plane, API

**Deployment**:
One broker with everything it runs on, in one AWS account and region, under an id of its own.
_Avoid_: stack, installation, environment, instance

**Sign-in**:
A person proving to a broker who they are, and what their device keeps of it.
_Avoid_: login, authentication, session

**Registration code**:
The one-use code the broker issues for registering one tunnel.
_Avoid_: token, activation, authtoken

**Grant**:
The broker's signed permission for one client to reach one mapping of a tunnel, within one session.
_Avoid_: token, ticket, lease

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

**Plain access**:
What a person at the box turns on for one mapping, so that a plain session reaches it with no encryption and no grant. A plain session that names port 1 and no host, as the deployment's own session document does, reaches a mapping only if that mapping is the only one with plain access. A plain session that names any other port, as AWS's own documents let it, reaches the mapping with that target, if that mapping has plain access.
_Avoid_: compatibility switch, insecure mode, raw access

### The library

**Core**:
The protocol library that every client and the agent are built on.
_Avoid_: engine, SDK, protocol crate

**Driver**:
The program around a core that does its I/O and passes it the time.
_Avoid_: host, embedder, shell

**Client**:
A program that reaches a tunnel through zae-tunnel's library.
_Avoid_: consumer, user, SDK

**Stream**:
One app connection carried through a session to a mapping.
_Avoid_: channel, connection, socket
