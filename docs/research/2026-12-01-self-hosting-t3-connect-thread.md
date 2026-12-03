# Thread digest for zae-tunnel

Source: T3 Code thread "Self-Hosting T3 Connect" (`8a947bda-3061-4c3f-8497-7d97cd0f3540`), 21 runs, 2026-11-21 to 2026-12-02. This digest keeps only material relevant to zae-tunnel.

**About the sources.** Everything below comes from the thread. Prices, limits and protocol details are what the _assistant_ reported, with the sources it cited. The digest does not re-verify any of them. The assistant marked several points "unverified"; those marks are kept, and further uncertainty is noted as **[uncertain]**.

Thread arc in one line: self-host T3 Connect → do it with only AWS services → what replaces `cloudflared` → SSM port forwarding plus Cognito → SSM's protocol limits → "the elegance of SSM is the 0-idle cost" → **zae-tunnel** → how a plain browser reaches it → SSM-client edge (Caddy + session broker) → traffic costs → Fargate vs EC2 scaled to zero.

---

## 1. Problem and goals (the user's own words)

The early runs (1–4) are about T3 Connect, data exposure and the orchestrator, and set the context. Direction-setting user messages, in order:

- Run 2: **"how can I achieve the same using aws only services."** This is the AWS-only constraint.
- Run 3: "where does t3code could steal my data?" Later the assistant ties zae-tunnel's pitch to this: no third party in the data path except AWS.
- Run 9: "next thing is implementation of cloudflared and its AWS equivalent. explain succinctly what it does, how/when it is used, and our infra equivalent in AWS"
- Run 10: **"okay, how about using SSM port forwarding but using IAM identity Provider?"** then **"i.e. our cognito itself."**
- Run 11: **"you said we have to run ssm as "root" is that really true? why couldn't we run the "ssm" server in t3-connect, and only accept the right commands? or HTTP? at 0.5 per pop \*with\* no traffic limits it seems like a steal."** Also: "investigate further why it would not work on for Mobile or hosted web. For example, the AWS console is able to ssm to "exec a shell" on the browser. If that is happening, there should be able to route the necessary traffic over WebSocket, no? Is that protocol defined?" (The real price is $0.05 per session, not $0.5; the assistant corrected this.)
- Run 12: "explain the limitation of the session protocol."
- Run 13: "what about cloudflared? was it a general purpose fast tunnel?"
- Run 14: **"the elegance of ssm is the 0-idle cost."**
- Run 15: **"Okay, I think we found something that is worth building here. "zae-tunnel" or "z-tunnel" or give me something similar. tell me if you see what I am seeing"**
- Run 16: "how can we carry "https" traffic natively in the browser?"
- Run 17, the core requirement: **"with cloudflared we can go to "https://<something>/"on the internet and get to 127.0.0.1:<something-else> on my local box. that is what I am asking if it is possible."**
- Run 18: **"with the small ec2 always on, could it talk SSM back so we don't need to ship frps back ?"** The user wrote "frps" (the server). In context they most likely meant not shipping frp's client, `frpc`, to the box. **[uncertain]**
- Run 19: **"plus \*traffic\*"** (traffic costs were missing from the cost estimate)
- Run 20: **"and I would say use Fargate instead of EC2, so we stay serverless."**
- Run 21, the last user message: **"what about EC2 scaled to zero?"**

Goals that follow from these: AWS-only; a public `https://<name>.<domain>/` that reaches `127.0.0.1:<port>` on a box behind NAT, with WebSockets; SSM as the transport; Cognito, "our cognito itself", as the identity provider; idle cost as close to zero as possible; serverless preferred; traffic costs counted.

---

## 2. Decisions

### 2a. What the user decided or stated as direction

| #   | Decision / direction                                                                                                                                                                                                                                    | Where           |
| --- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------- |
| D1  | Use only AWS services; no Cloudflare.                                                                                                                                                                                                                   | Run 2           |
| D2  | Use SSM Session Manager port forwarding as the transport, instead of frp, reverse SSH or Cloudflare Tunnel.                                                                                                                                             | Runs 10, 14, 18 |
| D3  | Use "our cognito itself" as the identity provider for SSM access.                                                                                                                                                                                       | Run 10          |
| D4  | Zero idle cost is the main selling point: "the elegance of ssm is the 0-idle cost."                                                                                                                                                                     | Run 14          |
| D5  | This is worth building as its own project. The user offered "zae-tunnel" or "z-tunnel". The project is now **zae-tunnel**.                                                                                                                              | Run 15          |
| D6  | The target is cloudflared-like: a public `https://<something>/` reaching `127.0.0.1:<port>` on the local box.                                                                                                                                           | Run 17          |
| D7  | The edge talks SSM to the box, so nothing like frp has to ship to the box. This was asked as a question; the assistant agreed and the user did not push back. Treat it as accepted direction.                                                           | Run 18          |
| D8  | Traffic costs must be in the cost model.                                                                                                                                                                                                                | Run 19          |
| D9  | "use Fargate instead of EC2, so we stay serverless." The user prefers serverless for the edge.                                                                                                                                                          | Run 20          |
| —   | Run 21: "what about EC2 scaled to zero?" This is a **question, not a decision**. The assistant then recommended EC2 `t4g.nano` scaled to zero as the default, and the thread ended with no reply. **Fargate (D9) vs EC2 scaled to zero is unresolved.** | Run 21          |

The user also challenged two of the assistant's claims, and both were revised:

- That SSM needs root on the box (run 11). The assistant confirmed the official agent runs as root and listed three ways around it.
- That web and mobile can't use SSM (run 11). The assistant retracted: "You're right, and I was wrong to call it 'not workable.'"

### 2b. What the assistant proposed and the user did not confirm

