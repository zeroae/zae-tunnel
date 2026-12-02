# Results: does the SSM service accept an agent of our own for one Port session? (issue #18)

Throwaway prototype, run 2026-12-02 04:35–04:53 UTC against account `<account>`, us-east-1. Code is `src/`, outputs are in `out/`
(account id and user name redacted). Never built or run: AWS's agent.

## Verdict

**Yes, through every step I tried.** An ordinary Linux process, as an unprivileged user, with no container, registered as a
managed node under the name `zae-tunnel-agent`, showed `Online`, received `Port` sessions on the control channel, completed the
handshake and carried HTTP through the AWS CLI's `session-manager-plugin` 1.2.779.0 to one local port: a page, a 3 MB file with
a matching SHA-256, and four concurrent smux streams. It refused a different port, a different host, a shell session and Run
Command. Two things stand in the way of calling the refusals "clean" (step 5), and several reliability parts were not built.

## Step by step

**1. Registration: yes.** `RegisterManagedInstance`, anonymous (no `Authorization`), JSON 1.1, user agent `zae-tunnel-agent/0.0.1`,
body `ActivationCode, ActivationId, PublicKey` (base64 PKIX DER of a 2048-bit RSA key), `PublicKeyType: "Rsa"`, `Fingerprint`
(a random UUID; no hardware hash, no `Provider`). Response: `HTTP 200 {"InstanceId":"mi-0c264af0a64804f75"}` (`out/step1.txt`).

**2. Credentials and heartbeat: yes, two corrections.**
- `RequestManagedInstanceRoleToken` with the same fingerprint, signed the way the source shows (SigV4-shaped
  `Authorization: AWS4-HMAC-SHA256 Credential=<mi-id>/<date>/us-east-1/ssm/aws4_request, SignedHeaders=content-type;host;x-amz-date;x-amz-target, Signature=<base64 RSA-PSS SHA-256 salt 32 over the string to sign>, SignedHeaderValues=…`):
  HTTP 200 on the first try, role credentials valid 3600 s, `UpdateKeyPair=false`. I did not try leaving out `SignedHeaderValues`.
- `UpdateInstanceInformation` (SigV4, role credentials) with `AgentName=zae-tunnel-agent`, `AgentVersion=0.0.1`: first answer
  `400 InvalidInstanceInformationValue "SSMConnectionChannel can only be service endpoint name"` because I sent `"MGS"`; with
  `"ssmmessages"` it answered `200 {}` (`out/step2-first-attempt-400.txt`, `out/step2-ownname.txt`). No need to fall back to AWS's agent name.
- `describe-instance-information` before the first heartbeat: `PingStatus ConnectionLost`; after: `Online`, `AgentVersion 0.0.1`,
  `PlatformType Linux`, `ResourceType ManagedInstance`, `IsLatestVersion false`, `ComputerName` and `IPAddress` as we sent them.
  The CLI output has no agent-name field, so I cannot show what name the service stored.

