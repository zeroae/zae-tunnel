# A broken-into edge reaches nothing else, and is shut off with one switch

Status: Proposed

The **edge** takes requests from the internet and sees **visitors**' traffic in plain, so whoever breaks into it reads what passes and reaches what is **published** ([ADR-0005-007](0005-007-one-edge-for-a-deployment.md)). It runs in the operator's AWS account, where nobody may look at it for months. The owner decided on 2026-12-16 what else it can reach, what shows a break-in and how it ends ([How far is a broken-into edge confined, and who notices?](https://github.com/zeroae/zae-tunnel/issues/482)).

## Decision

1. **The edge has a network of its own,** joined to nothing else of the operator's. An operator may name one that they have instead. In both, CloudFront alone connects in, and the edge connects out over HTTPS to public addresses alone, and to no private one.
2. **Its AWS role does four things:** the one call to the **broker** ([ADR-0005-001](0005-001-edge-visits-for-an-owner-or-anyone.md)), reading and writing its own table, reading our program, and writing its logs.
3. **Nobody can sign in to its machine,** by SSH or by AWS's shell. Our program runs there as a user with few rights, who cannot change the program's own files.
4. **The broker takes the edge's calls from the address of the edge's machine alone,** whether its role signs them or a **visitor token** comes with them. While the edge sleeps it takes none.
5. **The broker raises an alarm** for a call from another address, for a run of refused calls, and when a daily limit on session starts is reached ([ADR-0005-010](0005-010-what-strangers-can-make-a-deployment-spend.md)). It reaches the operator as the alarm for a failed renewal does ([ADR-0005-011](0005-011-edge-machine-is-renewed-by-a-fresh-disk.md)). The handbook advises Amazon GuardDuty and gives its price.
6. **One switch shuts the edge off,** by one command or a button in the AWS console. The broker takes no more of its calls and ends its open sessions, the machine stops, nothing wakes it, and visitors read that the service is not available right now. The old disk is kept until the operator deletes it.
7. **The switch is thrown without the operator for one sign alone:** the credentials of the edge's role used from another address.
8. **Turning the edge on again starts with a fresh disk and no stored sign-in,** so every visitor signs in again. Passwords and keys that passed through the edge are for their owners to change. The broker's record, which the edge cannot alter, shows which tunnels the edge reached and when.
9. **The two helpers have separate rights.** The one that strangers' requests reach may start this one machine and write whether it is awake. The watcher, which nothing outside can call, may stop and start the machine and change its disk, with images that Amazon owns and no others.

## Considered options

- **A firewall that lets the edge reach named hosts alone.** It would make it harder to carry data off. Rejected: AWS Network Firewall bills $0.395 an hour, about $288 a month, and a security group cannot name a host.
- **The operator always picks the network.** Not taken: some would pick one full of other machines, where the first design can keep the edge by itself for free.
- **A shell on the machine that an operator can turn on.** Rejected: the edge's role would need rights at Systems Manager, which ADR-0005-001 rules out. What went wrong is read from the logs, or from a copy of the disk on another machine.
- **A stolen visitor token works from anywhere until it runs out,** as was decided before. Given up: the broker sees the address of each call, so the check costs nothing to run.
- **The construct turns on GuardDuty.** Rejected: it covers and bills the operator's whole account and Region, at about $4 for a million management calls and $1 for a GB of network logs, and may be on already.
- **Deploying again with edge mode off, in place of a switch.** Rejected: it takes many minutes, leaves the sessions open meanwhile, and loses the disk.
- **Every sign shuts the edge off.** Rejected: a person of the deployment can get a visitor token of their own and use it from elsewhere, and would take every public name down.
- **A new client at the issuer after a break-in.** Not taken: copied sign-ins are of no use away from the machine's address, and it is a step by hand with an issuer of the operator's own.

## Consequences

- **A careful intruder is not noticed** who only reads what passes and makes the calls that a healthy edge makes, from the edge itself. The weekly fresh disk is what ends that, unless they come back the same way.
- An intruder can send what they read to any server on the internet.
- A security group has no rule that denies. So the edge's lists every public range: 47 rules, computed for all but `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `100.64.0.0/10` and `169.254.0.0/16`. AWS allows 60 in a group by default.
- **In a network that the operator picked,** four things differ. The edge can ask its DNS for internal names, which a security group does not filter. Private endpoints for AWS's services have to be allowed for the edge where the names of those services lead to them. A network with addresses outside those private ranges is refused by the construct. And the edge needs a subnet that gives it a public address.
- The edge's table is open only from inside its network where that has AWS's endpoint for DynamoDB, which is free. The construct puts one into the edge's own network, and not into the operator's.
- The broker has to know the machine's address before the edge's first call after each wake, since a stopped machine comes back with another.
- A Lambda in the edge's place has no address of its own, so Lambda mode needs another answer to a stolen token.
- A stolen key of a session that is already open may work from elsewhere until its grant ends, or the switch ends the session.
- **Nobody has tried any of it.** The build shows that the broker sees the machine's address as expected, that the switch ends the sessions, and that AWS holds the watcher to Amazon's images.
- The switch, the broker's check and the rights of both helpers are security controls.
