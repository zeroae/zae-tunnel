# One edge for a deployment, on one machine

Status: Proposed

The **edge** sees **visitors**' traffic in plain and can ask for sessions to what is **published** ([ADR-0005-001](0005-001-edge-visits-for-an-owner-or-anyone.md)), so how many there are sets what one break-in reaches. It also sets the cost, since each is a machine that bills while it is awake and for its disk while it is not ([ADR-0005-006](0005-006-edge-runs-on-a-stopped-ec2-machine.md)). The owner decided on 2026-12-16 ([How many edges does a deployment run?](https://github.com/zeroae/zae-tunnel/issues/466)).

## Decision

1. **A deployment has one edge,** which serves every **public name** in it and the **sign-in host**.
2. **One machine is at work at a time.** An operator whose visitors outgrow it picks a bigger one.
3. **People who have to be kept apart get a deployment each,** with a **broker** and an edge of its own. One AWS account can hold several already.
4. **The handbook says what a break-in at the edge reaches,** where it says how to turn edge mode on.

## Considered options

The months are computed for 1, 10 and 100 users, with one tunnel each, 8 hours on 22 days, and the machines asleep at night.

- **An edge for each owner.** Rejected: $3.4, $34 and $336 a month where a shared one costs $3.4, $14 and $113, and $0.64 a month for each owner with nobody visiting. A break-in would reach one owner's tunnels alone. But owners come with no step by the operator, so the broker would need the right to create machines, and it is the part that decides who gets in.
- **An edge for each tunnel.** Rejected for the same reasons. It costs more still where a person has several tunnels.
- **Several machines at once.** Not in the first release. One would survive the loss of another, but it takes a load balancer, which bills by the hour, or a way of our own to share the visitors out. Each machine would start its own session to a device, and two must not renew one sign-in at once, since a refresh token is spent when it is used.

## Consequences

- Whoever breaks into the edge sees everything that passes through it, reaches every service published to all in the deployment, and the services published to self of each owner who is signed in there. They reach no service that its device did not publish, and nothing else in the operator's account ([ADR-0005-012](0005-012-broken-into-edge-is-confined-and-shut-off.md)).
- A visitor to one tunnel keeps the edge awake for all. That costs at most a machine that is awake all month: about $7.4 for a `t4g.nano`, $17 for a `t4g.small` and $29 for a `t4g.medium`.
- One busy or hostile visitor can slow the edge for everybody, so what each service and each stranger may take of it has a limit ([ADR-0005-010](0005-010-what-strangers-can-make-a-deployment-spend.md)).
- When the machine is replaced, made bigger or lost, every public name is away until it is back.
- Ten people at once, with about half the memory of a `t4g.nano` in use, are the most that were tried. When an operator needs a bigger one is not known.
