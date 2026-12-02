# Do AWS's terms allow Session Manager to carry application traffic?

Ticket: zeroae/zae-tunnel#3. All sources read on 2026-12-01 (by fetching the live pages). This reports what the documents say; it is not legal advice.

## Short answer

**Silent, with a documented tunnelling feature and a hard rate cap; nothing found forbids it.**

- The Service Terms, the Acceptable Use Policy and the Customer Agreement contain no clause about Session Manager carrying an application's own traffic. The Systems Manager section of the Service Terms (§52) holds only a notification clause and a Chef clause.
- The user guide advertises tunnelling "http or a custom protocol" through port forwarding. It frames Session Manager as a way to manage nodes. It never says whether a standing public data path is intended, allowed or excluded.
- Service Terms §1.2 binds you to "current technical documentation" (user guides). No page found says "not for production application traffic", but the guide's framing is node access.
- Documented caps: `StartSession` is **3 transactions per second** per account (default, per Region); a session ends after at most **1,440 minutes** if you set a maximum, and after **20 minutes idle** by default (1 to 60 configurable). No documented limit on concurrent sessions or sessions per node was found.
- Cost: sessions on non-EC2 ("hybrid and multicloud") nodes cost **$0.05 per session** from 2026-09-30. EC2 nodes: no additional charge, "Limits may apply".
- Residual risk: Customer Agreement §4.1 lets AWS suspend use that "could adversely impact our systems". Only AWS can say whether heavy tunnelling counts.

## Evidence

### Service Terms (https://aws.amazon.com/service-terms/, "Last Updated: November 30, 2026")

- **§52 AWS Systems Manager**, in full: "52.1. Certain features of this Service include functionality that allows notifications to be sent to a contact channel ... 52.2. Your use of AWS-ApplyChefRecipes is subject to Section 23.2. above." Nothing on Session Manager, port forwarding or tunnelling.
- **§1.2**: "You must comply with current technical documentation applicable to the Services (including applicable user, admin, and developer guides) posted on the AWS Site at https://docs.aws.amazon.com/index.html".
- **§1.10**: "When you use a Service, you may be able to use or be required to use one or more other Services (each, an 'Associated Service'), and when you use an Associated Service, you are subject to the terms and fees that apply to that Associated Service."
- A search of the whole page for "proxy", "tunnel", "session manager" and "port forward" finds one hit: **§51.3, Amazon Lightsail only**: "You may not use Amazon Lightsail in a manner intended to avoid incurring data fees from other Services (e.g., proxying network traffic from Services to the public internet ...)". It names Lightsail, not Systems Manager. It shows AWS writes such limits explicitly when it wants them.

### Acceptable Use Policy (https://aws.amazon.com/aup/, "Last Updated: July 1, 2021")

The prohibitions: illegal or fraudulent activity; violating others' rights; incitement to violence; child sexual exploitation; "to violate the security, integrity, or availability of any user, network, computer or communications system, software application, or network or computing device"; spam. None concerns a legitimate tunnel to your own box. The security clause would matter only if the tunnel were used to attack a system.

### Customer Agreement (https://aws.amazon.com/agreement/, "Last Updated: October 29, 2026")

- **§2.2**: "You will ensure that Your Content and your and End Users' use of Your Content or the Services will not violate any of the Policies or any applicable law."
- **§2.5**: "You will be deemed to have taken any action that you permit, assist or facilitate any person or entity to take ... You are responsible for End Users' use of Your Content and the Services". End users reaching your app through the tunnel are your responsibility.
- **§4.1** (suspension): AWS may suspend access if it reasonably determines "your or an End User's use of the Services (i) poses a security risk to the Services or any third party, (ii) could adversely impact our systems, the Services or the systems or Content of any other AWS customer, (iii) could subject us ... to liability, or (iv) could be fraudulent".

### Systems Manager user guide

