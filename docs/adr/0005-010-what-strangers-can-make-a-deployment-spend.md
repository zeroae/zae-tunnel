# What strangers can make a deployment spend

Status: Proposed

Anyone can send a request to a **public name**, and the operator pays for what follows: the machine while it is awake, $0.05 for each session that starts to a device, and $0.085 for each GB sent to visitors past CloudFront's free 1 TB a month. Nobody guesses a random name, but scanners find the domain by its certificate and never stop. The owner decided on 2026-12-16 ([What keeps strangers from waking the edge and running up the bill?](https://github.com/zeroae/zae-tunnel/issues/469)).

## Decision

1. **A name whose id is no tunnel's is turned away in front,** with a page that says there is nothing here, and wakes nothing. What stands in front holds a list of the ids alone, which the **broker** keeps. Under an id that is a tunnel's, a service that is not published, one that is somebody else's and one that does not exist still look the same ([ADR-0005-004](0005-004-visitor-signs-in-once-at-one-host.md)).
2. **The sign-in host wakes the edge only for a step of a sign-in or a sign-out.** Anything else there gets a fixed page.
3. **A request that is refused is no use,** and an edge that woke for nothing, with nobody signed in or let through to a service, sleeps again after about 10 minutes.
4. **Services published to all move at most 10 GB a day each, and 30 GB together,** what visitors send up included, since CloudFront bills that too, at $0.02 a GB. Past it their visitors read that the service is not available right now, until the next day. An operator may change both. What is published to self has no such limit, since its owner alone uses it.
5. **The edge starts at most 50 sessions a day for an owner and 250 in all.** They count toward the deployment's limit as well, so the rest of it stays for people's own clients. An operator may change both.
6. **No service takes more than half of the edge's connections, and a visitor who is not signed in is limited by their address.** Past it they are told that there were too many requests, with a 429. A limit has to let T3 Code load, which asks for some 300 files at once.
7. **Only a few requests are held at once while the edge wakes.** The rest get a 503. The waking page takes no such place.
8. **AWS WAF is the operator's choice.** The construct takes a web ACL that the operator made, and makes none.

## Considered options

- **An unknown name looks like any other,** as was decided before. Given up: any scanner could keep the edge awake, for about $7 a month, against the $1 that a deployment nobody visits may cost. What a stranger learns instead is that a random id is not in use.
- **An id that proves itself,** with a part that CloudFront can check by a key. Not taken: it needs no list and has no delay, but makes each name longer, and a tunnel that was removed would still pass.
- **No limit on downloads, and a warning.** Rejected: 10 MB/s for a month come to about $2,000, and a budget alert of AWS's arrives hours late.
- **No limit of the edge's own on session starts.** Rejected: strangers could use up the 1,000 of the whole deployment, for $50 a day, and lock people out of their own tunnels.
- **WAF in every deployment.** Rejected: about $6 a month with no visitor at all, and $7.30 from 2027-02-01.

## Consequences

- With the limits, strangers who know a name cost at most about $7 a month for the machine and $12.50 a day in session starts, and those who know none cost next to nothing. The downloads stay inside CloudFront's free 1 TB, where nothing else in the account uses it.
- **A flood of requests has no limit of ours.** CloudFront bills each one before anything of ours can refuse it, about $1,100 for a billion. WAF stops one that comes from few addresses, and CloudFront bills nothing for what WAF blocks. The handbook says so, and tells an operator to set a budget alert in AWS.
- A new public name may take about 30 seconds to open, since CloudFront sees a change of its list that late.
- The broker gets the right to write that list, and the operator's IAM review grows by it.
- What was moved has to be counted where it outlasts the edge's sleep.
- The owner of a service and the operator have to be able to see that a limit was reached. How is open, with the logs.
- People behind one shared address count as one visitor where they are not signed in.
- The numbers of 6 and 7 are to be measured while edge mode is built.
