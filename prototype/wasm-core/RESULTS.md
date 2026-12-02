# Results: can a Rust core compiled to WebAssembly carry a WebSocket from a browser page to the box?

Throwaway spike for issue #10, run 2026-12-02 03:37–03:55 UTC against the shared sandbox (node `mi-09cd32c5aaffc9cdb`, agent 3.3.5828.0, us-east-1), as the sandbox client role. "Observed" means a run did it; "inferred" means I did not run it.

## Verdict: yes, with conditions

One Rust core serves the browser. A page in headless Chromium 1255 signed `StartSession` itself, opened the session WebSocket with no signed headers, and carried a real inner WebSocket to an echo server on the box (HTTP upgrade and frames as bytes on one smux stream). Three messages (the third 2,007 bytes, spanning several session messages) came back intact. The protocol core is 263 lines of Rust that do no I/O, compile for `wasm32-unknown-unknown` on the first try, and need two dependencies (`sha2`, `serde_json`).

Conditions:

1. **The unsigned upgrade is accepted today, not promised.** AWS's plugin signs it (since 1.2.764.0), so the gateway may start to require it. Nothing in this spike shows it will; nothing shows it will not. If it does, a browser cannot comply and the browser would need a presigned `StreamUrl` (not observed: `StartSession` returns an unsigned URL) or a server in between.
2. **The native half of "shared by native and browser" is not shown.** The same core builds natively, but my native client got closed by the service on every attempt and I could not tell why (step 4). The sharing argument rests on the core's shape, not on a second working run.
3. Resend timers, KMS, resume and several streams were out of scope and are not tested. Whether the core's shape holds up for them is inferred.

## Step 1: does an unsigned WebSocket carry a real `Port` session? Yes (observed)

`probe_py.py` (boto3 for `StartSession`, `websockets` with no `Authorization`, no `Origin`, three runs, once with `compression=None` and no `User-Agent`).

- `StartSession` → 200; keys `SessionId`, `StreamUrl`, `TokenValue`. `StreamUrl` is `wss://ssmmessages.us-east-1.amazonaws.com/v1/data-channel/<SessionId>?role=publish_subscribe&cell-number=<base64>`. It has **no `X-Amz-*` query**: it is not presigned.
- Unsigned upgrade → `101 Switching Protocols`, headers exactly: `Server: Server`, `Date`, `Connection: upgrade`, `upgrade: websocket`, `sec-websocket-accept`.
- First frame (text, `OpenDataChannel` with `ClientVersion` `1.2.764.0`) → the agent's `HandshakeRequest` (payload type 5) arrives as `output_stream_data` seq 0: `{"AgentVersion":"3.3.5828.0","RequestedClientActions":[{"ActionType":"SessionType","ActionParameters":{"SessionType":"Port","Properties":{"localPortNumber":"0","portNumber":"9101","type":"LocalPortFor...`. It requested only `SessionType` (no KMS).
- I acked it and answered with `ProcessedClientActions:[{ActionType:"SessionType",ActionStatus:1,ActionResult:null,Error:""}]`. The agent acked, then sent `HandshakeComplete` (type 7, `{"HandshakeTimeToComplete":...,"CustomerMessage":""}`).
- An smux v1 `SYN` for stream 3 plus the inner upgrade request as one `PSH` frame (flags 0 on data messages, flags 3 on acks, as the plugin does) → the agent replied with an smux `PSH` on stream 3 carrying the echo server's `HTTP/1.1 101 Switching Protocols`. So the agent chose smux for `ClientVersion` 1.2.764.0, as the research predicted.
- Nothing refused the upgrade, so I did not try presigned query strings or subprotocols.

## Step 2: browser, CORS on a signed `StartSession`. Yes (observed)

`web/step2.html` + `run_step2.mjs` (Chromium 1255 headless via `playwright-core` 1.65.2 with `executablePath`; page served from `http://localhost:<port>`; SigV4 in WebCrypto, `web/sigv4.js`). Raw output in `evidence/step2.txt`.

