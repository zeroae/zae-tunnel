# What AWS bills for a Session Manager port-forwarding session to a hybrid node

Ticket: zeroae/zae-tunnel#2. All sources were read on 2026-12-01 (US Eastern; the machine clock said 2026-12-02 UTC). Prices are us-east-1.

## Short answer

1. **$0.05 per session, from 2026-09-30.** Pricing page: "Session Manager $0.05 per session" for hybrid and multicloud nodes. EC2 nodes are free. The page and docs never say port forwarding is or is not a "session"; the only evidence is that port forwarding is a Session Manager feature started with `StartSession`, so treat it as billed. Unconfirmed by a test.
2. **Resume / reconnect: documents are silent.** No AWS page says whether `ResumeSession` creates a new billable session. `ResumeSession` takes the *same* `SessionId`, reconnects a *disconnected* (not terminated) session, and the idle-timeout doc calls it a reset of the same session. That points to "same session, not billed again", but it is an inference. A WebSocket reconnect inside one session is not documented at all. Needs a test.
3. **Data transfer: no Session Manager charge is published, and the pages that could say are silent.** The Systems Manager pricing page lists no data-transfer rate for Session Manager and has no usage type for it. The Bulk Pricing API has one session SKU (`USE1-HybridSession`) and no bytes SKU for sessions. The $0.90/GB "data retrieval" SKUs belong to Automation runbook attachments and Distributor, not sessions. Ordinary AWS data-transfer rules still apply to the legs, and which ones apply to `ssmmessages` traffic is unverified (see below). The thread's "standard data transfer rates apply" claim could not be traced to an AWS page.
4. **Registration is free, and the old 1,000 cap is gone: but the docs contradict each other.** Hybrid docs and pricing: no registration or per-node charge, no 1,000-node limit since 2026-06-30. The Service Quotas reference page still lists "Standard instances: 1,000 / Advanced instances" (stale). A separate fleet quota of 2,400 managed nodes (EC2 and hybrid, per account per Region) applies. Each hybrid activation registers at most 1,000 nodes (default 1), and an activation code expires in at most 30 days.

## Evidence

### Per-session fee