- **Name:** recommended **zae-tunnel** with the tagline "the zero-idle tunnel". Also listed `idletun` / `lulltun` and `zaetun`. Advised against `ztunnel` / `z-tunnel` (taken by Istio's `istio/ztunnel`, 496★, and about 160 repos) and `ssm-tunnel` / `ssmtun` (taken, and ties the name to SSM).
- **Three product modes,** all with only the SSM agent on the box; they differ in where the SSM client runs (section 3):
  1. "Public URL" mode: CloudFront → Lambda function URL → SSM. HTTP only, $0 idle.
  2. Client-library mode: a JS SSM client in the browser or app. $0 idle; the app ships the library.
  3. Edge mode: Caddy plus an SSM session broker on EC2 or Fargate. Fully native HTTPS and WSS.
- **Default edge:** in run 20, Fargate always-on as the default with scale-to-zero as a "personal" option. In run 21 this changed to **EC2 `t4g.nano` scaled to zero as the default edge**, with Fargate always-on for people who won't manage an OS.
- **CloudFront in front of the edge,** to get the 1 TB/month free egress and carry WebSockets.
- **Wake-on-request** through a CloudFront origin group that fails over to a wake Lambda.
- **Idle shutdown on EC2:** a systemd timer reads Caddy's metrics and runs `shutdown -h now`.
- **Auth at the edge:** Cognito OIDC in front of Caddy (`forward_auth` / oauth2-proxy), plus the app's own login.
- **Host agent:** first the official agent in a rootless container; later possibly a minimal agent that only does port forwarding.
- **An S3 presigned-URL channel for bulk data,** so large transfers stay off the tunnel.
- **KMS session encryption,** so AWS can't read the traffic it relays.
- **Hostname-to-node mapping** with managed-node tags, e.g. `zt-host=foo` → `foo.tunnels.example.com`.
- **A test to measure traffic legs (2) and (3)** (section 5).
- **Prototype order** (run 11): desktop over SSH-through-SSM → a browser spike (JS Port session + smux carrying one T3 RPC WebSocket, measure latency and throughput) → the agent decision.
- **Spec offers:** in runs 14 and 15 the assistant offered to write a spec (architecture, IAM, session documents, cost model, protocol limits, phases). The user did not take up either offer.

---

## 3. Architectures discussed

### 3.1 How cloudflared works (the reference model, run 9)

```text
phone/browser ──HTTPS──► <id>.<tunnel-zone> (Cloudflare edge, TLS ends here)
                              │  existing outbound tunnel
                              ▼
                 cloudflared on your host ──► http://127.0.0.1:<t3 port>
```

- **Relay side:** T3's relay calls Cloudflare's API to create a named tunnel per user/environment, add a CNAME `<stage>-<digest>.<tunnel-zone>`, and push an ingress rule (hostname → `http://127.0.0.1:<port>`, everything else → 404). It then gives the host a connector token.
- **Host side:** runs `cloudflared tunnel --no-autoupdate … run` with `TUNNEL_TOKEN`. It downloads a pinned, checksummed version from GitHub and swaps versions without dropping the connection. If the connector dies, it asks the relay for a replacement tunnel, at most once every 2 minutes, keeping the hostname.
- A reaper deletes idle tunnels because Cloudflare bills per tunnel.
- All client↔environment traffic goes through the tunnel. The relay only handles setup.

### 3.2 The first AWS mapping: ALB + frp (run 9, later dropped)

| Cloudflare piece         | AWS build                                                                                                 |
| ------------------------ | --------------------------------------------------------------------------------------------------------- |
| Edge + TLS + hostname    | ALB with a wildcard ACM cert `*.tunnels.example.com`                                                      |
| Per-environment CNAME    | One Route 53 wildcard alias → ALB                                                                         |
| Tunnel service           | frps on ECS Fargate or EC2. ALB → frps, routed by `Host` header. Clients reach frps through an NLB (TLS). |
| Tunnel + connector token | The relay assigns a subdomain and credentials; frps's server plugin checks them with the relay            |
| Routing rule             | frpc config: `type = "http"`, `subdomain = <id>`, `localPort = <port>`                                    |
| Idle-tunnel reaper       | Mostly unnecessary                                                                                        |

The downsides it listed: HA is hard (each client connects to one frps); single region; fixed cost (ALB + NLB + Fargate around the clock); you run the data path; the ALB idle timeout must be raised.

### 3.3 SSM port forwarding with Cognito (run 10): client mode

```text
1. Sign in to the Cognito user pool (loopback PKCE)
2. Cognito identity pool: ID token → temporary AWS credentials
   (role session tagged sub=<user>)
3. ssm:StartSession with AWS-StartPortForwardingSession
   → target = your host (EC2, or a registered laptop "mi-…")
4. session-manager-plugin: client 127.0.0.1:N ══(AWS)══► host 127.0.0.1:<t3 port>
5. The T3 client connects to http://127.0.0.1:N and pairs as usual
```

| T3 Connect job             | Replacement                                                                                                                      |
| -------------------------- | -------------------------------------------------------------------------------------------------------------------------------- |
| Account sign-in (Clerk)    | Cognito user pool                                                                                                                |
| Linking a machine          | Tag the SSM managed node `t3-owner=<sub>`. For laptops, a self-service Lambda issues a hybrid activation for the signed-in user. |
| "List my machines"         | `ssm:DescribeInstanceInformation`, filtered by tag                                                                               |
| Issuing access credentials | IAM: start sessions only on nodes tagged with your own `sub`                                                                     |
| Tunnel                     | Session Manager port forwarding                                                                                                  |

Checked against AWS docs, per the assistant:

- Identity pools map token claims to principal tags (`sub` and `aud` by default). The trust policy needs `sts:AssumeRoleWithWebIdentity` and `sts:TagSession`.
- `ssm:StartSession` can be restricted with `ssm:resourceTag/<key>`, and allowed documents limited by ARN.

IAM policy sketch, verbatim (the assistant called it untested):

```json
{ "Effect": "Allow", "Action": "ssm:StartSession",
  "Resource": ["arn:aws:ec2:*:ACCT:instance/*", "arn:aws:ssm:*:ACCT:managed-instance/*"],
  "Condition": { "StringEquals": { "ssm:resourceTag/t3-owner": "${aws:PrincipalTag/sub}" } } },
{ "Effect": "Allow", "Action": "ssm:StartSession",
  "Resource": "arn:aws:ssm:*::document/AWS-StartPortForwardingSession" }
```

Other notes from this run:

- The identity pool role must be named `PowerUserPB-*` and carry the PowerUserAccess permissions boundary.
- Turn off guest (unauthenticated) access on the identity pool.
- **Desktop:** use `~/.ssh/config` with `ProxyCommand aws ssm start-session --target %h --document-name AWS-StartSSHSession` and T3's existing desktop-managed SSH. Likely no code change; read but not tested. Needs `sshd` and a key on the host.

### 3.4 The SSM agent and root (run 11)

The official agent runs as root on Linux and macOS. Anyone with `ssm:SendCommand` in the account effectively has root on registered boxes. The three ways around it:

| Option                          | How                                                                                                                                            | Trade-off                                                                                                                                                                                                                       |
| ------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| a. Lock it down with IAM        | Dedicated AWS account. Custom Session document of type `Port`, with the port fixed. Allow only that document's ARN. Nobody gets `SendCommand`. | Account admins can still get root. Without a document restriction, `StartSession` falls back to the default shell document. `ssm:SessionDocumentAccessCheck` exists, but what it does exactly was not confirmed.                |
| b. Sandbox the agent            | Official agent in a rootless container with host networking                                                                                    | Untested                                                                                                                                                                                                                        |
| c. Build the agent into the app | The app registers as the managed node, without root, and implements only `Port` sessions                                                       | The agent is open source (Apache-2.0, Go), but its registration, credential-refresh, heartbeat and control-channel APIs are undocumented. JS, Go and Rust _client_ reimplementations exist; **no third-party agent** was found. |

On "or HTTP?": AWS's service sits between both ends and speaks only its own protocol to each. HTTP and WebSocket travel inside the tunnel as a byte stream.

### 3.5 The SSM session protocol (runs 11–12), from reading the plugin source

```text
1. StartSession (signed API call)         → StreamUrl, TokenValue
2. WebSocket wss://ssmmessages.<region>.amazonaws.com/...
   first frame: OpenDataChannel {TokenValue, ClientId, RequestId, ClientVersion}
3. Binary messages: header = length | 32-byte type | version | created | seq | flags | UUID | SHA-256 | payload type | payload length
   types: input_stream_data, output_stream_data, acknowledge, channel_closed, start/pause_publication
   reliability: sequence numbers, per-message acks, resend timer based on round-trip time
4. Handshake: agent asks for SessionType "Port" (+ optional KMS encryption); client responds; handshake complete
5. Port sessions: a raw byte stream. Several TCP connections are multiplexed with smux
   (xtaci/smux), from agent 3.0.196.0 onward.
```

AWS publishes no spec; the open-source `aws/session-manager-plugin` defines it. The `ssm-session` npm package does browser shells in plain JS. The AWS console's in-browser shell uses the `StreamUrl` + `TokenValue` WebSocket route.

**Limits** (run 12; from reading the source of `streaming.go`, `clientmessage.go`, `config.go`, the port-session files and the agent's `config.go`; nothing run or measured):

1. **Small messages, high overhead.** `StreamDataPayloadSize = 1024` on both sides. Each message has a fixed ~120-byte header (~12%) and a SHA-256 hash. Every data message gets an ack of roughly 250 bytes with a JSON body, about 25% extra traffic in the reverse direction.
2. **Reliability like a basic TCP on top of TCP.**
   - One sequence number for the whole session, delivered strictly in order, so **head-of-line blocking across every forwarded connection**.
   - A 100 ms timer resends only the oldest unacked message, at most ~10 resends/s (~10 KB/s recovery).
   - The resend timeout is between about RTT + 10 ms and 1 s. After 3,000 failed attempts (~5 min) the session is dead.
   - When the resend buffer fills (10,000 messages / ~10 MB on the client; 100,000 / ~100 MB on the agent), the oldest message is **dropped silently**, which can stall the stream for good.
3. **Weak flow control.** The sender never waits for acks. The service can pause and resume the agent. The client's only backpressure is withholding acks. One large transfer can starve everything else, because smux windows share one ordered channel.
4. **Multiplexing and ports.** smux needs agent ≥ 3.0.196.0; older "basic" mode carries one TCP connection at a time. **One port per session**, fixed by the document. Since agent 3.1.1511.0, smux keepalive is off, so only real traffic keeps a session alive.
5. **Lifetime.** Idle timeout 1–60 minutes (default 20). Maximum duration 1–1,440 minutes, with **no maximum by default** (run 18). WebSocket reconnects are fragile: plugin 1.2.835.0 (2026-06-17) fixed "port forwarding sessions dying after a WebSocket reconnect."
6. **Network path.** Everything relays through the regional `ssmmessages` endpoint. There is no global edge.
7. **Encryption.** TLS on each leg, and AWS decrypts in the middle. **Optional KMS encryption does cover port-forwarding data:** port data is sent as payload type `Output`, which KMS encrypts.
8. **No spec.** Behavior varies by agent version, and the plugin checks the version string before using features.

What this means for T3 (the assistant's view): fine for RPC and chat streaming; slow for diffs, images and attachments, which also block the RPC socket; weakest when a phone switches between Wi-Fi and cellular; needs heartbeats under the 60-minute idle cap. "Good enough for control and chat traffic, not a general-purpose fast tunnel."

### 3.6 cloudflared compared with SSM (run 13)

|                                      | SSM session protocol                                                     | `cloudflared`                                                                |
| ------------------------------------ | ------------------------------------------------------------------------ | ---------------------------------------------------------------------------- |
| Transport                            | One WebSocket; custom 1 KB messages, each with its own ack and SHA-256   | **QUIC** by default, falling back to **HTTP/2 over TCP** when UDP is blocked |
| Head-of-line blocking                | One sequence for everything, so one lost message stalls every connection | **QUIC: none across requests.** HTTP/2: TCP-level blocking under packet loss |
| Loss recovery and congestion control | Hand-written: resends only the oldest message, about 10 per second       | Built into QUIC and TCP                                                      |
| Redundancy                           | One WebSocket per session                                                | **"four long-lived connections to two Cloudflare data centers"**             |
| Edge                                 | One AWS region                                                           | Clients enter Cloudflare at their nearest data center                        |
| Cost model                           | Per session (non-EC2 nodes)                                              | Per tunnel, regardless of traffic (why T3 has the reaper)                    |
| Who can read traffic                 | AWS, unless KMS encryption is on                                         | **Cloudflare** (TLS ends at its edge)                                        |

cloudflared is a reverse-proxy connector: each request or WebSocket travels as its own stream. Its limits:

- HTTP and WebSocket only on a public hostname.
- 125 s response timeout; T3 splits forwarded waits into calls of at most 50 s.
- 100 MB uploads on Free/Pro; 128 KB headers.
- Idle limits: 400 s client↔Cloudflare (HTTP/2), 900 s Cloudflare↔origin.
- Unpublished rate limits.
- Content terms below Enterprise restrict heavy media.

Assessment: "cloudflared ≫ SSM" for T3's kind of traffic. frp-on-AWS sits in between.

### 3.7 Zero idle cost (run 14)

| Piece                                                                                 | Idle cost                                                                         |
| ------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------- |
| Cognito user pool + identity pool                                                     | none (billed per active user)                                                     |
| SSM managed nodes                                                                     | none. Registration is free since the paid advanced tier was removed on 2026-06-30 |
| SSM sessions                                                                          | **$0 to EC2**; $0.05 per session to non-EC2 nodes                                 |
| Web app on S3 + CloudFront                                                            | pennies                                                                           |
| A small Lambda for linking and device registration, plus DynamoDB on-demand if needed | none                                                                              |

Two ideas from this run:

- **Bulk data over S3:** the host uploads to S3 and hands the client a presigned URL. This keeps large transfers off the 1 KB-framed tunnel.
- **Session reuse:** reusing sessions is core to the design, not an optimization; try `ResumeSession` before starting a new session. How resumed sessions are billed was not verified.

### 3.8 What zae-tunnel would be (run 15, assistant's framing)

"A remote-access layer with no fixed monthly cost, running entirely in the user's own AWS account." It would reach any HTTP/WebSocket service behind NAT from a browser, a phone or a desktop:

- No inbound ports.
- No third party in the data path except AWS, and with KMS on AWS relays bytes it can't read.
- Access control and audit through Cognito, IAM and CloudTrail (every `StartSession` is logged).
- Not T3-specific.

"The part that's genuinely new": a TypeScript client for SSM _port forwarding_ that runs in browsers and React Native, and acts like a normal WebSocket and `fetch` to the app on top.

Components: the client library (SSM protocol, acks, handshake, KMS, smux, wrapped as WebSocket/HTTP-compatible objects); the host side (official agent in a rootless container, later possibly a minimal built-in agent); an infrastructure template (Cognito pools, per-user IAM, a locked-down `Port` document, the S3 bucket); and the S3 bulk-data channel.

### 3.9 Client mode in browser, mobile and desktop (run 16)

```text
page on https://app.zae.example        (a real HTTPS origin, so all secure-context features work)
  fetch("/zt/<node>/api/...")  <img src="/zt/<node>/asset/...">
        │
        ▼
Service Worker  ── catches every request under /zt/*
        │ MessagePort
        ▼
SharedWorker    ── holds the SSM WebSocket + smux, one session for every tab
        │ HTTP/1.1, one smux stream per request
        ▼
wss://ssmmessages.<region>.amazonaws.com ══► agent ══► 127.0.0.1:<app port>
```

**Web:**

- Browsers have no raw-socket or TLS API, so the transport is emulated while the page stays on a real HTTPS origin.
- The service worker covers `fetch`/XHR, `<img>`, media (with `Range`), iframes and `EventSource`.
- **WebSocket can't be intercepted by a service worker**, so the library provides a WebSocket-compatible stand-in over an smux stream. T3 has an injection point for this, `Socket.WebSocketConstructor`.
- Use a same-origin prefix `/zt/<node>/…`, not a made-up hostname.
- The SharedWorker holds one $0.05 session for all tabs. SharedWorker support: Chrome Android 148+, Safari iOS 16+, Firefox Android 33+. On older browsers, fall back to a leader tab chosen with Web Locks.

**Mobile (React Native):** a native module listens on `127.0.0.1:<random port>` inside the app and speaks SSM. On Android other apps can reach that port, so require a per-launch secret.

**Desktop:** the Electron main process runs the listener, or a SOCKS proxy.

**Hiding contents from AWS:** option 1 is KMS session encryption (start here). Option 2 is end-to-end TLS in JS inside the tunnel (`subtls`, which calls itself a proof-of-concept, or rustls compiled to WASM); treat it as a later step.

The proposed library API: `zt.fetch` / service worker (web), `zt.WebSocket` (all clients), `zt.listen()` (desktop and mobile), all on one shared protocol core.

### 3.10 A public URL for a plain browser (run 17, the cloudflared-equivalent question)

The answer: "ordinary HTTP requests, yes, with no idle cost. WebSockets, not cleanly."

Why SSM alone can't do it:

- cloudflared works because Cloudflare runs an always-on public edge.
- SSM has no public HTTP front door. Something on the internet must accept the browser's HTTPS **and** act as the SSM client toward the box.
- CloudFront, API Gateway and Lambda function URLs can accept the request, but none can **hold** a two-way connection to the box between requests.

| Option                                                                                                                                                                  | Native browser HTTP                                                                                                         | Native browser WebSocket                                                                                                                                                                                                                                                                                                          | Idle cost                                                                                                       |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| **A. CloudFront → Lambda function URL (streaming) → SSM → `127.0.0.1:port`**                                                                                            | **Yes.** Includes streamed responses: Server-Sent Events, up to ~15 minutes per invocation, up to 200 MB with streaming on. | **No.** Lambda's web docs say WebSocket upgrades aren't supported.                                                                                                                                                                                                                                                                | **$0**                                                                                                          |
| **B. A + API Gateway WebSocket as a relay.** The host also connects to the same WebSocket API as a client; a Lambda + DynamoDB pairs connections and forwards messages. | Yes (via A)                                                                                                                 | **Yes, with hard limits:** connections end after **2 hours**, idle connections after **10 minutes**, messages cap at **128 KB** (sent in frames of at most **32 KB**). None of these can be raised. Every message also triggers a Lambda run. The browser speaks WebSocket natively, but it's a message relay, not a byte tunnel. | ~$0 (the host's always-on connection is billed per minute, a negligible amount)                                 |
| **C. One small always-on EC2 instance** (public IPv4 + Caddy + frps) serving _all_ your tunnels                                                                         | Yes                                                                                                                         | **Yes, transparently**, like `cloudflared`                                                                                                                                                                                                                                                                                        | A few dollars a month for the instance and public IPv4. Spread across every tunnel; it doesn't grow per tunnel. |

Option A's catch: each Lambda container needs its own SSM session. Reuse it while the container is warm. A thawed container may find its session dead. Expect a few hundred milliseconds when a request has to open a session.

The suggested pitch: **"cloudflared, with no idle cost, for HTTP apps; for WebSocket apps, add our client library or a tiny edge."**

### 3.11 SSM-client edge: the main design (run 18)

Prompted by the user's question about having the edge talk SSM instead of shipping frp.

```text
browser ──HTTPS/WSS (native)──► edge EC2: Caddy (TLS, *.tunnels.example.com)
                                   │ reverse proxy by hostname → 127.0.0.1:<local port>
                                   ▼
                            session broker (SSM client)
                                   │ AWS-StartPortForwardingSession (or a locked-down Port doc)
                                   ▼
                    ssmmessages ══► SSM agent on your box ══► 127.0.0.1:<app port>
```

**Components:**

- **Caddy:** wildcard certificate through DNS-01 on Route 53. It proxies HTTP and WebSockets transparently. Because SSM carries raw TCP, **WebSockets just work** and the browser needs no extra code.
- **Session broker:** maps hostname → node through tags, e.g. `zt-host=foo` → `foo.tunnels.example.com`. On the first request for a host it opens a port-forwarding session and points Caddy's upstream at that local port. Start with one `session-manager-plugin` process per session (one local port each). At scale, one process built on the plugin's Go packages or `ssm-session-client`.
- **The edge's IAM role:** `ssm:StartSession` only on tagged nodes, and only with your Port document.

|                      | frps on the edge                                                                       | SSM-client edge                                                                                        |
| -------------------- | -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| Software on the box  | frpc + config + credentials                                                            | **SSM agent only.** Root as before, but a rootless container works.                                    |
| Who connects         | The box dials the edge                                                                 | **The edge dials the box**, through AWS                                                                |
| Adding a second edge | Hard: each box's connection lands on one frps, so traffic has to be routed to that one | **Easy: every edge can open its own session to any box.** Add edges behind DNS with no sticky routing. |
| Registering a box    | Your own credentials and plugin                                                        | Hybrid activation and a tag                                                                            |

**What to watch:**

1. **The edge becomes the trusted broker.** Its role can reach every box, much like Cloudflare or T3's relay. So it must authenticate users and check that they own the hostname, e.g. Cognito OIDC in front of Caddy (`forward_auth` / oauth2-proxy), plus the app's own login. The edge sees plaintext, but it's your instance.
2. **SSM's protocol limits move to the edge↔box leg.** The browser↔edge leg is native and fast. Mitigations: separate sessions per box for WebSockets and for bulk HTTP; keep the edge in the same region as the boxes' SSM endpoint.
3. **Session cost on non-EC2 boxes:** billed per reconnect, not per request. The idle cap is ≤ 60 minutes, so either send a light health check through the tunnel or close idle sessions on purpose. There is no maximum duration by default. Kept warm, that's about $1.50–$5 per box per month. Opened on demand, the first request in a burst waits about a second for the session to start.
4. **Fixed cost:** one small instance plus public IPv4, shared by every tunnel.

| Mode                           | Box runs      | Browser                      | Idle cost                  |
| ------------------------------ | ------------- | ---------------------------- | -------------------------- |
| Public URL (Lambda), HTTP only | SSM agent     | native HTTP                  | $0                         |
| Client library                 | SSM agent     | library + native page        | $0                         |
| **Edge (this)**                | **SSM agent** | **fully native HTTPS + WSS** | one small instance, shared |

"All three modes need only the SSM agent on the box. The difference is _where_ the SSM client runs: in Lambda, in the browser, or on the edge." For T3, edge mode needs no T3 code changes: point the environment at `https://foo.tunnels.example.com`.

### 3.12 Traffic legs and CloudFront (run 19)

```text
browser ◄──(1)── edge EC2 ◄──(2)── ssmmessages (regional) ◄──(3)── your box
```

| Leg                                                      | What's billed                                                                                                                                                                                                                               | Status                                                                                                                                                 |
| -------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **(1) Edge → browser** (responses, streaming, downloads) | AWS internet egress, us-east-1 per the pricing API (published 2026-11-19): **first 100 GB/month free**, counted across your whole account; **then $0.09/GB** up to 10 TB, $0.085/GB for the next 40 TB. Traffic _in_ from browsers is free. | **Verified.** This is the main traffic cost.                                                                                                           |
| **(2) Edge ↔ `ssmmessages`**                             | Same region, over the instance's public IP. AWS's port-forwarding posts say there's no Session Manager fee but "standard data transfer rates apply." SSM isn't on EC2's list of services with free same-region transfer.                    | **Unverified.** Don't add a NAT gateway or a VPC interface endpoint to dodge it: both charge by the hour _and_ per GB, which brings back an idle cost. |
| **(3) `ssmmessages` ↔ your box**                         | Traffic from your box into AWS is free. For traffic from AWS out to a non-EC2 box, SSM's pricing page lists only the $0.05 per session and says nothing about bandwidth.                                                                    | **Unverified.** Confirm before relying on "no traffic charges."                                                                                        |

The protocol inflates the bytes on any billed leg: about +12% for headers, plus roughly 25% of the payload coming back as acks.

**CloudFront in front of the edge:**

- It carries WebSockets, and transfer from AWS origins to CloudFront is free.
- Pay-as-you-go: 1 TB/month and 10M requests free, permanently.
- Or flat-rate plans with no overages: Free at $0 (100 GB, 1M requests), Pro at $15 (50 TB, 10M requests). Accounts still on the AWS Free Tier can't use these plans.
- Serve S3 bulk data through CloudFront too.

```text
monthly ≈ small instance + public IPv4
        + max(0, CloudFront egress − 1 TB) × ~$0.085
        + sessions ($0 to EC2; $0.05 each to non-EC2 boxes)
        + leg (2)/(3) data transfer — to be confirmed
```

Compared with the alternatives: Cloudflare Tunnel charges no bandwidth fees, within its content terms. Client mode skips legs (1) and (2), leaving only the unverified leg (3).

### 3.13 Fargate edge (run 20, after the user said "use Fargate … so we stay serverless")

The assistant's two catches: an always-on Fargate task is "serverless" only in that there's no OS to patch; it still costs money while idle. And **CloudFront can't point directly at a Fargate task**: VPC origins support only ALB, NLB and EC2.

Avoiding a load balancer:

1. The task gets a public IP. An EventBridge rule on ECS task-state changes triggers a Lambda that updates a Route 53 record (e.g. `origin.tunnels.example.com`) with a short TTL.
2. CloudFront uses that hostname as its origin, which gives the 1 TB free egress, WebSockets, and a stable URL.
3. CloudFront requires the origin's certificate to match the origin's hostname. The container gets a Let's Encrypt cert with DNS-01 on Route 53 at start-up, or loads one from Secrets Manager.
4. Deploys: briefly run old and new tasks side by side, or accept a gap of a few seconds.

**Scale to zero on Fargate:**

- ECS desired count = 0 while idle; a CloudWatch alarm scales the service to 0 after N minutes without traffic.
- **Waking:** a CloudFront origin group fails over to a small Lambda that sets desired count to 1 and returns `503` with `Retry-After`.
- CloudFront only fails over for GET/HEAD/OPTIONS, so a WebSocket client simply reconnects once the task is up.
- The first request after a sleep waits for a Fargate cold start, likely tens of seconds (not measured). Fine for personal use, bad for webhooks or shared use.

| Edge mode                                                                       | Monthly floor     | Notes                                              |
| ------------------------------------------------------------------------------- | ----------------- | -------------------------------------------------- |
| Fargate, always on (ARM, public IP, DNS updated on change, CloudFront in front) | **~$10.86**       | No OS to manage; fully native HTTPS and WebSockets |
| Fargate, scale to zero                                                          | **~$0 when idle** | First request after a sleep waits tens of seconds  |
| Fargate behind an ALB                                                           | ~$27+             | Avoid it                                           |

The run-20 recommendation was Fargate always-on as the default, scale-to-zero as a "personal" option.

### 3.14 EC2 scaled to zero (run 21, the final answer)

"EC2 scaled to zero is cheaper than Fargate and simpler to run, because it keeps its disk while stopped."

|                             | Running                                    | Stopped (idle)                                      |
| --------------------------- | ------------------------------------------ | --------------------------------------------------- |
| `t4g.nano`                  | $0.0042/h                                  | $0                                                  |
| Public IPv4 (auto-assigned) | $0.005/h                                   | $0, released on stop                                |
| ~~Elastic IP~~              | $0.005/h                                   | **$0.005/h, charged even when stopped**, so skip it |
| 8 GB gp3 root volume        | $0.64/month                                | **$0.64/month**                                     |
| **Total**                   | **~$0.0092/h** (~$6.72/month if always on) | **~$0.64/month**                                    |

| Edge                                 | Idle floor       | Awake per hour | Always on     |
| ------------------------------------ | ---------------- | -------------- | ------------- |
| **EC2 `t4g.nano`, scale to zero**    | **~$0.64/month** | ~$0.0092       | ~$6.72/month  |
| Fargate ARM 0.25 vCPU, scale to zero | $0               | ~$0.0149       | ~$10.86/month |

Why EC2 suits this better, per the assistant:

1. **The disk survives a stop:** the TLS certificate, Caddy config, broker binary and caches all persist. Fargate starts from its image every time.
2. **CloudFront can reach it privately:** EC2 is supported as a CloudFront VPC origin. That gives a stable target by instance ID, no public HTTP port, and no DNS updates or certificate-matching rules for the CloudFront-to-edge leg.
   - The instance still needs outbound access to `ssmmessages`. NAT gateways and VPC endpoints charge hourly, so keep the auto-assigned public IPv4 for outbound traffic ($0.005/h, only while running).
   - If SSM endpoints accept IPv6 (unverified), an IPv6-only instance with a free egress-only gateway would drop that charge too.
3. **Shutting down is simple:** set the instance to stop on OS shutdown; a systemd timer reads Caddy's metrics and runs `shutdown -h now` after N minutes with no requests and no open WebSockets. No CloudWatch alarms or ECS scaling.

```text
browser ─► CloudFront ─► primary origin: EC2 (VPC origin)
                      └► if it's down (GET/HEAD/OPTIONS): wake Lambda
                            ec2:StartInstances(edge) → 503 + Retry-After
EC2 boot (systemd): Caddy + SSM broker start; open sessions on demand
idle N minutes → shutdown -h → stopped (~$0.64/month)
```

WebSocket clients reconnect once the edge is up; T3's client already handles reconnecting.

**Caveats:**

- **Start-up time:** probably faster than a Fargate cold start (no image pull), but not measured. Expect seconds to tens of seconds.
- **CPU credits:** `t4g` defaults to "unlimited" mode, so sustained relaying (1 KB messages, a SHA-256 hash on each) can add CPU-credit charges. Set "standard" mode or move to `t4g.micro`.
- **The OS is yours:** Amazon Linux 2023 with automatic security updates, or rebuild the AMI regularly.

Final recommendation (assistant): **"EC2 `t4g.nano` scaled to zero as the default edge"**: about $0.64/month idle, about a cent per hour in use. Fargate always-on remains the option for anyone who won't manage an OS. **The user did not respond; this conflicts with the user's stated Fargate/serverless preference (D9).**

### 3.15 How WebSockets are handled, by mode

| Mode                            | WebSocket handling                                                                                                                          |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| Edge mode (Caddy + broker)      | Transparent. Caddy proxies the upgrade, and SSM carries raw TCP.                                                                            |
| CloudFront in front of the edge | CloudFront carries WebSockets. Origin-group failover (the wake path) works only for GET/HEAD/OPTIONS, so WS clients reconnect after a wake. |
| Lambda public-URL mode          | Not supported; Lambda doesn't do WS upgrades.                                                                                               |
| API Gateway WS relay            | Message relay with hard limits: 2 h, 10 min idle, 128 KB messages, 32 KB frames.                                                            |
| Client-library mode             | A WebSocket-compatible stand-in over an smux stream; service workers can't intercept WS.                                                    |
| ALB (earlier options)           | Supported, but raise the idle timeout above the 60 s default.                                                                               |

---

## 4. Rejected options and why

Most of these were judged by the assistant; only frp, and arguably EC2 for the always-on edge, were steered away from by the user.

| Option                                                                       | Why rejected or deprioritized                                                                                                                                                                                                                                                                                                                                             | By whom                                                                      |
| ---------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------- |
| Cloudflare Tunnel / cloudflared itself                                       | Not AWS-only (D1). TLS ends at Cloudflare's edge, so Cloudflare can read traffic. Per-tunnel billing needs a reaper. Remains the performance benchmark (QUIC, multi-edge).                                                                                                                                                                                                | User's AWS-only constraint; assistant's analysis                             |
| frp (frps on the edge, frpc on the box)                                      | Needs extra software and credentials on the box. HA is hard because each box connects to one frps. The run-9 design needed ALB + NLB + Fargate. Replaced by the SSM-client edge.                                                                                                                                                                                          | User (run 18: "so we don't need to ship frps"); assistant agreed it's better |
| Reverse SSH (`ssh -NR`) to an EC2 instance behind an ALB                     | Early suggestion for "only your own machines". Superseded. Needs an ALB (~$16.43/month).                                                                                                                                                                                                                                                                                  | Assistant (implicitly superseded)                                            |
| ALB                                                                          | ~$16.43/month floor ($0.0225/h), which works against zero idle cost. "Fargate behind an ALB ~$27+ — avoid it."                                                                                                                                                                                                                                                            | Assistant                                                                    |
| NLB                                                                          | Same price as an ALB; was part of the frp design                                                                                                                                                                                                                                                                                                                          | Assistant                                                                    |
| API Gateway (WebSocket)                                                      | Hard limits: 2 h connections, 10 min idle, 128 KB messages / 32 KB frames, a Lambda run per message. A message relay, not a byte tunnel. Kept only as "Option B".                                                                                                                                                                                                         | Assistant                                                                    |
| Lambda function URL alone                                                    | No WebSocket upgrades. Fine for HTTP-only "public URL" mode.                                                                                                                                                                                                                                                                                                              | Assistant (kept as a mode)                                                   |
| Elastic IP                                                                   | $0.005/h **even while stopped**; use the auto-assigned public IPv4 instead                                                                                                                                                                                                                                                                                                | Assistant                                                                    |
| NAT gateway / VPC interface endpoints (for reaching `ssmmessages`)           | Hourly plus per-GB charges bring back idle cost                                                                                                                                                                                                                                                                                                                           | Assistant                                                                    |
| AWS IoT Secure Tunneling                                                     | Needs a local proxy on both ends; browsers can't run one                                                                                                                                                                                                                                                                                                                  | Assistant                                                                    |
| Client VPN, Verified Access, VPC Lattice, CloudFront VPC origins as a tunnel | All assume the service is already inside your network                                                                                                                                                                                                                                                                                                                     | Assistant                                                                    |
| SSM client mode for web/mobile as "not workable"                             | **Retracted** after the user pushed back; it works with a JS protocol implementation                                                                                                                                                                                                                                                                                      | User challenge → assistant revised                                           |
| Running the official SSM agent as root, unrestricted                         | Anyone with `ssm:SendCommand` gets root on the box. Mitigations: IAM lockdown, rootless container, custom agent.                                                                                                                                                                                                                                                          | User challenged; assistant offered options                                   |
| Fargate for the edge                                                         | Not rejected. CloudFront VPC origins don't support Fargate, so it needs DNS updates and cert matching; slower cold start; no persistent disk. The assistant prefers EC2 scaled to zero, but the user wanted Fargate for serverless. **Unresolved.**                                                                                                                       | Assistant preference, not confirmed                                          |
| Names `ztunnel` / `z-tunnel`, `ssm-tunnel` / `ssmtun`                        | Taken, or tie the name to SSM                                                                                                                                                                                                                                                                                                                                             | Assistant                                                                    |
| Cognito device authorization grant (RFC 8628)                                | Cognito user pools don't support it natively. The AWS sample (`aws-samples/cognito-device-grant-flow`) has security problems (`Math.random()` codes, one-click GET approval without CSRF, refresh tokens by default, no rate limit, plaintext DynamoDB, no TTL) and bugs. Use loopback PKCE instead, with `ssh -L` / SSM port forwarding / copy-paste for headless boxes. | Assistant (runs 6–8)                                                         |

---

## 5. Costs (as stated in the thread)

All us-east-1 unless noted. The "source / date" column is what the assistant cited.

| Item                                                          | Price                                                                                                    | Source / date as stated                                                                                                                                      |
| ------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| SSM session to an EC2 node                                    | $0                                                                                                       | AWS Systems Manager pricing page                                                                                                                             |
| SSM session to a non-EC2 (hybrid) node                        | **$0.05 per session**, starting 2026-09-30                                                               | SSM pricing page; the paid advanced-instances tier was removed 2026-06-30. The page doesn't say whether port forwarding counts as a session; assume it does. |
| SSM managed-node registration                                 | Free (since 2026-06-30)                                                                                  | SSM pricing                                                                                                                                                  |
| `ResumeSession` billing                                       | **Unknown**                                                                                              | not verified                                                                                                                                                 |
| ALB                                                           | $0.0225/h ≈ $16.43/month before traffic; NLB the same                                                    | AWS Pricing API, published 2026-11-25                                                                                                                        |
| Internet egress                                               | First 100 GB/month free (account-wide); $0.09/GB up to 10 TB; $0.085/GB for the next 40 TB; inbound free | AWSDataTransfer Pricing API, published 2026-11-19                                                                                                            |
| CloudFront                                                    | 1 TB/month + 10M requests free, permanently; AWS origin → CloudFront transfer free                       | CloudFront pricing / free-tier blog                                                                                                                          |
| CloudFront flat-rate plans                                    | Free $0 (100 GB, 1M requests); Pro $15 (50 TB, 10M requests); not for accounts on the AWS Free Tier      | PricingPlanManager docs / AWS blog                                                                                                                           |
| S3 → internet direct                                          | $0.09/GB (use CloudFront instead)                                                                        | as stated, run 19                                                                                                                                            |
| Fargate ARM                                                   | $0.03238/vCPU-h, $0.00356/GB-h; 0.25 vCPU / 0.5 GB = $0.00988/h ≈ $7.21/month                            | AmazonECS Pricing API, published 2026-11-25                                                                                                                  |
| Fargate x86                                                   | $0.04048/vCPU-h, $0.004445/GB-h; $0.01234/h ≈ $9.01/month                                                | same                                                                                                                                                         |
| Public IPv4                                                   | $0.005/h ≈ $3.65/month                                                                                   | AmazonVPC Pricing API                                                                                                                                        |
| Fargate ARM always-on + public IPv4                           | ~$10.86/month                                                                                            | derived                                                                                                                                                      |
| Fargate awake per hour (scale to zero)                        | ~$0.0149/h                                                                                               | derived                                                                                                                                                      |
| Fargate behind an ALB                                         | ~$27+/month                                                                                              | derived                                                                                                                                                      |
| EC2 `t4g.nano`                                                | $0.0042/h                                                                                                | `aws pricing get-products`, us-east-1 (no date given)                                                                                                        |
| gp3                                                           | $0.08/GB-month → 8 GB = $0.64/month                                                                      | same                                                                                                                                                         |
| Elastic IP                                                    | $0.005/h, charged even when stopped                                                                      | as stated                                                                                                                                                    |
| EC2 `t4g.nano` edge, scale to zero                            | ~$0.0092/h awake; ~$0.64/month idle; ~$6.72/month always on                                              | derived                                                                                                                                                      |
| Break-even vs ALB alone (reverse SSH to EC2)                  | ~330 non-EC2 sessions/month (~$16.43 + EC2 floor)                                                        | derived, run 14                                                                                                                                              |
| Break-even vs ALB + NLB + Fargate (frp)                       | ~660+ sessions/month (~$32.85 + Fargate floor)                                                           | derived, run 14                                                                                                                                              |
| Warm edge sessions per non-EC2 box                            | ~$1.50–$5 per box per month                                                                              | estimate, run 18                                                                                                                                             |
| Mobile client mode without reuse                              | 30 opens/day ≈ $1.50 per user per day; ~20 opens/day ≈ 600 sessions/month                                | estimate, runs 11 and 14                                                                                                                                     |
| Traffic legs (2) edge↔`ssmmessages` and (3) `ssmmessages`↔box | **Unverified**                                                                                           | "standard data transfer rates apply" (AWS blog posts); the SSM pricing page is silent on bandwidth                                                           |
| Cognito                                                       | Billed per active user; no idle cost                                                                     | as stated, no figure                                                                                                                                         |

---

## 6. Open questions and unresolved issues (end of thread)

1. **Fargate or EC2 scaled to zero for the edge?** The user said "use Fargate instead of EC2, so we stay serverless," then asked "what about EC2 scaled to zero?" The assistant recommended EC2 `t4g.nano` scaled to zero as the default. **The user never confirmed.**
2. **Traffic charges on legs (2) and (3) are unverified.** The proposed test: push a known number of GB through one session to an EC2 box and one to a hybrid node, then read the data-transfer usage types in Cost Explorer a day later.
3. **`ResumeSession` billing:** does a resumed session count as a new $0.05 session?
4. **Does port forwarding count as a "session" for the $0.05 fee?** The pricing page doesn't say; the assumption is yes.
5. **Do SSM endpoints accept IPv6?** If so, an IPv6-only edge with an egress-only gateway would drop the public IPv4 charge.
6. **Unmeasured latencies:** EC2 start from stopped, Fargate cold start, SSM session setup (~1 s estimated), and SSM throughput under 1 KB framing.
7. **Securing the host agent:** IAM lockdown with a custom `Port` document, a rootless container (untested), or a custom minimal agent (undocumented APIs; none exists yet). What `ssm:SessionDocumentAccessCheck` does exactly is unconfirmed.
8. **AWS service terms:** not checked whether using Session Manager as an application data path conflicts with them.
9. **The protocol is undocumented** and changes with agent and plugin versions. This is the biggest long-term risk.
10. **Does the SSM API allow browser (CORS) calls to `StartSession`?** Unverified; client mode only. The fallback is a Lambda that returns `StreamUrl` and `TokenValue`.
11. **Edge auth design:** Cognito OIDC via Caddy `forward_auth` or oauth2-proxy, plus hostname-ownership checks. Proposed, not settled.
12. **Which modes to build, and in what order:** edge mode, Lambda public-URL mode, client library. Earlier the assistant suggested prototyping desktop SSH-over-SSM → a browser spike → the agent decision. No phase plan was agreed.
13. **Hostname → node mapping:** tag-based (`zt-host=foo`) was proposed; how a box gets its name, and how ownership is recorded, isn't settled.
14. **Idle-shutdown signal and session keep-warm policy** (health checks vs closing idle sessions), especially given the $0.05 fee on non-EC2 boxes.
15. **The spec was offered twice and never written.**

---

## 7. T3 Connect constraints relevant to zae-tunnel

- **What T3 needs from a tunnel:** HTTPS plus long-lived **WebSockets** (the RPC socket) to the `t3` server on `http://127.0.0.1:<t3 port>`. All client↔environment HTTP and WS traffic goes over the tunnel; the relay only does setup. Forwarded waits are split into calls of ≤ 50 s, because of Cloudflare's 125 s response timeout. Edge mode needs no T3 code changes: point the environment at `https://foo.tunnels.example.com`.
- **Auth stays end-to-end in T3:** T3's own pairing and session login sit on top of any tunnel. Getting through SSM or the edge alone doesn't grant a T3 session. The relay is a trusted broker that can mint credentials; `requireConnectDeviceApproval` limits that.
- **Client seams:**
  - The RPC socket is built from an injected `Socket.WebSocketConstructor` (`packages/client-runtime/src/rpc/session.ts:180`).
  - Connection routes (`relay`, `ssh`) live in `packages/client-runtime/src/connection/routes.ts`; an `ssm` route type was suggested.
  - The mobile app already runs a loopback listener for device preview.
  - T3's client already reconnects WebSockets.
- **CLI login:** loopback PKCE on `127.0.0.1:34338/callback`. The CLI forces device flow when `SSH_CONNECTION` / `SSH_TTY` is set or there's no TTY (`apps/server/src/cli/connect.ts:80`). Cognito lacks device flow (see section 4).
- **Files a Cloudflare replacement would touch, for a full T3 Connect port:**
  - relay: `ManagedEndpointProvider`, the reaper;
  - server: `ManagedEndpointRuntime`, `managedTunnelStartup`, `relayClient.ts`.
  - cloudflared runs with QUIC and remembers an HTTP/2 fallback (`HTTP2_FALLBACK_STATE`).
- **Account constraint:** IAM roles must be named `PowerUserPB-*` and carry the `arn:aws:iam::aws:policy/PowerUserAccess` permissions boundary (from the user's environment, repeated in the thread).