- **Preflight** `OPTIONS https://ssm.us-east-1.amazonaws.com/`: 200, `Access-Control-Allow-Origin: *`, `Allow-Methods: POST`, `Allow-Headers: *,Authorization,Date,X-Amz-Date,X-Amz-Security-Token,X-Amz-Target,content-type,x-amz-content-sha256,x-amz-user-agent,x-amzn-platform-id,x-amzn-trace-id`, `Max-Age: 86400`. Same as the research note.
- **Signed `StartSession`** (`application/x-amz-json-1.1`, `X-Amz-Target: AmazonSSM.StartSession`): **200**, `Access-Control-Allow-Origin: *`, `Access-Control-Expose-Headers: x-amzn-RequestId,x-amzn-ErrorType,x-amzn-ErrorMessage,Date,smithy-protocol`, `Cache-Control: no-store`. The page read the body (`SessionId`, `StreamUrl`, `TokenValue`).
- **Signed error response** (document `AWS-NoSuchDoc`, which the role may not use): **400**, `Access-Control-Allow-Origin: *`; the page read the `AccessDeniedException` body. So errors are readable too.
- **Signed `TerminateSession`** from the page: 200 with the same CORS header.
- **A badly signed request** (my first canonical request had stray blank lines) → **403, `Content-Type: application/octet-stream`, no CORS headers**; the page saw only `TypeError: Failed to fetch` (`corsError: MissingAllowOriginHeader`). So a signing bug is invisible to page code; worth knowing when debugging. This is the same 403 the research saw on an unsigned POST.
- JS `response.headers.get("access-control-allow-origin")` returns `null` even though the header is on the wire, because it is not in `Access-Control-Expose-Headers`. Irrelevant to the page working; do not test for it in code.
- **Session WebSocket from the page** (`new WebSocket(StreamUrl)`, first frame the token): `open`, then the agent's `HandshakeRequest`. The page's own `ws.close()` / closing the socket without a close handshake is reported as code `1006`; every run ended that way (see surprises).

## Step 3: the Rust core in WebAssembly. Works (observed)

`./demo.sh`, three full runs (plus earlier runs that exposed my own bugs). Output in `evidence/demo.txt`: `session-ready`, `ws-open`, three `text:` events, `stream-closed`, `ALL ECHOED: true`, then `TerminateSession 200`. The 2,007-byte message arrived as two session messages (1,144 and 1,115 bytes, smux frames not aligned with messages), so the stream parser works across messages.

What the core does: 120-byte header codec (halves-swapped message ids, SHA-256 digest), in-order delivery with acks (duplicates re-acked, early messages acked and buffered), `OpenDataChannel` text frame, handshake response, smux v1 client (SYN, PSH, FIN; 1,024-byte chunking), plus a demo inner WebSocket client. What it does not: resend timers, retransmission-timeout estimation, KMS, pause/resume, `ResumeSession`, more than one stream, verifying `Sec-WebSocket-Accept` of the inner socket.

### Sizes and lines

| | |
|---|---|
| `zt_wasm_bg.wasm`, raw | 140,995 bytes (release, `opt-level="s"`, LTO, **no `wasm-opt`, no strip**) |
| gzip -9 | 51,557 bytes |
| generated `zt_wasm.js` (wasm-bindgen glue) | 10,094 bytes |
| Protocol core (`proto.rs` 203 + `smux.rs` 52 + `lib.rs` 8) | 263 lines of Rust |
| Demo app on top (`inner_ws.rs` 44 + `demo.rs` 36) | 80 lines of Rust |
| wasm shim (`crates/wasm`) | 19 lines of Rust |
| Browser glue (`web/demo.html` 36, of which the pump is 3 lines; SigV4 `web/sigv4.js` 23) | 59 lines of JS |
| Native client (`crates/native`) | 28 lines of Rust |

Most of the wasm size is probably `serde_json` and the formatting machinery (inferred; I did not profile). `serde_json` could be replaced by hand-built strings for the five small JSON shapes, and `wasm-opt` was not run; both would shrink it (inferred).

### Crates, and what was avoided

- Needed: `sha2` (pure Rust, builds for wasm), `serde`, `serde_json` (all fine on `wasm32-unknown-unknown`), `wasm-bindgen` 0.2.130 (shim only).
- Avoided by design, not tried: `uuid` with random ids (needs `getrandom` with a JS feature on this target), `std::time::SystemTime` (panics on `wasm32-unknown-unknown`), `tokio`, `tokio-tungstenite`, `aws-sdk-*` and `aws-config` (inferred: they are the reason the research found `aws-ssm-bridge` cannot target wasm). Not read: `aws-ssm-bridge`'s code.

### What the core has to look like for native and browser to share it

What worked is this shape, and I think all of it matters:

1. **No I/O, no clock, no randomness inside.** The host passes `now_ms` and a 32-byte seed into `Session::new`; message ids, request id and client id derive from the seed with SHA-256 and a counter. Nothing else is needed from the host.
2. **Methods are bytes in, bytes and events out**: `handle_input(now, frame)`, `poll_transmit()`, `poll_event()`, `take_open_frame()`, `open_stream()`, `stream_write()`. No callbacks, no async, no threads, no lifetimes crossing the boundary. The shim is `Vec<u8>`, `&[u8]`, `String` and `Option` only, which is what wasm-bindgen handles without effort.
3. **The host owns the pump**: after every input or user call, drain events then drain transmit. I got this wrong once (drained transmit before events, so replies queued by an event handler never left until the next frame); the loop should be "until both are empty", or the core should expose a single `poll()`. Resend timers will need a `poll_timeout()` / `handle_timeout(now)` pair in the same style (inferred; not built).
4. **Signing and `StartSession` stay outside** the core (the page does SigV4 with WebCrypto; Python used boto3). The core takes a `StreamUrl`-less token and never sees credentials.

## Step 4: the same core natively: not working, stopped (partly observed)

`crates/native` builds the same `zt_core::demo::Tunnel` into a blocking `tungstenite` client (28 lines). It compiles and runs on aarch64 Linux, with `rustls` (ring) and again with `native-tls`. In 6 attempts with a fresh session each, the upgrade returns `101`, the first frame is sent, and the service then closes the channel with **code 1003 (Unsupported), reason `"Service temporarily unavailable"`**, before the agent's handshake request arrives. Browser runs, Python runs (also with `compression=None` and no `User-Agent`), and a Python run that read the same `.session.json` file all succeeded in the same period, and the box was not paused. I checked the opened frame's bytes against a local listener (a normal masked text frame, 176-byte payload; same JSON as the browser sends) and the request line (the `cell-number` query reaches the wire unchanged). I did not find the cause and stopped at about 25 minutes. So I cannot say whether it is a `tungstenite` difference (header order, no `User-Agent`, TCP segmentation: all untested) or something else. This is not evidence against the core: the same bytes work from a browser. It does mean "native runs the same core" is unproven.

## Contradictions with, and additions to, the research notes

- Confirms the browser note's open questions: signed `StartSession` carries `Access-Control-Allow-Origin: *` on success and error; an unsigned upgrade with a valid token carries a real `Port` session (shell sessions were the only prior evidence).
- The clients note says `ActionResult` for `SessionType` carries a value; the agent accepted `null` (observed).
- The clients note says smux needs `ClientVersion` above 1.2.331.0 and the agent keys on it: observed with `1.2.764.0`. I did not try other versions.
- The clients note says the first client stream id is 3: observed working (SYN on 3). I did not try 1.
- `StreamUrl` is not presigned and has `role=publish_subscribe&cell-number=` in the query. Not mentioned in either note.
- A separate 1003 `"Service temporarily unavailable"` close exists on the data channel (the native failure above); neither note mentions it.

## Surprises

- It worked on the first full attempt in Python, and nearly so in the browser; my own bugs (SigV4 canonical request, pump order) cost more than the protocol.
- The page's WebSocket ends with `1006` every time at the end of a run, which looks like the service not completing the close handshake rather than an error (inferred; I did not look at close frames from the service during normal shutdown).
- The inner WebSocket's `Sec-WebSocket-Accept` value in the echo was the standard one for the sample key (observed), but the core does not verify it (needs SHA-1; not in dependencies).

## Not done

KMS-encrypted sessions, resend/retransmission, `ResumeSession` and reconnects, more than one stream, larger payloads than 1,024 bytes per message (one 1,115-byte message was received from the agent; I never sent more), idle timeouts and pings, other browsers (Firefox, Safari), a non-localhost origin, Cognito credentials, `wasm-opt`, running native successfully.

## Housekeeping

Sessions opened: about 17 of the 60 allowed (3 step 1, 2 step 2, 4 browser demo, 8 native debugging and cross-checks; a few of the native ones were opened and never connected, and `TerminateSession` answered `Session is not in a valid state` for those, so they ended on their own), between 03:37 and 03:55 UTC. Every session the page or script opened and connected was terminated; at the end `describe-sessions --state Active` for the node listed only another agent's session. The echo server on the box (port 9101) and its file were removed; no dev server or browser of mine is still running. Credentials are in `.creds.json` only, git-ignored; the run logs contain no tokens.