- Session Manager overview (https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager.html):
  - "Session Manager is a fully managed AWS Systems Manager tool. With Session Manager, you can manage your Amazon Elastic Compute Cloud (Amazon EC2) instances, edge devices, on-premises servers, and virtual machines (VMs)."
  - Port forwarding: "Redirect any port inside your managed node to a local port on a client. After that, connect to the local port and access the server application that is running inside the node."
  - Tunneling: "In a session, use a Session-type AWS Systems Manager (SSM) document to tunnel traffic, such as http or a custom protocol, between a local port on a client machine and a remote port on a managed node."
  - "You can connect to both Amazon EC2 instances and non-EC2 nodes in your hybrid and multicloud environment."
  - "Logging isn't available for Session Manager sessions that connect through port forwarding or SSH ... Session Manager only serves as a tunnel for SSH connections."
  - Banner: "The Session Manager legacy page will be deprecated on December 31, 2026" (console move only).
- Starting a port forwarding session (https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-working-with-sessions-start.html): `aws ssm start-session --target instance-id --document-name AWS-StartPortForwardingSession --parameters '{"portNumber":["80"], "localPortNumber":["56789"]}'`. Needs SSM Agent 2.3.672.0 or later; forwarding to a remote host needs 3.1.1374.0 or later, and the remote host "isn't required to be managed by Systems Manager". The page gives no usage restriction.
- StartSession API (https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_StartSession.html): returns `StreamUrl` (`wss://ssmmessages.region.amazonaws.com/v1/data-channel/session-id?stream=(input|output)`) and a `TokenValue`. Errors listed: `InternalServerError`, `InvalidDocument`, `TargetNotConnected`, plus common errors. It documents no session-count limit.
- Idle timeout (https://docs.aws.amazon.com/systems-manager/latest/userguide/session-preferences-timeout.html): "By default, sessions time out after 20 minutes of inactivity. You can modify this setting to specify that a session times out between 1 and 60 minutes". The timer resets on client input, resize events and ResumeSession.
- Maximum duration (https://docs.aws.amazon.com/systems-manager/latest/userguide/session-preferences-max-timeout.html): "By default, sessions do not have a maximum duration. The value you specify ... must be between 1 and 1,440 minutes."

### Quotas (https://docs.aws.amazon.com/general/latest/gr/ssm.html, "Service quotas for Session Manager")

| Quota | Default |
|---|---|
| `StartSession` transactions per second | **3** |
| `ResumeSession` transactions per second | 6 |
| `TerminateSession` transactions per second | 6 |
| `DescribeSessions` transactions per second | 6 |
| `GetConnectionStatus` transactions per second | 50 |
| Idle time before session termination | 20 minutes, configurable 1 to 60 |

Also on that page: maximum managed nodes (EC2 and hybrid) per fleet, per account per Region: **2,400**; "Exceeding this quota may cause instances to stop communicating with Systems Manager". The page lists no concurrent-session or sessions-per-node quota.

### Pricing (https://aws.amazon.com/systems-manager/pricing/)

- "On June 30, 2026 we removed the Advanced Instances Tier, and you can now register any number of on-premises servers, edge devices, or instances running in other cloud environments (hybrid and multicloud nodes) with AWS Systems Manager at no registration or per-instance charge."
- "Starting September 30, 2026 ... Session Manager $0.05 per session" on hybrid and multicloud nodes.
- Session Manager on EC2: "No additional charges for usage on Amazon EC2 instances. Limits may apply."
- The General Reference quota page still says advanced instances "enable you to connect to your non-EC2 machines by using AWS Systems Manager Session Manager". That conflicts with the pricing page. The pricing page is newer and appears to supersede it.

## Reading the cap

At 3 `StartSession` calls per second, session creation tops out at about 180 per minute per account per Region. That is plenty if one session carries many connections (the agent multiplexes TCP connections with smux, per the owner's thread; not verified here). It is a hard wall if each end user or request opens its own session. On non-EC2 boxes each session costs $0.05.

## Unknown, or needing AWS's own answer

1. Whether AWS considers a standing production data path for end-user traffic a permitted use of Session Manager. The documents are silent. A support case or the account team is the only route to an answer.
2. Whether the 3 TPS `StartSession` quota can be raised. The page does not say. It could not be checked with `aws service-quotas`, because no credentials were available.
3. Whether any unpublished concurrent-session or per-node session limit exists. None is documented; it would need a load test.
4. Whether AWS would treat high-volume tunnelling as "adversely impact[ing] our systems" under Customer Agreement §4.1.
5. Whether the `ssmmessages` data-channel protocol, which the owner's thread calls undocumented, is covered by any support commitment. The user guide documents only the CLI and plugin path.
6. The conflict between the pricing page and the quota page on advanced instances (see above).
