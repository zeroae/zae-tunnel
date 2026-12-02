# Results: why did the service close the native client with 1003?

Throwaway spike for issue #19, run 2026-12-02 04:48–04:59 UTC against the shared sandbox (node `mi-09cd32c5aaffc9cdb`, client role, us-east-1). "Observed" means a run did it; "inferred" means I did not run it. Run-by-run log: `runs.log` (one line per session), full redacted output: `runs.full.log`. Code: `../wasm-core/crates/native/src/bin/exp.rs` (one env toggle per hypothesis), `run1.sh` (session → run → terminate).

## Cause

**The native client passed `0` as `now_ms` to the shared core**, `t.input(0, &b)` in `crates/native/src/main.rs`. The core writes `now_ms` into the `CreatedDate` field of every message it sends (the acknowledgements and the handshake response). So every native message said it was created on 1 January 1970. The agent ignores such messages: it never saw an acknowledgement, re-sent its `HandshakeRequest` (five 333-byte frames seen), and about 15–18 s after the upgrade the service closed the channel with 1003, "Service temporarily unavailable". The browser passes `Date.now()` and the Python probe `time.time()`, so they worked.

The upgrade request, its headers, SigV4, the TLS library, the first frame and the WebSocket library were never the cause. The earlier note "closed before the agent's handshake request arrives" was wrong: the request does arrive; the native client just never printed the frames it received.

**Smallest fix: pass the wall clock (milliseconds since the epoch) to `Session::handle_input`.** One expression in the host. The core did not change.

How sure: confident that `0` is the trigger (below: 3 of 3 flips each way, plus 8 more runs at 0 and 29 at the wall clock, never a 1003 with the wall clock). Not isolated: whether the agent drops the acknowledgements, the handshake response or both (I changed one value for all messages), and the exact rule: a clock 1 hour behind or 1 day ahead mostly worked (see below), so it is "0 / 1970 is rejected", not "older than N seconds" (inferred, not measured further).

## A second, different failure (not the cause of 1003)

Even with the correct clock, **12 of 41 runs were closed by the service with code 1000 (Normal, no reason), about 5 s after the upgrade, with no frame from the agent at all**. The Python probe (unchanged, wall clock) did the same in 1 of 2 runs (`upgrade ok`, then `received 1000`, run after a 13 s pause). So it is not a native problem. It looked related to idle time: every run started ≤2 s after the previous one's end succeeded (all 21 of them), runs after a gap ≥4 s failed about half the time (12 of 24; my reading of `runs.log`, not tested on its own). I did not find the cause. I suspect the agent or the data channel being cold after a pause (inferred), possibly made worse by the machine's load average of about 22. A client needs a retry on a fresh session (inferred); I did not test a retry.

## What was tried

`now=0` is the original behaviour. "Wall" is the epoch milliseconds at each received frame. A run counts as OK when it ended `ALL ECHOED: true` (handshake, smux, inner WebSocket, three echoes) or, for the first four rows, when a binary frame arrived (they stopped there).

| # | Change (one at a time) | Runs | Outcome |
|---|---|---|---|
| 0 | Original `zt-native` (tungstenite 0.24, native-tls, unsigned, `now=0`) | 3 (1 + 2) | 1003 ×3 |
| 0b | Python probe, wall clock (sandbox healthy) | 2 | OK ×1; 1000 with no frame ×1 (after a pause) |
| 1 | Capture of upgrade request and first frame | 0 sessions | see below; headers differ, none matters |
| 2 | Sign the upgrade (SigV4, `ssmmessages`, host;x-amz-date;x-amz-security-token) | 2 | OK ×2 (one first-frame only, one full echo, with wall clock): the gateway also accepts a signed upgrade |
| 3 | Headers (UA, Origin, order, extensions) | 0 | not needed; Python without UA also works (earlier RESULTS) |
| 4 | Frame, timing, ping before the first frame, UUID shape, key order | 0 | built as toggles (`PING`, `DELAY_MS`, `ORDER`, `V4`) but not run: the clock explained the failure first |
| 5, 6 | Other libraries, ALPN, `aws-ssm-bridge` | 0 | not needed; I did not read `aws-ssm-bridge` |
| **7** | **`now_ms` = wall clock instead of 0** | see flips | **fixes the 1003** |

The four first-row baselines (`exp` with unsigned upgrade, `now=0`, which stopped at the first agent frame) all got that 333-byte frame, which is how I saw the agent's request does arrive.

### Flip-flop of the smallest change (host `now_ms` 0 ↔ wall clock; full echo demo, same binary, strictly alternating, 1–2 s apart)

