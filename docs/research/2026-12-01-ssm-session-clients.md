# SSM session clients: what the Rust core can reuse or learn from

Research for issue #4. Everything below comes from source code read on 2026-12-01. Nothing was built, run or tested, and no AWS call was made. Where a statement is my reading of the code and not something the code states, it says "my reading".

Sources read:

| Source | Commit | Tag / version |
|---|---|---|
| `aws/session-manager-plugin` (Go) | `6430675a44032a551be1937fb27a2d3fdfeb27f7`, 2026-10-09 | tag `1.2.896.0` (the `VERSION` file says `1.3.0.0`, the next number) |
| `aws/amazon-ssm-agent` (Go) | `2f0fe3497d95ca586b61e973448eca116cd12987`, 2026-11-09 | tag `3.3.5828.0` (the `VERSION` file says `3.3.0.0`) |
| `hupe1980/aws-ssm-bridge` (Rust) | `ddcce88`, 2026-09-19 | `0.6.0` |
| `bertrandmartel/aws-ssm-session`, npm `ssm-session` (JS) | `00a2df0`, 2021-07-04 | `1.0.6` |
| `mmmorris1975/ssm-session-client` (Go) | `6cecab4`, 2026-10-19 | no release tag |
| `dacort/pyssm-client` (Python) | `5f01013`, 2026-03-15 | `0.2.0` |
| `mludvig/aws-ssm-tools` (Python) | `5a8c4aa`, 2026-12-02 | `3.2.0` |

Paths below are relative to the repository named in each section. "Plugin" means `session-manager-plugin`, "agent" means `amazon-ssm-agent`.

## 1. Short answer

**Write the Rust core from the plugin's and the agent's source, and treat `aws-ssm-bridge` as a second reference and a test oracle. Do not depend on it, and do not port any other client.**

- The protocol is small. The wire format, the ack and resend rules and the handshake fit in about 1,500 lines of Go in the plugin (`src/message`, `src/datachannel/streaming.go`, `src/encryption`), plus about 200 lines of smux framing. Only the plugin and the agent are authoritative, and each is the other's test.
- `aws-ssm-bridge` is the only implementation that is Rust, handles `Port` sessions with smux, KMS encryption, SigV4-signed upgrades and `ResumeSession`, and was released in the last year (0.6.0, MIT, 2026-09-19). It is seven weeks old, has one author, 715 downloads and seven stars. Its README says it implements a protocol "documented-by-observation". It is the nearest thing to what we need, but it cannot be used as is for two reasons:
  1. It is one crate whose network layer is welded to `tokio`, `tokio-tungstenite` with `native-tls`, `aws-sdk-ssm`, `aws-sdk-kms` and `aws-config` (`Cargo.toml`). Its `connection.rs` and `session.rs` spawn tokio tasks. Nothing in it targets WebAssembly: a search for `wasm` and `target_arch` in `src/`, `Cargo.toml` and `README.md` finds nothing.
  2. Its protocol modules are separable, and I think they are the useful part: `binary_protocol.rs`, `ack.rs`, `crypto.rs`'s cipher code and the pure parts of `handshake.rs` use no I/O. The smux code in `mux.rs` is bound to `tokio::io`.
- The two things to take from it are its design (protocol types separate from the connection) and its test and fuzz material (`tests/`, `fuzz/`). Both can be reused as ideas under the MIT licence. Copying code is possible under MIT, but a separate sans-I/O core (no sockets, no clock, no runtime) is a different shape from what the crate has, so there is little to copy.
- Nothing else is worth porting. The npm `ssm-session` is a 2021 shell-only client with no handshake, resend, `Port`, smux or KMS. The Go `ssm-session-client` and the Python `aws-ssm-tools` both call the AWS plugin, or its code, and implement nothing themselves. `pyssm-client` is a real reimplementation, but it has no KMS or resend and is Python only.
- The plugin itself is Apache-2.0, so copying and porting from it is allowed with attribution.

What to take from the plugin's code and what to fix are in sections 3 and 4. Section 3.9 lists places where the plugin and the agent disagree, or where I think the plugin is wrong. A new core should follow the agent's behaviour in those places.

## 2. The implementations compared

"Separable" means that the byte-level protocol code (framing, sequence numbers, acknowledgements, handshake) can be compiled and tested without sockets or an async runtime, which is what a WebAssembly build needs.