- Pricing page, "Hybrid and Multicloud Node Management": "On June 30, 2026 we removed the Advanced Instances Tier, and you can now register any number of on-premises servers, edge devices, and instances running in other cloud environments (hybrid and multicloud nodes) with AWS Systems Manager at no registration or per-instance charge. Transition period (June 30-September 30, 2026): Usage of Session Manager and Run Command on hybrid and multicloud nodes is not billed during this period. Starting September 30, 2026, ... Session Manager $0.05 per session; Run Command $0.002 per invocation." https://aws.amazon.com/systems-manager/pricing/
- Same page, Session Manager row: "No additional charges for usage on Amazon EC2 instances."
- Bulk Pricing API `AWSSystemsManager`, version 20261125150131, published 2026-11-25: SKU `6GH8U3AN8N2B49F3`, usage type `USE1-HybridSession`, "$0.05 per session for HybridSession in US East (N. Virginia)", unit `session`, effective 2026-11-01 (that is the price list's effective date, not the fee start date). Companion SKU `2B7S26DXYCWQ9PMA` `USE1-HybridInvocation` is $0.002. https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AWSSystemsManager/current/us-east-1/index.json
- The usage type to look for in Cost Explorer is `USE1-HybridSession` (inferred from the SKU; the bill's line item name was not observed).
- The hybrid docs repeat the dates and note that you "no longer need to enable a paid tier to use Session Manager on non-EC2 machines". https://docs.aws.amazon.com/systems-manager/latest/userguide/systems-manager-hybrid-multicloud.html
- AWS's blog example counts "Session Manager connections" as one session each (2,000 nodes x 1 access x $0.05 = $100). https://aws.amazon.com/blogs/multicloud/centralize-your-multicloud-management-in-aws-systems-manager-with-automated-onboarding-and-simplified-pricing/
- Port forwarding is a Session Manager feature ("Redirect any port inside your managed node to a local port on a client") and works on hybrid nodes ("You can connect to both Amazon EC2 instances and non-EC2 nodes"); it needs SSM Agent 3.0.222.0 or later. https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager.html and https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-prerequisites.html
- No AWS page defines "session" for billing. Searches of the pricing page and docs found no sentence that includes or excludes port-forwarding or SSH-over-Session-Manager sessions.

### Resumed sessions

- `ResumeSession`: "Reconnects a session to a managed node after it has been disconnected. Connections can be resumed for disconnected sessions, but not terminated sessions. ... primarily for use by client machines to automatically reconnect during intermittent network issues." Input is the existing `SessionId`; it returns a new `StreamUrl` and `TokenValue` for that id. https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_ResumeSession.html
- The idle-timeout page lists "Session reconnection (ResumeSession)" among inputs that reset the idle timer of the session, which treats it as the same session. https://docs.aws.amazon.com/systems-manager/latest/userguide/session-preferences-timeout.html
- Quotas: `ResumeSession` 6 TPS, `StartSession` 3 TPS, idle timeout default 20 min (1 to 60 configurable). https://docs.aws.amazon.com/general/latest/gr/ssm.html
- Nothing in the pricing page, the Bulk API (only a per-session SKU, no per-resume SKU) or the docs says a resume is billed. Absence of a SKU is weak evidence of "not billed separately", not proof, because the meter could still fire on the data-channel open.

### Data transfer

- The Systems Manager pricing page ends with: "Your application workflow may incur other charges if it uses other AWS services or transfers data. ... For details, see the pricing section of the AWS service or the data transfer type you're using." The only per-GB rates on that page are $0.90/GB for Automation runbook attachments and Distributor non-AWS packages (cross-account, out-of-Region or on-premises transfers), which are not session traffic. https://aws.amazon.com/systems-manager/pricing/
- In the Bulk API the `*-AWS-Out-Bytes` and `DataTransfer-Out-Bytes` SKUs under `AWSSystemsManager` are all "$0.9 per GB - Data Retrieval": these are the Automation/Distributor transfers above, not Session Manager. No SKU is named for session bytes.
- `ssmmessages` is the endpoint SSM Agent and the session client use for the data channel (`CreateDataChannel`, `OpenDataChannel`), over HTTPS 443; the `StreamUrl` is `wss://ssmmessages.<region>.amazonaws.com/v1/data-channel/<id>`. https://docs.aws.amazon.com/systems-manager/latest/userguide/systems-manager-setting-up-messageAPIs.html and the `ResumeSession` page above.
- Bulk API `AWSDataTransfer` (published 2026-11-19), us-east-1 to Internet, usage type `DataTransfer-Out-Bytes`: $0.09/GB to 10,240 GB, $0.085 to 51,200 GB, $0.07 to 153,600 GB, then $0.05. Inbound from the internet is free (EC2 pricing page, "Data Transfer IN ... All data transfer in"). https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AWSDataTransfer/current/us-east-1/index.json and https://aws.amazon.com/ec2/pricing/on-demand/
- EC2 pricing page, same-Region rules: traffic between EC2 and S3, DynamoDB, SQS, SNS, Kinesis, ECR, SES, SimpleDB, Glacier or EBS direct APIs in the same Region is free; "If other AWS services are in the path ... PrivateLink endpoints, NAT Gateway ...", their processing charges apply; and "Data transferred 'in' to and 'out' from public or Elastic IPv4 address is charged at $0.01/GB in each direction" (that sentence appears in the same-Region IPv4 paragraph; its exact scope, EC2 to EC2 across VPCs or also to AWS public endpoints, is not spelled out). Systems Manager / `ssmmessages` is not in the free list. https://aws.amazon.com/ec2/pricing/on-demand/
- The Session Manager PrivateLink docs page has no pricing text. https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-getting-started-privatelink.html
- Net: for each of the two legs the possible charges are (a) the internet-egress rate of the sender when it is on AWS (leg 2: edge on EC2/Fargate to `ssmmessages`; the edge's own egress is billed on its own account), (b) NAT Gateway or interface-endpoint processing if the edge sits behind one, and (c) the hybrid box's ISP, not AWS, for leg 3 upload. Whether AWS bills anything for bytes received by or sent from `ssmmessages` itself (the service endpoint) is not documented.

### Registration and limits

- No registration charge; any number of nodes: pricing page and hybrid page above; also AWS's What's New post, "eliminates the Advanced Instances Tier entirely ... connect any number of hybrid and multicloud nodes". https://aws.amazon.com/about-aws/whats-new/2026/06/aws-systems-manager-multicloud-vm/
- The hybrid activations page: "There is no longer a 1,000-instance limit for hybrid managed nodes". https://docs.aws.amazon.com/systems-manager/latest/userguide/activations.html
- Contradiction: the Service Quotas reference (read 2026-12-01) still reads "Maximum number of hybrid-activated machines ... Standard instances: 1,000. Advanced instances: ... pay-per-use ... also enable you to connect ... using Session Manager." That text predates the tier removal and is probably stale. https://docs.aws.amazon.com/general/latest/gr/ssm.html
- Fleet quota on the same page: "Maximum number of managed nodes (Amazon EC2 and hybrid) in a fleet: 2,400" (default, per account per Region; exceeding it "may cause instances to stop communicating with Systems Manager"; increase on request).
- `CreateActivation`: `RegistrationLimit` default 1, range 1 to 1000; `ExpirationDate` up to 30 days ahead, default 24 hours. These are per activation, not per account. https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_CreateActivation.html

## Corrections to the thread digest (section 5)

- "$0.05 per session, starting 2026-09-30" and "registration free since 2026-06-30": confirmed.
- "The page doesn't say whether port forwarding counts": confirmed, still silent.
- "Standard data transfer rates apply (AWS blog posts)": not found on any page read here; the Systems Manager pricing page says only that other charges may apply.

## Unknown, with the smallest test

1. **Does a port-forwarding session count as a billable session, and is a resume or an in-session WebSocket reconnect a new one?** Test, on a hybrid node in a throwaway account, one fresh run per case: (a) start one `AWS-StartPortForwardingSession` session, send a few MB, terminate; (b) start one, kill the client's network for about a minute so the plugin calls `ResumeSession`, reconnect, send more, terminate; (c) open three TCP connections inside one session (a WebSocket in the zae-tunnel case). Count the `StartSession` and `ResumeSession` calls in CloudTrail. A day later read Cost Explorer for usage type `USE1-HybridSession`, grouped by usage type. Expect 1 / 1 / 1 units if resumes and extra connections are free. Cost is a few cents.
2. **Which data-transfer usage types appear, and at what GB?** Same node plus one EC2 managed node, one session each, push a known 10 GB each way (for example `dd` over the forwarded port to a listener). Read Cost Explorer a day later grouped by usage type for `DataTransfer-Out-Bytes`, `DataTransfer-Regional-Bytes`, NAT and PrivateLink usage. Run the edge once in a public subnet with a public IPv4 and once behind a NAT Gateway to see the difference.
3. **Is the quota page stale about the 1,000 hybrid limit?** Cheapest answer: open a Support case or watch the page for a fix; a test would need over 1,000 activations, which is not worth running. The 2,400 fleet quota is the practical bound.
4. **Does the first-use date matter?** The fee starts 2026-09-30 per the pricing page; no test needed, just keep the first bill's `USE1-HybridSession` line as confirmation.