| Pair | `now=0` | wall clock |
|---|---|---|
| 1 | closed 1000 (Normal, no frame; the second failure) | ALL ECHOED |
| 2 | **1003** | ALL ECHOED |
| 3 | **1003** | ALL ECHOED |

Elsewhere `now=0`: 1003 in 10 of 11 full runs (the other is the Normal above); wall clock: 0 of 41 runs ended in 1003, 29 ended `ALL ECHOED`, 12 were the second failure. The 1003 runs take about 18 s (timestamps in `runs.log`); the traced one shows five 333-byte handshake requests before the close.

### Clock offsets (wall clock plus an offset, full echo)

| Offset | Result |
|---|---|
| +1 day, +1 h | OK, OK |
| −1 s, −3 s, −6 s, −7 s, −8 s, −9 s, −9.7 s, −10.5 s | OK each |
| −10 s (×6) | OK ×4, 1000 no-frame ×2 |
| −60 s | OK |
| −5 min (×5) | OK ×4, 1000 no-frame ×1 |
| −1 h (×4) | OK ×3, 1000 no-frame ×1 |

The failures here are the second failure (no frame, 1000, never 1003), not a threshold. So a skewed clock was not what broke it; only the 1970 value did.

## Wire captures (step 1)

Local listener (`capture.py`, plain `ws://`, so no TLS/ALPN comparison; the TLS layer was not compared). Query and token redacted.

| | tungstenite 0.24 (`zt-native`) | Python `websockets` 17.4 | AWS plugin (from source) |
|---|---|---|---|
| Request line | `GET /v1/data-channel/<sid>?role=…&cell-number=… HTTP/1.1` | same | same, gorilla/websocket |
| Headers, in order | `Host`, `Connection: Upgrade`, `Upgrade: websocket`, `Sec-WebSocket-Version: 13`, `Sec-WebSocket-Key` | `Host`, `Upgrade`, `Connection`, `Sec-WebSocket-Key`, `Sec-WebSocket-Version`, `Sec-WebSocket-Extensions: permessage-deflate; client_max_window_bits`, `User-Agent` | `Authorization`, `X-Amz-Date`, `X-Amz-Security-Token` (SigV4, service `ssmmessages`, empty-body hash) plus gorilla's defaults (inferred from the gorilla defaults; not captured) |
| First frame | one masked text frame, FIN, 183 bytes, keys alphabetical (`ClientId`, `ClientVersion`, `MessageSchemaVersion`, `RequestId`, `TokenValue`) | one masked text frame, FIN, 192 bytes, keys in the plugin's order, v4 UUIDs | text frame; a ping `"keepalive"` goes out first (`StartPings` runs before the open frame, inferred from source order) |

Differences: no `User-Agent`, no extensions offer, other header order, alphabetical JSON keys, non-v4 UUIDs (the core's ids). None of it matters: the exp client with those unchanged connected and echoed. The plugin signs only when the URL is not presigned (`IsPresignedURL`); the sandbox URL is not.

## Does the core change?

No. The host must pass real time; the core cannot know it. Hardening worth doing in the real core, not tested here: refuse `now_ms == 0` (or make the clock a required constructor argument), because the failure is silent and looks like a gateway problem for ~18 s.

## What a native client must do

1. Give the core the wall clock in epoch milliseconds on every `handle_input` (and, once resend timers exist, on every timer call). Unsigned upgrade, no `User-Agent`, `tungstenite` 0.24 with `native-tls` is enough today.
2. Expect and retry the second failure (code 1000 right after the upgrade, no agent frame) on a fresh session. Cause unknown.
3. Sign the upgrade if you like: it was accepted (observed once), and AWS's plugin does it. It is not needed today.

Browser: the 1970 value cannot hit it, since `Date.now()` is the natural source, but the same rule holds (do not pass a fake or zero clock, e.g. in a test harness). If the gateway ever required the signed upgrade, a browser could not comply, as in the earlier RESULTS; this spike says nothing new about that.

## Housekeeping

Sessions opened: 58 of 60 (3 manual: reproduction and two Python probe runs; 55 in `runs.log`), between 04:48:51 and 04:58:43 UTC. My run script terminated each session after its run; sessions closed by the service already showed as not valid. At the end `describe-sessions --state Active` (as the power-user role) listed one session, another owner's on another node: not mine; none of mine (all `zt-sandbox-…` ids). The echo server on port 9150 and `/tmp/echo_ws_1003.py` in the box are removed. No AWS resource was created or changed. `.creds.json` and `.session.json` are git-ignored; no account id, credential or token is in these files.
