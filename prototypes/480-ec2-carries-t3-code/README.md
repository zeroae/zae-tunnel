# Prototype for #480: does a small stopped EC2 machine carry T3 Code, and wake for any request?

**THROWAWAY. Never merged. No product code changed.** Branch `prototype/480-ec2-carries-t3-code`, off
`prototype/479-microvm-carries-t3-code`. Measured on real AWS, `us-east-1`, 2026-12-15, from one machine.

> **NOT FINISHED.** The AWS sign-in expired during the run. Only measurement 1 was made, partly. Nothing was removed;
> see "What is left" at the end. The verdict is the owner's.

## What was built

```
Chromium ──https, __Host- cookie──▶ CloudFront + one function ──▶ VPC origin ──▶ t4g.nano: hyper edge (a client of the tunnel)
                                     │ store says awake, or the               ──▶ SSM session ──▶ Docker container here:
                                     │ visitor's 45 s "awake" cookie              zae-tunnel agent, T3 Code, test app, probe
                                     └─ else: origin = waker Lambda (function URL): StartInstances, poll the edge through
                                        CloudFront until it has a stream to the device, then 307 to the same URL + the cookie
```

- **Every method is carried by the `307`:** the browser sends the same method and body again, and the waker never
  forwards it. A WebSocket upgrade cannot follow a redirect: it gets `503` and the app reconnects.
- **Just started** (store still says asleep): the waker finds the machine up and answers `307` at once.
  **Just stopped** (the store says awake): not measured. A sleeper here writes "asleep", waits 35 s, then stops.
- The waker is a function URL with no AWS authorization, checking the secret. A second URL behind origin access control
  was deployed to check what a `POST` without a body hash gets; **not asked yet**.
- The secret is refused for, before anything, by the CloudFront function, and checked again by the waker and the edge.

## 1. The wake (partly measured)

Machine really `stopped`, request from Chromium. Seconds. Load of the measuring machine 21 to 35.

| Request | Completed | Median | Slowest | Past 30 s |
|---|---|---|---|---|
| `GET` navigation | 6 of 10 | 17.3 | 28.6 | 0 of the 6 |
| `POST` of a form, 100 KB | 7 of 10 | 15.0 | 26.2 | 0 of the 7; **each reached the app once and whole** |
| WebSocket from an open page | 2 of 5, and 1 pilot | 51.4 | 59.8 | all 3 (31.5, 51.4, 59.8) |

Parts, median / slowest:

| Part | `GET` | `POST` |
|---|---|---|
| Noticing (request to the waker's start) | 0.13 / 1.36 | 0.07 / 0.08 |
| `StartInstances` call | 0.74 / 0.85 | 0.75 / 0.84 |
| Call returns to the kernel's start | 5.3 / 6.2 | 6.0 / 6.5 |
| Kernel's start to the edge listening | 5.8 / 6.4 | 6.4 / 7.0 |
| Listening to a stream to the device | 3.8 / 16.6 | 2.0 / 11.9 |
| of which opening the session | 2.3 / 16.4 | 1.7 / 11.7 |
| Back to the app's first byte | 0.08 / 0.10 | 0.10 / 0.10 |

- **Slow wakes within the limit** (`GET` 28.6 and 25.1, `POST` 26.2) were the first session to the device taking 12 to 16 s.
- **WebSocket past 30 s: the cookie is lost.** Chromium did not keep the `Set-Cookie` of a failed WebSocket handshake
  (no cookie in the context afterwards), so each reconnect goes to the waker until the store's change is seen. The waker
  had the edge up at 13.9 s in the pilot and the socket opened at 31.5 s; in another, edge at about 17 s, socket at 59.8 s.

### The failures

- **4 `GET`, 1 `POST`: `502` after 58 s.** My waker's bug: its last health request could outlast the function's own 58 s.
- **2 `POST` and 2 WebSocket runs could not load their page, and 1 WebSocket run gave up after 120 s.**
- **Cause of the failing health checks, an inference:** 10 sessions of the broker's were `Connected` afterwards, the
  broker's limit a user. My edge did not end its sessions on SIGTERM, so each stop may have left one live until the agent
  gave up on it ("a session ended: its client was not heard from for too long", 15 times in the agent's log, against 24
  "a session is open"). The edge's log was not read. #464 saw an orderly stop end the session with `zae-tunnel connect`.
- Both bugs are fixed in the code here (`SIGTERM` closes the client; the health check is bounded); **neither is deployed
  or measured**.

Raw: `results/wake-{get,post,ws}.jsonl`, pilots `results/wake-pilot-*.jsonl`.

## Not tried

Two requests together; a request while stopping; the store saying awake for a stopped machine; the OAC check; a waiting
page (only the waker's `503` retry page exists); a `cf.fetch` status call for upgrades while the store says asleep (an
idea for the WebSocket case); measurements 2, 3 and 4 (the real thing, ten people, long sessions).

## How to run it

```sh
# build: pnpm install && pnpm build; cargo build --release -p zae-tunnel -p zae-tunnel-test-app; (cd edge && cargo build --release)
# cdk/node_modules: links to packages/zae-tunnel-cdk (and its aws-cdk-lib, constructs); work/node: npm i ws playwright-core
# work/secret, work/pw (openssl rand); work/waker: index.py with boto3[crt] for arm64 (pip --target)
scripts/cdk.sh deploy zae-tunnel-proto-480-{broker,base} --outputs-file ../work/base.json
# two sign-ins with scripts/signin.mjs into work/me and work/edge; set the user's password first
scripts/device.sh build && scripts/device.sh start && scripts/tunnel.sh 1
scripts/bundle.sh && scripts/deploy-edge.sh      # then add the VPC origin's group to the machine's, port 80
gcc -shared -fPIC -o work/nonetlink.so scripts/nonetlink.c
. scripts/env.sh; node scripts/wake.mjs <get|post|ws> <n> results/x.jsonl; node scripts/report.mjs results/x.jsonl
```

## Spend (limit $3)

An estimate: 24 session starts in the agent's log, $1.20; compute, CloudFront, Lambda, storage under $0.10.
**About $1.30**, plus what is left running.

## What is left (nothing was removed)

Sign in, then remove with `DEPLOYED.md`'s list, or resume.

- **The `t4g.nano` is RUNNING** (its edge answered at 04:29 UTC on 2026-12-16): $0.0042 machine + $0.005 public IPv4 =
  **$0.0092 an hour**, plus 8 GB gp3, $0.64 a month. Nothing here can stop it without AWS credentials.
- Up to 10 Session Manager sessions showed `Connected`; the agent's container is stopped. No session start costs anything more.
- Two registered managed instances in Systems Manager (the device's and the machine's own). If the account bills the
  advanced tier for the device's, $0.007 an hour (not checked).
- The stacks `-broker`, `-base`, `-edge` (VPC, VPC origin, distribution, function, store, two Lambdas, certificate,
  records, a KMS key at about $1 a month until scheduled for deletion). Idle cost only, beyond the above.
- Here: the stopped container `zae-proto480-device`, its image, `work/` (two throwaway sign-ins and the secret).