| | Language / licence | Last release / activity | `Port` sessions | smux | KMS | Protocol separable from network code? |
|---|---|---|---|---|---|---|
| **aws/session-manager-plugin** | Go, Apache-2.0 (`LICENSE`) | Tag 1.2.896.0, 2026-10-09; release notes list a release every few weeks; official | Yes: `portsession/` has `muxportforwarding.go`, `basicportforwarding.go` and `standardstreamforwarding.go` | Yes, as the smux **client**, using `xtaci/smux` v1 config (`muxportforwarding.go:initialize`) | Yes (`encryption/`, `datachannel/streaming.go`) | Partly. `src/message` is pure. `datachannel/streaming.go` mixes the state machine with `gorilla/websocket` and `time.Sleep` goroutines. Handshake logic lives inside the `DataChannel` struct. No interface boundary a Rust port would keep. |
| **aws/amazon-ssm-agent** | Go, Apache-2.0 | Tag 3.3.5828.0, 2026-11-09; official | Yes, the agent side (`agent/session/plugins/port/`) | Yes, as the smux **server** (`port_mux.go`) | Yes (`agent/session/crypto/blockcipher.go`) | Same shape as the plugin. Needed as the other half of every rule below. Not a client. |
| **hupe1980/aws-ssm-bridge** | Rust, MIT (`LICENSE`, `Cargo.toml`) | 0.6.0, 2026-09-19. Six releases on crates.io and PyPI. One commit in the shallow clone, so history was not examined. | Yes (`port_forward.rs`, `documents.rs`) | Yes, smux v1 written by hand in `mux.rs` (770 lines) | Yes, `kms` feature (`crypto.rs`, AES-256-GCM). It answers the encryption challenge (`handshake.rs:456`) | Partly. Pure: `binary_protocol.rs` (709 lines), `ack.rs` (577), `crypto.rs` cipher, `documents.rs`. I/O-bound: `connection.rs`, `session.rs`, `mux.rs`, `signing.rs`, `handshake.rs` (KMS client type in its public API). It is one crate, and its dependencies make the whole crate unbuildable for `wasm32`. It already ships Python bindings (PyO3 `abi3-py38`, wheels on PyPI). |
| **bertrandmartel/aws-ssm-session** (npm `ssm-session`) | JavaScript, MIT (`LICENSE.md`) | 1.0.6 on npm 2021-04-11; last commit 2021-07-04 | No. Shell sessions only (`ssm.js`: it sends `cols`/`rows` as the first input message) | No | No | The message code is pure JS (`ssm.js`, `sha256.js`, 438 lines in all) and runs in a browser, but it sends no handshake response, no resend and no smux, and only handles the 2021 shell flow. It never answers a `HandshakeRequest`, so I think it cannot open a `Port` session today (my reading; not tested). |
| **mmmorris1975/ssm-session-client** | Go, MIT | Last commit 2026-10-19 (it removed its own datachannel code that day) | Through the plugin only | Through the plugin only | Through the plugin only | Not applicable. `ssmclient/plugin_wrapper.go` imports `github.com/aws/session-manager-plugin/src/...` and calls `session.Execute`. The README's TODO list still says "Allow multiplexed connections". It is a way to embed the plugin in Go, not a second implementation. |
| **dacort/pyssm-client** | Python 3.12+, Apache-2.0 (`pyproject.toml`) | 0.2.0 on PyPI, 2026-03-15; three releases | Yes (`cli/port_forward.py`) | Yes (`communicator/smux.py`, 204 lines) | No: a search for `kms` finds no match in `src/` | Yes, in layout: `communicator/message_parser.py` and `protocol.py` are separate from `websocket_channel.py`. But it has no resend or retransmission code (a search finds none), so it relies on TCP not losing data. Python only, and the README calls it beta. |
| **mludvig/aws-ssm-tools** | Python, Apache-2.0 | 3.2.0, 2026-12-02; 31 releases; active | Through the plugin | Through the plugin | Through the plugin | Not applicable. It runs `session-manager-plugin` as a subprocess (`ssm_tools/common.py`). |

I did not clone or read the other Go, Rust and Python repositories that a GitHub search turned up (`gossm`, `sigil`, `kv5h/session-manager-wrapper`, `ssmctl`, `aws-gate`, and others). Their descriptions say they wrap the AWS CLI or the plugin binary. That is an assumption from descriptions, not from source.

