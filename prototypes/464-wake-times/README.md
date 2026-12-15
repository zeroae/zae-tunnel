# Prototype for #464: how long does each candidate take from asleep to a visitor's first byte?

**THROWAWAY. Never merged. No product code changed.** Branch `prototype/464-wake-times`, off `wayfinder/453`.
Figures of 2026-12-15, `us-east-1`. The run was cut once by an expired AWS sign-in and finished after the owner signed in
again (the second part is marked "second part").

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

Remove (what was done is under "Removed"; everything was tagged `zae-tunnel-prototype=464` where it takes tags; names begin `zae-tunnel-proto-464`):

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
| b | Does a hibernated machine resume faster than it boots? | **No: it did not resume** (3 tries; see "Hibernation"). |
| c | Does a changing address behind a DNS name work as CloudFront's origin, and how soon? | **Yes.** The task wrote its public address into an A record (TTL 5) at `fargate.proto464.dev.zeroae.com` 0.5 s after it was RUNNING; CloudFront reached it at a **median 11.8 s (slowest 16.7) after the record was submitted**. The origin is `http-only` (CloudFront needs a certificate that names the origin for https; none here), so the secret header crosses the internet in clear. |
| d | Can a CloudFront Function send a MicroVM a visitor's page and a WebSocket, with endpoint and token from a KeyValueStore? | **Yes**, a `GET`, a `POST` and a WebSocket upgrade (the token in the header `X-aws-proxy-auth` works for the upgrade; the subprotocol form is not needed). `updateRequestOrigin` with `customHeaders` does it. |

### Wake times (the limit is 30 s)

