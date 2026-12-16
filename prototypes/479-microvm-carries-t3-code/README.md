# Prototype for #479: does the smallest MicroVM carry T3 Code at a public name?

**Throwaway. Never merged. No product code changed.** Branch `prototype/479-microvm-carries-t3-code`, off
`prototype/464-wake-times`. Measured on real AWS, `us-east-1`, 2026-12-15, from one machine. The verdict is the owner's:
this file says what was measured and recommends nothing.

## The question

Two limits could rule the smallest Lambda MicroVM (0.5 GB, ARM) out as the edge: its open connections and its requests a
second. Does T3 Code, unmodified, work through it at a public name with several tabs, and what does the remembered
address save?

## What was built

```
Chromium ──https, __Host- cookie──▶ CloudFront + one function ──▶ MicroVM: hyper edge (473's, a client of the tunnel)
                                     │  record in KeyValueStore                   │ SSM session
                                     └─ no record: cf.fetch ──▶ resolver Lambda   ▼
                                                                  Docker container on this machine: zae-tunnel agent,
                                                                  T3 Code 0.1.16 (a copy), test app, probe app
```

- `limits/`: a trivial Node server in the MicroVM, for the endpoint's own limits.
- `edge/`: 473's `edge-hyper` and its shared checks. Added: the secret is checked again and taken out (header, cookie,
  the MicroVM token), the public `Host` comes from the function, `/__stats`; the access token comes from
  `zae-tunnel auth token` on a throwaway sign-in in the image.
- `device/`: the container: user `dev`, `--cap-drop ALL`, `no-new-privileges`, bridge network, no mounts, no AWS
  credentials of anyone's (the agent holds its own node's, as it does anywhere). Registered with a one-use code, so no
  user sign-in is in it.
- `cdk/`: the broker (own Cognito pool, one throwaway user), a bucket and build role, and the front: a distribution at
  `t3.`, `probe.` and `app.proto479.dev.zeroae.com`, one function, a store, the resolver.
- The function refuses every request without the secret before anything else (403). A plain browser first visits
  `/__enter?s=<secret>`, which sets it as a `__Host-` cookie.

## How to run it, and remove it

```sh
pnpm install && pnpm build && cargo build --release -p zae-tunnel -p zae-tunnel-test-app && (cd edge && cargo build --release)
# cdk/node_modules: links to infra/node_modules (aws-cdk-lib, constructs) and packages/zae-tunnel-cdk (@zeroae/zae-tunnel-cdk)
. scripts/env.sh                                   # the profile's credentials, in the environment
(cd cdk && cdk deploy zae-tunnel-proto-479-base --outputs-file ../work/base.json)
scripts/mvm.sh image zae-tunnel-proto-479-limits-512 limits 512 && scripts/mvm.sh run zae-tunnel-proto-479-limits-512
# EP=<endpoint> TOKEN_FILE=<from mvm.sh token> node scripts/{edge-of,conn,step,streams,rate,quiet}.mjs <out.json>
(cd cdk && cdk deploy zae-tunnel-proto-479-broker --outputs-file ../work/broker.json)
# work/pw, work/secret (openssl rand); two sign-ins with scripts/signin.mjs into work/me and work/edge
scripts/device.sh build && scripts/device.sh start  # then `create desk` here, its code piped to `create` in the container
scripts/edge-bundle.sh && scripts/mvm.sh image zae-tunnel-proto-479-edge-512 work/edge-image 512
# PROTO_SECRET, RESOLVER_DIR (index.py and boto3[crt] for arm64), IMAGE_ARN; deploy zae-tunnel-proto-479-front
node scripts/{functional,t3first,t3load,tabs,suspend,store}.mjs ...   # work/node holds ws and playwright-core
```

Remove: `zae-tunnel delete desk` in the container; terminate every MicroVM; delete the six images and their log groups
`/aws/lambda-microvms/zae-tunnel-proto-479-*`; destroy `-front`; delete the certificate's validation CNAME from the zone
(CloudFormation leaves it); destroy `-broker`; empty the bucket; destroy `-base`; delete the log groups
`/aws/lambda/zae-tunnel-proto-479-*`; `scripts/device.sh stop`; delete `work/` and `edge/target/`.