I found no maintained npm package or crate that exposes the protocol separately from a runtime. The crates.io searches I ran (`ssm session manager`, `session-manager-plugin`, `ssm port forward`) returned only `aws-ssm-bridge` as a protocol implementation. The npm searches (`ssm-session`, `session-manager`, `ssm session websocket`) returned only `ssm-session`. The PyPI names I tried returned `pyssm-client`, `aws-ssm-bridge` and `aws-ssm-tools`; `ssm-client` is a different thing (its summary is "SSM Python Client") and I did not read it.

## 3. The protocol, from the plugin and the agent

### 3.1 Setting up a session

1. The client calls the ordinary SSM API `StartSession` (SigV4-signed, service `ssm`) with a target and a document name. For a port session the document is `AWS-StartPortForwardingSession` or `AWS-StartPortForwardingSessionToRemoteHost`, with `portNumber` and, for the plugin, `localPortNumber`. The response gives `SessionId`, `StreamUrl` and `TokenValue`. (`session-manager-plugin/src/sessionmanagerplugin/session/session.go`, `ValidateInputAndStartSession` and `StartSessionOperation`.) I did not read how the AWS CLI builds the `StartSession` request; the plugin receives the response as JSON on its command line.
2. The client opens a WebSocket to `StreamUrl`. The service name for signing is `ssmmessages` (`src/config/config.go`: `ServiceName = "ssmmessages"`).
   - If `StreamUrl` carries `X-Amz-*` query parameters it is presigned and sent as is (`src/communicator/websocketchannel.go`: `IsPresignedURL`, `Open`).
   - Otherwise the plugin adds SigV4 headers to the upgrade request, signed for an empty body (`getV4SignatureHeader`). It does that only if it finds credentials (`session/sessionhandler.go:OpenDataChannel`). Environment variable `SSM_PLUGIN_SKIP_CLIENT_CONFIGURE=true` skips it.
   - `aws-ssm-bridge` 0.6.0 reports (CHANGELOG, not tested by me) that "only the `Host` header is signed" and that the live gateway accepted it.
3. The first frame on the socket is a **text** frame holding JSON `OpenDataChannelInput`: `MessageSchemaVersion` (`"1.0"`), `RequestId` (a UUID, at least 16 characters), `TokenValue`, `ClientId` (a UUID the client makes up), `ClientVersion` (`src/datachannel/streaming.go:FinalizeDataChannelHandshake`; `src/service/service.go`).
4. After that every frame is **binary**, in the format below. The client also sends a WebSocket ping every 5 minutes (`PingTimeInterval`); the agent pings every 54 seconds and expects traffic within 60 + 54 seconds (`agent/session/config/config.go`, `agent/session/communicator/websocketchannel.go`).

### 3.2 Message format

Source: `src/message/clientmessage.go` (constants and the layout comment), `src/message/messageparser.go` (serialise and deserialise). All integers are big-endian. The header is 120 bytes. The `HeaderLength` field holds 116 (the offset of `PayloadLength`) and does not count itself.

| Offset | Size | Field | Notes |
|---|---|---|---|
| 0 | 4 | HeaderLength | 116 as sent by the plugin |
| 4 | 32 | MessageType | UTF-8, padded; on read, NULs and spaces are trimmed |
| 36 | 4 | SchemaVersion | the plugin sends 1 |
| 40 | 8 | CreatedDate | Unix milliseconds |
| 48 | 8 | SequenceNumber | signed 64-bit |
| 56 | 8 | Flags | bit 0 SYN, bit 1 FIN (comment in `clientmessage.go`) |
| 64 | 16 | MessageId | UUID with **its two 8-byte halves swapped**: `putUuid` writes bytes 8..16 first, then 0..8 (the Java least/most significant long order) |
| 80 | 32 | PayloadDigest | SHA-256 of the payload |
| 112 | 4 | PayloadType | see 3.3 |
| 116 | 4 | PayloadLength | |
| 120 | n | Payload | the plugin reads it as `input[HeaderLength+4:]` |

Details that matter for a reimplementation:

- The plugin checks the digest on every message that has a payload (`Validate`) and rejects a message if it differs. `start_publication` and `pause_publication` are exempt from every check. The agent's `Validate` (`agent/session/contracts/agentmessage.go`) checks only that the header length, type and created date are present, and not the digest. My reading: a sender must always compute the digest, because the plugin side checks it.
- The plugin reads the payload start from `HeaderLength`, not from a fixed 120. Use the field.
- The plugin's `PayloadLength` is never compared against the real length of the received payload (my reading of `DeserializeClientMessage`, which does not check). An implementation should check it.

