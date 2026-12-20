# What can AWS run that takes a WebSocket, sleeps when idle and wakes on a request? (issue #455)

Read on 15 December 2026, for [#455](https://github.com/zeroae/zae-tunnel/issues/455) on the map [#453](https://github.com/zeroae/zae-tunnel/issues/453). Prices come from AWS's Bulk Pricing API for us-east-1, downloaded that day (each file's publication date is given where it is used). Nothing was created in AWS. The only things run were reads of AWS's documentation and DNS lookups.

The map's limits, which this note measures each candidate against: nothing billed by the hour while the edge sleeps; about $1 a month added for a whole deployment; a visitor's first page within 30 seconds of a request to a sleeping edge; no load balancer in the first design; and the edge is a client of the broker (the map's Notes).

## Answer

Three candidates meet every limit on paper and are worth measuring. One more, a variant of the first, is worth a short test. Seven are ruled out by AWS's own pages.

- **A small EC2 machine that is stopped when idle** (`t4g.nano`) is the one the first conversation chose, and its prices hold. Asleep it costs its disk, **$0.64 a month** for 8 GB of gp3; awake it costs **$0.0092 an hour** ($0.0042 for the machine, $0.005 for the public IPv4 address that the session leg needs). The prices are as the conversation stated them. Nothing else about it is settled by a source. AWS publishes no start time for a stopped instance.
- **A Fargate service at zero tasks** costs nothing asleep and **$0.0149 an hour** awake (ARM, 0.25 vCPU, 0.5 GB, with a public IPv4 address), so $10.86 a month if it never slept. That matches the conversation. AWS publishes no start time either. Its weak point is the front: CloudFront's VPC origins take a load balancer or an EC2 machine, not a task, so a task needs a changing address and a DNS update in front of it.
- **A hibernated EC2 machine** is a variant of the first: the same prices, plus room on the disk for the RAM, and a resume instead of a boot. Whether it resumes faster than a boot, and whether the edge's open sessions survive it, only a measurement settles.
- **A Lambda MicroVM**, a service of June 2026, is the only one made to sleep and wake on a request: it suspends when no traffic comes, and AWS holds the next request while it resumes. It takes WebSockets. Asleep it costs its image, about $0.08 a month for each GB; awake **$0.0315 an hour** at its smallest size, over three times the EC2 machine. Three limits count against it: it lives 8 hours at most, sleep included, and then another starts at another address; a token must go with every request; and its smallest size carries 2 MB/s. Section 3.11 says how it might stand behind a public name.
- **Ruled out:** Lambda Web Functions (no WebSocket), App Runner (closed to new customers on 30 April 2026), Lightsail (bills a stopped instance), Lambda Managed Instances and API Gateway's WebSocket API (neither holds a connection to a device), ECS Managed Instances (more cost and more steps than EC2 for no gain here) and Bedrock AgentCore Runtime (it can carry a WebSocket and sleeps at no cost, but a visitor's plain browser cannot reach it, and a WebSocket ends after an hour). Section 3 says why.

Sections 3.11 and 3.12 were added on review, the same day: the first reading missed both services.

Three findings change the picture the first conversation drew.

1. **CloudFront reaches an EC2 machine by instance ID only through a VPC origin, and AWS's page says that machine sits in a private subnet.** The edge needs the open internet to reach AWS's session service, and a private subnet has none without a NAT gateway, which bills by the hour. Whether a machine with a public address in a public subnet works as a VPC origin is not written down. If it does not, the front becomes a custom origin at a changing public name, as the conversation proposed for Fargate. A VPC origin is also not offered on CloudFront's Free or Pro flat-rate plans.
2. **IPv6 does not reach the session leg.** The Systems Manager endpoints `ssm.us-east-1.api.aws` and `ssmmessages.us-east-1.api.aws` answer with IPv6 addresses today, but `StartSession` returns a `StreamUrl` on `ssmmessages.<region>.amazonaws.com`, which has none. An IPv6-only edge is unproven and likely to fail at that step. The conversation's hope of dropping the IPv4 charge stays a hope.
3. **The wake path has a 30-second trap built into CloudFront's defaults.** A request to a stopped origin waits up to 3 attempts of 10 seconds before CloudFront fails over to the Lambda that starts the machine.

What no source settles, and only a measurement can: how long each candidate takes from the start call to a first page; whether a stopped VPC-origin machine fails over quickly; whether a WebSocket upgrade is failed over at all; whether the edge can use a dual-stack endpoint for the session leg; and whether a machine in a public subnet can be a VPC origin.

## 1. How the candidates were chosen

The ticket names: a stopped EC2 machine, a Fargate service at zero tasks, a hibernated EC2 machine or one kept warm in a pool, ECS Managed Instances, Lambda Managed Instances, App Runner, Lightsail, Bedrock AgentCore Runtime, API Gateway's WebSocket API as a relay, and what is new in 2026. The first conversation's claims are in sections 3.10 to 3.15 and 5 of [the thread's digest](2026-12-01-self-hosting-t3-connect-thread.md).

What is new in 2026 and bears on the question, from AWS's announcements:

- CloudFront carries WebSockets to VPC origins, announced [1 May 2026](https://aws.amazon.com/about-aws/whats-new/2026/05/amazon-cloudfront-websockets-vpc-origins/), at no added cost for the WebSocket traffic.
- App Runner [closed to new customers on 30 April 2026](https://docs.aws.amazon.com/apprunner/latest/dg/apprunner-availability-change.html).
- Lambda Managed Instances [can scale to zero](https://docs.aws.amazon.com/lambda/latest/dg/lambda-managed-instances-scaling.html) and has [scheduled scaling](https://aws.amazon.com/about-aws/whats-new/2026/05/aws-lambda-managed-instances/) (May 2026).
- Bedrock AgentCore Runtime added [session endpoints](https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/runtime-session-endpoints.html), an authenticated URL to any port, path and WebSocket route inside a runtime session. The release notes list them as new in October 2026.
- Fargate gained [32 vCPU sizes](https://aws.amazon.com/about-aws/whats-new/2026/06/amazon-ecs-fargate-32vcpu) and [faster service autoscaling](https://aws.amazon.com/ru/about-aws/whats-new/2026/06/amazon-ecs-faster-autoscaling/) (June 2026, the second page in Russian). Neither changes the question.
- No 2026 announcement found changes how long an EC2 machine takes to start, and none adds an EC2 scale-to-zero. I searched AWS's What's New for the year and found none, which does not prove there is none.

## 2. The pieces every candidate shares

### 2.1 The front, without a load balancer

**Documentation.**

- CloudFront carries WebSocket "automatically", with the `AllViewer` origin request policy or the `Sec-WebSocket-Key` and `Sec-WebSocket-Version` headers forwarded ([CloudFront](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/distribution-working-with.websockets.html)).
- A WebSocket through CloudFront closes when no byte has come from the origin for **10 minutes** ([quotas](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cloudfront-limits.html)). The page gives no limit on how long it may stay open. The edge must send something at least every 10 minutes.
- A VPC origin may be an ALB, an NLB or **an EC2 instance** in a private subnet; the VPC needs an internet gateway, and CloudFront makes its own network interface in the subnet. It does not support gRPC or Lambda@Edge origin triggers. A dual-stack origin is possible ([VPC origins](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/private-content-vpc-origins.html)). No Fargate task is listed.
- VPC origins are on the Business and Premium flat-rate plans, and not on Free or Pro ([plans](https://aws.amazon.com/cloudfront/pricing/)). On pay-as-you-go pricing there is no such limit stated. The price list for CloudFront ([published 2026-10-19](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AmazonCloudFront/current/index.json)) has no line for VPC origins, so no hourly price for one is published there. Pay-as-you-go carries a free tier of 1 TB out and 10 million requests a month ([CloudFront pricing](https://aws.amazon.com/cloudfront/pricing/), as the thread stated).
- VPC origins exist in nearly every commercial region, and not in `use1-az3`, `usw1-az2`, `apne1-az3` and `cac1-az3` ([regions](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/private-content-vpc-origins.html)). AZ ids differ in name from the zone letters per account, so a stack must pick its subnet's zone by id.
- Origin failover (the way the thread proposed to wake a sleeping edge) happens only when the viewer's request is `GET`, `HEAD` or `OPTIONS`, on a chosen list of status codes (500, 502, 503, 504 among them). With a connection timeout of 10 seconds and 3 attempts, CloudFront can wait **30 seconds** before failing over; both are settable, 1 to 10 seconds and 1 to 3 attempts ([failover](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/high_availability_origin_failover.html), [origin settings](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/DownloadDistValuesOrigin.html)).

**Inference.**

- A stopped instance has no network interface that answers, so a request to it should time out and not be refused. If so, the wake path costs the connection timeout times the attempts, and the setting must be 1 attempt and a short timeout. Unverified.
- A WebSocket upgrade is a `GET`. Whether CloudFront fails it over to the waking Lambda, or ends it with an error the browser cannot tell from any other, is not documented. The thread assumed a WebSocket client simply reconnects; a visitor's first page is a plain `GET`, so the page's own request does the waking.

**What the owner needs to know from this.** The first design's front is CloudFront on pay-as-you-go pricing, with a VPC origin if that works with a public subnet and with a custom origin if not. A load balancer in its place is the fallback the map already keeps open.

### 2.2 The session leg: reaching AWS's session service without a NAT gateway or a paid endpoint

**Documentation and price list.**

- A public IPv4 address costs **$0.005 an hour** while in use; an idle one costs the same ([VPC price list](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AmazonVPC/current/us-east-1/index.json), published 2026-12-14). An interface endpoint costs $0.01 an hour per endpoint and $0.01 a GB; resource and tunnel endpoints $0.02 an hour. Each is an hourly price and so ruled out by the first limit. The NAT gateway's price is not repeated here; the thread already ruled it out and no line was needed to confirm that an hourly price is an hourly price.
- EC2 releases a stopped or hibernated instance's public IPv4 address and assigns a new one on start ([addressing](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/using-instance-addressing.html)). An Elastic IP stays and costs $0.005 an hour stopped. So an instance with an automatic public address costs nothing asleep for the address.
- Systems Manager documents dual-stack endpoints `ssm.<region>.api.aws`, `ssmmessages.<region>.api.aws` and `ec2messages.<region>.api.aws` for environments with only IPv6, and a `UseDualStackEndpoint` setting for the agent ([Systems Manager VPC setup](https://docs.aws.amazon.com/systems-manager/latest/userguide/setup-create-vpc.html), [IPv6 tutorial](https://docs.aws.amazon.com/systems-manager/latest/userguide/patch-manager-server-patching-iPv6-tutorial.html)).
- `StartSession` returns a `StreamUrl` of the form `wss://ssmmessages.<region>.amazonaws.com/v1/data-channel/<id>` ([API reference](https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_StartSession.html)).

**Measured, by DNS lookup on 2026-12-15 at 13:38 UTC** (`dig` for A and AAAA of each name; a lookup, not a connection):

| Name                                  | A record | AAAA record |
| ------------------------------------- | -------- | ----------- |
| `ssm.us-east-1.amazonaws.com`         | yes      | **none**    |
| `ssmmessages.us-east-1.amazonaws.com` | yes      | **none**    |
| `ec2messages.us-east-1.amazonaws.com` | yes      | **none**    |
| `ssm.us-east-1.api.aws`               | yes      | yes         |
| `ssmmessages.us-east-1.api.aws`       | yes      | yes         |

**Inference.** Whether an SSM client library can be told to use the `.api.aws` names for `StartSession`, and whether it then rewrites the `StreamUrl`, decides if an IPv6-only edge works. The documented dual-stack setting is for the agent, not the client. So an edge with an IPv4 address while it runs, at $0.005 an hour, is the safe assumption, and an IPv6-only edge one measurement away. The thread's remark that SSM's IPv6 support was unverified stands, with the added fact that the default `StreamUrl` name has no IPv6 address.

**Where the machine is.** An instance with a public address in a public subnet reaches the session service for free. A VPC origin's page says "private subnet" and names no way to reconcile the two. If the subnet is private, outbound traffic needs a NAT gateway or an endpoint. If the page means only that the origin is not reachable from the internet except through CloudFront (a security group does that in a public subnet), a public subnet works. The page does not say. This is the first thing to measure for the EC2 candidates.

## 3. The candidates

Prices are us-east-1, on demand, from the price lists named. A month is 730 hours.

| Candidate                  | Asleep                    | Awake, an hour                                        | Wake call                                          | Meets the limits on paper?                                             |
| -------------------------- | ------------------------- | ----------------------------------------------------- | -------------------------------------------------- | ---------------------------------------------------------------------- |
| EC2 `t4g.nano`, stopped    | $0.64 a month (8 GB)      | $0.0092                                               | `ec2:StartInstances`                               | Yes, if a public subnet can be the VPC origin                          |
| EC2 `t4g.nano`, hibernated | about $0.64 a month       | $0.0092                                               | `ec2:StartInstances`                               | Yes, same condition; resume time unknown                               |
| EC2 in a warm pool         | same as stopped           | same                                                  | Auto Scaling raises desired capacity               | Adds Auto Scaling for nothing the first design needs                   |
| Fargate, zero tasks        | $0                        | $0.0149                                               | `ecs:UpdateService` (desired count 1)              | Yes on cost; no VPC origin, so a changing public address and DNS       |
| ECS Managed Instances      | none while empty          | $0.0188 at least                                      | task start, which launches an instance             | No: starts an instance and a task; smallest type listed is `t4g.small` |
| Lambda Managed Instances   | none, at zero             | EC2 plus fee                                          | `Invoke`                                           | No: no way to hold a connection                                        |
| App Runner, paused         | none                      | n/a                                                   | `ResumeService`                                    | No: closed to new customers                                            |
| Lightsail instance         | full price, stopped       | n/a                                                   | n/a                                                | No: bills while stopped                                                |
| Bedrock AgentCore Runtime  | none, no session          | about $0.0085 at 0.5 GB of memory, CPU only when used | an invoke that starts a session                    | Not for the first design; the front problem below                      |
| Lambda MicroVM, 0.5 GB     | about $0.08 a GB of image | $0.0315                                               | a request while suspended; `RunMicrovm` after that | Yes, if CloudFront can be pointed at it with its token                 |
| Lambda Web Functions       | none                      | by request, active CPU and memory                     | a request                                          | No: no WebSocket                                                       |
| API Gateway WebSocket API  | none                      | $0.25 a million connection minutes                    | n/a                                                | No: holds no session; see below                                        |

### 3.1 EC2, stopped when idle

**Prices** ([EC2 price list](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AmazonEC2/current/us-east-1/index.json), published 2026-12-14; [VPC price list](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AmazonVPC/current/us-east-1/index.json), 2026-12-14):

- `t4g.nano`, 2 vCPU, 0.5 GiB: $0.0042 an hour. `t4g.micro` (1 GiB): $0.0084.
- gp3 storage: $0.08 a GB-month, so 8 GB is $0.64. Snapshot storage: $0.05 a GB-month.
- Public IPv4: $0.005 an hour, in use.
- Awake: $0.0092 an hour, $6.72 a month if it never slept. Asleep: $0.64 a month.

All as the thread stated. A stopped instance is not billed for usage, only its volumes ([stop and start](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/Stop_Start.html), and the warm pool page below). Each start bills at least one minute.

**Start.** `StartInstances`. The instance goes through `pending`, "typically migrated to a new underlying host computer and assigned a new public IPv4 address" ([stop and start](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/Stop_Start.html)). AWS publishes no duration. A search of AWS's documentation and blogs found no benchmark for a stopped instance or for a hibernate resume. The thread said "seconds to tens of seconds"; no source backs the number.

**WebSocket.** The edge program (Caddy and the session broker) holds it; the limit is CloudFront's 10-minute idle close (2.1) and the session's own limits in [the session behaviour note](2026-12-04-aws-session-behaviour.md). EC2 imposes none.

**Patching.** The owner's: the AMI and its updates. The thread proposed Amazon Linux 2023 with automatic updates; a machine asleep most of the day patches only while awake. This is for the "Keeping the edge up to date" ticket.

**Regions.** Every region has EC2. The VPC-origin region list in 2.1 applies to the front.

**CPU credits.** The thread's note stands: `t4g` runs in "unlimited" credit mode by default, which can add a charge under sustained load. Not re-checked here.

### 3.2 EC2, hibernated

**Documentation** ([hibernation](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/Hibernate.html), [prerequisites](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/hibernating-prerequisites.html)):

- Not billed for the instance while hibernated, nor for the transfer of RAM to disk; billed for EBS storage "including storage for the RAM contents".
- `T4g` is on the supported list, with an AL2023 Arm AMI released July 2024 or later. Linux RAM must be under 150 GiB. The root volume must be EBS, encrypted, and "large enough to store the RAM contents". The public IPv4 address is released on hibernate and a new one assigned on start.
- Hibernation must be turned on when the instance is launched.

**Inference.** `t4g.nano` has 0.5 GiB of RAM ([price list](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AmazonEC2/current/us-east-1/index.json)), so the disk grows by about 0.5 GiB over a plain stop: roughly the same $0.64 a month with an 8 GB disk if it has room. What it buys: the processes (Caddy, broker, certificates in memory) come back as they were, with no boot. What it costs: the SSM sessions and TCP connections the edge held do not survive, since the other ends have moved on; the edge must reopen them either way. A hibernated machine also resumes with a clock and a public address that have changed. Whether resume is faster than boot is **not published and not known**.

### 3.3 EC2 kept warm in a pool

**Documentation** ([warm pools](https://docs.aws.amazon.com/autoscaling/ec2/userguide/ec2-auto-scaling-warm-pools.html)): an Auto Scaling group can hold instances `Stopped`, `Hibernated` or `Running` in a warm pool. Stopped costs only "the volumes that you use and the Elastic IP addresses attached"; hibernated costs the same, RAM storage included. Running is billed as running, and AWS "highly discourages" keeping instances running.

**Inference.** A stopped or hibernated warm pool is the same bill as 3.1 or 3.2, with Auto Scaling doing the starting. It brings a launch template, a group and its scaling calls, and in return the deploy and replacement story of an Auto Scaling group (relevant to "keeping the edge up to date" and "more than one edge"). It adds no cost and no speed that 3.1 does not have. Not worth measuring on its own; the specs may choose it later for replacement.

### 3.4 Fargate, zero tasks

**Prices** ([ECS price list](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AmazonECS/current/us-east-1/index.json), published 2026-12-10): Fargate ARM $0.03238 per vCPU-hour and $0.003560 per GB-hour. The smallest task, 0.25 vCPU and 0.5 GB, is $0.009875 an hour, with a public IPv4 address $0.014875 ($10.86 a month always on). Asleep: nothing. As the thread stated. Nothing is stored between runs: the thread's point about the disk (TLS certificate, caches) holds, and a task starts from its image.

**Start.** ECS service scaling to zero is documented: a minimum capacity of 0 with target tracking ([service auto scaling](https://docs.aws.amazon.com/AmazonECS/latest/developerguide/service-auto-scaling.html)). That path scales out only after a CloudWatch data point arrives, so a request cannot use it to wake the service; the wake call is `UpdateService` with a desired count of 1, from a Lambda. AWS publishes **no start time**. What it says: the start time "correlates directly to the time it takes to pull the container images" ([decision guide](https://docs.aws.amazon.com/decision-guides/latest/decision-guides/fargate-or-lambda.html)); lazy loading with SOCI helps images over 250 MiB and "may even slow down" small ones ([containers blog](https://aws.amazon.com/blogs/containers/under-the-hood-lazy-loading-container-images-with-seekable-oci-and-aws-fargate/)). The thread's "tens of seconds" has no source.

**Front.** No VPC origin takes a task (2.1). The task has a public address that changes each run. The thread's way: an EventBridge rule on the task's state change triggers a Lambda that points a Route 53 name at the new address, CloudFront uses that name as a custom origin, and the container holds a certificate for the name. That is three moving parts the EC2 machine does not need, and a DNS TTL during which a stale address can answer. None is new in 2026; the map's note that no source names a Fargate task as a VPC origin without a load balancer holds.

**Session leg.** A task with a public IPv4 address reaches the session service. Fargate IPv6 and dual-stack support was not checked.

**Patching.** None for the operating system; AWS retires tasks, and since January 2026 the operator can set [weekly windows for the retirement](https://www.amazonaws.cn/en/new/2026/amazon-ecs-enables-you-to-define-weekly-event-windows-for-scheduling-task-retirements-on-amazon-fargate/). The owner of the image patches it.

**Regions.** Fargate is in the regions of ECS; the front's regions are CloudFront's. Not tabulated.

### 3.5 ECS Managed Instances

**Documentation** ([overview](https://docs.aws.amazon.com/AmazonECS/latest/developerguide/ManagedInstances.html)): ECS runs your tasks on EC2 instances that it provisions and patches. It starts draining an instance after **14 days** and replaces it. It looks for idle instances and ends them while keeping a service's minimum number of tasks.

**Prices** (ECS price list): the fee per hour is on top of EC2's, and the smallest listed instance types are `t3.small` ($0.002496) and `t4g.small` ($0.002016); no `nano` or `micro` has a fee line. `t4g.small` is $0.0168 an hour, so $0.0188 with the fee, before a public address.

**Inference.** Asleep it costs nothing, since an empty cluster has no instance. A request would start a task, which starts an instance (EC2 launch time), then pulls an image (Fargate's wait, plus a launch). Two slow steps in series for a machine twice the size of `t4g.nano`, and an instance that AWS replaces every 14 days anyway. The one gain, patching done by AWS, is also what Fargate gives with fewer steps. Rule out on cost and on number of steps; no measurement worth its share of the $20.

### 3.6 Lambda Managed Instances

**Documentation** ([overview](https://docs.aws.amazon.com/lambda/latest/dg/lambda-managed-instances.html), [scaling](https://docs.aws.amazon.com/lambda/latest/dg/lambda-managed-instances-scaling.html)): Lambda functions on EC2 instances in your account, with a management fee. The default minimum is 3 execution environments across zones; setting the minimum to 0 lets it stop all of them when idle, and it starts one again on invocation. Instance charges continue until termination completes, "which typically takes a few minutes". Memory starts at 2 GB. The management fee for `m8g.large` is $0.01347 an hour ([Lambda price list](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AWSLambda/current/us-east-1/index.json), published 2026-12-10); the EC2 price is on top.

**Why ruled out.** The documentation describes event functions that are invoked. It describes no inbound socket, and no page offers a WebSocket server on Lambda; the function is reached through an invoke call. AWS's pattern for a WebSocket with Lambda is an API Gateway WebSocket API that calls the function once per message ([API Gateway routes](https://docs.aws.amazon.com/apigateway/latest/developerguide/apigateway-websocket-api-routes-integrations.html)). The map's note that "nothing announces a Lambda that takes a WebSocket itself" holds. Absence of a page is not proof that none exists. The edge would also have no way to keep a session open between invocations.

### 3.7 App Runner

**Documentation.** A paused service goes to zero compute and billing stops, and resume deploys the last version ([pausing](https://docs.aws.amazon.com/apprunner/latest/dg/manage-pause.html)); the pages disagree on whether the domain survives, as they say "retains" in one place and "remains the same" in another, but never "new" for a pause. Prices exist ($0.064 per vCPU-hour, $0.007 per GB-hour, [App Runner price list](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AWSAppRunner/current/us-east-1/index.json), 2026-09-11).

**Rule out.** "AWS App Runner is no longer open to new customers" since 30 April 2026, and "we do not plan to introduce new features" ([availability change](https://docs.aws.amazon.com/apprunner/latest/dg/apprunner-availability-change.html)). A deployment of zae-tunnel in a new account could not use it. AWS points to ECS Express Mode, which makes "an Application Load Balancer" as part of its stack, so it is out of the first design.

### 3.8 Lightsail

**Documentation.** "Lightsail instances and managed databases incur charges until they are deleted. These resources accrue charges even when they are in the stopped state" ([billing FAQ](https://docs.aws.amazon.com/lightsail/latest/userguide/amazon-lightsail-frequently-asked-questions-faq-billing-and-account-management.html)). The smallest plan is $5 on the pricing page. **Rule out**: an hourly charge while asleep. (The Lightsail for Research exception, a lower rate while stopped, is a different product.)

### 3.9 Bedrock AgentCore Runtime

The strangest fit, and the one the thread could not have known: AgentCore Runtime is serverless compute that bills only for a session, takes WebSocket and, since October 2026, any HTTP path.

**Documentation.**

- **Compute.** microVMs "serverless, consumption-based"; billed per second for CPU and memory used, 1 second minimum, 128 MB minimum memory; "CPU scales to zero during I/O wait" and idle memory is reclaimed after 120 seconds in the second runtime version ([pricing page](https://aws.amazon.com/bedrock/agentcore/pricing/)). Prices ([AgentCore price list](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AmazonBedrockAgentCore/current/us-east-1/index.json), published 2026-11-30), second version, ARM: $0.1276 per vCPU-hour and $0.0169 per GB-hour. A session holding 0.5 GB with no CPU in use is about $0.0085 an hour. Data transfer is "at standard EC2 rates". Container images are stored in ECR, billed separately.
- **Asleep.** A session ends after the idle timeout (default 900 seconds, 60 to 28,800) or after a maximum lifetime (default and maximum 8 hours); the next call with the same session ID starts a new microVM ([lifecycle](https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/runtime-lifecycle-settings.html)). With no session there is no charge; the runtime itself is not billed by the hour.
- **Start.** A call to `InvokeAgentRuntime` or the WebSocket stream, with a new session ID. AWS says only "predictable, fast session initialization"; **no duration is published**. New session creation is limited to 25 a second per account.
- **WebSocket.** `wss://bedrock-agentcore.<region>.amazonaws.com/runtimes/<arn>/ws`, authenticated by a pre-signed SigV4 URL or an OAuth bearer token, which a browser may send in the `Sec-WebSocket-Protocol` header ([WebSocket guide](https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/runtime-get-started-websocket.html)). Message activity, pings included, resets the idle timer.
- **Limits** ([quotas](https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/bedrock-agentcore-limits.html)): streaming and WebSocket connections last at most **60 minutes**; one microVM takes 150 plus 50 per vCPU concurrent connections; 250 frames a second per connection; a frame of 64 KB there, while the WebSocket guide says 32 KB (the two pages disagree).
- **Session endpoints** ([page](https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/runtime-session-endpoints.html)): an HTTPS URL for one session that keeps the method, path, query and body, selects a port by a hostname prefix (`8081--<id>.<service-domain>`), carries WebSocket and streamed responses, and requires credentials on **every request and every WebSocket handshake**. A WebSocket client "that can supply authentication headers" is needed. The URL is returned in a response header of an invoke call. The application sees an internal `Host`, with no `X-Forwarded-Host`.
- **Reach out.** In public network mode a runtime has internet access; in a VPC it needs a NAT gateway to reach the internet ([VPC page](https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/agentcore-vpc.html)). So a public-mode runtime could open sessions to the session service. Not tested.
- **Regions.** A subset: the second runtime version (ARM) is missing in several of the regions in [AgentCore's table](https://docs.aws.amazon.com/bedrock-agentcore/latest/devguide/agentcore-regions.html), and the account's active-session quota is 5,000 in us-east-1 and us-west-2, and 2,500 elsewhere.
- **Patching.** None by the operator for the operating system; the container image is theirs.

**Inference, and why it does not fit the first design.**

- The visitor must reach `https://<public name>/` in a plain browser. A session endpoint is on AWS's domain, per session, and every request needs a signature or a token that a plain browser holds none of. A front that adds a token (a CloudFront function with a stored token, refreshed by a scheduled job) has no source and would have to be built; the per-session hostname would have to be written into CloudFront each time. CloudFront origin access control signs for S3, Lambda function URLs and a few others, not for AgentCore. So AgentCore cannot be the edge a visitor's browser reaches.
- A WebSocket ends after 60 minutes, short of "for hours". The app's own client reconnects; whether T3's does is a fact about T3, not AWS.
- Its real interest is that its sign-in is an OAuth authorizer that can name a JWT issuer, which is what the map's issuer already is. That makes it a different design (the visitor's browser talks to AgentCore's own host after signing in), not an edge behind a public name.

**Verdict.** Not for the first design. Worth one line in the specs as an alternative shape to name and set aside.

### 3.10 API Gateway's WebSocket API as a relay

**Documentation** ([quotas](https://docs.aws.amazon.com/apigateway/latest/developerguide/apigateway-execution-service-websocket-limits-table.html), [price list](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AmazonApiGateway/current/us-east-1/index.json), published 2026-12-10): a connection lasts at most **2 hours** and closes after **10 minutes** idle; frames 32 KB, messages 128 KB; 500 new connections a second. $0.25 a million connection minutes and $1 a million messages. No hourly price. The thread's numbers (2 h, 10 min, 128 KB, 32 KB) all check out.

**Why ruled out.** API Gateway turns each message into a route and an integration call; the integration timeout is at most 29 seconds. Nothing in it holds a session to a device, so something else must hold it, which is the edge this ticket looks for. It could sit between CloudFront and a sleeping edge to hold the visitor's connection while the edge wakes, but then the edge is still an always-needed compute, and the visitor's WebSocket is capped at 2 hours with 128 KB messages, which a streaming app can exceed. No fit as the edge.

### 3.11 Lambda MicroVMs

**Documentation.**

- **What it is.** A Firecracker virtual machine with Amazon Linux 2023, started from a snapshot of a container image whose program is already running ([core concepts](https://docs.aws.amazon.com/lambda/latest/dg/microvms-how-it-works.html)). [Announced on 22 June 2026](https://aws.amazon.com/about-aws/whats-new/2026/06/aws-lambda-microvms) in five regions; on 2026-12-15 the price lists of 21 regions had a price for it.
- **Sleeping and waking.** An idle policy suspends it after a set time with no traffic through its endpoint. With `autoResumeEnabled`, "Lambda holds the inbound request while the resume completes", then delivers it. A program can act on its own suspend and resume through hooks ([running MicroVMs](https://docs.aws.amazon.com/lambda/latest/dg/microvms-launching.html)). AWS says "near-instant" and publishes no duration.
- **Life.** 8 hours at most, "including both running and suspended time", and not adjustable ([quotas](https://docs.aws.amazon.com/lambda/latest/dg/gettingstarted-limits.html#microvms-quotas)). After that it is gone, and `RunMicrovm` makes another, with another endpoint.
- **The way in.** Each has an HTTPS endpoint of its own that takes HTTP/1.1, HTTP/2, WebSockets and server-sent events. Every request needs a token in the header `X-aws-proxy-auth`, or in a WebSocket's subprotocols; "there is no unauthenticated access option" ([networking](https://docs.aws.amazon.com/lambda/latest/dg/microvms-networking.html)). A token lasts 60 minutes at most ([`create-microvm-auth-token`](https://docs.aws.amazon.com/cli/latest/reference/lambda-microvms/create-microvm-auth-token.html)).
- **The way out.** Public internet by default, with no VPC, NAT gateway or address to pay for (the same page).
- **Limits at the smallest size** (0.5 GB and 0.25 vCPU, rising to 2 GB and 1 vCPU under load): 2 MB/s through the endpoint, requests and responses together, after a burst of 10 MB; about 150 connections at once. AWS gives 40 requests a second for a peak of 4 vCPU, and no figure for 1 vCPU ([quotas](https://docs.aws.amazon.com/lambda/latest/dg/gettingstarted-limits.html#microvms-quotas)).
- **Patching.** AWS publishes the base image, and the operator builds an image of their own on it. Whether a new base reaches an image without a rebuild was not read.

**Prices** ([Lambda price list](https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AWSLambda/current/us-east-1/index.json), published 2026-12-10, ARM): $0.0000276944 a vCPU-second and $0.0000036667 a GB-second, so **$0.0315 an hour** for 0.25 vCPU and 0.5 GB, $23 a month if it never slept. Snapshot storage $0.0001111 a GB-hour, $0.08 a GB-month. Each suspend writes a snapshot at $0.0038 a GB, and each start or resume reads one at $0.0015 a GB.

**Inference.**

- **Behind a public name.** A CloudFront Function may give a request another origin `domainName` and add `customHeaders` ([origin helpers](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/helper-functions-origin-modification.html)). So it could read the current MicroVM's endpoint and token from a KeyValueStore, and send a visitor there with a plain browser. Something must then write both at each new MicroVM, and a fresh token within each hour. Nobody has shown this working, with a WebSocket above all. The same idea might serve AgentCore (3.9), which its 60-minute WebSocket still rules out.
- **A sleep of more than 8 hours** ends in a new MicroVM and not in a resume, so the wake after a night has the longer path: the waker runs, `RunMicrovm` answers, and the record in CloudFront changes.
- **WebSockets end** at 8 hours at the latest. Whether an open and quiet one counts as no traffic, so that the MicroVM suspends under it, is not said; AWS's troubleshooting page answers "connections dropping" with "idle timeout triggered".
- **The fixed ground holds.** The token lets CloudFront reach the edge, and gives the edge nothing at the broker. A snapshot is shared by every MicroVM of an image, so a key made while the image is built would be shared too: the edge must make its keys after it starts.

**Verdict.** Measure it. It is the only candidate that may wake in about a second, and it has no operating system to keep; against that stand its price awake, its 2 MB/s and the moving endpoint.

### 3.12 Lambda Web Functions

Ordinary HTTP servers on Lambda, in Node.js or Python, that scale to zero and take several requests at once ([overview](https://docs.aws.amazon.com/lambda/latest/dg/web-functions.html)). **Ruled out** for the edge: "Lambda does not support WebSocket upgrades" ([networking](https://docs.aws.amazon.com/lambda/latest/dg/web-functions-networking.html)). They bear on Lambda mode ([#49](https://github.com/zeroae/zae-tunnel/issues/49)), which needs no WebSocket.

## 4. What the owner might care about in how they compare

| Question                                        | EC2 stopped / hibernated                                   | Fargate at zero                                                               |
| ----------------------------------------------- | ---------------------------------------------------------- | ----------------------------------------------------------------------------- |
| Cost asleep                                     | $0.64 a month, a disk                                      | $0                                                                            |
| Cost awake, an hour                             | $0.0092                                                    | $0.0149                                                                       |
| Share of the $1 a month asleep                  | 64%                                                        | 0%                                                                            |
| What the thread's preference (D9, Fargate) gets | An operating system to patch                               | No operating system; an image to rebuild                                      |
| Front                                           | A VPC origin by instance ID, if a public subnet is allowed | A custom origin at a changing name, with DNS updates and a certificate for it |
| Wake                                            | `StartInstances`, then Caddy and the broker                | `UpdateService`, then an image pull                                           |
| State kept across sleeps                        | The disk (certificate, config); RAM too if hibernated      | Nothing                                                                       |
| A source for the start time                     | None                                                       | None                                                                          |

The conversation's decision tension, the owner's Fargate preference against the assistant's EC2 recommendation, comes down to patching versus the front. Fargate needs more parts at the front and none at the operating system; EC2 needs fewer parts at the front and an operating system. The note does not decide.

## 5. Recommendation: what to measure, and what rules out the rest

**Measure first** (in the map's $20, one stack each, removed before the ticket closes, as the Notes require):

1. **EC2 `t4g.nano`, stopped and started, behind CloudFront.** Measure, in this order: (a) whether a machine with an automatic public IPv4 address in a public subnet can be a VPC origin; (b) time from `StartInstances` to the first byte of a first page through CloudFront, split into the instance's boot, Caddy and the broker, and a session to a device; (c) how long a request to the stopped origin waits before failover, at 1 attempt and a 1-second timeout and at the defaults; (d) whether a WebSocket upgrade fails over to the wake Lambda or only the plain `GET` does; (e) a WebSocket held past 10 minutes, with the edge sending nothing and then sending; (f) whether the edge's session client can use `ssm.<region>.api.aws` and `ssmmessages.<region>.api.aws` over IPv6, and whether the `StreamUrl` it gets works without an IPv4 address. If (a) fails, repeat with a custom origin at the instance's public name and a Route 53 record the wake Lambda updates.
2. **The same machine, hibernated.** Only the resume: time to a first page, and what the edge's sessions do after it. Cheap to add to run 1, since the machine is the same size and only the launch and stop calls differ.
3. **Fargate at zero tasks, ARM 0.25 vCPU.** Time from `UpdateService` to a first page through a custom origin and the DNS update, with the image as small as the edge program will be, and once with SOCI. This is what the owner first asked for, though while charting they let the measurements decide, and the thread's "tens of seconds" has no source, so it cannot be dropped without a number.

4. **A Lambda MicroVM, 0.5 GB on ARM.** First whether a CloudFront Function can send it a visitor's page and a WebSocket with its token; if not, stop there. Then the time to a first page on a resume and on a new MicroVM, the rate it carries, and whether it suspends under a quiet WebSocket.

**Do not measure**, and what rules each out:

- **Lambda Web Functions**: no WebSocket.
- **EC2 in a warm pool**: the same bill as 1 and 2 with more parts; a choice for the specs on replacement, not a wake-time candidate.
- **ECS Managed Instances**: an instance start and a task start in series, on an instance with no `nano` size; AWS replaces it every 14 days.
- **Lambda Managed Instances**: no inbound socket.
- **App Runner**: closed to new customers.
- **Lightsail**: bills while stopped.
- **API Gateway's WebSocket API**: holds no session; 2-hour cap.
- **Bedrock AgentCore Runtime**: a plain browser cannot reach a session endpoint, and a WebSocket ends at 60 minutes. It could be measured later only if the owner wants the shape where the visitor's browser talks to AWS's own host.

## 6. What no source settles

- The start time of a stopped EC2 machine, a hibernate resume, a Fargate task, a MicroVM and an AgentCore session. AWS publishes none; only a measurement gives it.
- Whether an EC2 instance in a public subnet can be a CloudFront VPC origin.
- Whether a stopped origin fails over quickly, and whether a WebSocket upgrade can fail over at all.
- Whether the session leg works over IPv6 only.
- Whether the Fargate wake needs a Route 53 record change to settle before the first request, and how long a stale record answers.
- The VPC origin's price on pay-as-you-go pricing: no line in the price list, and no page found that states one.
- AgentCore's two frame-size limits (32 KB and 64 KB) and its 60-minute against 8-hour WebSocket limit disagree across its own pages.

## 7. For the map

- **A question the map does not hold**: _can the edge's machine sit in a public subnet and still be CloudFront's VPC origin?_ It decides whether EC2 is a single-part front or needs the Fargate-style custom origin and DNS update. It is the first measurement above, and could be asked as a ticket of its own, or folded into the prototype's.
- **A question for the cost ticket**: whether the $1 a month counts the edge's disk. At $0.64 for 8 GB it is 64% of the budget; a smaller disk, or a launch from an AMI (a snapshot at $0.05 a GB-month, billed on data stored) in place of a stopped machine, would lower it, at the price of a launch instead of a start. Neither was measured.
- **The fixed ground**: nothing here breaks it. The edge, in each candidate, runs the broker's client and has no right of its own to start a session. A hibernated machine's memory image sits on its encrypted disk, with whatever the edge held (grants, session tokens) in it: a point for the security ticket, not a break.
