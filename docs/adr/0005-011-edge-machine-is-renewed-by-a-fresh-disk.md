# The edge's machine is renewed by a fresh disk

Status: Proposed

The **edge** takes requests from the internet on an EC2 machine in the operator's account ([ADR-0005-006](0005-006-edge-runs-on-a-stopped-ec2-machine.md)), and nobody may look at it for months. Amazon Linux 2023 stays on the version of the image that a machine was made from ([AWS](https://docs.aws.amazon.com/linux/al2023/ug/deterministic-upgrades.html)), and AWS published 8 images in the four weeks to 2026-12-15. Another machine in its place means another VPC origin, for which CloudFront takes up to 15 minutes. EC2 can put a disk made from a newer image into the machine that is there, which keeps its network interface and address ([AWS](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/replace-root.html)). The owner decided on 2026-12-16 ([How is the edge's machine kept patched?](https://github.com/zeroae/zae-tunnel/issues/481)).

## Decision

1. **The edge is renewed by a fresh disk,** made from AWS's newest image of Amazon Linux, in the same machine. The same way brings a new release of our program. Nothing is patched where it stands.
2. **The disk holds nothing that has to last.** What does is kept in a table.
3. **The watcher renews the system by itself.** It looks once a day for a newer image, and puts it in while the edge sleeps. An edge that has not slept for a week is renewed in a quiet hour, which the operator may set. An operator may also start a renewal at once.
4. **The new disk is tried before it is kept.** Where the edge does not work with it, the old disk comes back and the operator gets an alarm.
5. **Our own program changes only when the operator deploys,** as the broker's does. The watcher reads once a day a public list of the security fixes of zae-tunnel, and raises an alarm in the operator's account when the edge lacks one. It sends nothing about the deployment, and an operator may turn it off.
6. **Who visits during a renewal** reads on the waking page that the edge is being updated, and waits. A program gets a 503.
7. **A bigger machine is the same one,** stopped, changed and started.

## Considered options

- **The machine patches itself.** Rejected: it has to be awake and has half a gigabyte of memory, and what an intruder left would stay.
- **Another machine each time.** Not taken while the disk can be changed: every public name would be away for up to 15 minutes, or two machines and two VPC origins would be kept for the exchange. It is what is left if the first does not work.
- **The system is renewed only when the operator deploys.** Rejected: an operator who does not would keep an old system facing the internet.
- **An edge that never sleeps is renewed after every image,** about twice a week, or once a month. Not taken: the first interrupts more and starts sessions again each time, and the second leaves a known flaw open for weeks.
- **Security fixes of our program install themselves.** Rejected: whoever took over our releases could run code in every operator's account.
- **Only the handbook says where fixes are announced.** Rejected: the edge is the first part of zae-tunnel that takes requests from anyone, and many operators would not notice.

## Consequences

- **Nobody has tried it yet.** The build first finds out whether CloudFront still reaches the machine after its disk was changed, and how long that takes. AWS's page says that the machine has to be running for it and is restarted by it.
- A visitor who comes during a renewal may wait longer than the 30 seconds of a first page.
- What an intruder left on the disk is gone with the next image, within days for an edge that sleeps.
- An image of AWS's that breaks the edge is found by the trial in each deployment, and not by us before.
- An edge that never sleeps is away for some minutes about once a week. Its sessions start again, at $0.05 for each tunnel that is then visited, unless they can be taken up ([ADR-0005-008](0005-008-edge-sleeps-after-an-hour-without-use.md)).
- The watcher may now change the machine's disk too, with images of Amazon's alone, so it is a security control ([ADR-0005-012](0005-012-broken-into-edge-is-confined-and-shut-off.md)).
- We have to keep the public list of security fixes, and say in each release whether it holds one.
