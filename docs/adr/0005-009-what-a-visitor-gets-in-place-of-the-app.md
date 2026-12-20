# What a visitor gets in place of the app

Status: Proposed

The **edge** takes about 14 seconds to wake ([ADR-0005-006](0005-006-edge-runs-on-a-stopped-ec2-machine.md)), and once it is awake the device may be off or its app not running. Other tunnels have a front that never sleeps, so none shows what to say meanwhile. A **visitor** may be a person, a program, or a page that is already open, and each can do something else with an answer. The owner decided on 2026-12-16 ([What does a visitor get while the edge wakes, and when the device cannot be reached?](https://github.com/zeroae/zae-tunnel/issues/468)).

## Decision

1. **Whoever opens a page while the edge sleeps gets a waking page at once.** It says that the edge is waking and for about how long, and opens the app by itself. It is the same for every service of a tunnel, published or not, and for the **sign-in host**. A name whose id is no tunnel's gets none ([ADR-0005-010](0005-010-what-strangers-can-make-a-deployment-spend.md)). It keeps the whole link, the part after `#` included, which T3 Code's pairing links need.
2. **A form, and a request from a program, are held until the edge is up** and then told to come again at the same address, with a `307`, so that the method and the body come again too. A body past 6 MB cannot be held, and gets a 503.
3. **What an open page asks for by itself gets a 503** while the edge sleeps, and wakes nothing ([ADR-0005-008](0005-008-edge-sleeps-after-an-hour-without-use.md)).
4. **A slow wake is said to be one.** At 30 seconds the waking page says that it takes longer than usual, and goes on. At 60 it says that the edge could not be started, and offers to try again. What is held gets a 503 after about 50 seconds.
5. **The edge gives up on a session to a device that hangs** after about 10 seconds, and tries once more.
6. **When the device or its app cannot be reached, its owner alone is told what is wrong:** which device, when it was last heard, and whether the device is away or the app does not answer. This needs the owner to be signed in. Whoever visits a service published to all reads that it is not available right now. A program gets a 502.
7. **A service that is no longer published cuts what it has open.** The next visit gets what a service that does not exist gets, or the sign-in where the service went from all to self ([ADR-0005-004](0005-004-visitor-signs-in-once-at-one-host.md)).
8. **Every answer of zae-tunnel's own says so in a header,** so that nobody takes it for the app's.
9. **None of these pages counts as use.** The waking page asks again by itself until it ends. The others do not, and have a button.

## Considered options

- **The browser loads until the app comes.** It was tried and works. Not taken: 14 seconds of nothing look broken.
- **A program is refused at once and told when to come again.** Not taken: only those that try again would get through. Most follow a `307`, though `curl` does so only with `-L`.
- **The same short page for everyone when a device is offline.** Not taken: its owner would have to go to the command line to learn why.
- **Everyone is told that a device is offline,** as Cloudflare and ngrok do. Not taken: it tells strangers when somebody's machine is off.
- **Give up at 30 seconds,** the limit for a first page. Not taken: a wake that would have come a little later would be shown as a failure.

## Consequences

- What stands in front tells a page that is opened from a form, a program and an open page's own requests by their method and the headers that browsers set. A browser that sets none is held like a program, and gets the app after the wait.
- An `EventSource` gives up for good on a 503, and T3 Code's "Retry now" does not help while the edge sleeps. Both come back when the page is loaded again.
- The waking page was not built in a prototype. The holding and the `307` were: each of 5 forms arrived once and whole.
- A stranger who knows a name of a tunnel wakes the edge by opening it. What that may cost is in [ADR-0005-010](0005-010-what-strangers-can-make-a-deployment-spend.md).
- A wait of 14 seconds comes before the sign-in, and not after it, for whoever is not signed in.