Message types (`clientmessage.go`): `input_stream_data` (client to agent), `output_stream_data` (agent to client), `acknowledge`, `channel_closed`, `start_publication`, `pause_publication`.

Where the agent sets the first-message flag: the agent's data messages carry flag 1 (SYN) on sequence number 0 and 0 afterwards (`agent/session/datachannel/datachannel.go`, `SendStreamDataMessage`). The agent's acknowledgements and the plugin's acknowledgements use sequence number 0 and flags 3 (SYN|FIN) (plugin `SerializeClientMessageWithAcknowledgeContent`; agent `datachannel.go` near line 690). The plugin's data messages use flags 0 throughout (`SendInputDataMessage`).

### 3.3 Payload types

`clientmessage.go` and the agent's `session/contracts/model.go` agree on these:

| Value | Name | Use |
|---|---|---|
| 1 | Output | stream data; for port sessions, the forwarded bytes |
| 2 | Error | |
| 3 | Size | terminal size (shell) |
| 4 | Parameter | |
| 5 | HandshakeRequest | agent to client |
| 6 | HandshakeResponse | client to agent |
| 7 | HandshakeComplete | agent to client |
| 8 | EncChallengeRequest | agent to client |
| 9 | EncChallengeResponse | client to agent |
| 10 | Flag | a 4-byte big-endian flag value, see below |
| 11 | StdErr | |
| 12 | ExitCode | |

Flag values (`PayloadTypeFlag`): 1 `DisconnectToPort` (client to agent, in basic mode when the local TCP connection closes), 2 `TerminateSession` (client to agent), 3 `ConnectToPortError` (agent to client, when the agent cannot dial the target in smux mode: `port_mux.go:handleServerConnections`).

### 3.4 Acknowledgement and resend rules

The plugin (`src/datachannel/streaming.go`) and the agent (`agent/session/datachannel/datachannel.go`) use the same design, with differences listed in 3.9.

- **Sequence numbers.** Each side numbers the stream-data messages it sends, from 0, in one sequence per session. `acknowledge` messages are not numbered in the stream.
- **Ack content** is JSON in an `acknowledge` message: `AcknowledgedMessageType` (the type of the acknowledged message), `AcknowledgedMessageId` (its UUID as a string), `AcknowledgedMessageSequenceNumber`, `IsSequentialMessage` (always `true` in the plugin).
- **Receiving.** A message whose sequence number equals the expected one is processed, acknowledged and the expected number is incremented. Messages that were buffered out of order and are now next are then processed. A message with a higher number is acknowledged and stored in a buffer of up to 10,000 entries (plugin: `IncomingMessageBufferCapacity`; agent: 100,000), and dropped without an ack if the buffer is full. A message with a lower number (a duplicate): the **agent** sends another ack (`handleStreamDataMessage`, final `else`); the **plugin** does nothing, which I think is a bug in the plugin (3.9).
- **Sending.** Each sent message is kept in an outgoing buffer until its ack arrives. An ack removes the matching message from anywhere in the buffer (not only the head), and updates the retransmission timer from that message.
- **Resend scheduler.** Every 100 ms (`ResendSleepInterval`), look at the **oldest** unacknowledged message only. If more than `RetransmissionTimeout` has passed since it was last sent, send it again. The plugin counts attempts for that message; after 3,000 (`ResendMaxAttempt`, "5 minutes / ResendSleepInterval") it signals the session to terminate (`handleStreamMessageResendTimeout` in `session.go`). The agent has no attempt limit in the code I read.
- **Timer** (`CalculateRetransmissionTimeout`, a TCP-style estimator): start with RTT 100 ms, variation 0 and timeout 200 ms. For each acked message, `RTTVAR = 3/4 * RTTVAR + 1/4 * |RTT - sample|`, `RTT = 7/8 * RTT + 1/8 * sample`, `timeout = RTT + max(10 ms, 4 * RTTVAR)`, capped at 1 s (constants `RTTConstant`, `RTTVConstant`, `ClockGranularity`, `MaxTransmissionTimeout`). The sample is the time since the message was last sent, so an ack for a message that was resent gives a wrong sample (no Karn's rule in the plugin; `aws-ssm-bridge` says it applies Karn's algorithm, `ack.rs`).
- **Flow control.** None of its own. The service can send `pause_publication` and `start_publication`; the agent stops sending and resending while paused (`Pause` in `datachannel.go`); the plugin ignores both messages (`OutputMessageHandler` returns nil).

### 3.5 Buffer and payload sizes

