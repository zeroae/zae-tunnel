# Prototype for #464: how long does each candidate take from asleep to a visitor's first byte?

**THROWAWAY. Never merged. No product code changed.** Branch `prototype/464-wake-times`, off `wayfinder/453`.
Figures of 2026-12-15, `us-east-1`. **This run stopped early: the AWS sign-in (SSO) ran out at 11:49 local while the
chains were running, so the rest was not run and nothing is removed yet. See "State when it stopped" below.**

## The question

From the request that finds the edge asleep to the first byte of the device's app, in a plain browser's terms (a
request through CloudFront to a public name), for each candidate that could be the *edge* of edge mode:

1. EC2 `t4g.nano`, stopped, and the same machine hibernated.
2. Fargate at zero tasks, ARM 0.25 vCPU, 0.5 GB.
3. A Lambda MicroVM, 0.5 GB on ARM (a resume, and a wholly new one).

The limit under test is **30 seconds** (map #453). The verdict is the owner's.

## What was built

```
visitor/measuring client ──https, secret header──▶ CloudFront ──▶ (the edge, if awake | the waker, if not)
                                                                   edge = Caddy + `zae-tunnel connect` (a client of the tunnel,
                                                                          signed in as one throwaway user, files copied in)
                                                                   ──▶ SSM session ──▶ `zae-tunnel agent run` on THIS machine ──▶ the test app
```

- **The broker** is the repository's `Broker` construct in its own stack with its own Cognito pool and one throwaway
  user (`cdk/app.ts`). **The device** is this machine: the repository's agent and test app, in a temporary folder
  (`scripts/device.sh`), nothing of the user's own.
- **The edge's program** (`edge/`) is the same everywhere: Caddy refuses every request without the long random
  `X-Proto-Secret` header *before it opens a stream*, and proxies the rest to the local port that
  `zae-tunnel connect <broker>/<tunnel> http:18090` opens. CloudFront's own function refuses first (403 at the edge of
  CloudFront); the origin checks again. The secret is `PROTO_SECRET` in the environment and in nothing committed.
  The sign-in is the 2 KB folder `zae-tunnel auth login` writes, copied into the machine, container and image.
- **The two ways to wake** (`cdk/ec2.ts`, `cdk/fargate.ts`): a distribution whose **origin group** is the edge first
  (one attempt, 1 second) then a **waker** (a Lambda function URL: `StartInstances` / `UpdateService`, answers 503 with
  its own timeline in `x-waker`); and a distribution whose **CloudFront Function** reads `awake` from a
  **KeyValueStore** and calls `selectRequestOriginById('edge' | 'waker')`.
- **The MicroVM** (`cdk/microvm.ts`, `edge/Dockerfile.microvm`): an image built on `al2023-1` from a Dockerfile
  (`FROM public.ecr.aws/ubuntu/ubuntu:24.04`, 512 MiB), run by `run-microvm`. A CloudFront Function reads `endpoint` and
  `token` from a KeyValueStore and calls `updateRequestOrigin({domainName, customHeaders:{'x-aws-proxy-auth': token}})`.