## 1. The endpoint's limits (straight at the MicroVM, with its token)

| MicroVM | What the guest sees | Open connections | Requests a second, sustained | Answered of 250 sent at once (HTTP/1.1) | $ an hour running |
|---|---|---|---|---|---|
| 0.5 GB | 1 CPU, 2 GB | **200** | **about 10** | 133 | $0.0315 |
| 1 GB | 2 CPU, 4 GB | **250** | **about 20** | 174 | $0.063 |
| 2 GB | 4 CPU, 8 GB | **350** (351 once) | **about 40** | 202 | $0.126 |

- **What is counted as a connection:** open WebSockets **plus requests in flight**. With 180 WebSockets open, exactly 20
  more slow requests passed, as HTTP/2 streams of one connection and as HTTP/1.1 connections alike. Idle keep-alive
  connections (50 asked for, 6 kept) did not count.
- **Past the limit:** `429`, `retry-after: 1`, body `Rate limit exceeded` (sometimes empty), for new requests and new
  WebSocket upgrades. Every open WebSocket stayed open and echoed. Below the limit again, requests pass at once.
- **Messages on open WebSockets do not count:** 200 a second on 20 sockets refused nothing.
- **A silent WebSocket is closed by the endpoint after 60 s** (1006, at 60.07 and 60.10 s). One ping or message each 30 s
  keeps it.
- The endpoint speaks HTTP/1.1 and HTTP/2 (100 streams a connection, no WebSocket over HTTP/2).
- The quotas page's "floor of 150, plus 50 per additional vCPU" agrees with the 200, 250 and 350 if the vCPUs are those
  the guest sees (four times the baseline). The account's service quota "8 per 1 vCPU" was not what happened.

**Requests a second**, small `GET`s, 10 s a step, HTTP/1.1 (answered / sent):

| Rate | 0.5 GB h1 | 0.5 GB h2 | 1 GB h1 | 2 GB h1 |
|---|---|---|---|---|
| 5/s | 49/50 | 49/50 | 50/50 | 50/50 |
| 10/s | 93/100 | 93/100 | 98/100 | 100/100 |
| 20/s | 103/200 | 97/200 | 175/200 | 200/200 |
| 40/s | 183/400 | 95/400 | 242/400 | 358/400 |
| 80/s | 163/800 | 126/800 | 493/800 | 389/800 |
| 160/s | 161/1600 | 118/1600 | 680/1600 | 565/1600 |
| 50 at once | 50 | 35 | 50 | 50 |
| 100 at once | 51 | 33 | 98 | 100 |
| 250 at once | 133 | 75 | 174 | 202 |

Over 45 s: 0.5 GB at 8, 10, 12, 16, 20, 30/s answered 356/360, 429/450, 435/540, 435/720, 443/900, 453/1350 (about 10 a
second once the burst is spent). 1 GB at 20/s 835/900, at 40/s 905/1800. 2 GB at 40/s 1753/1800, at 80/s 1754/3600.

- **Recovery:** after a step with refusals, a request passed again within 10 ms to 24 s; no rule was found.
- **Latency of the answered requests does not grow with load** (median 8 to 12 ms, 95th mostly under 40; two steps had a
  95th near 0.5 and 1 s). A refusal is immediate. A burst of 100 or 250 took up to 230 ms.
- **Refusals also come far under the rate:** one request each 2 s straight at a 0.5 GB edge got 1 `429` in 45; 5/s got
  1 in 50; after one load of T3 Code, one plain request each 2 s through CloudFront got 5 and 10 refusals in 30.

## 2. Through CloudFront, at public names

**Test app and probe (0.5 GB):** all 11 checks of 473 passed: page, `GET` and `POST` (the app sees the public `Host` and
`Origin`), a streamed response, SSE, a 20 MB upload, `Range`, a WebSocket with a 1 MB message, `/source/5000000`, a
20 MB `/sink`, `/websocket`.