| Constant | Plugin 1.2.896.0 (`src/config/config.go`) | Agent 3.3.5828.0 (`agent/session/config/config.go`) |
|---|---|---|
| `StreamDataPayloadSize` | 1024 bytes | 1024 bytes |
| Outgoing buffer capacity | 10,000 messages | 100,000 messages |
| Incoming buffer capacity | 10,000 messages | 100,000 messages |
| Resend interval | 100 ms | 100 ms |
| Resend attempts | 3,000 | no limit found |
| Initial / maximum retransmission timeout | 200 ms / 1 s | 200 ms / 1 s |
| WebSocket ping | 5 min | 54 s |

Both read from the local socket into a 1,024-byte buffer and send one message per read (`muxportforwarding.go:transferDataToServer`, `port_mux.go:transferDataToMgs`), and both sleep 1 ms between reads. The agent's comment says "100,000 items of 1,024 bytes leads to a maximum usage of 100 MB". The agent's handshake timeout defaults to 15 s, with a minimum of 1 s and a maximum of 60 s (`appconfig/constants.go`, `DefaultSessionHandshakeTimeoutSeconds`).

The 1,024-byte payload is a constant, not negotiated. `aws-ssm-bridge` uses the same default (`DEFAULT_PAYLOAD_CHUNK_SIZE = 1024`) but lets callers raise it to 10 MiB (`MAX_PAYLOAD_SIZE`); I found nothing in the plugin or agent source that rejects a larger payload on the receive side, and I did not test it. Whether the gateway accepts one is unknown.

### 3.6 The handshake

Agent side: `agent/session/datachannel/datachannel.go` (`PerformHandshake`, `buildHandshakeRequestPayload`, `handleHandshakeResponse`). Plugin side: `src/datachannel/streaming.go` (`handleHandshakeRequest`, `handleHandshakeComplete`, `handleEncryptionChallengeRequest`), `src/message/handshakemessage.go`.

