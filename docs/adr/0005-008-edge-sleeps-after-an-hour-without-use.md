# The edge sleeps after an hour without use, and an open page does not wake it

Status: Proposed

The **edge**'s machine costs $0.0092 for each hour it is awake ([ADR-0005-006](0005-006-edge-runs-on-a-stopped-ec2-machine.md)), and each session that it starts to a device costs $0.05, as much as five hours awake. There is one edge for the deployment, so any **visitor** keeps it awake for all ([ADR-0005-007](0005-007-one-edge-for-a-deployment.md)). An open T3 Code tab that nobody touches sends a heartbeat every 10 seconds and a request about every minute, and when the edge is gone it asks for it again and again. The owner decided on 2026-12-16 when the edge sleeps, what wakes it and what becomes of its sessions ([When is the edge idle, and what puts it to sleep?](https://github.com/zeroae/zae-tunnel/issues/467)).

## Decision

1. **It sleeps after one hour without use,** or after about 10 minutes where it woke for nothing ([ADR-0005-010](0005-010-what-strangers-can-make-a-deployment-spend.md)). An operator may set another time, or that it never sleeps. No setting caps its hours in a month.
2. **Use is** a page that is opened, a request from a program that is no browser, or an open page that moves more than about 10 KB in ten minutes, in either direction. So what an agent writes counts while nobody types, and an untouched T3 Code tab, at about 2 KB in ten minutes, does not.
3. **A page that is already open does not wake it.** While the edge sleeps, what such a page asks for by itself, a background request or a WebSocket, is turned away by what stands in front. Opening a page or loading it again wakes the edge, a form that is sent does, and so does a program's request.
4. **A watcher beside the edge puts it to sleep.** It looks every 5 minutes and asks the edge how long it has been without use. It stops an idle one. It stops one that has not answered three times in a row, so that the next visitor wakes it afresh, or starts it again where it never sleeps. It mends the record that tells CloudFront whether the edge is awake. The edge has no right over its own machine or that record.
5. **The edge keeps its sessions over a sleep,** and takes each up again when its tunnel is next visited, since a resume is free. Where one cannot be taken up, it starts another. How the two ends go on after it is a ticket of its own ([How does the edge take up its sessions again after a sleep?](https://github.com/zeroae/zae-tunnel/issues/483)).
6. **While it is awake, it keeps the session of a tunnel that nobody visits.**

## Considered options

- **An open page keeps the edge awake.** Turned down by the owner: a forgotten tab would cost up to about $7 a month, until its sign-in ends where the service is published to self.
- **An open page may wake it again.** Rejected: where a session starts anew each time, a forgotten tab would wake the edge some 700 times a month, for about $43.
- **Only what the visitor sends counts as use.** Rejected: whoever watches an agent's long run without typing would be cut off.
- **15 minutes, or 4 hours.** Not taken: the first saves about 15 cents a month and adds wakes of some 14 seconds during the day, and the second costs about 80 cents a month for a person who works every weekday.
- **The edge stops itself.** Rejected: one that hangs or crashes cannot, and nobody would mend the record that it left.
- **Sessions end when it sleeps.** Turned down by the owner: it is simpler, and costs about $1.10 a month for each person who works every weekday. It is what is left if a session cannot be taken up after hours.

## Consequences

- **That a session carries data again after a night is not shown.** AWS kept one listed for over 8 hours with nobody on it, and the longest absence after which a resume was tried is 15 minutes ([the note](../research/2026-12-16-a-session-left-alone-for-eight-hours.md)). The owner has it tried while edge mode is built, at 12 hours or more, before what rests on it.
- A month, computed for 1, 10 and 100 people with one tunnel each, 8 hours on 22 days: about $2.5, $3 and $3 if sessions are taken up again, and $3.6, $14 and $113 if they start anew each day. An edge that never sleeps comes to $7.5, $8.4 and $17, if its sessions last for weeks, which is untried too. So whether an operator with many users should turn sleep off depends on that trial, and the handbook says which.
- Whoever comes back to an old tab after a sleep sees the app's own "reconnecting" until they load the page again. If another visitor has woken the edge meanwhile, the tab comes back by itself.
- What a page asks for by itself is told apart by the headers that browsers set (`Sec-Fetch-Mode`). A program that sets them as a browser does is taken for one.
- An app whose open page is chattier than T3 Code's keeps the edge awake, for about $7 a month at the most on a `t4g.nano`. The 10 KB were held against T3 Code alone.
- The agent ends a session today whose client it has not heard for 22 minutes. It has to wait longer for an edge's.
- The watcher is one more part that may stop and start the edge's machine. It also renews its disk ([ADR-0005-011](0005-011-edge-machine-is-renewed-by-a-fresh-disk.md)).
