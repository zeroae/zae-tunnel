# Own agent that serves only `Port` sessions (issue #7)

Researched 2026-12-01. Question: what would it take to write our own agent that registers as an SSM managed node, runs without root and serves only `Port` sessions?

**Source read:** `aws/amazon-ssm-agent`, shallow clone of commit `2f0fe34` (2026-11-06), tag `3.3.5828.0` (`git describe`; the `VERSION` file says `3.3.0.0`). Read only; nothing built or run. All paths below are relative to that tree. AWS documentation fetched 2026-12-01. No AWS API was called.

## Short answer

**Feasible, but it is a protocol reimplementation against private, unversioned APIs, not an SDK job.** Nothing I found stops it technically, and nothing found proves AWS will keep it working. One partial precedent exists (below). I found no complete third-party agent.

- **Minimal subset, 8 calls and 10 message types:**
  - SSM, JSON 1.1: `RegisterManagedInstance` (once), `RequestManagedInstanceRoleToken` (about every half token lifetime), `UpdateManagedInstancePublicKey` (key rotation), `UpdateInstanceInformation` (heartbeat, at least every 5 min).
  - MGS (`ssmmessages`), REST + WebSocket: `CreateControlChannel`, `OpenControlChannel`, `CreateDataChannel`, `OpenDataChannel`.
  - Control channel messages: receive `interactive_shell` and `channel_closed`; send `agent_task_complete`, receive `agent_task_acknowledge`.
  - Data channel messages: `input_stream_data`, `output_stream_data`, `acknowledge`, `agent_session_state`, `pause_publication`, `start_publication`, plus the handshake payloads (types 5, 6, 7) inside stream data.
  - Port session: smux server over the stream, dial `localhost:<port>`.
- **What can be dropped:** MDS/`ec2messages`, Run Command (`agent_job`), State Manager, inventory, documents other than `Port`, EC2/IMDS identity, KMS encryption, the shell and the whole `ssm-user` / `RunAs` / root machinery.
- **Size:** about 8,100 lines of Go sit in the 20-odd files that matter; the part a Port-only agent needs is about 3,000. My estimate for Rust is **2.5–4k lines**, plus the work of reproducing wire details the Go source only implies (see Unknowns). This is my estimate, not a measurement.
- **Top risks:**
  1. The registration, token, heartbeat and MGS APIs are undocumented. AWS can change them without notice (§ API status).
  2. The service may identify or reject unknown agents by `AgentName`/`AgentVersion`/User-Agent, or by a hardware fingerprint. Nothing in the source shows a server check, and nothing rules one out. The source shows no signed or allow-listed agent identity: authentication is the node's own RSA key plus role credentials.
  3. AWS "doesn't provide support for running modified copies" of the agent, and says nothing at all about independent agents. Apache-2.0 allows the copying; it grants no right to the service.
  4. `Port` plus smux plus the reliability layer is the hard part to get right. Version-dependent behaviours (`muxSupportedClientVersion`, keepalive) key off the *client's* version, so they affect the plugin side, not agent identity.
- **Does it solve the root problem?** Yes for the node: our process holds the node's private key and role credentials, not AWS's root-run agent. It does not change what IAM lets a principal do through `ssm:StartSession` — document restriction still matters. Ticket #6 covers confining AWS's own agent.

## 1. Registration of a node outside EC2

