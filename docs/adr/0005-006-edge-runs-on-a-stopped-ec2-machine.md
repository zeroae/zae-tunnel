# The edge runs on a small EC2 machine, stopped while idle

Status: Proposed

The **edge** has to take a WebSocket, cost at most about $1 a month more while nobody visits, with nothing billed by the hour, and give a **visitor** a first page within 30 seconds of waking. The first conversation left "Fargate or EC2" open, and the owner let measurements on AWS decide. On 2026-12-15 they noted that with many users edge mode spends real money, so the month's cost for 1, 10 and 100 of them counted too. They decided on 2026-12-16 ([What does the edge run on?](https://github.com/zeroae/zae-tunnel/issues/465)).

## Decision

1. **The edge runs on an EC2 machine in the operator's account,** a `t4g.nano` by default, which is stopped while the edge is idle.
2. **CloudFront stands in front,** and reaches the machine by a VPC origin. The machine takes connections from there and from nowhere else.
3. **A request wakes it, whatever its method.** What stands in front sends the request to a Lambda while the machine sleeps, and the Lambda starts the machine. What a page that is already open asks for by itself is the exception ([ADR-0005-008](0005-008-edge-sleeps-after-an-hour-without-use.md)).
4. **When it sleeps, and whether an operator may keep it awake on purpose,** is in [ADR-0005-008](0005-008-edge-sleeps-after-an-hour-without-use.md).

## Considered options

Measured in `us-east-1` ([wake times](https://github.com/zeroae/zae-tunnel/issues/464), [the MicroVM](https://github.com/zeroae/zae-tunnel/issues/479), [the EC2 machine](https://github.com/zeroae/zae-tunnel/issues/480)). The months are computed, with one tunnel and 8 hours on 22 days for each user.

|                                       | From asleep to the first page, median | T3 Code                                      | A month for 1, 10 and 100 users |
| ------------------------------------- | ------------------------------------- | -------------------------------------------- | ------------------------------- |
| **EC2 `t4g.nano`, stopped overnight** | 14 s                                  | 8 tabs, or 10 people at once, with no reload | $3.4, $14, $113                 |
| The same, never stopped               | none                                  | the same                                     | $7.5, $8.4, $17                 |
| Lambda MicroVM, 1 GB                  | 1.5 s suspended, 8.1 s for a new one  | 8 tabs with no reload; 10 people not tried   | $13, $36, $234                  |

- **Lambda MicroVM.** Rejected, though it wakes fastest and has no operating system of the operator's to patch. At its smallest size AWS refuses requests past about 10 a second, and T3 Code, which asks for some 300 files as it loads, needed reloads by hand. The next size costs more than EC2 at each number of users. It lives 8 hours at most, so each user's session starts again every day.
- **Fargate, at zero tasks.** Rejected: 46 s to the first page, and 79 s at the slowest.
- **The EC2 machine hibernated.** Rejected: it never came back, in three tries.

## Consequences

- Stopped, it costs $0.64 a month for its disk. Awake, it costs $0.0092 an hour, its public IPv4 address included.
- The machine has an operating system, and somebody has to keep it patched while it sleeps most of the day.
- Of 15 wakes, 14 took at most 20 s. In one, the first session to the device hung, and the visitor got an error after 50 s. The cause is not known. The edge has to give up early on such a session and try another within the 30 seconds.
- CloudFront learns that the machine sleeps from a record that it may see some 30 s late. While that record wrongly says "awake", a visitor gets an error and nothing wakes the machine. So whatever stops the machine writes the record first and waits, and something has to mend a record left wrong, such as after a crash.
- An edge that is stopped or killed without ending its sessions leaves them live until the **agent** gives up on them after 22 minutes, and they count against the **broker**'s limit of 10 meanwhile.
- A session start costs $0.05, and in the prototype every restart of the edge's program started each of its sessions again. From a few users on, this is more than the machine costs.
- The figure for 100 users on a machine that never stops takes one `t4g.nano` to be enough and its sessions to last for weeks. Ten people at once and 26 minutes are the most that were tried.
- A load balancer can take CloudFront's place where a region has none. It bills by the hour, which the idle cost does not allow, so the first design does not build it.