1. Agent sends payload type 5, JSON `{"AgentVersion": "...", "RequestedClientActions": [ ... ]}`. Actions are `SessionType` (always) and `KMSEncryption` (when the account's session preferences ask for encryption). `SessionType` parameters are `{"SessionType": "Port", "Properties": {...}}`. For `Port` the properties are `portNumber`, `localPortNumber`, `type` and others from the document (`portsession.go:PortParameters`); `type` is `LocalPortForwarding` for the smux mode. `KMSEncryption` parameters are `KMSKeyId` and (agent only) `Challenge`.
2. Client acks that message, then sends payload type 6: `{"ClientVersion": "...", "ProcessedClientActions": [{"ActionType", "ActionStatus", "ActionResult", "Error"}], "Errors": []}`. Status values: 1 success, 2 failed, 3 unsupported. For `KMSEncryption` the result holds `KMSCipherTextKey` (and `ChallengeAcknowledgement` in the agent's struct).
3. If encryption was agreed, the agent sends payload type 8, `{"Challenge": <bytes>}` (random bytes encrypted with the agent's key). The client decrypts with its decryption key, re-encrypts with its encryption key and returns it as payload type 9. The agent compares with its original (`handleEncryptionChallengeResponse`).
4. Agent sends payload type 7: `{"HandshakeTimeToComplete": <duration>, "CustomerMessage": "..."}`. The plugin treats this as the signal to start the session type's handlers (`isSessionTypeSet` channel).

Handshake rules worth recording:

- **The agent starts it** and the client never does. If the client does not answer within the handshake timeout (15 s default) the agent fails the session with "Handshake timed out" (`PerformHandshake`).
- Whether a handshake happens at all depends on the session plugin. `aws-ssm-bridge`'s `handshake.rs` doc comment says an unencrypted plain shell gets none, and that `RequireHandshake()` is true for `port` (citing `plugins/sessionplugin/sessionplugin.go:88`). I did not open that file. For `Port` the agent always does a handshake in the plugin's flow, and the plugin has a fallback for agents that do not (`ProcessFirstMessage` sets the session type to shell from the first `Output` message).
- **Until the handshake is complete the agent drops stream data from the client** (it ignores messages that are not handshake responses while `!skipped && !complete`, `processStreamDataMessage`). It does still ack them, so nothing resends.
- **The client's `ClientVersion` string is what the agent keys its behaviour on** (3.8). A new client must send a version that is high enough, and a true one.
- In the plugin, the client's output handler acks `output_stream_data` messages only **after** the session-type handler is ready. For port sessions the plugin drops `output_stream_data` before the local streams are set up (`portsession.go`, `SetOnMessage`) without acking, and the agent resends.

### 3.7 Port sessions and smux

Plugin: `src/sessionmanagerplugin/session/portsession/`. Agent: `agent/session/plugins/port/`.

- **Basic mode** (no multiplexing): the plugin listens on the local port, accepts **one** TCP connection at a time and copies its bytes into `Output` messages. When the connection closes it sends the `DisconnectToPort` flag and waits for the next one (`basicportforwarding.go`).
- **Multiplexed mode** (`type` = `LocalPortForwarding` and the agent supports it): the plugin creates a local loop-back pair (a Unix socket on Linux/macOS, via `sessionutil.NewListener`), runs an **smux client** on one end and sends everything that comes out of the other end through the data channel as `Output` messages. The agent does the mirror image with an **smux server**: it accepts each new smux stream, dials the target, and copies bytes (`port_mux.go:handleServerConnections`). Each local TCP connection becomes one smux stream. There is one session, one sequence number and one resend queue for all of them.
- **smux is v1.** The plugin uses `smux.DefaultConfig()` (`Version: 1`, `MaxFrameSize` 32,768, `MaxReceiveBuffer` 4 MiB, `MaxStreamBuffer` 64 KiB, keep-alive interval 10 s, timeout 30 s; vendored `xtaci/smux/mux.go`). The v1 frame header is 8 bytes: version (1), command (1), length (2, little-endian), stream id (4, little-endian). Commands: SYN 0, FIN 1, PSH 2, NOP 3 (`vendor/src/github.com/xtaci/smux/frame.go`; v2 adds UPD 4, which is not used). Header size and byte order are from the vendored `frame.go` (`headerSize` 8, `binary.LittleEndian` for length and stream id).
- **Client streams use odd ids, and the first one is 3.** In the vendored `smux/session.go`, a client session starts `nextStreamID` at 1 and `OpenStream` adds 2 before using it, so the first stream is 3, then 5 and so on (a server session starts at 0 and would use 2, 4, ...). `aws-ssm-bridge`'s doc example shows ids 1, 3, 5; whether that matters to the agent's smux server I did not test.
- **smux keep-alive must be off on both sides**, or it "breaks Session Manager idle timeout" (the comment in both `muxportforwarding.go` and `port_mux.go`). The plugin turns it off when the agent is newer than 3.1.1511.0; the agent turns it off when the client version is newer than 1.2.331.0 (3.8).
- **Flow control** exists only as smux v1's per-stream buffer limits, which do not stop one stream from filling the shared channel. (My reading; `aws-ssm-bridge`'s own comment says v1 has no per-stream flow control and it evicts instead.)
- **Order of payloads.** All smux bytes travel as one ordered byte stream cut into 1,024-byte `Output` messages. smux frames are not aligned with messages, so the receiver must feed bytes into a stream parser and not assume one message is one frame.

### 3.8 Behaviour that depends on versions

| Rule | Where | Value |
|---|---|---|
| Plugin uses smux only if the agent is newer than | plugin `config.go:TCPMultiplexingSupportedAfterThisAgentVersion`, used in `portsession.go` via `version.DoesAgentSupportTCPMultiplexing` | agent `3.0.196.0` |
| Plugin turns smux keep-alive off if the agent is newer than | `TCPMultiplexingWithSmuxKeepAliveDisabledAfterThisAgentVersion` | agent `3.1.1511.0` |
| Plugin may send the `TerminateSession` flag if the agent is newer than | `TerminateSessionFlagSupportedAfterThisAgentVersion` | agent `2.3.722.0` (I did not trace where this is used) |
| Agent picks smux (else basic) if the client version is at least | agent `plugins/port/port.go:muxSupportedClientVersion` | client `1.1.70` |
| Agent turns smux keep-alive off if the client version is newer than | `muxKeepAliveDisabledAfterThisClientVersion` | client `1.2.331.0` |
| Agent sends a "please update" message about StdOut/StdErr separation if the client version is at most | `datachannel.go:clientVersionWithoutOutputSeparation` | client `1.2.295` (applies to shells) |
| Agent version string comes from | `HandshakeRequestPayload.AgentVersion` | the plugin only learns it if the handshake happens |
| Client version string comes from | `HandshakeResponsePayload.ClientVersion` | plugin sends the content of `version.Version`; `aws-ssm-bridge` 0.6.0 sends `1.2.764.0` and says that is the minimum AWS documents as supported |

Version comparison in the plugin (`src/version/versionutil.go`) splits on `.` and requires **equal length** (four parts); a string of a different shape gives an error, and the plugin's callers then treat the agent as not supporting the feature (my reading of `DoesAgentSupportTCPMultiplexing`; I did not read `versionvalidator.go` closely). In the agent, `versionutil.Compare` is called with an extra `true` argument whose meaning I did not check.

Other version-linked facts from the plugin's `RELEASENOTES.md` (no dates in the file): 1.2.889.0 added a check that the stream URL is an AWS Session Manager endpoint; 1.2.835.0 fixed "port forwarding sessions silently dying after WebSocket reconnection"; 1.2.764.0 "reapplied signing for OpenDataChannel request". The most recent entry ("Latest") reverts a "session failure reason check".

### 3.9 Differences between the plugin and the agent, and likely plugin bugs

These are what I would want a design to settle before it copies the plugin. They are my reading of the code and none is tested.

1. **A full outgoing buffer drops different messages.** Plugin: removes the **oldest** unacknowledged message to make room (`AddDataToOutgoingMessageBuffer`), so a message that was never acknowledged is lost for good and the stream stalls. Agent: refuses to buffer the **new** message (it was already sent once, but cannot be resent). Either way the sender silently loses the ability to resend.
2. **The plugin ignores duplicates without acking**, the agent re-acks them. If an ack from the plugin is lost, the agent resends the same message forever and the plugin never answers. (The agent has no attempt limit.) A new core should ack duplicates.
3. **The plugin's resend timer does not persist.** In `ResendStreamDataMessageScheduler` the element's value is copied (`streamMessage := streamMessageElement.Value.(StreamingMessage)`), and `streamMessage.LastSentTime = time.Now()` changes only the copy. The attempt counter is a pointer, so it does persist. Result (my reading): once the oldest message is older than the timeout it is resent on every 100 ms tick, up to the attempt limit, not once per timeout. The agent's scheduler writes the new time back (the comment in `datachannel.go` describes a recent fix). A new core should resend once per timeout.
4. **Ack-then-process order.** The plugin acks a stream-data message after its handler accepts it; the agent processes and then acks (`handleStreamDataMessage`). For handshake messages the plugin acks first.
5. **Plugin ignores `pause_publication` / `start_publication`**, the agent honours them. Whether a client that sends no data during a pause needs to do anything is not known.
6. **Encryption context.** The plugin's `ProcessKMSEncryptionHandshakeAction` builds the context from `aws:ssm:SessionId` and `aws:ssm:TargetId` only, and its `KMSEncryptionRequest` struct has no `Challenge` field (`handshakemessage.go`). The agent's request struct has a `Challenge` and its `UpdateEncryptionKey` adds `aws:ssm:RandomChallenge` to the decrypt context when the client acknowledges (`ChallengeAcknowledgement`). The agent default `RequireKMSChallengeResponse` is `false` (`appconfig/constants.go`). So a client built from the plugin works only while the agent has the default; a client that wants to work if an account turns this on has to implement the random-challenge context. How the client should use `Challenge` in `GenerateDataKey`'s encryption context is not in the plugin; I did not find it documented and did not read the AWS CLI. `aws-ssm-bridge`'s `handshake.rs` references the challenge, and its handling would be the thing to check.
7. **The plugin's `HandshakeResponse` for KMS leaves `KMSCipherTextHash` unset** (it is declared in `KMSEncryptionResponse` but `handleHandshakeRequest` sets only the key). The agent's struct does not have the field.

### 3.10 KMS encryption

Plugin: `src/encryption/encrypter.go`, `kmsservice.go`; agent: `agent/session/crypto/blockcipher.go`.

- The **client** calls `kms:GenerateDataKey` with `NumberOfBytes = 64` (`KMSKeySizeInBytes`) and the encryption context above; the **agent** calls `kms:Decrypt` on the ciphertext blob the client returns. Both principals need KMS permissions.
- The 64-byte key is split. The **plugin** uses the first half to decrypt (data from the agent) and the second half to encrypt (data to the agent). The agent does the reverse (`blockcipher.go:UpdateEncryptionKey`: `encryptionKey = plainTextKey[:32]`, `decryptionKey = plainTextKey[32:]`).
- Cipher: AES-256-GCM, 12-byte random nonce prepended to the ciphertext, no additional data (`encrypter.go`). The agent keeps its own nonce generator (`gcmNonce`); I did not read it.
- **What is encrypted.** Plugin sends: only payload type `Output` (`SendInputDataMessage`). Agent sends: `Output`, `StdErr` and `ExitCode`. Plugin decrypts the same three; the agent decrypts only `Output`. Handshake and flag messages are never encrypted. Headers are never encrypted, so sequence numbers and sizes are visible to AWS. This confirms the earlier claim that KMS covers port-forwarded data (which is carried as `Output`), including the smux framing bytes.
- The plugin refuses KMS if `IsAwsCliUpgradeNeeded` (set from the CLI's arguments, so a standalone client sets its own).

## 4. What this means for the Rust core

These follow from the sections above and are my judgement.

1. Build a sans-I/O core with these parts: the 120-byte codec, the sequence/ack/resend state machine driven by explicit `now` and "bytes in" calls, the handshake as a state machine, the AES-GCM framing, and an smux v1 client. Keep sockets, timers, KMS and SigV4 outside it, behind the host's calls. That is the only shape that compiles to `wasm32`, to an npm addon and to a Python extension from one source.
2. Take sizes and timings from the table in 3.5, the version rules from 3.8, and resolve every item in 3.9 in favour of the agent's behaviour.
3. Send a `ClientVersion` that is true and above `1.2.331.0`, so the agent selects smux and turns keep-alive off. `aws-ssm-bridge` already made this argument for `1.2.764.0`.
4. Use `aws-ssm-bridge`'s tests and fuzz targets, and its `binary_protocol.rs` tests, as cross-checks against our codec. Cross-check against the plugin's `messageparser_test.go` (1,064 lines) too.
5. Python bindings for a Rust protocol core already exist as `aws-ssm-bridge` on PyPI; that is evidence the approach works and a competitor to know about, not a reason to adopt it.

## 5. What remains unknown

- **Whether a browser can open the WebSocket at all.** A browser's `WebSocket` cannot set headers, so it cannot add SigV4 headers. The 2021 npm client opened a plain `new WebSocket(StreamUrl)` and sent the token in the first frame, but the plugin's release notes show signing of the upgrade was added later (1.2.764.0 "reapplied signing for OpenDataChannel request"). I did not test whether the gateway still accepts an unsigned upgrade. `aws-ssm-bridge` sends presigned or attached URLs unsigned, and signs the rest. This decides whether the WebAssembly build is possible, and it needs a live test.
- **Whether `StartSession` can be called from a browser** (CORS), and whether `StartSession` can return a presigned `StreamUrl`. Not looked at: this is API behaviour, not in these sources. (Thread section 6 item 10.)
- **The gateway's own behaviour.** Everything above is client and agent. The message gateway sits between them, and its rules (the maximum message size, rate limits, when it sends `pause_publication`, how it treats messages after a `ResumeSession`) are not in either repository. Whether the gateway accepts payloads larger than 1,024 bytes is unknown.
- **What the agent does with a client `ClientVersion` it does not parse.** Only the plugin's version comparison was read closely; the agent's `versionutil.Compare(..., true)` was not.
- **The random-challenge KMS flow** (3.9, item 6): how an up-to-date client should use `Challenge`. Needs the AWS CLI's or the console's behaviour, or a live test with `RequireKMSChallengeResponse` on.
- **`ResumeSession` details**: how the plugin resumes (`GetResumeSessionParams`, `ResumeSessionHandler` in `sessionhandler.go`) was seen but not studied, and I did not check what sequence numbers each side keeps across a resume. `aws-ssm-bridge` 0.6.0 says a resumed channel "continues the agent's numbering"; that is its claim.
- **smux details** not verified: the `NOP` frame behaviour with keep-alive off, and whether the agent's smux server accepts a client whose first stream id is 1 and not 3.
- **How well `aws-ssm-bridge` behaves.** I read its structure and some modules, not its whole code, did not run its tests, and did not check its history (the shallow clone has one commit). Its claims about a live gateway (CHANGELOG 0.6.0, "agent 3.3.3572.0, `eu-central-1`") are the author's.
- **The other Go, Rust and Python projects** listed in section 2 were not read.
- **Older agents.** I read only agent 3.3.5828.0. Behaviour of older agents is known only from the version gates above, not from their source.
- **Whether plugin and agent releases change the protocol again.** The plugin's `RELEASENOTES.md` and the agent's `RELEASENOTES.md` show frequent releases; I did not read the full agent history for protocol changes.