**T3 Code** paired, showed its app, reloaded, and its terminal ran a command. It asks for about **320 requests** on a
first load and about 170 on a reload.

First load with an empty browser cache, a minute after the last request of the test (3 runs each):

| | 0.5 GB | 1 GB | 2 GB |
|---|---|---|---|
| Document loads needed until the app showed | 6, 8, 1 | 1, 1, 1 | 2, 1, 1 |
| Time until the app showed | 28.1 s, 51.8 s, 2.1 s | 1.6 to 1.7 s | 4.8 s, 1.7 s, 1.5 s |
| Refused (`429`) | 46, 85, 12 | 0, 1, 3 | 2, 0, 0 |
| Reload 45 s later: refused | document; 8 (app not shown); document | 5; 5; document | 2; 0; 2 |

One 0.5 GB load with the MicroVM suspended first: shown in 2.2 s, 23 refused.

Tabs opened together in a paired browser, each reloaded by hand (by the script) when it showed no app, at most 6 times:

| Size | Tabs | Reloads (all tabs) | Slowest tab shown | Refused | Terminal answered | Guest memory used | CPU busy |
|---|---|---|---|---|---|---|---|
| 0.5 GB | 1, three runs | 0, 5, 6 | 14 s, 50 s, 60 s | 52, 32, 38 | yes in the two with a sound check (below) | 285 to 312 MB | 1 to 3% |
| 0.5 GB | 2, two runs | 0, 5 | 2 s, 31 s | 49, 25 | yes, both tabs (second run) | 286 to 312 MB | 1 to 3% |
| 0.5 GB | 4, two runs | 2, 1 | 24 s, 27 s | 64, 35 | yes, both tabs (second run) | 286 to 295 MB | 2% |
| 0.5 GB | 8, two runs | 4, 4 | 31 s, 31 s | 55, 37 | yes, both tabs | 285 to 300 MB | 2 to 3% |
| 1 GB | 1, 2, 4, 8 | 0 | 1.2 to 1.9 s | 4, 0, 6, 29 | all | 307 to 317 MB | under 1% |
| 2 GB | 1, 2, 4, 8 | 0 | 1.2 to 1.8 s | 0, 0, 0, 1 | all | 331 to 340 MB | under 1% |

The terminal was tried in the first and the last tab. Edge's own memory: 7 to 11 MB. Connections open at the edge: 16 to
75, peak 75; far from the limit.

**What a refused file looks like.** A refused document is a white page saying `Rate limit exceeded`. After refused scripts at
start the page stayed blank and asked for nothing more in the 8 s waited. A refused script later gives T3 Code's **"Something went wrong. Failed to
fetch dynamically imported module …"** with "Try again" and "Reload app" (seen at 0.5 GB, one tab, when the terminal was
opened). At 0.5 GB some of a tab's WebSockets also failed to open.

**Suspend under two open tabs:**

| | 0.5 GB | 1 GB |
|---|---|---|
| Sockets closed after the suspend call | from 1.4 s | about 22 s (after it was running again) |
| MicroVM running again (T3's own reconnect wakes it) | 8.8 s | 16.5 s |
| On the screen | "proto479-device is reconnecting · Retry now" | the same, on one tab |
| Both tabs back | 11 s and 24 s | 22 s and 116 s |
| Terminal afterwards | both tabs | both tabs |
| Tunnel session | the same one | not told apart (several left from earlier MicroVMs) |

**Suspended for 23 minutes (0.5 GB, no tab open):** AWS had ended the tunnel's session while it was suspended (none
active). The reopened tab showed the app in 2.9 s and the edge had **started a new session**. The terminal check in this
run failed because the script closed an open terminal drawer; it was not repeated.

## 3. The remembered address