| Item | Finding | Source |
|---|---|---|
| Trigger | `amazon-ssm-agent -register -code … -id … -region …` | `agent/agent_parser.go`, `registerManagedInstance` |
| Key pair | RSA, 2048 bits, generated locally. Public key sent as base64 DER (PKIX), type string `"Rsa"` | `agent/managedInstances/auth/rsa_key.go` (`keySize`, `KeyType`, `EncodePublicKey`) |
| Fingerprint | Computed from hardware attributes, sent as an opaque string. Documented as protecting against two machines sharing one instance id | `agent/managedInstances/fingerprint/fingerprint.go`; [AWS docs, fingerprint validation](https://docs.aws.amazon.com/systems-manager/latest/userguide/ssm-agent-technical-details.html) |
| Call | `ssm:RegisterManagedInstance`, **anonymous** (no SigV4), JSON 1.1, `X-Amz-Target: AmazonSSM.RegisterManagedInstance`. Fields: `ActivationCode`, `ActivationId`, `PublicKey`, `PublicKeyType`, `Fingerprint`, optional `Provider`. Returns `InstanceId` (`mi-…`) | `agent/ssm/anonauth/anonauth_client.go`; `extra/aws-sdk-go-v2/service/ssm/api_op_RegisterManagedInstance.go`; `…/serializers.go:1585` |
| Stored | Vault under `/var/lib/amazon/ssm/Vault/Store/RegistrationKey`: JSON with `instanceID`, `region`, `privateKey`, `publicKey`, `privateKeyType`, `privateKeyCreatedDate`, `provider`. Plus a small registration file with `ManagedInstanceID` and `Region`. Fingerprint and hardware hash sit in the same vault | `agent/managedInstances/registration/instance_info.go` (`instanceInfo`); `agent/managedInstances/vault/fsvault/fsvault.go` (`vaultFolderPath`, `storeFolderPath`); `agent/agent_parser.go` |
| Signing afterwards | Not SigV4 with a secret. The request is built like SigV4 (`AWS4-HMAC-SHA256`, `Credential=<instance id>/…`), but the final `Signature` is **RSA-PSS (SHA-256, salt 32) over the string-to-sign, base64-encoded**, made with the node's private key. A `SignedHeaderValues=` suffix is appended to the `Authorization` header | `agent/ssm/rsaauth/ssm_rsaV4.go` (`SignRsa`, `buildRsa`, `setSignedHeaderValuesInAuth`); `agent/managedInstances/auth/rsa_key.go` (`Sign`); `agent/ssm/rsaauth/rsa_client.go` (`NewRsaClient`) |

The EC2 variant signs with instance-identity credentials and adds an `SSM-AsymmetricKeyAuthorization` header (`NewIirRsaClient`, `MakeSignRsaHandler`); a hybrid node does not.

**Public or private:** none of `RegisterManagedInstance`, `RequestManagedInstanceRoleToken`, `UpdateInstanceInformation` and `UpdateManagedInstancePublicKey` has an API-reference page. The URLs `…/APIReference/API_<name>.html` answer HTTP 302 to the index, while the public `UpdateManagedInstanceRole` answers 200 (checked 2026-12-01). They are named only in [Reference: ec2messages, ssmmessages, and other API operations](https://docs.aws.amazon.com/systems-manager/latest/userguide/systems-manager-setting-up-messageAPIs.html) as "special operations". The agent does not use the public SDK for them: `go.mod` replaces `service/ssm` with a local patched copy, `extra/aws-sdk-go-v2/service/ssm`, whose files carry hand-written serializers ("Change once added to serializers.go"). The public AWS SDKs therefore do not carry these operations (I checked the Go v2 SDK pin only; I did not check the Rust SDK crate).

**Gatekeeping:** the activation (code and id, with a registration limit and expiry) is documented and public ([activations](https://docs.aws.amazon.com/systems-manager/latest/userguide/activations.html)). I found no allow-list of agents in the source. The service sees the User-Agent, set to `<agent name>/<agent version>` via `AddUserAgentKeyValue(appConfig.Agent.Name, …Version)` (same files).

## 2. Credential refresh and key rotation

- **Refresh:** `ssm:RequestManagedInstanceRoleToken` with only `Fingerprint`, signed with the RSA scheme above. Response: `AccessKeyId`, `SecretAccessKey`, `SessionToken`, `TokenExpirationDate`, `UpdateKeyPair` (bool). Credentials are those of the activation's IAM role. The agent refreshes at half the remaining lifetime (`expiryWindow = time.Until(expiry)/2`). Source: `common/identity/credentialproviders/onpremprovider/role_provider.go` (`RemoteRetrieve`); `agent/ssm/authtokenrequest/authtokenrequest_client.go`; `…/api_op_RequestManagedInstanceRoleToken.go`.
- **Rotation:** the service sets `UpdateKeyPair`, or the key exceeds `Profile.KeyAutoRotateDays`. The agent makes a new key pair and calls `UpdateManagedInstancePublicKey(NewPublicKey, NewPublicKeyType)`. On failure it probes which key (old or new) the service holds, and rolls back if it cannot save the new one locally. This is the most delicate part to copy: losing the key means re-registering (`rotatePrivateKey`, same file).
- **Fingerprint check:** if the hardware hash drifts too far, `RequestManagedInstanceRoleToken` fails and the agent hibernates (AWS docs, fingerprint validation, above). A new agent must produce a *stable* fingerprint.
- **Where the credentials go:** the core process shares them with workers through a file under `/var/lib/amazon/ssm/` (`agent/managedInstances/sharedCredentials`, `shared_Credentials*.go`); AWS documents hybrid credentials at `/root/.aws/credentials` ([technical details](https://docs.aws.amazon.com/systems-manager/latest/userguide/ssm-agent-technical-details.html)). A single-process agent needs none of this.

## 3. Liveness

- `ssm:UpdateInstanceInformation`, signed with the **role credentials** (SigV4), run on a scheduler. Interval default 5 min, allowed 5–60 (`agent/appconfig/constants.go`: `DefaultSsmHealthFrequencyMinutes*`; `agent/health/healthcheck.go`, `scheduleInMinutes`; the first beat is delayed by a random time up to one interval, `ModuleExecute`).
- **Fields** (`agent/ssm/service.go`, `UpdateInstanceInformation`; request type in `…/api_op_UpdateInstanceInformation.go`): `InstanceId`, `AgentName` (`amazon-ssm-agent`, `appconfig.DefaultAgentName`), `AgentVersion`, `AgentStatus` (`"Active"`), `PlatformType` (Linux/macOS/Windows), `PlatformName`, `PlatformVersion`, `ComputerName`, `IPAddress`, `SSMConnectionChannel` (`"MGS"` or `"MDS"`), and for non-EC2 optionally `SourceId`, `SourceType`, `SourceLocation`, `AvailabilityZone(Id)`.
- **Does the service check them?** The agent reports `AgentName`/`AgentVersion`; they appear in `DescribeInstanceInformation` (public, documented: `PingStatus`, `AgentVersion`, `IsLatestVersion`). I found no agent-side use of a service response, and cannot see the server. Whether an unknown name or version changes behaviour (for example `PingStatus`, or session routing) is **unknown**; an experiment is needed.
- The beat only decides `PingStatus` for the control plane. Session routing uses the control channel (§4).

## 4. Control channel

- **Which service:** MGS, the Amazon Message Gateway Service, prefix `ssmmessages`, endpoint `ssm-messages.<region>.amazonaws.com` (`agent/session/config/config.go`, `GetMgsEndpoint`, `ServiceName`; `agent/session/service/service.go`, `getMGSBaseUrl`). Its IAM actions are listed in the [Service Authorization Reference](https://docs.aws.amazon.com/service-authorization/latest/reference/list_amazonmessagegatewayservice.html) (`ssmmessages:CreateControlChannel`, `CreateDataChannel`, `OpenControlChannel`, `OpenDataChannel`), and the hybrid service-role policy must grant them ([hybrid service role](https://docs.aws.amazon.com/systems-manager/latest/userguide/hybrid-multicloud-service-role.html)). The wire protocol itself is **not documented**.
- **Legacy path:** MDS/`ec2messages` (`GetMessages`, `AcknowledgeMessage`, `SendReply`, …). Since agent 3.3.40.0, MGS is preferred whenever IAM allows it, MDS is the fallback only in regions launched before 2024, and regions launched in 2024 and later support MGS only ([AWS docs](https://docs.aws.amazon.com/systems-manager/latest/userguide/systems-manager-setting-up-messageAPIs.html); `agent/ssmconnectionchannel/ssmconnectionchannel.go`). A new agent can ignore MDS.
- **Sequence** (`agent/session/controlchannel/controlchannel.go`, `Open`, `getControlChannelToken`; `agent/session/service/service.go`, `makeRestcall`):
  1. `POST https://ssm-messages.<region>.amazonaws.com/v1/control-channel/<instance id>` body `{MessageSchemaVersion:"1.0", RequestId:<uuid>}`, SigV4 (service `ssmmessages`) with the role credentials. Success is HTTP 201 with an **XML** body holding `TokenValue`.
  2. WebSocket `wss://…/v1/control-channel/<instance id>?role=subscribe`, upgrade request SigV4-signed with the same credentials (`agent/session/communicator/websocketchannel.go`, `getV4SignatureHeader`).
  3. First text frame: `OpenControlChannelInput {MessageSchemaVersion, RequestId, TokenValue, AgentVersion, PlatformType}` (`agent/session/service/api.go`). The token is minted *after* the dial succeeds.
  4. Keepalive: WebSocket ping every 54 s, pong wait 60 s (`config.go`). On error, reconnect forever with exponential backoff.
- **Binary framing** for every message (both channels), big-endian, from the comment and offsets in `agent/session/contracts/agentmessage.go`: `HeaderLength(4) | MessageType(32, space padded) | SchemaVersion(4) | CreatedDate(8) | SequenceNumber(8) | Flags(8) | MessageId(16, UUID in a Java-style swapped layout, see getUuid/putUuid) | PayloadDigest(32, SHA-256) | PayloadType(4) | PayloadLength(4) | Payload`.
- **"Start a session":** message type `interactive_shell` (`agent/session/contracts/model.go`, `InteractiveShellMessage`). Payload is JSON `MGSPayload{Content, TaskId, Topic, SchemaVersion}` whose `Content` is itself a JSON **string** ("workaround … should be fixed from the service side", `deserializeAgentTaskPayload`). Decoded: `AgentTaskPayload{DocumentName, DocumentContent{schemaVersion, description, sessionType, inputs, parameters, properties}, SessionId, Parameters, RunAsUser, SessionOwner}`. The agent's `parseAgentTaskMessage` also generates a `clientId` with `uuid.New()`; I did not trace whether it is the one the data channel later uses (the client's id may come from the handshake or the payload). `kmsKeyId` reaches the plugin as `config.KmsKeyId` (source of the value not traced). `DocumentContent.sessionType` is the plugin name; the document name (for example `AWS-StartPortForwardingSession`) and `Properties` carry `portNumber`, optional `host`, `type`.
- `channel_closed` terminates a session. `agent_job` (Run Command / associations) is answered with `agent_job_ack` and `agent_job_reply`; a Port-only agent should **not ack or run** these (behaviour of the service when nobody acks is unknown).
- At session end the agent sends `agent_task_complete` (`agent/messageservice/interactor/mgsinteractor/replytypes/sessioncompletereplytype.go`) and expects `agent_task_acknowledge` (`processTaskAcknowledgeMessage`).
- `messageservice/interactor/mgsinteractor/mgsinteractor.go` `processSessionRelatedMessages`: the comment records that an un-acknowledged session "stays in Connecting until the caller gives up". Which message acks session start is **not clear from this read**; likely the first `agent_session_state` on the data channel (§5). Unknown.

## 5. Data channel for a `Port` session

Everything in `agent/session/datachannel/datachannel.go` unless noted.

1. **`CreateDataChannel`:** `POST …/v1/data-channel/<session id>` body `{MessageSchemaVersion, RequestId, ClientId}`, SigV4, XML `TokenValue` back (`getDataChannelToken`).
2. **Open:** WebSocket `wss://…/v1/data-channel/<session id>?stream=input&role=publish_subscribe` (`websocketchannel.go`: `StreamQueryParameter`, `RolePublishSubscribe`), SigV4 on the upgrade. First text frame `OpenDataChannelInput {MessageSchemaVersion, RequestId, TokenValue, ClientInstanceId, ClientId}` (`Open`).
3. **Session state:** send `agent_session_state` payload `Connected` immediately (`agent/session/plugins/sessionplugin/sessionplugin.go`, `SendAgentSessionStateMessage`); `Terminating` before close.
4. **Handshake** (the `Port` plugin sets `RequireHandshake() == true`, `port.go`): the agent sends a `HandshakeRequest` (payload type 5): `{AgentVersion, RequestedClientActions:[{ActionType:"SessionType", ActionParameters:{SessionType:"Port", Properties}}]}`; the client replies `HandshakeResponse` (type 6) with `ClientVersion` and `ProcessedClientActions`; the agent sends `HandshakeComplete` (type 7). Timeout `Ssm.SessionHandshakeTimeoutSeconds`. `ClientVersion` learned here drives later behaviour.
5. **KMS:** `isEncryptionEnabled := kmsKeyId != "" && pluginName != PluginNamePort` (`sessionplugin.go`, with a `TODO: make encryption configurable for port plugin`). So in this source, **KMS encryption is never applied to `Port` sessions**, which contradicts the thread digest (§3.5 limit 7: "Optional KMS encryption does cover port-forwarding data"). The agent README's Kms section says encryption applies "if kmsKeyId is set or using Port plugin", which also conflicts with the code. See Unknowns. A Port-only agent can skip KMS (and could refuse documents that set a key).
6. **Reliability layer:** every stream message carries a sequence number; the receiver sends `acknowledge` with `{AcknowledgedMessageType, AcknowledgedMessageId, AcknowledgedMessageSequenceNumber, IsSequentialMessage}` (`agent/session/contracts/model.go`, `AcknowledgeContent`; `SendAcknowledgeMessage`, `ProcessAcknowledgedMessage`). Resend scheduler with RTT estimation (`ResendStreamDataMessageScheduler`, `calculateRetransmissionTimeout`; constants in `config.go`: `RTTConstant`, `ClockGranularity`, `MaxTransmissionTimeout = 1 s`). Payload per message 1024 bytes (`StreamDataPayloadSize`). Out-of-order input is buffered until the sequence is contiguous (`processIncomingMessageBufferItems`). Details are in the thread digest §3.5 and match the code I read.
7. **`pause_publication` / `start_publication`:** flow control from the service (`handlePausePublicationMessage`).
8. **Port forwarding** (`agent/session/plugins/port/port.go`, `port_mux.go`, `port_basic.go`):
   - Plugin parameters `{host, portNumber, type}`; `host == ""` means dial `localhost:<portNumber>` (`DialCall`). A non-empty `host` is the remote-host document; loopback and unspecified addresses are refused there (`isDeniedAddressClass`), so a Port-only agent that accepts only the local form never needs DNS or the deny list.
   - If `type == "LocalPortForwarding"` and client version ≥ `1.1.70` the agent uses **smux** (`github.com/xtaci/smux`) as server over the stream (`NewMuxPortSession`); otherwise a basic one-connection session. Keepalive is disabled for client versions > `1.2.331.0` (`muxKeepAliveDisabledAfterThisClientVersion`).
   - Bytes the client sends arrive as `input_stream_data`; bytes to the client go out as `output_stream_data` with payload type `Output` (1). Control flags: payload type `Flag` (10) with `DisconnectToPort`, `TerminateSession`, `ConnectToPortError`.
   - Smux is a stable third-party wire format. A Rust crate speaking the same protocol must be checked for compatibility (xtaci/smux v1 frames); I did not look for one.

**Public status:** none of the above is in AWS's API reference. `StartSession` and `TerminateSession` are public (clients call them); the agent-facing MGS calls are only named in the service authorization reference and in the message-API page.

## 6. Signed, versioned or allow-listed things (could AWS refuse or break an unknown agent?)

| Thing | Signed / versioned? | Can AWS refuse an unknown agent? |
|---|---|---|
| `RegisterManagedInstance` | Anonymous, authorised only by the activation code and id. No version field | Could check the User-Agent; nothing in the source suggests it does. |
| `RequestManagedInstanceRoleToken`, `UpdateManagedInstancePublicKey` | Signed with the node's own RSA key; the fingerprint is checked server-side per AWS docs | Not by agent identity as far as I can tell; the fingerprint must stay stable. |
| `UpdateInstanceInformation` | SigV4 with the role credentials; carries `AgentName`, `AgentVersion` | Could. Unknown. |
| MGS control and data channel | SigV4 `ssmmessages` with role creds plus a service-issued token; schema version `"1.0"`; `OpenControlChannel` carries `AgentVersion` and `PlatformType` | Could, by `AgentVersion`. Unknown. |
| Message framing | Header has a `SchemaVersion` field and the service can add types; older agents ignore unknown ones (agent logs "invalid message type"). No signature on messages other than the SHA-256 payload digest | Can break us by adding required acks or fields. |
| Agent binary | **No attestation seen.** The agent is not code-signed to the service; it is published as open source | — |

Nothing in the source shows the service verifying the *binary*. The one version-keyed thing the source does show is client behaviour keyed off the **client's** (session-manager-plugin / CLI) version, and a documented minimum agent version for port forwarding ("version 2.3.672.0 or later of SSM Agent must be installed on the managed node", [start a session](https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-working-with-sessions-start.html)), which the CLI may check against what the agent reported. A new agent must therefore report a plausible `AgentVersion` (≥ 3.0.196.0 for smux per the thread, not verified here).

## 7. Third-party agents and precedent

Looked in: GitHub repository search (`ssm-agent`, `amazon-ssm-agent`, `ssm agent`, `ssmmessages`), GitHub code search (`RequestManagedInstanceRoleToken`), crates.io API (query `ssm agent`), docs.rs, and web searches (2026-12-01).

- **No complete third-party agent found.** Closest:
  - [`Frichetten/ssm-agent-research`](https://github.com/Frichetten/ssm-agent-research) ("a custom SSM agent which is sorta functional", 2021, no licence, Python PoCs for session and send-command interception). Security research, not a usable agent. I looked only at its README and file list.
  - [`aidansteele/awsaccountcreds`](https://github.com/aidansteele/awsaccountcreds) (2023, PoC): implements `RegisterManagedInstance` and `RequestManagedInstanceRoleToken` with the RSA signing outside the official agent, for an EC2 instance using Default Host Management Configuration. It calls them "undocumented" and says "Don't use this for anything beyond education". **This is direct evidence that registration and token refresh can be done without AWS's binary.** It stops at credentials; it does not touch MGS. I read only the README.
  - [`bastionzero/bzero-ssm-agent`](https://github.com/bastionzero/bzero-ssm-agent) (Apache-2.0, last push 2022): a modified build *of* the official agent, not a reimplementation. Precedent for shipping a modified agent.
- **Client-side only:** [`hupe1980/aws-ssm-bridge`](https://crates.io/crates/aws-ssm-bridge) (Rust, v0.6.0 on crates.io; "not affiliated with AWS"), `session-manager-plugin` (AWS), `brunetto/ssmc` (Go). Their docs describe the client end of the data channel; the agent end is the mirror, so their message structs and reliability code are reusable references. I did not read their source.
- Forks and wrappers (`uswitch/amazon-ssm-agent`, `mumoshu/kube-ssm-agent`, …) run the unmodified agent.
- Nothing found on crates.io registering as a managed node.

## 8. Risks

- **Licence:** the agent is Apache-2.0 (`LICENSE`, README "License"). That permits reading, copying and porting with notices; it grants no rights to the service. The `NOTICE.md` lists third-party code (creack/pty, etc.) that does not matter for a Port-only agent. **If we port Go code to Rust we are making a derivative work**; keep the Apache notice and state changes. A clean reimplementation from the protocol needs no notice.
- **Terms and documentation:** AWS says it "doesn't provide support for running modified copies of this software" ([technical details](https://docs.aws.amazon.com/systems-manager/latest/userguide/ssm-agent-technical-details.html), "SSM Agent on GitHub"; same line in the README) and encourages adapting it "to meet your needs". It states nothing about independent agents. I did not read the AWS Service Terms or Customer Agreement, so I cannot say whether they bear on this.
- **Breakage:**
  - The private APIs and the MGS framing carry no compatibility promise; the agent's own source shows MDS giving way to MGS (AWS docs, since 3.3.40.0) and a patched local copy of the SSM SDK.
  - New required message types or acks would break an agent that does not handle them.
  - `AgentVersion`/`AgentName` gating, if it exists, is invisible until it fires.
  - Smux and handshake behaviour is keyed off the client version.
  - Fingerprint drift hibernates the node (AWS docs).
  - `UpdateKeyPair` rotation: bug equals lost node.
- **Operations:** we would own the reliability layer (resend, RTT, buffer limits), WebSocket reconnect, and the session-end replies. No AWS agent auto-update path applies.
- **Security:** a user-space agent has no `ssm-user`/sudoers handling and runs no commands: a gain over the official agent. The private key and role credentials must live in a file readable only by our user.

## 9. Unknown; needs an experiment against a real account

Each needs a sandbox AWS account, a hybrid activation and a node; none was done here.

1. **Does the service accept an unknown `AgentName` / `AgentVersion` / User-Agent** on `UpdateInstanceInformation` and `OpenControlChannel`? Try a build that sends official values, then a deliberately odd one.
2. **Exact wire details the Go source only implies:** the `Authorization` header string and `SignedHeaderValues` format (which headers, what order), the base64 RSA-PSS form, the `X-Amz-Date` handling, and whether `RegisterManagedInstance` needs `Provider`. Record a real registration (mitm-proxy the official agent through `appconfig.Ssm.Endpoint`) and diff.
3. **What acks a session start** on the control channel, and what the service does if the node ignores `agent_job` messages. Does a StartSession caller time out if `agent_task_acknowledge` or session-state is late?
4. **Whether the service sends `interactive_shell` for non-`Port` documents** (for example the default shell document) and what a Port-only agent must reply to refuse one cleanly.
5. **KMS and Port:** the agent source says Port never uses KMS, the thread and the agent README say it does. Run a Port session with `kmsKeyId` set in Session Manager preferences and inspect the handshake (`KMSEncryption` action present or not).
6. **Fingerprint:** what exactly the service stores and compares; whether a trivial constant fingerprint is accepted; what changes cause `RequestManagedInstanceRoleToken` to fail. Needed to decide whether to port the 387-line algorithm.
7. **A Rust smux that interoperates** with the `session-manager-plugin` client's smux (xtaci/smux v1) under load and reconnects. Not looked for here.
8. **Minimum client versions** the service or CLI enforce for a node reporting a given `AgentVersion`.
9. **Quotas:** the standard-tier limit on hybrid nodes (documented as 1,000 per account per region on the search result I saw) and activation expiry/limits as they affect fleets of apps.
10. **Whether a second process (the official agent) can coexist** for non-Port use on the same node. Not needed for the stated goal; mentioned because both would hold the same registration.

## Size table (Go lines, commit `2f0fe34`)

| Area | File | Lines |
|---|---|---|
| Registration | `agent/ssm/anonauth/anonauth_client.go` | 157 |
| | `agent/ssm/authregister/authregister_client.go` (EC2 variant, not needed) | 151 |
| | `agent/managedInstances/auth/rsa_key.go` | 134 |
| | `agent/managedInstances/fingerprint/fingerprint.go` | 387 |
| | `agent/managedInstances/registration/instance_info.go` | 336 |
| | `agent/managedInstances/vault/fsvault/fsvault.go` | 176 |
| Signing and refresh | `agent/ssm/rsaauth/{ssm_rsaV4,v4,rsa_client}.go` | 216 + 492 + 102 |
| | `common/identity/credentialproviders/onpremprovider/role_provider.go` | 322 |
| Heartbeat | `agent/health/healthcheck.go` | 348 |
| | `agent/ssm/service.go` (whole file; heartbeat is about 100 lines) | 583 |
| MGS control | `agent/session/controlchannel/controlchannel.go` | 361 |
| | `agent/session/communicator/websocketchannel.go` | 341 |
| | `agent/session/service/{service,api}.go` | 241 + 99 |
| | `agent/messageservice/interactor/mgsinteractor/mgsinteractor.go` | 607 |
| Framing and models | `agent/session/contracts/agentmessage.go` | 797 |
| | `agent/session/contracts/model.go` | 442 |
| Data channel | `agent/session/datachannel/datachannel.go` | 1312 |
| Port | `agent/session/plugins/port/{port,port_mux}.go` | 443 + 325 |
| | `agent/session/plugins/sessionplugin/sessionplugin.go` | 149 |
| **Whole files** | | **about 8,100** |

Parts that can be dropped from the large files (MDS, Run Command parsing, shell and EC2 handling, KMS, encryption, the basic port mode, remote-host DNS) leave the **~3,000** I use for the estimate. Go-to-Rust expansion plus tests is why I say 2.5–4k lines.