- **The measuring client** (`scripts/`): `probe` sends `GET /source/16` through CloudFront every 250 ms from the moment
  of the request until a `200` with 16 bytes (the test app's own content). `wake.mjs` and `mvm.mjs` put the candidate
  to sleep, wait until it is asleep, optionally wait, then start the clock. Parts come from the waker's own clock
  (`x-waker`), the edge's headers (`X-Zt-Boot`, when its process 1 began; `X-Zt-Proc-Start`), and ECS's task timestamps.
  All clocks are this machine's and AWS's, within tens of milliseconds.
- "Right after a sleep" means the wake began as soon as AWS said stopped / suspended; "after a wait" means 20 to 40
  seconds later. A series is 20 wakes; the first 5 are "right after".

## How to run, and remove it

```sh
# once: pnpm install; pnpm build (the CDK package); cargo build --release -p zae-tunnel -p zae-tunnel-test-app
# per run: sign in at the account (aws sso login --profile zeroae-code/ZAEPowerUserAccess), then
export PROTO_SECRET=$(openssl rand -hex 24) EDGE_URLS_FILE=<json from scripts/bundle.sh> BROKER=<broker url>
cd prototypes/464-wake-times/cdk
npx cdk deploy zae-tunnel-proto-464-{broker,base,ec2,fargate,microvm}   # eval "$(aws configure export-credentials --format env)" first:
                                                                         # the CDK app did not take the SSO profile directly
scripts/signin.mjs, scripts/device.sh start   # a throwaway sign-in and the device (this machine)
scripts/chain.sh ws | others | ec2             # the runs; results/*.jsonl, results/logs/*.log
node scripts/report.mjs                       # the tables
```

Remove (everything is tagged `zae-tunnel-prototype=464` where it takes tags; names begin `zae-tunnel-proto-464`):

1. Local: `scripts/device.sh stop <work dir> <repo root>` (the agent and the test app), the 2-hour `scripts/ws.mjs` if it
   still runs, `docker rmi proto464-edge`, the temporary folder.
2. MicroVMs: `aws lambda-microvms list-microvms`, `terminate-microvm` each; then `delete-microvm-image` for
   `zae-tunnel-proto-464-edge2` (the first, `-edge`, is deleted); delete the log group `/aws/lambda-microvms/zae-tunnel-proto-464-edge*`.
3. Fargate: `aws ecs update-service --desired-count 0`; delete the Route 53 record `fargate.proto464.dev.zeroae.com`
   (made by the task, not by CloudFormation); delete the images in the ECR repository (it has no empty-on-delete).
4. EC2: `aws iam detach-role-policy` of `AmazonSSMManagedInstanceCore` from the role
   `PowerUserPB-zae-tunnel-proto-464-ec2-edge` (added by hand to read logs); revoke the instance security group's
   ingress rule that names `CloudFront-VPCOrigins-Service-SG` (added by hand); the IPv6 test's additions to the VPC
   (its instances are terminated; delete security group `proto464-ipv6-test`, the `::/0` route, the
   subnet's IPv6 block, the VPC's IPv6 block; `aws s3 rm .../ipv6/`).
5. Empty the bucket `zae-tunnel-proto-464-base-bundle…` (`aws s3 rm --recursive`).
6. `npx cdk destroy zae-tunnel-proto-464-microvm zae-tunnel-proto-464-fargate zae-tunnel-proto-464-ec2 zae-tunnel-proto-464-base zae-tunnel-proto-464-broker`
   (a distribution and a VPC origin take 5 to 10 minutes each to go). The Lambda log groups `/aws/lambda/zae-tunnel-proto-464-*`
   are not in the stacks: delete them. The broker stack may hold a KMS key: it can only be **scheduled** for deletion.
7. List what is left: `aws resourcegroupstaggingapi get-resources --tag-filters Key=zae-tunnel-prototype,Values=464`, and by name
   `aws cloudformation list-stacks`, `aws cloudfront list-distributions`, `aws cloudfront list-vpc-origins`,
   `aws lambda list-functions`, `aws logs describe-log-groups --log-group-name-prefix /aws/lambda/zae-tunnel-proto-464`.

## Results

Times are seconds from the request that finds the edge asleep to the first byte of the test app's `/source/16`.
Every number below is from a file in `results/`.

### The early questions

| # | Question | Answer |
|---|---|---|
| a | Can a machine that reaches the internet by itself be CloudFront's VPC origin? | **Yes.** A `t4g.nano` with an automatic public IPv4 address in a public subnet (internet gateway, no NAT) was accepted as a VPC origin; the first creation took 9 minutes, an update of it a few. **One catch:** the instance's security group must allow the managed group `CloudFront-VPCOrigins-Service-SG` *by reference*; a rule for the VPC's whole address block did **not** work (504 at exactly the 1-second connect timeout; `tcpdump` on the machine saw no packet). That group exists only once the VPC origin does, so a template needs a second step. After it: 0.05 to 0.09 s to the edge. |
| c | Does a changing address behind a DNS name work as CloudFront's origin, and how soon? | **Yes.** The task wrote its public address into an A record (TTL 5) at `fargate.proto464.dev.zeroae.com` 0.5 s after it was RUNNING; CloudFront reached it at a **median 11.8 s (slowest 16.7) after the record was submitted**. The origin is `http-only` (CloudFront needs a certificate that names the origin for https; none here), so the secret header crosses the internet in clear. |
| d | Can a CloudFront Function send a MicroVM a visitor's page and a WebSocket, with endpoint and token from a KeyValueStore? | **Yes**, a `GET`, a `POST` and a WebSocket upgrade (the token in the header `X-aws-proxy-auth` works for the upgrade; the subprotocol form is not needed). `updateRequestOrigin` with `customHeaders` does it. |

### Wake times (the limit is 30 s)

| Candidate, way to wake | Wakes | Median | 90th | Slowest | Fastest | Notes |
|---|---|---|---|---|---|---|
| **EC2 stopped**, origin group | 13 (planned 20) | **15.1** | 19.3 | 52.2 | 14.1 | the 52.2 is the first wake: a session to the device that took 38 s (every other session 1.0 s). Wake 14 on failed for the reason in "The cap of 10 live sessions". Right after a sleep (first 5): median 15.1. After a wait (8): 15.0 |
| EC2 **hibernated** | **0** | | | | | not run |
| EC2 stopped, function + store | 0 | | | | | not run (the record's delay is measured below) |
| **Fargate at zero**, origin group | 18 of 20 | **46.1** | 66.4 | 79.2 | 37.4 | right after a sleep (first 5): median 57.6, slowest 79.2; after a wait (13): median 39.3, p90 47.9. the series stopped at the 18th when the credentials ran out |
| Fargate, function + store | 4 | | | 121.6 | 91.4 | 91.8, 121.6, 91.4, 91.4: the record's delay (27 to 30 s) twice over, see below |
| **MicroVM, a resume** | 20 | **1.5** | 1.7 | 2.0 | 0.6 | right after a suspend (first 5): 0.6 to 0.7. After 40 s suspended (15): 1.5 to 2.0. The tunnel's session survived every suspend (no new session) |
| **MicroVM, a wholly new one** | 3 (planned 20) | | | | | 43.1, 51.8, 56.6, with `run-microvm` 0.5 to 1.8 s, RUNNING 1.4 to 2.4 s later, the two writes to the store 1.8 to 3.6 s, and then the store's delay |

Parts of the EC2 stopped wake (13 wakes, median; the figures for the slowest in `results/before-session-cap/ec2-og.jsonl`):

| Part | Median | Slowest |
|---|---|---|
| CloudFront noticing: the request to the waker's start (the origin group's one 1-second attempt, then the waker) | 1.1 | 1.9 |
| The wake call (`StartInstances`) | 0.75 | 0.9 |
| The call returns to process 1 of the machine beginning ("the start") | 5.9 | 8.0 |
| Process 1 to the program's start (systemd, network, Caddy) | 5.0 | 5.8 |
| The program's start to the first byte (poll gap of up to 0.25 s, and the first session to the device, 1.0 s) | 2.0 | 38.3 |

Parts of the Fargate wake (18 wakes, origin group): `UpdateService` returns to the task **created** a median
**28 s** (slowest 46); created to its address attached 5.6; created to the image pull starting **15.2**; the pull 2.3
(a 173 MB image); created to RUNNING **17.6**; RUNNING to the DNS change submitted 0.5; the change to the first byte
through CloudFront 11.8. (`node scripts/report.mjs`.)

### The two ways to wake

- **Origin group, one attempt of 1 second:** works for a `GET` and costs 1.1 s (the 1-second attempt) before the waker
  runs. **It cannot take a `POST` at all:** CloudFront refuses to create a distribution whose origin group allows `POST`,
  `PUT`, `PATCH` or `DELETE` (`The parameter AllowedMethods cannot include POST, PUT, PATCH, or DELETE for a cached
  behavior associated with an origin group`), so a `POST` to it is a 403 from CloudFront whether the edge sleeps or not.
  A WebSocket upgrade is a `GET`; to a sleeping edge: **not run**.
- **A CloudFront Function with a KeyValueStore:** takes any method, and a `POST` and a WebSocket went through to the awake edge.
  **How soon a change of the record is seen: 27 to 30 s, every time** (6 flips between `awake` 0 and 1, polling every
  200 ms; `results/kvs-propagation-ec2.jsonl`: 30.3, 27.4, 27.4, 27.0, 26.7, 27.9 s after the write returned; a write
  takes 0.4 to 1.5 s). A change of "asleep" is seen late too, so a sleeper must write it 30 s before it stops, and a waker that
  writes "awake" when the edge is up delays the visitor by 30 s: this way alone spends the whole limit, and in the
  Fargate run it came on top of a 55 s wake. A **new** MicroVM's endpoint and token take the same.
  `POST` and upgrade to a *sleeping* edge by this way: **not run**.

### WebSockets through CloudFront to the device

- **A quiet one is ended after exactly 10 minutes** without a byte from the edge: closed with code 1006 at
  +600.2 s (`results/logs/ws-ec2.log`). AWS's quota is right, the blog's 60 seconds is not what happens here.
- **One with a message each 30 seconds** had 80 echoes at +40 minutes and was still open when the sign-in ran out; the
  2-hour result is in `results/logs/ws-ec2.log` once that run ends (it needs no AWS and ran on).
- **The edge's program restarting under a WebSocket** (a mistake of this run: Caddy was restarted to fix a header): both
  open sockets ended with **code 1001 (going away) after 125 s**, ending at the same time. A stop of the machine under a
  WebSocket: **not run**.
- **A MicroVM that suspends under a quiet WebSocket:** not run (`scripts/mvm-extra.mjs idle` does it).

### The rate a MicroVM carries (`results/mvm-rate.jsonl`)

One download of 10 MB ran at **28 MB/s**, one of 30 MB at **25 MB/s**, an upload of 10 MB at **33 MB/s**, each through
CloudFront with the MicroVM at 0.5 GB: ten times AWS's 2 MB/s (after a burst of 10 MB) in the quota page, and not slowed
after the burst. (The first, of 2 MB, took 3.1 s: the MicroVM was suspended and it resumed under it. A first byte after
a resume of 3 s there, 0.6 to 2 s in the series.) The 150 simultaneous connections and the 40 requests a second were not tried.

### IPv6: an edge with no public IPv4 address

**Yes, a session opens at `ssmmessages.us-east-1.api.aws` with the token AWS gave.** A `t4g.nano` in a dual-stack subnet
with no public IPv4 address (an IPv4 connection to the host timed out, as it should) connected over IPv6, got
`101 Switching Protocols`, sent `OpenDataChannel` with the token from `ssm:StartSession` and had 13 frames from the
device's agent in 6 s (`edge/ipv6-test.py`, run from user data; the console output). Over IPv4 from this machine the
same host and token work identically. Caveats: the answer's `StreamUrl` names `ssmmessages.us-east-1.amazonaws.com`, which has
**no IPv6 address**, so the client must swap the host (a small change of the product, not made here); a token must be used
within seconds of `StartSession` (one tried 30 s later got the upgrade and no frames); **the broker's own address
(`execute-api`) and `ssm.us-east-1.amazonaws.com` have no IPv6 address either**, so an IPv6-only edge could not reach the
broker as built (Cognito's host has one). The test did not call the broker or `ssm` from IPv6.

### The cap of 10 live sessions (not asked, and it mattered)

An edge that goes to sleep leaves its session to the device live at AWS (`describe-sessions` shows it `Connected`)
until the device's agent notices that its client is gone, about 20 minutes. The broker lets a user have **10 live
sessions**: `cap reached: you can have 10 live sessions: end one, or ask again in 1 minute`. Three chains (EC2, Fargate, MicroVM) ran at once, each waking about every 1.7 minutes, so the 14th EC2 wake, the 6th
Fargate one and the 4th new MicroVM failed, and every one after it for as long as the old sessions lasted
(`results/before-session-cap/`; the machine's `connect` logged the refusal each second at first). At the moment of
the first failure `describe-sessions` listed exactly 10, the oldest 35 minutes old. A real edge that wakes more than ten
times in 20 minutes would meet it. Whether the sessions of a stopped machine stay live because the client's
orderly end (systemd logged `Stopped.` at the stop) is lost at the stop, or because AWS lists them until the agent
gives up, was not told apart. The runs after this one end the sessions between wakes (`endSessions` in `scripts/lib.mjs`),
as an edge that ended them itself would, and so are fewer than three at a time.

### Cost, asleep and awake (against the price lists of 2026-12-10 and 2026-10-19)

| | Asleep | Awake, an hour |
|---|---|---|
| EC2 `t4g.nano`, stopped | **$0.64 a month** (8 GB gp3; a hibernated machine keeps its memory on the same disk, 8 GB is enough for 0.5 GB of memory) | **$0.0092** ($0.0042 machine, $0.005 public IPv4 address) |
| Fargate, 0.25 vCPU 0.5 GB ARM | **$0** (the image in ECR, 0.173 GB: $0.02 a month) | **$0.0149** (with the public IPv4 address) |
| MicroVM 0.5 GB ARM | a snapshot: memory and disk of it at $0.0001111 a GB-hour (about $0.05 to $0.08 a month for 0.6 to 1 GB) and the image at about $0.08 a GB-month; each suspend $0.0038 a GB, each resume $0.0015 a GB | **$0.0315** |
| CloudFront in front (all three) | a Function: $0.10 per million after 2 million free; KeyValueStore reads $0.03 per million after 2 million free; its API writes $1 per 1000; no price in AWS's file for a VPC origin or an origin group | |

## What surprised

- **The record of a KeyValueStore takes 27 to 30 s to be seen**, as steady as a clock. The way to wake that reads it
  cannot meet 30 s alone; the origin group can, for a `GET`, and cannot take a `POST`.
- **A resume of a MicroVM is 0.6 to 2 s with the tunnel's session still open**, and it carried 25 to 33 MB/s.
  Its snag is the wholly new one (43 to 57 s here, with 27 to 30 s of that being the store).
- **Fargate: 28 s from `UpdateService` to a task being *created***, before any image pull.
- **The VPC origin's security group**: a rule for the VPC's block does not work; the managed group must be named.
- **The cap of 10 live sessions** and sessions that outlive a sleeping edge.

## State when it stopped (READ BEFORE ANYTHING ELSE)

- **The sign-in expired at about 11:49 local (16:49 UTC).** Nothing could call AWS after it. I did not sign in.
- **Run before it:** the early questions; EC2 stopped (13 wakes, then the cap); Fargate origin group (18 of 20), function
  (4, then the cap); MicroVM resume (20) and new (3, then the cap); the store's delay (6); WebSockets (quiet one done,
  ping one at +40 min and running); IPv6; the MicroVM's rate.
- **Not run:** EC2 hibernated; EC2 stopped with the function; the rest of the Fargate function series, the MicroVM
  new series (17 more); a `POST` and an upgrade to a *sleeping* edge (`scripts/methods.mjs`); a stop under a WebSocket;
  a MicroVM suspending under a quiet WebSocket (`scripts/mvm-extra.mjs idle`); the 2-hour result (ran on, local).
- **Left in the account, and running:** stacks `zae-tunnel-proto-464-{broker,base,ec2,fargate,microvm}`; the EC2
  instance (running); possibly a Fargate task; MicroVMs (a running one suspends itself after 50 min idle, all end 8 h after
  they began) and the image `zae-tunnel-proto-464-edge2`; the Route 53 record; the manual changes listed under "Remove".
  They bill about $0.06 an hour together and nothing else. On this machine: the agent and the test app (device) and the
  2-hour WebSocket (ends by itself).
- **To finish:** sign in; `scripts/chain.sh ec2` (EC2 stopped 20, hibernated 20, function 8, the methods); the MicroVM new
  and idle runs; then remove everything above and list what is left.

## Spend (limit $12)

An estimate; AWS's billing does not show a day's spend until later. Session starts, each counted at $0.05 (the
first, $0.05 at the start): about 85 (the wake series, the tests, the IPv6 trials), **about $4.3**. Compute, requests
and storage so far (EC2 about 6 hours of $0.0092, Fargate about 3 hours of $0.0149, MicroVMs about 6 hours of $0.0315, 2
CloudFront distributions' requests, Lambda, S3, ECR, a log group): **about $0.5**. **In all about $4.8.** The runs that
remain would add about $4 (another 70 sessions, an hour of machines) and the 2-hour WebSocket nothing more.