**3. Control channel: yes.** Host is `ssmmessages.us-east-1.amazonaws.com` (the source comment's `ssm-messages` does not resolve).
`GET wss://…/v1/control-channel/<mi-id>?role=subscribe&stream=input`, SigV4 headers (service `ssmmessages`, role credentials)
on the upgrade: `101`. `POST /v1/control-channel/<mi-id>` `{MessageSchemaVersion:"1.0",RequestId}`: `201` with XML `TokenValue`.
First text frame `OpenControlChannelInput` with `AgentVersion`, `PlatformType`. After that the service sent `interactive_shell`
(binary message, type string `interactive_shell`) when a session was started from the client (`out/step4-attempt3-agent.txt` shows the raw payload and the decoded `content`, cut at 600 characters per line; the shell payload is in `out/step5b-shell-agent.txt`). Payload of a Port session,
1494 bytes: JSON with **lower-case** keys `schemaVersion`, `taskId` (`<account>:<session id>`), `topic` (`test_topic`) and `content`,
a JSON string holding `RunAsUser`, `Parameters` (flat strings `portNumber`, `localPortNumber`), `DocumentContent`
(`sessionType:"Port"`, `inputs` with `kmsKeyId:""`, `properties:{type:"LocalPortForwarding", portNumber:"{{ portNumber }}", localPortNumber:"{{ localPortNumber }}"}`
(templates not resolved: the agent must substitute from `Parameters`), `SessionOwner` (an ARN), `SessionId`, `DocumentName`.
The default shell session is 701 bytes: no `DocumentName`, `sessionType:"Standard_Stream"`, empty parameters.
No acknowledgement of `interactive_shell` is needed: the session reached `Connected` as soon as the data channel was open.

**4. Data channel and one connection: yes.** `POST /v1/data-channel/<session id>` `{…,ClientId:<any UUID we make up>}`: `201` + token;
WebSocket `…?role=publish_subscribe` (no `stream` parameter); text frame `OpenDataChannelInput` with `ClientInstanceId` = the mi id.
Then `agent_session_state Connected`, a handshake request (payload type 5) with `AgentVersion` and
`SessionType`/`Port` whose `Properties` carry `portNumber`, `localPortNumber`, `type`; the plugin answered
`{"ClientVersion":"1.2.779.0","ProcessedClientActions":[{"ActionType":"SessionType","ActionStatus":1,…}]}`; we sent
`HandshakeComplete`; the plugin sent `SYN` for stream 3, then 5, 7, …; we dialled `127.0.0.1:19237` per stream. `curl` returned
the test app's page twice (`out/step4-attempt6-client.txt`); `out/step4c-large-and-concurrent.txt`: 3,000,000 bytes, same SHA-256
both ends, 0.16 s, plus 3 parallel requests (4 smux streams in all). With a reported agent version of `2.3.672.0` the plugin used
basic mode instead of smux and that worked too (`out/step4b-basic-2.3.672.0-*.txt`).
What the service/client required that the research did not list, in the order I hit them:
1. **Reported `AgentVersion` gates `StartSession`.** With `0.0.1` the CLI says `BadRequest … The version of SSM Agent on this instance doesn't support Port Forwarding`
   (`out/step3-agentversion-0.0.1-client.txt`; also `2.3.600.0`). `2.3.672.0` and `3.3.5828.0` pass. `2.3.671.0` also passed, probably because the service
   still held the previous heartbeat's value; the exact floor is not established. The name is not checked, only the version.
2. **The session id contains `@`**, so the canonical path of the SigV4 request must percent-encode it (`%40`); without that
   `CreateDataChannel` answers `403 Server authentication failed` (`out/step4-attempt3-agent.txt`). The control channel is unaffected.
3. **The service drops what the agent sends before the client has connected.** Right after `OpenDataChannel` it sends
   `pause_publication`, later `start_publication`. The handshake request sent before that was lost and the plugin never answered
   (`out/step4-attempt4-*.txt`: session `Connected`, no local port). Fix: keep unacknowledged messages, hold while paused, resend all on `start_publication`
   (plus a 1 s resend of the oldest). After that every message was acknowledged by the plugin (one ack per message, sequence numbers as in the research).
4. **The handshake request's `Properties` must include `localPortNumber`** (and `portNumber`, `type`); without it the plugin opened a random local port (42141).
5. The plugin chooses smux or basic mode from the **agent version we put in the handshake** (smux above 3.0.196.0, as the research said); with smux it disables keep-alive for agent
   versions above 3.1.1511.0. I saw no keep-alive (NOP) problem in 3 MB / 4 streams; I did not run long idle sessions.

**5. Refusals: the agent refuses; the caller is told only if the agent opens the data channel to say so.**
- *Other port* (`portNumber=19238`, `out/step5a-*`), *other host* (`…ToRemoteHost host=10.1.2.3`, `out/step5d-*`), *shell* (no document, `out/step5b-*`): the agent receives
  `interactive_shell`, decides from `sessionType`/`host`/`portNumber`, and never dials anything but the allowed address.
  - Replying with `agent_task_complete` (`FinalTaskStatus: Failed`, as the source builds it, `TaskId` either the session id or `<account>:<session id>`): the service sent no
    `agent_task_acknowledge` and ignored it. The session stayed `Connecting` and the `aws` command printed nothing for 20 s (until I terminated it). That is the failure to avoid.
  - Opening the data channel anyway and sending `agent_session_state Connected` then `Terminating`, then closing: the caller's `aws` exits within about 2 s with
    `Exiting session with sessionId: …`; `describe-sessions` shows `Terminating`, then `Terminated`, reason `None`. No refusal text reaches the caller. (I did not try sending an `Error`-type stream message first.)
- *Run Command* (`AWS-RunShellScript`, `out/step5c-*`): the agent receives `agent_job` (topic `aws.ssm.sendCommand`, `jobId aws.ssm.<command id>.<mi id>`, 1508 bytes) twice (the
  service resends when unacknowledged) and later `agent_job` with topic `aws.ssm.cancelCommand` when I cancelled. Ignored: the invocation stays `Pending`/`Delayed`. Replying `agent_job_ack` with
  `statusCode 51403`, `errorMessage UnexpectedDocumentType` (as the source's `ackSkipCodes` do): the invocation changes to `InProgress` and stays there; the caller is never told it failed.
  I did not try `agent_job_reply`. Nothing was executed (marker file absent).

## What the service checks or ignores (from what I saw)
- Checks: the RSA signature (`RequestManagedInstanceRoleToken`); the SigV4 signature on `ssmmessages` including `%40` in the path; the reported **agent version** at `StartSession`; that the data channel token matches.
- Ignores or accepts: the agent **name** (`zae-tunnel-agent`) and user agent at registration, heartbeat and channel opens; an arbitrary random-UUID fingerprint (registration and token); no `Provider`; any `ClientId`; no acknowledgement of
  session start; the version and name we send on `OpenControlChannel` (I always sent the same version as in the heartbeat; a mismatch was not tried).
- Not tested: fingerprint drift, key rotation, AWS's own agent name, KMS (Session Manager preferences were not touched, `kmsKeyId` was empty, so research unknown #5 stands), the effect of `OpenControlChannel`'s `AgentVersion` alone.

## Corrections to the research note (`own-agent-port-only`)
1. MGS host is `ssmmessages.<region>.amazonaws.com`, not `ssm-messages.<region>…`.
2. `SSMConnectionChannel` must be `ssmmessages`, not `"MGS"`.
3. Start-session outer keys are lower-case (`taskId`, …), `taskId` has the account id prefix, `Parameters` values are plain strings, `properties` still hold `{{ name }}` templates.
   The data channel `ClientId` is the agent's own choice (answers the note's "I did not trace" remark).
4. The service never sent `agent_task_acknowledge` in any run (I never sent a success `agent_task_complete`); nothing acks the start of a session; the data channel does it (answers unknown #3).
5. The service drops agent output until `start_publication`; resend is mandatory, not an optimisation.
6. The canonical path needs `@` encoded as `%40` for data channels.
7. The reported `AgentVersion` is enforced at `StartSession`; the note guessed it might be.
8. A non-Port document reaches the agent as `interactive_shell` with `sessionType Standard_Stream` (answers unknown #4); refusing it on the control channel does not reach the caller, closing through the data channel does.
9. Run Command arrives as `agent_job` on the same control channel; unacknowledged it is resent.
10. The estimate of 2.5–4k lines of Rust was high for the happy path (below).

## Size (lines of Rust, `wc -l`, approximate by part; total 502)
Registration and signing (`sign.rs` 62 + register/call/token in `ssm.rs` ≈ 58): ~120. Heartbeat (`ssm.rs` ≈ 9, plus the loop in `main.rs` ≈ 8): ~17. Control channel and session-start decision
(REST/WebSocket helpers 34, control loop 56, decision and refusals ≈ 60, `agent_job` 10): ~160. Data channel and handshake (`data_channel` ≈ 100 without smux, `Out`/resend 17, framing `msg.rs` 36, refuse-on-datachannel 13): ~165.
Smux server (frame parsing inside `data_channel` ≈ 20, `frame` 4): ~25. Port forwarding (dial and basic mode ≈ 25): ~25. Not a count of a product: no tests, almost no error handling, no RTT estimator.

**Crates:** tokio, reqwest (rustls), tokio-tungstenite (rustls, webpki roots), futures-util, rsa (0.9, `sha2`), rand, sha2, hmac, base64, serde, serde_json, uuid, hex, chrono, url. 188 packages in `Cargo.lock`. No smux crate (hand-written, ~25 lines for the server side), no AWS SDK.

## Tied to Linux
Only the `/etc/hostname` read for `ComputerName` (`ssm.rs`); everything else is portable crates and std. **It was only built and run on Linux/aarch64**; I did not try a Windows or macOS build. State is a plain file under `state/`, with no file-permission handling (the product needs an owner-only key file on each OS).

## Not done
Key rotation (`UpdateManagedInstancePublicKey`; `UpdateKeyPair` was always false); credential refresh and the 5-minute heartbeat loop exist in `main.rs` but were not observed past the first call (each agent run lasted under 5 minutes, credentials last an hour); control-channel reconnect after a drop (the loop exists, untested) and data-channel `ResumeSession`; RTT-based resend, resend limits, out-of-order buffer limits; flow control (local reads are unbounded, so a slow client would grow memory); KMS; a success `agent_task_complete`; `Terminating` state on a normal end; the agent ignores `agent_task_acknowledge` entirely; long or idle sessions; several streams beyond 4; fingerprint stability; `agent_job_reply`; error text to the caller.

## Risks of depending on these private APIs
- Four registration and token calls and the whole `ssmmessages` protocol are undocumented. This run needed three facts nobody wrote down (host name, `ssmmessages` as the connection channel, `%40` in the signed path) and one behaviour (drop before `start_publication`) found only by failing. AWS can change any of them without notice.
- The service enforces the agent version at `StartSession`: a version floor it controls can rise, and a made-up version string is a lie it could start to check against the name.
- Whether AWS's terms allow an independent agent was not read (the research note says so too).
- The caller's experience of a refusal depends on behaviour (terminate through the data channel) that no document describes; the Run Command path leaves the caller waiting.
- Account-wide exposure: anyone who can `ssm:StartSession` to the node reaches whatever the agent allows; the single hard-coded `host:port` held in every refusal test, but IAM on the `Document` is still the first line.

## Run record
- Sessions: 15 sessions were created (all terminated; none active at the end; `out/sessions-history.txt`), plus 3 `StartSession` calls the service rejected before any session existed.
  Window 04:41:41Z–04:52:28Z (first `StartSession` 04:41Z, last session 04:52Z). Under the 60-session limit. Two Run Command invocations (both cancelled, nothing ran).
- Teardown at 04:52:56Z (`out/teardown.txt`): agent and test app stopped by PID (confirmed gone), node `mi-0c264af0a64804f75` deregistered, activation deleted; listing afterwards shows no node tagged `zae-tunnel=ownagent` and no activation named `zae-tunnel-ownagent`.
