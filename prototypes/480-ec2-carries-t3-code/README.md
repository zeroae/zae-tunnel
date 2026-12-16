# Prototype for #480: does a small stopped EC2 machine carry T3 Code, and wake for any request?

**THROWAWAY. Never merged. No product code changed.** Branch `prototype/480-ec2-carries-t3-code`, off
`prototype/479-microvm-carries-t3-code`. Measured on real AWS, `us-east-1`, 2026-12-16 UTC, from one machine whose
load stayed between 21 and 36 (other work). The verdict is the owner's: this file says what was measured and
recommends nothing.

## The question

Does a stopped `t4g.nano` with the edge's program wake within 30 s for any request, and carry T3 Code, unmodified, at a
public name, for one person with several tabs and for ten people at once?

## What was built

```
Chromium ──https, __Host- cookie──▶ CloudFront + one function ──▶ VPC origin ──▶ t4g.nano: hyper edge (a client of the tunnel)
                                     │ store says awake, or the               ──▶ SSM session ──▶ Docker container here:
                                     │ visitor's 45 s "awake" cookie              zae-tunnel agent, T3 Code, test app, probe
                                     └─ else: origin = waker Lambda (function URL): StartInstances, poll the edge through
                                        CloudFront until it has a stream to the device, then 307 to the same URL + the cookie
```

- **Every method is carried by the `307`:** the browser sends the same method and body again; the waker never forwards
  it.