| Candidate, way to wake | Wakes | Median | 90th | Slowest | Fastest | Notes |
|---|---|---|---|---|---|---|
| **EC2 stopped**, origin group | 20 | **16.0** | 18.3 | 31.0 | 13.9 | right after the sleep (first 5): median 15.7, slowest 27.7; after a wait (15): median 16.1, 90th 17.1, slowest 31.0 (one wake over 30 s, caused by a first session to the device that took 17 s). A first series of 13 before the cap (below) had a median of 15.1 and a 52.2 s first wake |
| EC2 **hibernated** | **0 of 3 tries** | does not come back | | | | see "Hibernation" |
| Fargate at zero, origin group | 18 of 20 | **46.1** | 66.4 | 79.2 | 37.4 | first 5: median 57.6, slowest 79.2; after a wait (13): median 39.3, 90th 47.9. Stopped at 18 by the sign-in; not repeated |
| Fargate, function + store | 4 | | | 121.6 | 91.4 | 91.8, 121.6, 91.4, 91.4. Not repeated |
| **MicroVM, a resume** | 20 | **1.5** | 1.7 | 2.0 | 0.6 | right after a suspend (first 5): 0.6 to 0.7; after 40 s suspended (15): 1.5 to 2.0. The tunnel's session survived every suspend |
| MicroVM, a wholly new one, **by the store** | 3 | | | 56.6 | 43.1 | 43.1, 51.8, 56.6 (the store's 27 to 30 s on top of 4 to 9 s of `run-microvm` and writes); 2 more failed on the session cap |
| **MicroVM, a wholly new one, by a resolver** (second part) | 20 | **8.1** | 11.3 | 13.2 | 3.9 | no store: the function makes its one network call, to a Lambda that lists the MicroVMs, starts one if none lives, and gives endpoint and token |

Skipped, as the owner decided for the second part: the rest of the Fargate series (18 wakes with a median of 46 s answer
it) and EC2 with the function (the store's delay answers it).

Parts of the EC2 stopped wake (20 wakes, median / slowest):

| Part | Median | Slowest |
|---|---|---|
| CloudFront noticing: the request to the waker's start (the origin group's one 1-second attempt, then the waker) | 1.1 | 2.0 |
| The wake call (`StartInstances`) | 0.7 | 0.9 |
| The call returns to process 1 of the machine beginning ("the start") | 6.3 | 8.3 |
| Process 1 to the program's start (systemd, network, Caddy) | 5.3 | 6.5 |
| The program's start to the first byte (poll gap of up to 0.25 s, and the first session to the device, 1.0 s) | 2.3 | 17.4 |

Parts of the Fargate wake (18 wakes, origin group): `UpdateService` returns to the task **created** a median
**28 s** (slowest 46); created to its address attached 5.6; created to the image pull starting **15.2**; the pull 2.3
(a 173 MB image); created to RUNNING **17.6**; RUNNING to the DNS change submitted 0.5; the change to the first byte
through CloudFront 11.8.

#### Hibernation (second part)

`stop-instances --hibernate` reached `stopped` in 8 s. On the start the kernel read the 138 MB image in 0.46 s, then the
network driver failed to restore (`ena ... pci_pm_restore returns -62` at +117 s) and the machine never answered a request:
first wake of the series, 140 s without a byte; the second hibernate stayed `stopping` for 12 minutes until
`stop-instances --force`; a third, watched alone, was dead after 2 minutes. Ubuntu 24.04 arm64 AMI (kernel 7.0.0-1021-aws),
`t4g.nano`, `ec2-hibinit-agent` with a 4 GB swap file, an encrypted 8 GB root. **It did not resume faster than a boot: it did
not resume.** Not tried: Amazon Linux 2023, another size.

#### The MicroVM, a resume, a new one, and the methods (second part)

- **A POST and a WebSocket upgrade as the request that finds it suspended** (resolver distribution): both are held by Lambda
  while it resumes and answered at once by the app: POST `200` in 2.35 s, upgrade `101` in 3.4 s (one request each).
- **As the request that finds none:** the function answers `503` at once (the resolver has started one), and the same request
  retried every 250 ms is answered: POST `200` after 3.1 s (5 tries), upgrade `101` after 4.5 s (7 tries). A caller that
  does not retry gets the `503` and nothing more.
- **Suspending under a WebSocket** (idle policy 60 s): a **quiet** open socket does not hold it up: it suspended after
  60 s without traffic and **the socket was closed, code 1006, as it did**; state `SUSPENDED` 9 s later; a new connection
  wakes it (the next request resumed it). With **17 bytes each 10 s** (an untouched T3 Code tab) the MicroVM stayed `RUNNING`
  for the 5 minutes and the socket stayed open. So any idle policy shorter than the app's own quiet needs the app to
  keep talking, or a client that reconnects.
- **The resolver** costs one Lambda call (0.13 to 0.3 s warm) on every request; a cold one is slower than the function's
  1-second limit, so the first request after a quiet hour gets a `503` (retry). It needs a newer `boto3` than the Lambda
  runtime has (1.45 as an asset): the runtime's own did not know `lambda-microvms`.

### The two ways to wake

- **Origin group, one attempt of 1 second:** works for a `GET` and costs 1.1 s (the 1-second attempt) before the waker
  runs. **It cannot take a `POST` at all:** CloudFront refuses to create a distribution whose origin group allows `POST`,
  `PUT`, `PATCH` or `DELETE` (`The parameter AllowedMethods cannot include POST, PUT, PATCH, or DELETE for a cached
  behavior associated with an origin group`), so a `POST` to it is a 403 from CloudFront whether the edge sleeps or not.
  A WebSocket upgrade is a `GET` and **does fail over**: to the sleeping machine it got the waker's `503` after 2.7 s
  and the machine was `running` 3 s later; the client must retry.
- **A CloudFront Function with a KeyValueStore:** takes any method, and a `POST` and a WebSocket went through to the awake edge.
  **How soon a change of the record is seen: 27 to 30 s, every time** (6 flips between `awake` 0 and 1, polling every
  200 ms; `results/kvs-propagation-ec2.jsonl`: 30.3, 27.4, 27.4, 27.0, 26.7, 27.9 s after the write returned; a write
  takes 0.4 to 1.5 s). A change of "asleep" is seen late too, so a sleeper must write it 30 s before it stops, and a waker that
  writes "awake" when the edge is up delays the visitor by 30 s: this way alone spends the whole limit, and in the
  Fargate run it came on top of a 55 s wake. A **new** MicroVM's endpoint and token take the same.
  To the **sleeping** machine (second part, `results/methods.jsonl`): a `POST` and a WebSocket upgrade both reach the waker
  by this way (`503` after 1.0 s each, machine started: the function runs for every method); by the origin group the `POST`
  is `403` from CloudFront in 0.07 s and **the machine is not started**.

| To the sleeping machine | Origin group | Function + store |
|---|---|---|
| `GET` | waker, `503` in 1.9 s, started | waker, `503` in 1.0 s, started |
| `POST` | `403` from CloudFront, **not started** | waker, `503` in 1.1 s, started |
| WebSocket upgrade | fails over: waker, `503` in 2.7 s, started | waker, `503` in 1.0 s, started |

### WebSockets through CloudFront to the device

- **A quiet one is ended after exactly 10 minutes** without a byte from the edge: closed with code 1006 at
  +600.2 s (`results/logs/ws-ec2.log`). AWS's quota is right, the blog's 60 seconds is not what happens here.
- **One with a message each 30 seconds stayed open for 2 hours 5 minutes** (125 minutes; 250 messages, 250 echoes, no
  close; `results/logs/ws-ec2-2h.log`). A first try of this was lost when the local process was killed at 40 minutes (80 echoes).
- **The edge's program restarting under a WebSocket** (a mistake of this run: Caddy was restarted to fix a header): both
  open sockets ended with **code 1001 (going away) after 125 s**, ending at the same time.
- **The machine stopped under an open WebSocket** (`stop-instances`, second part, `results/logs/ws-stop.log`): the socket
  was **closed with code 1001 (going away) 0.9 s after the call**, as the machine shut its programs down; a message sent
  after that went nowhere. No frame, no error before: a client must reconnect.
- **A MicroVM under a quiet WebSocket:** see "The MicroVM, a resume..." above (it suspends at its idle limit and the socket closes with 1006).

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

An edge that goes to sleep can leave its session to the device live at AWS (`describe-sessions` shows it `Connected`)
until the device's agent notices that its client is gone, about 20 minutes. The broker lets a user have **10 live
sessions**: `cap reached: you can have 10 live sessions: end one, or ask again in 1 minute`. In the first part three chains
(EC2, Fargate, MicroVM) ran at once, each waking about every 1.7 minutes, so the 14th EC2 wake, the 6th Fargate one and the
4th new MicroVM failed, and every one after it for as long as the old sessions lasted (`results/before-session-cap/`).
At the first failure `describe-sessions` listed exactly 10, the oldest 35 minutes old.

**Second part, told apart:** with the machine stopped by `stop-instances` under an open WebSocket, the session was live at
AWS 7 s before the stop and **0 live sessions at the next look, 26 s after the stop, and still 0 for 4 minutes**: the
orderly stop of the machine ends the session (the client's own end is not lost). So the leaked sessions of the first
part came from the other ways of stopping: a scale-in of Fargate, terminating or suspending a MicroVM (a suspended one
keeps its session on purpose), a forced stop. Not told apart between those three. Between the wakes of every series
the harness ended the live sessions (`endSessions` in `scripts/lib.mjs`).

### Cost, asleep and awake (against the price lists of 2026-12-10 and 2026-10-19)

| | Asleep | Awake, an hour |
|---|---|---|
| EC2 `t4g.nano`, stopped | **$0.64 a month** (8 GB gp3; a hibernated machine keeps its memory on the same disk, 8 GB is enough for 0.5 GB of memory) | **$0.0092** ($0.0042 machine, $0.005 public IPv4 address) |
| Fargate, 0.25 vCPU 0.5 GB ARM | **$0** (the image in ECR, 0.173 GB: $0.02 a month) | **$0.0149** (with the public IPv4 address) |
| MicroVM 0.5 GB ARM | a snapshot: memory and disk of it at $0.0001111 a GB-hour (about $0.05 to $0.08 a month for 0.6 to 1 GB) and the image at about $0.08 a GB-month; each suspend $0.0038 a GB, each resume $0.0015 a GB | **$0.0315** |
| CloudFront in front (all three) | a Function: $0.10 per million after 2 million free; KeyValueStore reads $0.03 per million after 2 million free; its API writes $1 per 1000; no price in AWS's file for a VPC origin or an origin group | |

## What surprised

- **The record of a KeyValueStore takes 27 to 30 s to be seen**, as steady as a clock. The way to wake that reads it
  cannot meet 30 s alone. The way round (one network call from the function, to a resolver Lambda) took a new MicroVM from
  43 to 57 s down to a median of 8.1 s.
- **A resume of a MicroVM is 0.6 to 2 s with the tunnel's session still open**, and it carried 25 to 33 MB/s. A quiet
  WebSocket does not keep it awake: it suspends and the socket dies (1006); 17 bytes each 10 s keep it awake.
- **Hibernation on a `t4g.nano` does not come back** (the network driver cannot restore).
- **Fargate: 28 s from `UpdateService` to a task being *created***, before any image pull.
- **The VPC origin's security group**: a rule for the VPC's block does not work; the managed group must be named.
- **A `POST` cannot go through an origin group at all**, awake or asleep.
- **The cap of 10 live sessions** and the sessions that outlive some ways of sleeping, but not an orderly stop of EC2.

## Removed (second part)

Removed, in this order, and checked after: the MicroVMs and the image `zae-tunnel-proto-464-edge2` (the first image was
deleted earlier), the stack `zae-tunnel-proto-464-microvm` (two distributions, two functions, the store, the resolver),
the Route 53 record `fargate.proto464.dev.zeroae.com`, the ECR images, the stack `-fargate`, the hand-made rule and policy on
the EC2 machine, the IPv6 additions to the VPC, the bucket's contents, the stacks `-ec2`, `-broker` and `-base`
(a first `destroy` of `-ec2` ended `DELETE_FAILED` on a Lambda `409` and passed when repeated), the log groups of the
MicroVMs and of the Lambdas, the device's registration in Systems Manager (the node `mi-0f94…` deregistered and its activation
deleted), and on this machine the agent, the test app, the Docker image and the temporary folder.

What the checks found afterwards: no stack, distribution, VPC origin, key-value store, function, Lambda, MicroVM, image,
cluster, repository, role, policy, record, bucket or log group of `zae-tunnel-proto-464` is left. The tag index
(`resourcegroupstaggingapi`) still listed ids of resources that no longer exist (terminated instances, an inactive task
definition, a deleted service and cluster, the deleted Cognito pool: it lags a day or so). **One thing is left, and cannot be
removed: the KMS key of the broker's signing, scheduled for deletion by CloudFormation, `PendingDeletion`, which goes on
2027-01-14.** It costs $0.00 while pending.

## Spend (limit $12)

An estimate; AWS's billing shows a day's spend only later. Session starts counted at $0.05 each, the first $0.05 at the
start: about 85 in the first part and 50 in the second (46 in `describe-sessions`' history since 16:50 UTC, plus the
tests), so about **$6.8**; compute, requests and storage (the EC2 machine about 9 hours of $0.0092, Fargate about 3 hours of
$0.0149, MicroVMs about 12 hours of $0.0315, CloudFront, Lambda, S3, ECR, logs): **about $0.9**. **In all about $7.7.**
