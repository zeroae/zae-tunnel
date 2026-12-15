# CloudFront in front of an edge that is asleep, waking or gone

Researched 2026-12-15 for ticket #456 of map #453 ("What does CloudFront do in front of an edge that is asleep, waking or gone?"). The words are the glossary's: **edge**, **public name**, **visitor**, **service**, **device**. This note decides nothing about the design. It keeps what a source says (**Fact**) apart from what follows from it (**Inference**), and ends with what no source settles and only a measurement can.

All AWS pages were read on 2026-12-15 from `docs.aws.amazon.com` and `aws.amazon.com`; prices come from the AWS Bulk Pricing API (the files' own publication dates are given in section 8). Nothing was created in AWS.

## Short answer

1. **CloudFront has no health check of its own.** It sends every request to the primary origin first, even right after a failover, and falls back only for that request ([failover](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/high_availability_origin_failover.html)). Against a stopped edge, each request waits out the origin's connection settings: 3 attempts of 10 s each by default (30 s, the whole wake budget), shortened to 1 s with 1 attempt of 1 s.
2. **Origin groups cover GET, HEAD and OPTIONS only.** A POST gets the error and no failover. A WebSocket upgrade is a GET, but no page says whether an upgrade fails over; that needs a measurement.
3. **A new way to choose the origin before the request leaves exists in 2026:** a CloudFront Function (JavaScript runtime 2.0) may make one 1-second network call, with `cf.fetch` or fire-and-forget `cf.beacon`, to an origin of the same distribution, and then pick the origin with `cf.selectRequestOriginById`, for any method ([network calls](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/helper-functions-network-calls.html), [origin helpers](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/helper-functions-origin-modification.html)). AWS's own example for it is "failover for POST, which origin groups cannot do". The ticket's question, whether a function can choose the origin from a record of whether the edge is awake, is answered yes by the documents: a KeyValueStore key read costs no call.
4. **WebSockets on VPC origins are real** (announced 2026-05-01, no added cost, commercial regions where VPC origins exist) with one documented limit: 10 minutes without a byte from the origin closes the connection. No maximum lifetime is documented.
5. **Cost shape:** pay-as-you-go CloudFront has no hourly or monthly charge; a distribution, a VPC origin and a wildcard name cost nothing while idle. The flat-rate plans do not fit: VPC origins are on Business ($200/month) and Premium only. A visitor's upload costs $0.02/GB from CloudFront to the origin, which the earlier thread did not know.
6. **Where it does not exist:** CloudFront is not in the GovCloud (US) partition; in China it has no VPC origins, no CloudFront Functions and no Lambda@Edge; in the European Sovereign Cloud it launched 2026-11-23 with its feature list unread.

What only a measurement settles is in section 9.

## 1. What CloudFront does when it cannot reach the origin

### Facts

- **Noticing, settings.** Per origin: connection timeout 1 to 10 s (default 10), connection attempts 1 to 3 (default 3), response timeout 1 to 120 s (default 30), keep-alive 1 to 300 s. "By default, CloudFront tries to connect to the primary origin in an origin group for as long as 30 seconds (3 connection attempts of 10 seconds each) before failing over." Fewer attempts or a shorter timeout fail over faster. [origin failover](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/high_availability_origin_failover.html), [origin settings](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/DownloadDistValuesOrigin.html), [quotas](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cloudfront-limits.html). The same settings apply to VPC origins and public ones; the pages draw no distinction and name no faster path for either.
- **A response timeout is not retried for writes.** GET, HEAD, and DELETE or OPTIONS without a body are retried per the connection-attempts value after a read timeout. "DELETE (with a body), OPTIONS (with a body), PATCH, PUT, and POST requests: ... CloudFront drops the connection and doesn't try again ... The client can resubmit." [origin settings](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/DownloadDistValuesOrigin.html)
- **What the viewer gets.** The 504 page says CloudFront returns 504 "if traffic is blocked to the origin by a firewall or security group, or if the origin isn't accessible", and treats an origin that does not respond as a 5xx. [504](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/http-504-gateway-timeout.html), [status codes](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/HTTPStatusCodes.html). The failover page lists the triggers as the configured status codes, a failed connection "(when 503 is set as a failover code)" and a timeout "(when 504 is set as a failover code)".
- **Errors are cached.** A 4xx or 5xx for an object not in the cache is cached for the "error caching minimum TTL (10 seconds by default)", and CloudFront answers later requests for that object from the cached error until it elapses. [status codes](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/HTTPStatusCodes.html)
- **Origin groups.** One primary, one secondary; failover codes chosen from 400, 403, 404, 416, 429, 500, 502, 503, 504; "CloudFront fails over to the secondary origin only when the HTTP method of the viewer request is GET, HEAD, or OPTIONS ... does not fail over when the viewer sends a different HTTP method"; no failover "if OPTIONS are not set as a Cached HTTP method". Requests always go to the primary first. Lambda@Edge origin triggers run twice on a failed-over request. [failover](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/high_availability_origin_failover.html), [group behaviour](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/RequestAndResponseBehaviorOriginGroups.html)
- **On flat-rate plans** "Automatic origin failover" appears in the feature table under Premium only. [flat-rate plans](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/flat-rate-pricing-plan.html). On pay-as-you-go the pages show no such restriction.
- **A stopped EC2 machine keeps its private address.** "A private IPv4 address ... remains associated with the network interface when the instance is stopped and started." Its auto-assigned public IPv4 does not. [EC2 addressing](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/using-instance-addressing.html)
- **A VPC origin takes up to 15 minutes to reach Deployed** after creation or change, and to update one you first disassociate it from its distributions. An EC2 machine as origin is named by its instance ARN, and the distribution's origin domain is the machine's private DNS name. [VPC origins](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/private-content-vpc-origins.html)

### Inference

- A stopped machine's network interface answers no SYN, so the likely case is the full connection timeout, not a quick refusal; a machine that is running with nothing listening yet (Caddy not started) likely refuses at once. Neither is documented for a VPC origin. Section 9.
- With defaults, the first byte of the first visitor's page comes after 30 s of failed connecting plus the wake origin's answer, so past the 30-second promise on the map. With 1 attempt of 1 s the wait is about 1 s plus the answer, by the documents' own numbers.
- Because every request tries the primary first, every visitor request while the edge sleeps pays that connect wait again, and a warm edge pays nothing.
- A stopped machine's address staying put means an unchanged VPC origin keeps working after a wake. Replacing the machine (a new instance ARN) means changing the VPC origin, which takes up to 15 minutes; that bears on "keeping the edge up to date" and on "how many edges".

## 2. What each kind of request gets

"Asleep" is a stopped machine; "waking" is a machine that is running and not yet serving; "stops under it" is a shutdown while a request or connection is open. Wake option letters are in section 3.

| Request | Asleep | Waking | Stops under it |
| --- | --- | --- | --- |
| **GET / HEAD** (a page) | Fact: waits the connect timeout, then an origin group fails over to its secondary (GET, HEAD, OPTIONS covered), or a 5xx goes to the viewer. A function may choose the origin first (3). The error is cached 10 s by default. | Fact: same machinery; whether it is a refusal or a timeout is not documented. Inference: refusal fails over immediately. | Fact: a GET read timeout is retried per connection attempts. A response cut mid-body is not cached (chunked, incomplete). What the viewer sees of a cut is not documented. |
| **POST / PUT / PATCH / DELETE with body** | Fact: no origin-group failover. The viewer gets CloudFront's error. Only a viewer-request function can choose another origin first, and AWS's example does exactly this for POST. | Fact: same. | Fact: after a read timeout CloudFront "doesn't try again"; the client resubmits. An upload in flight is lost; nothing in the sources says otherwise. |
| **WebSocket upgrade** | Fact: an upgrade is a GET with `Upgrade: websocket` ([FAQ](https://aws.amazon.com/cloudfront/faqs/): a connection is made only when the server answers 101). Fact: the pages do not say whether an upgrade fails over, or whether a function runs on it. Inference: an upgrade to a stopped edge fails like a GET with no 101; the client must reconnect, and the pages say clients "are expected to re-initiate the connection". | Same, after the machine runs. | Fact: the connection ends; the page says clients re-initiate. Fact: a connection with no byte from the origin for 10 minutes is closed ([quotas](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cloudfront-limits.html)); see section 4 for a contradicting 60 s figure. |
| **Event stream** (SSE, streamed body) | Fact: a GET, so as a GET. | As a GET. | Fact: the response timeout applies per gap between packets (default 30 s, up to 120 s), so a quiet stream needs keep-alive events; an origin that closes ends the stream. No page names `text/event-stream`. Whether CloudFront buffers it is unread (section 9). |

Cached copies are another case: a cached, expired object is served while the origin errors ("CloudFront serves the object even though it has expired" for 5xx) ([status codes](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/HTTPStatusCodes.html)). Whether a service's responses may be cached at all is not a question for this ticket.

## 3. Ways to start the edge that CloudFront allows

Each is a **Fact** about what CloudFront permits and an **Inference** about what it misses.

**A. Origin group, secondary is the waker.** The secondary origin is a small function behind a Lambda function URL (CloudFront signs the call with origin access control) that starts the machine and answers `503` with `Retry-After`. This is the first conversation's design ([research note section 3.14](2026-12-01-self-hosting-t3-connect-thread.md)).
- Fact: covers GET, HEAD, OPTIONS only; always tries the primary first; Premium only on flat-rate plans; with a Lambda function URL a PUT or POST needs the viewer to send the body's SHA-256 ([OAC for Lambda](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/private-content-restricting-access-to-lambda.html)).
- Misses: POST; a WebSocket upgrade (unknown); the wait of the connect timeout before the secondary is tried.

**B. Viewer-request CloudFront Function with a network call.** A function calls the waker origin, or probes the edge, and chooses the origin.
- Fact: one call per run, 1 s from request to last byte, 10 KB bodies; a call goes only to an origin already on the distribution (VPC origins included; the origin's headers and OAC signing apply); `cf.beacon` returns at once and is best effort; any HTTP method; the function may `selectRequestOriginById` a VPC origin (`updateRequestOrigin` "can't update VPC origins"); it may return a response itself (the example returns 503); a KeyValueStore read is free of the one-call limit. Needs JavaScript runtime 2.0. Not available on the Free flat-rate plan, nor on multi-tenant distributions, nor with continuous deployment, nor in the test console. [network calls](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/helper-functions-network-calls.html), [origin helpers](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/helper-functions-origin-modification.html), [probe-and-failover example](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/example_cloudfront_functions_network_call_origin_health_failover_section.html), [Route through a VPC origin](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/example_cloudfront_functions_network_call_vpc_private_routing_section.html), [quotas](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cloudfront-limits.html).
- Fact: AWS's example probes `/health` on the primary on each request and, on a TimeoutError or a "could not be completed due to" TypeError, uses the secondary: the probe costs a call per request.
- Inference: a function can read "awake" from KeyValueStore (no call), send the waker beacon only when the key says "asleep", and route to the waker or the edge. The key must be written by something that sees the machine's state change (an EventBridge rule on EC2 state changes into a function that updates the store, which AWS prices at $1 per 1,000 API operations, section 6).
- Misses: the pages do not say a function runs on a WebSocket upgrade; nothing documents how soon a KeyValueStore write is seen at every edge location; the one-call limit means one wake call per request, so a burst sends many (the waker must be idempotent).

**C. Lambda@Edge, viewer-request trigger.** The function starts the machine through the EC2 API itself.
- Fact: Lambda@Edge origin-request and origin-response triggers are not supported with VPC origins; viewer triggers are not excluded. Function timeout 30 s on the quotas page (the page shows no separate viewer-event figure). Functions "can make network calls to ... Amazon EC2 instances in AWS Regions". Billed per use on every plan ($0.0000006 a request, price list). [VPC origins](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/private-content-vpc-origins.html), [quotas](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cloudfront-limits.html), [flat-rate](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/flat-rate-pricing-plan.html).
- Misses: not available in China; the `ec2:StartInstances` right sits in a role that Lambda@Edge replicates (replication not read in a source here; a point for the "what the edge may do" ticket, not decided here); no source on its use for WebSocket upgrades.

**D. Custom error response served by a behavior that points at the waker.**
- Fact: an error page is fetched from the origin of the behavior whose path pattern matches the error page's path ([different locations](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/custom-error-pages-different-locations.html)); the error is cached for the error-caching minimum TTL (10 s default, [status codes](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/HTTPStatusCodes.html)).
- Inference: that behavior's origin could be the waker, so the first visitor's error page is also the wake call. No page says that a custom error response applies to POST or an upgrade, nor that an origin function behind it may have side effects on every error fetch. Misses the same as A until measured, and the cached error can outlast the wake by up to the minimum TTL unless set to 0.

**E. Outside the request path** (the alarm, the log, the schedule).
- Fact: CloudFront's own metrics display at 1-minute granularity ([metrics](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/viewing-cloudfront-metrics.html)); real-time logs bill $0.01 per million lines and need a Kinesis data stream ([FAQ](https://aws.amazon.com/cloudfront/faqs/)).
- Inference: an alarm on CloudFront metrics sees a visitor a minute or more after the fact, past the 30-second promise; a Kinesis stream bills by the shard-hour (a charge by the hour while the edge sleeps, which the map rules out; its price was not read). Neither wakes the edge in time for the first page; they can serve a webhook's retry, for which the map promises nothing.

**F. DNS or an active probe in front.** Fact: nothing found. CloudFront has no origin health check of its own, and the failover pages mention only Route 53 DNS failover for "managing DNS failover" ([failover](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/high_availability_origin_failover.html)). Route 53 health checks were not priced here.

## 4. Carrying: WebSockets, streams, uploads, headers

### WebSockets

- Fact: announced 2026-05-01: ALB, NLB and EC2 VPC origins carry WebSockets, "no additional cost for WebSockets traffic through VPC origins", in all commercial regions where VPC origins exist. [announcement](https://aws.amazon.com/about-aws/whats-new/2026/05/amazon-cloudfront-websockets-vpc-origins/)
- Fact: no setting turns them on. The behavior must forward all viewer headers (the `AllViewer` policy) or at least `Sec-WebSocket-Key` and `Sec-WebSocket-Version`; AWS recommends also forwarding `Sec-WebSocket-Protocol`, `-Accept` and `-Extensions`. Viewers use HTTP/1.1 only for WebSockets; to the origin CloudFront uses HTTP/1.1, or HTTP/2 extended CONNECT when the origin offers it. [WebSockets](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/distribution-working-with.websockets.html)
- Fact: limit: "Origin response timeout (idle timeout): 10 minutes. If CloudFront hasn't detected any bytes sent from the origin to the client within the past 10 minutes, the connection is assumed to be idle and is closed." No maximum connection duration, no frame size and no connection count per distribution are listed on the quotas page. [quotas](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cloudfront-limits.html)
- A conflicting figure: an AWS blog (2026-07-15) says "CloudFront maintains an idle connection to the origin for up to 60 seconds" and sets keep-alive frames every 25 s. It is the blog's own design choice for its load balancer and is not the quota; the two cannot both describe the same limit. [AWS blog](https://aws.amazon.com/blogs/networking-and-content-delivery/private-ai-agent-with-websocket-streaming-over-cloudfront-vpc-origins-and-the-next-generation-of-opensearch-serverless-for-knowledge-retrieval/)
- Fact: with AWS WAF in front, the managed common rule set may block the handshake with a 403 until an allow rule for `Upgrade: websocket` is placed first; the same rule set blocks bodies over 8 KB by default (same blog).
- Fact: the plan table shows WebSockets on every flat-rate tier. In November 2026 AWS also announced WebSocket and gRPC for origin mTLS ([announcement](https://aws.amazon.com/about-aws/whats-new/2026/11/amazon-cloudfront-origin-mtls-websockets-grpc/), listed from a search, not read); "You can't use origin mTLS with VPC origins" ([enable origin mTLS](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/origin-enable-mtls-distributions.html)).

### Streamed responses and event streams

- Fact: CloudFront forwards a chunked response to the viewer as it receives it ("CloudFront returns the object to the viewer as it gets the object from your origin"; an incomplete chunked response is not cached); it adds `Transfer-Encoding: chunked` itself. The origin response timeout applies between packets. [custom origin behaviour](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/RequestAndResponseBehaviorCustomOrigin.html), [origin settings](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/DownloadDistValuesOrigin.html)
- Fact: no CloudFront page names server-sent events or `text/event-stream`. Whether CloudFront buffers or compresses such a response is not documented.

### Uploads and sizes

- Fact: maximum request body 64 GB; request or origin response headers 32,768 bytes; URL 8,192 bytes; 50 GB cacheable GET response; a write gets no retry after a read timeout. [quotas](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cloudfront-limits.html)
- Fact: AWS WAF's body inspection stops at 8 KB by default in the managed rules; the blog counts that sub-rule, not blocks it.

### Headers

- **Host.** Fact: CloudFront sets `Host` to the origin's domain name unless the origin request policy forwards the viewer's; the managed policy `AllViewer` forwards all viewer values and `AllViewerExceptHostHeader` exists to leave Host out. A function may also set the host header with `selectRequestOriginById(..., {hostHeader})`. [custom origin](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/RequestAndResponseBehaviorCustomOrigin.html), [managed policies](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/using-managed-origin-request-policies.html), [origin helpers](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/helper-functions-origin-modification.html)
- **Origin, cookies.** Fact: `Origin` is forwarded when the policy forwards it (needed for CORS); `Cookie` is removed unless the policy forwards cookies; `User-Agent` becomes `Amazon CloudFront` unless forwarded. `Upgrade` is removed except for a WebSocket. [custom origin](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/RequestAndResponseBehaviorCustomOrigin.html)
- **Visitor's address.** Fact: CloudFront adds the viewer's address to the end of `X-Forwarded-For`, keeping what the viewer sent before it; `CloudFront-Viewer-Address` (address and source port) and `CloudFront-Forwarded-Proto` can be added by an origin request policy. [custom origin](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/RequestAndResponseBehaviorCustomOrigin.html), [added headers](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/adding-cloudfront-headers.html)
- Inference: a visitor can put anything earlier in `X-Forwarded-For`; only the last entry (or `CloudFront-Viewer-Address`) is CloudFront's word. Something at the edge that tells an app who visited must say which.
- Fact: a network call made by a function copies only `X-Forwarded-For`, `Via` and `CDN-Loop` from the viewer, and sets `x-amz-content-sha256`; it forwards no cookie or query. [network calls](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/helper-functions-network-calls.html)

## 5. Names, certificates and keeping others out

### Many names on one distribution

- Fact: a distribution takes up to 100 alternate domain names (quota "Request a higher quota"); a wildcard name must start with `*.` and covers any host under it, at any depth ("marketing.product-name.example.com"); a wildcard cannot replace part of a label or a middle label. [wildcards](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/alternate-domain-names-wildcard.html), [quotas](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cloudfront-limits.html)
- Fact: the certificate must cover each alternate name in its subject alternative names (an exact match or a wildcard "at the same level"); only one certificate is attached to a distribution; an ACM certificate for CloudFront "must be requested (or imported) in us-east-1". Public ACM certificates cost nothing. [requirements](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/cnames-and-https-requirements.html), [CNAMEs](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/CNAMEs.html), [ACM pricing](https://aws.amazon.com/certificate-manager/pricing/)
- Fact: a name already on another distribution cannot be added, even in the same account, except that a wildcard may overlap a non-wildcard and the more specific one wins. [CNAMEs](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/CNAMEs.html)
- Fact: multi-tenant distributions (one tenant per name) exist; they do not support network calls from CloudFront Functions or continuous deployment. [config options](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/distribution-config-options.html), [network calls](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/helper-functions-network-calls.html)
- Inference: one distribution with `*.<zone>` and one wildcard certificate covers every public name of a deployment under that zone with no per-name step; a name outside the wildcard needs its own alternate name and a certificate that covers it (one attached certificate, so a second zone needs a second SAN on it or a second distribution).

### A zone that is not in Route 53, or not in the account

- Fact: CloudFront asks you to "update your DNS records with your DNS provider to prove domain ownership" for a certificate it requests; ACM's validation record is a record in the zone; CloudFront's managed certificates for tenants can validate by an HTTP token or a `_cf-challenge` TXT record instead ([managed certificates](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/managed-cloudfront-certificates.html), [add a name](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/CreatingCNAME.html)).
- Inference: nothing in these pages requires Route 53; a wildcard CNAME to the distribution at any DNS provider works for names below the zone's apex, and the certificate's validation record is the one step a person with the zone must do. An apex name needs an alias, which is a Route 53 feature (not read in a primary source here).

### How the edge knows a request came through this distribution

- Fact: the EC2 machine's security group may allow the CloudFront managed prefix list, or the service-managed group `CloudFront-VPCOrigins-Service-SG`, which AWS describes as "further restrictive ... only your CloudFront distributions". Custom origin headers can mark a distribution's requests ("determining which requests come from a particular distribution"). A VPC origin can be shared with other accounts through AWS RAM. [VPC origins](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/private-content-vpc-origins.html), [custom headers](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/add-origin-custom-headers.html), [FAQ](https://aws.amazon.com/cloudfront/faqs/)
- Fact: the custom-header page names custom origins and S3 origins; the network-call page says "custom origin headers configured on the origin are sent on the call" for VPC origins.
- Inference: the prefix list admits any distribution of any account; the service-managed group is the account's distributions; a per-distribution proof needs a secret custom header checked by Caddy or the broker, which the pages show for custom origins and do not show for VPC origins. Origin mTLS is excluded for VPC origins (section 4).

## 6. Cost

All rates from the Bulk Pricing API, us-east-1 or the CloudFront global file; see section 8 for dates.

| Item | Rate | Source |
| --- | --- | --- |
| Distribution, VPC origin, alternate names, ACM public certificate | no charge found | CloudFront file has no per-distribution or per-hour item except an optional Anycast static IP ($0.005/h); [FAQ](https://aws.amazon.com/cloudfront/faqs/): VPC origins cross-account "at no additional cost"; [ACM](https://aws.amazon.com/certificate-manager/pricing/) |
| Data out to visitors, US | first 1 TB a month free ("CloudFront free tier"), then $0.085/GB to 10 TB | `Global-DataTransfer-Out-Bytes`, `US-DataTransfer-Out-Bytes` |
| HTTPS requests, US | first 10 M a month free, then $0.01 per 10,000; proxy (non-cacheable method) requests the same $0.01 per 10,000 | `Global-Requests-Tier1`, `US-Requests-Tier2-HTTPS`, `US-Requests-HTTPS-Proxy` |
| CloudFront to the origin, US | **$0.02/GB**; the FAQ says charged for AWS origins too | `US-DataTransfer-Out-OBytes`; [FAQ](https://aws.amazon.com/cloudfront/faqs/) |
| Origin to CloudFront, from an AWS origin | free | [FAQ](https://aws.amazon.com/cloudfront/faqs/) |
| CloudFront Functions | first 2 M invocations a month free, then $0.10 per M | `Executions-CloudFrontFunctions` |
| KeyValueStore | 2 M edge reads free, then $0.03 per M; API operations $1 per 1,000 | `KeyValueStore-EdgeReads`, `KeyValueStore-APIOperations` |
| Lambda@Edge | $0.0000006 a request, plus duration | `Lambda-Edge-Request` |
| Lambda (ARM, us-east-1) for a waker | $0.0000002 a request, $0.0000133334 per GB-second | AWSLambda file |
| Network call from a function | no separate price item found | the CloudFront file lists none; it may bill as part of the invocation, unread |
| A failover | no separate price item found | a failed-over request is one viewer request; whether the attempts to the failed primary are billed is not stated |
| WebSocket on a VPC origin | "no additional cost" | [announcement](https://aws.amazon.com/about-aws/whats-new/2026/05/amazon-cloudfront-websockets-vpc-origins/) |

- Fact: the $0.02/GB to the origin applies to uploads and to everything a visitor sends over a WebSocket. The earlier thread called "traffic in from browsers" free; for the browser-to-CloudFront leg that holds, for the CloudFront-to-edge leg it does not.
- Fact: whether the 1 TB free tier also covers data to the origin is not stated; the API description reads "data transfer free ... under CloudFront free tier" for the out-to-internet item only.
- **Flat-rate plans** (verified, [plans](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/flat-rate-pricing-plan.html), [pricing page](https://aws.amazon.com/cloudfront/pricing/)): Free $0 (1 M requests, 100 GB), Pro $15 (10 M, 50 TB), Business $200 (125 M, 50 TB), Premium $1,000 (500 M, 50 TB). VPC origins: Business and Premium. Network calls and KeyValueStore: Pro and up. Origin failover: Premium. WebSockets: all. An account on the AWS Free Tier cannot subscribe. A function that uses a KeyValueStore cannot be shared with a distribution on a plan.
- Inference: against the map's idle ceiling of about $1 a month, only pay-as-you-go fits; any plan with VPC origins starts at $200. With 2 state-change writes a day (about 60 a month) a KeyValueStore costs $0.06 a month; function and edge reads stay inside the free allowances at personal volumes.
- The first conversation's table of CloudFront terms (1 TB free, 10 M requests free; Free $0, Pro $15 plans) is confirmed. Its "transfer from AWS origins to CloudFront is free" is confirmed. "Traffic in from browsers is free" is incomplete (above).

### What a load balancer in its place would cost

- Fact: an Application Load Balancer or a Network Load Balancer is $0.0225 per hour in us-east-1, plus capacity units ($0.008 and $0.006 per LCU-hour). EC2 `t4g.nano` $0.0042/h; gp3 $0.08/GB-month (8 GB, $0.64); a public IPv4 address $0.005/h. [ELB, EC2 and VPC price files]
- Inference: an ALB alone is about $16.4 a month (730 h) before capacity units, the thing the map names as a billed-by-the-hour front. Both load balancers are also accepted as VPC origins, so CloudFront in front of a load balancer is not needed for the load balancer to be private.

## 7. Where it is not available

- **VPC origins** are listed for 34 commercial regions (the page's table; us-east-1, us-west-1, ap-northeast-1 and ca-central-1 each exclude one availability zone), and "are currently supported in the following commercial AWS Regions". Not in the table: GovCloud, China. [VPC origins](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/private-content-vpc-origins.html)
- **GovCloud (US):** "CloudFront is not within AWS GovCloud (US) Regions"; it is used from a standard account against GovCloud origins, outside the ITAR boundary. [GovCloud guide](https://docs.aws.amazon.com/govcloud-us/latest/UserGuide/setting-up-cloudfront-tips.html)
- **China (Beijing, Ningxia):** CloudFront exists with four edge locations, needs an ICP registration and a CNAME, no ACM (a certificate from another authority goes into IAM), and no VPC origins, CloudFront Functions, Lambda@Edge, WAF, cache policies or origin request policies, real-time logs or gRPC. [China page](https://docs.amazonaws.cn/en_us/aws/latest/userguide/cloudfront.html)
- **European Sovereign Cloud:** CloudFront available since 2026-11-23, "the same CloudFront APIs and console"; whether VPC origins, functions with network calls and WebSockets are on, and its prices, are on pages not read ("see the CloudFront Developer Guide and pricing page in ESC"). [announcement](https://aws.amazon.com/about-aws/whats-new/2026/11/cloudfront-european-sovereign-cloud/)
- Inference: edge mode on CloudFront as the documents describe it reaches the commercial partition; the other partitions need a different front or a reading of their own pages. Replacing it with a load balancer brings the hourly charge above and the public-subnet exposure that VPC origins avoid.

## 8. What changed in 2026, and the files read

- 2026-01: HTTP/2 from CloudFront to custom origins (and, per 2026-12-14's SDK changelog, VPC origins), WebSockets over HTTP/2 when the origin supports extended CONNECT. [announcement](https://aws.amazon.com/about-aws/whats-new/2026/01/amazon-cloudfront-http2-origins/)
- 2026-05-01: WebSockets on VPC origins (above).
- 2026-10-15: dual-stack VPC origins. [announcement](https://aws.amazon.com/about-aws/whats-new/2026/10/cloudfront-vpc-origin-dualstack/)
- 2026-09: flat-rate plans become manageable by API. 2026-11: origin mTLS for WebSockets and gRPC; CloudFront in the European Sovereign Cloud (above).
- Undated in the pages read (the sources show the feature, not its date): CloudFront Functions network calls (`cf.fetch`, `cf.beacon`), `selectRequestOriginById`/`createRequestOriginGroup`, and multi-tenant distributions. The note does not claim a date for them.
- Price files read: CloudFront `AmazonCloudFront` global file published 2026-10-19; `AWSELB` 2026-12-10; `AmazonVPC` 2026-12-14; `AmazonEC2` us-east-1 2026-12-14; `AWSLambda` us-east-1 2026-12-10.

## 9. What no source settles, and what only a measurement can

No source settles:
- The status a visitor gets when CloudFront cannot connect to a VPC origin (503 or 504), and whether it differs for a stopped machine (no reply) and a running one with nothing listening (refusal).
- Whether an origin group fails over on a WebSocket upgrade, and whether a CloudFront Function or Lambda@Edge viewer function runs on one.
- How fast a KeyValueStore write is seen at every edge location.
- Whether the free 1 TB covers CloudFront-to-origin traffic; how a network call is billed; whether attempts to a failed primary are billed.
- A WebSocket's maximum lifetime, and whether the 10-minute idle limit or the blog's 60 seconds is what a VPC origin really enforces.
- Whether CloudFront buffers or compresses `text/event-stream`.
- Whether a custom origin header applies to a VPC origin's requests; whether a VPC origin works with an EC2 machine in a public subnet that keeps an auto-assigned public address for outbound traffic (the pages say "private subnet"; the first conversation's design keeps a public IPv4 so the machine can reach `ssmmessages` without a NAT gateway).
- Whether the edge can do without a public IPv4 address. **Facts:** VPC origins are dual-stack since 2026-10-15 ([announcement](https://aws.amazon.com/about-aws/whats-new/2026/10/cloudfront-vpc-origin-dualstack/)), and the subnet still needs a private IPv4 address, which is free ([VPC origins](https://docs.aws.amazon.com/AmazonCloudFront/latest/DeveloperGuide/private-content-vpc-origins.html)); the [FAQ](https://aws.amazon.com/cloudfront/faqs/) still says that VPC origins do not support IPv6, and is out of date. On 2026-12-15 `ssmmessages.us-east-1.api.aws` had an IPv6 address in DNS, and `ssmmessages.us-east-1.amazonaws.com` had none. **Inference:** a machine with a private IPv4 address for CloudFront and IPv6 alone for what it calls, through an egress-only internet gateway, would need no public IPv4. Nobody has shown that AWS's session service takes a session's WebSocket at the `api.aws` host with the token that StartSession gave for the other.
- How CloudFront Functions and Lambda@Edge behave under a burst of requests while one wake is in flight.

Only a measurement settles: the seconds from a visitor's first request to its first byte, per wake option, with the connection timeout at 10 s and at 1 s; the seconds from `StartInstances` to the machine accepting a connection from CloudFront; whether a viewer-request function's `selectRequestOriginById` sees an updated KeyValueStore key within seconds of a state change; the visitor's view of a machine stopping under an open WebSocket, an upload and a stream; the cached-error window after a wake.

## 10. Does anything here break the map's fixed ground?

- **The edge is a client / the device decides:** nothing found. A wake path needs a right to start one EC2 machine, held by a function or Lambda; that is not a right to start a session.
- **Off unless turned on:** no finding; every item above is created only when asked for.
- **Idle cost, about $1 a month:** a distribution on pay-as-you-go holds; any flat-rate plan with VPC origins does not ($200). The 10 M free requests and 1 TB free transfer a month are the likeliest cause of a surprise at larger use; the idle floor stays that of the disk, as in the first conversation.
- **A front that bills by the hour is not in the first design:** confirmed: the only hourly charges found are a load balancer ($0.0225/h), and an optional Anycast static IP. Real-time logs need a Kinesis data stream, whose price was not read.