The function reads `good-until|endpoint|token` (about 920 of a value's 1024 bytes) from the store, and only if it is
missing or past calls the resolver once with `cf.fetch`. Good-until is the earlier of the token's 60 minutes and the
MicroVM's 8 hours, less 5 minutes. The resolver writes the record by invoking itself asynchronously.

`GET /` of the probe app through the whole path, 40 each, alternating (0.5 GB, awake):

| | median | 90th | slowest |
|---|---|---|---|
| With the record | **33 ms** | 39 | 44 |
| With the resolver (record skipped) | **111 ms** | 129 | 180 |

- **A cold resolver is slower than the function's limit** on `cf.fetch`: the first two requests got `503` (about 1.1 s
  each), the third passed. Its cold start took 1.0 to 1.4 s.
- **A wholly new MicroVM** was not timed again (464: median 8.1 s with a resolver).
- **The store is behind:** a deleted record was still read for about 45 s (a write by the resolver was seen after about 30 s).
  Meanwhile requests pass with the old record; after it, each asks the resolver (100 to 190 ms) until the new one is seen.
- **The record points at a MicroVM terminated early** (its good-until was 52 minutes off): requests were still answered for the first few
  seconds, then **every request got CloudFront's `502`** after about 3 s each, for as long as the test waited (90 s).
  A viewer-request function never learns of it, so **it heals only when good-until passes**: up to 55 minutes. When the
  record's good-until was rewritten to 20 s ahead by hand, the function saw it some 36 s later, then one `503` (the
  resolver started a new MicroVM), `200` 3 s after, and the store again 27 s after that. Nothing that rewrites the record
  on a termination was built.

## 4. The stopped EC2 machine

**Skipped.** Its condition was that the MicroVM cannot carry T3 Code with 2 tabs at any size up to 2 GB. It did at 1 GB
and 2 GB with no reload, and at 0.5 GB after reloads by hand.

## Every failure, in words

- `429` from the MicroVM endpoint, as above: the one product-side failure.
- `503` twice from the function on a cold resolver; `502` under a record of a terminated MicroVM.
- At 0.5 GB, the first navigation of the pairing run and two of three reloads were the white `Rate limit exceeded` page.
- **Mine, in the scripts:** the first terminal check toggled the drawer closed when it was already open, so its
  "no" answers in `results/tabs-512.json` and `suspend-512-long.json` are not the product's (the tabs runs were repeated
  with a check that waits for the drawn terminal: `tabs-512-again*.json`). `t3first-512.json` counted statuses twice;
  only its terminal result is used. Some multi-size runs were cut by my own timeouts and repeated.

## What was not tried

Sizes over 2 GB; X86; a client far from `us-east-1`; a browser other than Chromium; a real agent's work in T3 Code (no
provider set up: the terminal alone); uploads while refused; `retry` by the edge or CloudFront on a `429`; HTTP/3; caching
T3's hashed files at CloudFront (caching was off), which would change how many requests reach the MicroVM; more than one
MicroVM; a quota increase; a full 8 hours; anything that heals the record on a termination.

## Spend (limit $5)

An estimate. Session starts: about 8, at $0.05, $0.40. MicroVM time (about 5 hours across sizes), image builds and
snapshots, CloudFront, Lambda, the store's writes, S3, logs, Cognito: under $0.60. **In all about $1.**

## Removed

Removed and checked on 2026-12-15: the tunnel (deleted on its device), every MicroVM, the six images and their log
groups, the stacks `-front`, `-broker` and `-base`, the bucket's contents, the certificate's validation record, the
resolver's log group, the SSM activation (the node was already gone), and here the container, its image and the
temporary folder with both sign-ins and the secret. No stack, distribution, function, store, Lambda, MicroVM, image,
role, policy, record, certificate, user pool, bucket, table or log group of `zae-tunnel-proto-479` is left.

**Left:**

- The broker's KMS key, scheduled for deletion by CloudFormation, which goes on **2027-01-14**. Nothing while pending.
  The tag index still lists it, and the deleted user pool.
- The broker stack's and the resolver's code in the account's CDK bootstrap bucket, as after any deployment.
- Not of this run, and not touched: one Session Manager session of a `zae-tunnel-proto-broker` role that still shows
  `Connected`, started at 18:29 UTC, before this run's broker existed.
