# zae-tunnel

A tunnel that runs in your own AWS account: a client reaches a tunnel to a local port on a device behind NAT, carried over AWS Systems Manager sessions. These are the words the project uses for its own parts.

## Language

### Tunnels and access

**Tunnel**:
A named route to a device, carrying one or more services, registered by its owner.
_Avoid_: connection, endpoint

**Full name**:
A tunnel's name with a host of its broker before it, as in `tunnel.example.com/desk`.
_Avoid_: qualified name, path, URL

**Service**:
One named target on a device that a tunnel leads to.
_Avoid_: mapping, forward, port forward, ingress rule, route

**Owner**:
The person who registered a tunnel, as the deployment's issuer names them. A person it names twice is two owners.
_Avoid_: user, account, principal

**Broker**:
The part of zae-tunnel that runs in an AWS account, registers tunnels and grants sessions. A person names a broker by a host of its own.
_Avoid_: relay, control plane, API

**Address**:
A broker's URL at a host of its own, as in `https://tunnel.example.com`. A broker may have several.
_Avoid_: URL (alone), endpoint, origin

**Default broker**:
The broker, among those a person is signed in to on a machine, whose tunnels they name with no broker.
_Avoid_: profile, context, current broker

**Deployment**:
One broker with everything it runs on, in one AWS account and region, under an id of its own.
_Avoid_: stack, installation, environment, instance

**Sign-in**:
A person proving to a broker who they are, and what their machine keeps of it. A **visitor** proves it to the **edge**, and their browser keeps it. The command line's commands for it are `auth login` and `auth logout`, as other tools spell them. What an issuer's page keeps in one browser, so that it does not ask again, is the browser's sign-in: it is the issuer's, and no part of a sign-in.
_Avoid_: login (but in those commands), authentication, session

**Sign-in provider**:
What a deployment's broker trusts to say who a person is. A service that it signs people in through in turn is not the deployment's sign-in provider.
_Avoid_: broker type, auth mode, backend, IdP

**Issuer**:
What signs the tokens a broker takes: the sign-in provider itself, or a part that signs people in through it. A deployment has one.
_Avoid_: authorization server, token service, IdP

**Subject**:
An issuer's name for one person, which it never changes and never gives to another.
_Avoid_: user id, account, username, `sub` (but as the claim)

**Discovery document**:
What a broker serves at each address, to anyone, to say how to sign in to it: its issuer and what to ask for. It is a broker's, about itself, and does not describe a client: what a client is, is in a client document. It may carry the id of a client that the operator registered beforehand.
_Avoid_: metadata document, well-known, configuration

**Client document**:
The file a client's publisher hosts to say what the client is, whose address is the client's id at an issuer that takes one. Its standard's name, written at first use, is a client ID metadata document. A discovery document is a broker's; a client document is a client's.
_Avoid_: metadata document (alone), CIMD, client metadata, client registration, manifest

**Admission**:
An issuer's decision that a person may have a token for one broker. It is apart from client registration, which is about a program and admits nobody, and from a listing in a registry, which is how a client is found.
_Avoid_: authorization, access control, allowlist, enrolment, membership

**Registration code**:
The one-use code the broker issues for registering one tunnel. It registers a tunnel on a device and signs nobody in.
_Avoid_: token, activation, authtoken, device code

**Grant**:
The broker's signed permission for one client to reach one service of a tunnel, within one session.
_Avoid_: token, ticket, lease

### Public names

**Edge**:
The part of a **deployment** that takes a **visitor**'s HTTPS and reaches the device as a **client**.
_Avoid_: gateway, proxy, relay, ingress, front door

**Public name**:
The host at which **visitors** reach one **service**, as in `x7k2m9qp-web.tunnels.example.com`. zae-tunnel makes it, and nobody picks it. An **address** is a broker's, and a **full name** is what a client calls a tunnel.
_Avoid_: public address, hostname, public URL, domain

**Publish**:
To give a **service** a **public name**, so that **visitors** reach it: to self, where its tunnel's **owner** alone gets in, once signed in, or to all, where anyone does. A service that is not published is private.
_Avoid_: expose, share, open, make public, funnel

**Visitor**:
Who reaches a **service** at its **public name**, with a plain browser or another program that holds none of zae-tunnel's code. A visitor is not a **client**: the edge is.
_Avoid_: guest, end user, client, consumer

**Sign-in host**:
The one host of a **deployment**'s **edge** where **visitors** sign in, for all the **public names** that they may visit, and sign out.
_Avoid_: login page, portal, team domain, callback host

**Visitor token**:
What an **issuer** gives the **edge** when a **visitor** signs in. It stands for the visitor as an owner, for reaching their published services through the edge and for nothing else.
_Avoid_: access token (alone), edge token, session token, cookie

### On a machine

**Machine**:
A computer that runs zae-tunnel's program, at either end.
_Avoid_: computer, host (for a machine), device (for a machine in general)

**Device**:
A machine, as the place a tunnel is registered on: the tunnel's device. One machine may be the device of several tunnels and run clients of others. A device needs no sign-in. The device authorization grant is a standard's name: its "device" is a machine with no browser that a person signs in on, and need not be a device.
_Avoid_: box, host (for a machine), node, server

**Agent**:
zae-tunnel's own program on a machine, which runs the tunnels registered there and the machine's saved listeners.
_Avoid_: daemon, connector, SSM agent

**Listener**:
A port on a machine that leads to one service of a tunnel. A client opens one for as long as it runs; the machine's agent opens a saved one.
_Avoid_: forward, local port, connection

**Saved listener**:
A listener that a machine keeps, and that its agent opens whenever it runs.
_Avoid_: kept connection, persistent connection, standing forward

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

**Encryption protocol**:
The way a session with the tunnel layer is encrypted between the client and the agent, which a grant names.
_Avoid_: protocol (alone), transport protocol, data protocol, cipher suite, pattern

**Hybrid key exchange**:
A key exchange that joins one of today's methods with a post-quantum one, so that a session's keys hold while either does. `hybrid`, as a value of `zae-tunnel set --encryption`, is this term: a tunnel set to it takes no session with the tunnel layer without it. A plain session has no encryption, whatever the tunnel requires. Elsewhere always in full: "hybrid" alone is AWS's word for how a device becomes a managed node.
_Avoid_: hybrid (alone), PQ, quantum-safe, quantum-proof

**Plain session**:
A session that carries an app's bytes with no tunnel layer, as AWS's own client opens one.
_Avoid_: raw session, compatible mode

**Plain access**:
What a person at the tunnel's device turns on for one service, so that a plain session reaches it with no encryption and no grant. A plain session that names port 1 and no host, as the deployment's own session document does, reaches a service only if that service is the only one with plain access. A plain session that names any other port, as AWS's own documents let it, reaches the service with that target, if that service has plain access.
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
One app connection carried through a session to a service.
_Avoid_: channel, connection, socket

### What a reader is given

**Handbook**:
The pages that tell a reader how to use, run and trust zae-tunnel, kept as one version for each release, and one of `main` as it stands.
_Avoid_: docs, documentation site, manual, wiki