- **A WebSocket upgrade** cannot follow a redirect: the waker holds it, answers `503`, and the app reconnects. Chromium
  does not keep the cookie of a failed handshake, so **while the store says asleep the function makes its one network
  call** (`cf.fetch` to the waker's `/__status`: instance running, and the edge answers `/__stats`) for upgrades only, and
  sends the request to the edge if so. CloudFront ends that call after 1 s ([AWS's
  announcement](https://aws.amazon.com/blogs/networking-and-content-delivery/introducing-network-calls-in-amazon-cloudfront-functions/),
  as a web search reported it; $0.10 a million calls by the same).
- The function sees no `Upgrade` header: the test is for `Sec-WebSocket-Key`.
- **Who writes the store:** the waker writes "awake" when the edge answers; what puts the machine to sleep (here the
  measuring script) writes "asleep", waits 35 s, then stops. No product part does either.
- **The edge ends its sessions on SIGTERM** (added after the first try, below).
- The function refuses every request without the secret before anything; the waker and the edge check it again. The
  waker is a function URL with no AWS authorization. A URL behind origin access control was deployed to try a `POST`
  without a body hash; it was **never asked**.
- What else was tried: the function alone without the status call (the first try); nothing else.

## 1. The wake

Machine really `stopped`. Seconds from the browser's request to the app's answer. Median / slowest.

| Request | Completed | Median | Slowest | Past 30 s |
|---|---|---|---|---|
| `GET` navigation | 4 of 5 (+1 `503`) | 13.9 | 15.1 | 1: the `503` at 50.4 |
| `POST` of a form, 100 KB | 5 of 5, **each reached the app once and whole** | 14.9 | 15.0 | 0 |
| WebSocket from an open page that reconnects 1 s after each close | 5 of 5 | 15.9 | 19.8 | 0 |

The `GET` row's median is of the four that completed; 90th is the slowest in every row, with five tries.

| Part, median / slowest | `GET` | `POST` | WebSocket |
|---|---|---|---|
| Noticing (request to the waker's start) | 0.13 / 0.16 | 0.07 / 0.08 | 0.20 / 0.26 |
| `StartInstances` call | 0.80 / 0.91 | 0.73 / 0.76 | 0.75 / 0.80 |
| Call returns to the kernel's start | 5.8 / 6.2 | 6.1 / 6.6 | 5.5 / 5.8 |
| Kernel's start to the edge listening | 5.5 / 6.0 | 6.0 / 6.7 | 6.0 / 6.7 |
| Listening to a stream to the device | 1.8 / 2.1 | 1.3 / 2.2 | 1.7 / 6.3 |
| Back to the app (for a WebSocket: the next try and its handshake) | 0.09 / 0.12 | 0.11 / 0.14 | 1.3 / 1.4 |

- **The `GET` past 30 s:** the first session to the device hung. The waker's health request got `502` after about 36 s;
  the edge logged `tunnel offline: its agent does not answer`, and the device's agent `let nobody into a session: the
  handshake took too long`. The next request woke nothing and was answered. Why the handshake hung is not known.
- **What the status call costs** (machine up, 30 handshakes): while the store says asleep a WebSocket opened in
  **196 ms median** (257 at the 90th, 282 slowest), against **48 ms** straight to the edge (59, 60). The waker's own part
  was 100 ms median, 197 slowest. No cold waker was seen; one slower than 1 s would send that upgrade to the waker.
- A request that finds the edge awake asks nothing of the waker.

### One try each

| Case | What happened |
|---|---|
| Two requests together while it sleeps (`GET` and `POST`) | Both `307` then `200`, 14.2 s. One `StartInstances`: the second waker saw `pending` and did not call |
| A request while it is stopping (2 s after `stop-instances`) | The waker waited 9.8 s for `stopped`, started it: `200` after 29.5 s |
| The store says awake for a stopped machine (90 s after the write) | **`504` from CloudFront after 1.7 s (`GET`) and 1.0 s (`POST`), and nothing starts the machine.** It stays so until something writes "asleep" |

In a first try of the last case, 40 s after the write, the `GET` still went to the waker: the store's change had not
been seen.

### The first try (before the fixes)

| Request | Completed | Median | Slowest |
|---|---|---|---|
| `GET` | 6 of 10 | 17.3 | 28.6 |
| `POST` | 7 of 10, each once and whole | 15.0 | 26.2 |
| WebSocket (no status call) | 2 of 5, and 1 pilot | 51.4 | 59.8 |

- **Sessions leaked.** My edge did not end its sessions at a stop, and at the broker's limit of 10 every wake after
  failed (`cap reached: you can have 10 live sessions`, 46 times in the edge's log). With the SIGTERM handler, one stop
  was checked: 1 session before, 0 after, and the agent logged `the session was ended`.
- 5 requests got `502` after 58 s: my waker's last health request could outlast its own time limit.
- Without the status call a WebSocket waits until the store's change is seen: 31.5, 51.4 and 59.8 s.

Raw: `results/wake-*.jsonl`, `results/once*.json`, `results/ws-status-cost.json`, `results/first-try/`.

## 2. The real thing, through the public name

**473's 11 checks passed:** page, `GET` and `POST` (the app sees the public `Host` and `Origin`), a streamed response,
SSE, a 20 MB upload, `Range`, a WebSocket with a 1 MB message, `/source/5000000`, a 20 MB `/sink`, `/websocket`.

**T3 Code 0.1.16** (a copy) paired, showed its app with an empty cache in **1.3 s** (302 requests), reloaded in 0.24 s
(76), and its terminal ran a command.

| Tabs | Slowest tab shown | Reloads by hand | Refused or failed requests | Terminal answered | Nano: least memory free of 406 MB | Processor, share (peak second) | Edge's memory |
|---|---|---|---|---|---|---|---|
| 1 | 1.3 s | 0 | 0 | yes | 214 | 0.9% (8%) | 12 MB |
| 2 | 1.2 s | 0 | 0 | yes, both | 213 | 0.9% (7%) | 13 MB |
| 4 | 1.5 s | 0 | 0 | yes, first and last | 215 | 1.1% (7%) | 13 MB |
| 8 | 1.7 s | 0 | 0 | yes, first and last | 216 | 1.3% (9%) | 14 MB |

The single first load has 101 requests the browser aborted and one WebSocket refused before pairing; #479's 1 GB run has
the same 101 and the same refusal.

## 3. Ten people at once

Ten browser contexts, empty caches, each pairing with its own link, started 200 ms apart (all within 1.8 s).

| Where | Run | Shown: median / slowest | Reloads | Refused (status) | Terminal (first and ninth or tenth) | Nano: least free | Processor (peak second) | Device's container, peak |
|---|---|---|---|---|---|---|---|---|
| 1 device | 1 | 1.9 / 2.0 s | 0 | 0 | yes | 208 MB | 7% (38%) | 69% of a core |
| 1 device | 2 | 1.8 / 1.8 s | 0 | 0 | yes | 207 MB | 7% (40%) | 43% |
| 1 device | 3 | 1.8 / 1.9 s | 0 | 0 | yes | 208 MB | 7% (37%) | 48% |
| 4 tunnels | 1 | 2.5 / 3.5 s | 0 | 0 | yes (both on the first device) | 197 MB | 7% (41%) | 21% (first device) |
| 4 tunnels | 2 | 1.7 / 1.8 s | 0 | 0 | yes | 194 MB | 7% (39%) | 22% |
| 4 tunnels | 3 | 1.6 / 1.7 s | 0 | 0 | yes | 197 MB | 7% (42%) | 53% |

About 3,100 requests a run. About 1,000 show as `net::ERR_ABORTED` (the 101 of each first load), and 7 to 10 of the 20
WebSockets failed (one a person, as with one). Edge's memory 21 MB, 217 connections at the peak. Nothing was slow
enough to name a bottleneck. Run 1 over 4 tunnels included the first contact with three new ones (an inference for its
3.5 s).

**Small requests through the public name** (`GET` of the probe's page, 10 s a step, kept-alive HTTP/1.1):

| A second | Answered | Median | 95th | Slowest | Nano's processor |
|---|---|---|---|---|---|
| 10 | 100 of 100 | 36 ms | 51 | 119 | 0.7% |
| 20 | 200 of 200 | 35 | 50 | 84 | 5.5% |
| 40 | 400 of 400 | 23 | 68 | 88 | 2.8% |
| 80 | 800 of 800 | 22 | 72 | 100 | 4.0% |
| 160 | 1600 of 1600 | 22 | 73 | 148 | 6.6% |
| 300 | 3000 of 3000 | 23 | 76 | 108 | 13% |

**No ceiling was found** up to 300 a second. The processor figures are samples of `/proc/stat` over both cores.

### CPU credits

The nano ran in `unlimited` mode (the default). From CloudWatch, 5-minute figures:

- It earned about 6 credits an hour and ended with 4.3. Through the first series of wakes, with a stop every two
  minutes, the balance stayed between 0 and 0.8.
- A 5-minute window with a boot or a measurement used about 0.2 credits, the heaviest (ten people) 0.29; a quiet one
  0.01. The highest 5-minute average of processor use was 2.5%.
- **Surplus credits charged: 1.96 in all**, all in the first series. At AWS's published $0.04 a vCPU-hour for T4g (not
  looked up live) that is about $0.001.

## 4. Sessions on an edge that does not sleep

The machine stopped many times during the run, so the longest sessions are short ones. Ages are from the session's
start in `describe-sessions`.

| Session | Age | How it ended, and who said so |
|---|---|---|
| The one kept through parts 2 and 3 | 9 min 17 s | My orderly restart of the edge. Agent: `the session was ended`. Edge: `SIGTERM: closing the sessions`, `closed` |
| The one after that restart | 33 s to the kill | The edge killed with `SIGKILL`. It stayed `Connected` until **the device's agent** ended it, 21 min 28 s after the kill: `a session ended: its client was not heard from for too long`. AWS had not ended it |
| The one after the kill | **25 min 56 s**, most of it idle | Alive until the tunnel was deleted; answered a request in 90 ms after 24 quiet minutes, with no new session |

- **A restart, orderly or not, gave a new session**, opened on the next request (1.5 s and 1.4 s for that request).
- **What a resume would need** (read from the client's code, not tried): a resume sends the session's id to the broker's
  `/resume` and goes on with the same connection state, which the library holds in memory only (the id, and the session
  layer's sequence numbers and keys). A restarted program would have to keep that across the restart, which the client
  library does not offer today.
- No session was seen ended by AWS. An orderly `stop-instances` with the SIGTERM handler left none behind (1 before, 0
  after).

Raw: `results/restart.txt`, `results/age.txt`.

## Not tried

A sleeper (nothing in the product puts the machine to sleep or writes "asleep"; an open T3 Code tab reconnecting to a
sleeping machine would, by this design, wake it again, which is an inference); a waiting page answered at once (the
waker has only a `503` retry page for a wake that fails); a body over the function URL's 6 MB, which by AWS's limit the
waker could not take even to wake; the origin-access-control check; a store change that was not seen; a POP far from
`us-east-1`; a browser other than Chromium; hand tuning of the machine's boot; a real agent's work in T3 Code (the
terminal alone); more than 300 requests a second; a forced stop; a session older than the figures above; resuming.

## How to run it, and remove it

```sh
# build: pnpm install && pnpm build; cargo build --release -p zae-tunnel -p zae-tunnel-test-app; (cd edge && cargo build --release)
# cdk/node_modules: links to packages/zae-tunnel-cdk (and its aws-cdk-lib, constructs); work/node: npm i ws playwright-core
# work/secret, work/pw (openssl rand); work/waker: index.py with boto3[crt] for arm64 (pip --target)
scripts/cdk.sh deploy zae-tunnel-proto-480-{broker,base} --outputs-file ../work/base.json
# set the user's password; two sign-ins with scripts/signin.mjs into work/me and work/edge
scripts/device.sh build && scripts/device.sh start && scripts/tunnel.sh 1
scripts/bundle.sh && scripts/deploy-edge.sh      # then add the VPC origin's group to the machine's, port 80
gcc -shared -fPIC -o work/nonetlink.so scripts/nonetlink.c   # keeps Chromium from aborting on other containers
. scripts/env.sh
node scripts/wake.mjs <get|post|ws> <n> results/x.jsonl; node scripts/report.mjs results/x.jsonl
node scripts/{functional,t3first}.mjs <out>; node scripts/{tabs,ten,ten4,rate}.mjs <out> ...; scripts/{restart,age}.sh
```

Remove: `DEPLOYED.md` lists everything. In order: `zae-tunnel delete` each tunnel; end the broker's live sessions;
delete the security group rule added by hand; empty the bucket; destroy `-edge`, then `-broker` and `-base`; delete
the certificate's validation CNAME from the zone, the log groups `/aws/lambda/zae-tunnel-proto-480-*` and the
function's, SSM activations and nodes; here `scripts/device.sh stop`, `work/`, `edge/target/`.

## Spend (limit $3)

An estimate; AWS's bill shows later. **50 session starts** (47 to the first tunnel by `describe-sessions`, 3 to the
others) at $0.05: $2.50. The nano (under 4 hours), Lambda, CloudFront, the hybrid nodes, surplus credits, S3, logs and
storage: under $0.15. **In all about $2.65.**

## Removed

Removed and checked on 2026-12-16: the four tunnels, the broker's live sessions (none left), the device's managed
instances and activations, the rule added by hand, the bucket's contents, the stacks `-edge`, `-broker` and `-base`
(with the distribution, VPC origin, VPC, machine and volume, function, store, Lambdas, roles, user pool, certificate
and records), the certificate's validation record, and here the containers, their image, `work/` (both sign-ins and the
secret), the build output and `cdk/`'s links. No stack, distribution, VPC origin, function, store, Lambda, VPC, volume,
role, policy, user pool, certificate, record, log group or SSM document of the prototype was found.

**Left:**

- The broker's KMS key, `PendingDeletion`, gone on **2027-01-15**. Nothing while pending.
- The tag index still lists the deleted distribution, user pool and terminated instance (it lags).
- The stacks' templates and code in the account's CDK bootstrap bucket, as after any deployment. The templates hold the
  prototype's secret, which opens nothing now.
