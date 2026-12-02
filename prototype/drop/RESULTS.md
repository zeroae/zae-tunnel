# Results: what an app's connection sees when the link drops (ticket #23)

Throwaway measurements; `README.md` has the command behind each row, `results/` the redacted raw data (`cases.jsonl`, `freeze.jsonl`, `killresume.jsonl`, `disc_resume.jsonl`, `idle_timeout.jsonl`, `open_gaps.jsonl`, `sessions.jsonl`, and per case the `.plugin.log`, `.box.log`, `.aws.log`, `.json`).
Measured 2026-12-02 05:03 to 08:26 UTC, account `zeroae-code`, us-east-1.
**Client:** AWS's own `aws ssm start-session` (AWS CLI 2.43.1) with session-manager-plugin **1.2.779.0** and **1.2.896.0** (the current release; it contains the 1.2.835.0 fix), inside the Docker container `zae-tunnel-drop-client` (Ubuntu 24.04 arm64) on the user-defined network `zae-tunnel-drop-net`; the app side of every tunnel (echo, bulk transfer with SHA-256) runs in the same container on `127.0.0.1`, so a cut never touches the app's socket. **Box:** `zae-tunnel-sandbox-box`, AWS's agent 3.3.5828.0, `box_app.py` on 127.0.0.1:9000.
The plugin ran at debug level; the agent at its default (info) level, so agent-side statements rest on info-level lines only.
"Observed" = seen in a log or a measurement. "Inferred" = my reading of what the logs imply.

**Four fault modes** (each applied inside the client container, so it is a real loss of packets and not a pause):

| Mode | What it does | What it models |
|---|---|---|
| `net` | `docker network disconnect` / `connect` of the container | packets silently lost; the TCP connections stay in the kernel and the NAT entry survives, so TCP itself can recover when the link returns |
| `drop` | `iptables -j DROP`, both directions | the same, and new connections hang until they time out |
| `reset` | outgoing TCP rejected with RST | the NAT table or a middlebox kills the connection: the app's socket to the service dies at once |
| `newip` | `net`, back with another address | a client that changed network: the old TCP connection is black-holed |

## Headline

- **The tunnel survives a silent outage by itself, because TCP does, and never calls `ResumeSession`.** An idle echo connection survived `net` cuts of 2, 10 and 60 s with no reconnect (first echo after the cut 10 to 20 ms), and uploads survived 2, 10 and 60 s with a correct checksum (the transfer took the cut time plus 0 to 3 s). Nothing in the client noticed.
- **Anything that makes the client reconnect usually wedges a transfer for good.** In all 8 download and upload runs where the plugin reconnected or tried to, the connection never moved again; the AWS client stayed alive and silent (no exit, no error, local sockets open) until I killed it; the service still showed the session `Connected`. Two causes, both visible in the plugin log: the plugin does not re-acknowledge a message it has already processed, so the agent resends the same message for ever (3,252 times in one 10 s run); and after one failed send the app-to-box forwarder stops (inferred).
- **A client that gives up after about 5 s is the normal case.** Detection of a silent outage takes about 148 s (Go's TCP keep-alive; no read deadline), then 6 `ResumeSession` calls in 4 to 5 s; if the link is still down the client never tries again, although the service session and the box's connections to the app live on (checked up to 15 min).
- **The box side holds the app's connections through everything done to the client**: killing the client, 15 minutes without one, and resuming the session id by hand; the session is only ended by the idle timeout (20 min, confirmed) or a terminate.
- **A box freeze of 9 s or more wedged all 7 uploads; 6 s or less recovered 8 of 9 (the 5 s runs: 2 of 3); 7 and 8 s: 2 of 3.** The service closes the plugin's WebSocket about 6 s after the agent stops answering and the agent's reconnect never completes (log below).
- **The "dies right after opening" failures are the host's inotify limit, not the service** (case 8): 24 of 24 sessions opened at gaps of 1, 5, 15 and 60 s; every failure I saw had the agent's `too many open files` line.

## Case 1: client-side drop, idle and mid-transfer (plugin 1.2.896.0 unless marked)

30 MB transfers (baseline 42 s at 0.72 MB/s), one idle echo connection on the same session, cut starting 8 s into the transfer (5 s into the idle case). "Reconnect" = the plugin logged `Trying to reconnect` and `Successfully reconnected`. Observed throughout; the causes of the wedges are in the section on wedges below.

| Mode, case | Cut | What the app saw | Back to normal after the link returned | Reconnect? | Data |
|---|---|---|---|---|---|
| `net` idle echo (also 779: 2 s, 60 s) | 2, 10, 60 s | connection open the whole time, no error | first echo 10 to 20 ms after the probe (probe sent 1 s after the link) | no | n/a |
| `net` download (also 779: 2 s, 10 s) | 2 s | stalled 3.25 s | 1.3 s | no | SHA-256 ok (also 779) |
| `net` download (also 779: 10 s) | 10 s | stalled 10.5 s, resumed 0.6 s after the link, then **stuck for good** at 10.5 MB (60 s run: 5.9 MB); the idle echo on the same session stuck too | never | yes, ResumeSession ok, 0 failures | not complete |
| `net` download | 60 s | as above | never | yes | not complete |
| `net` upload (also 779: 10 s) | 2, 10, 60 s | writes accepted, transfer took 45.5 / 52.2 / 102.4 s | no visible stall beyond the cut | no | SHA-256 ok |
| `reset` idle echo | 10 s | connection open; the first read error came 9 s into the cut (plugin sends nothing idle) and the 6 resumes straddled the end of the cut | echo 10 ms | yes, after 1 resume failure | n/a |
| `reset` idle echo | 60 s | stuck: 6 `ResumeSession` failures in 5 s, then nothing; aws process alive | never | no (gave up) | n/a |
| `reset` download | 2 s | reconnected after 4 failed resumes, then stuck at 5.8 MB | never | yes | not complete |
| `reset` download (also 779) | 10 s | gave up after 6 failures, stuck at 5.7 MB, aws alive | never | no | not complete |
| `reset` upload | 2 s | one failed send, reconnected, stuck at 9.4 MB | never | yes | not complete |
| `reset` upload | 10 s | gave up, stuck at 9.4 MB | never | no | not complete |
| `reset` echo with writes every 100 ms (case 2) | 2 s | all 68 echoes returned, worst round trip 2.5 s | 2.5 s | yes, 4 failures then ok | ok |

What the client logs: on `net` cuts shorter than the TCP give-up time nothing at all (it never calls `ResumeSession`); on `reset` and on long cuts, five `An error happened when receiving the message`, `Reach the retry limit 5`, `Trying to reconnect the session`, then `Resume Session failed` per attempt or `Successfully reconnected to data channel`. 1.2.779.0 and 1.2.896.0 behaved the same in every case I ran on both (idle 2 and 60 s, download 2 and 10 s, upload 10 s, `reset` download 10 s, `reset` write 10 s).

## Case 2: an app write during the gap

| Run | App wrote | Result (observed) |
|---|---|---|
| `net`, 10 s, echo every 100 ms | writes through the gap (71 echoes in the run) | none lost; the one in flight waited 10.06 s; no error, no reconnect |
| `reset`, 2 s | same | recovered, all 68 echoed (worst 2.5 s); no failed send logged |
| `reset`, 10 s (also 779) | same | plugin logs `Failed to send packet on data channel`; **the plugin did not exit and no local connection was closed** (aws alive, both echo connections open, no EOF); the connections just never answered again |
| `reset` upload, 2 s | bulk upload | one failed send logged, the session reconnected, and the upload still never moved again |

## Case 3: kill the client, resume the same session id (1.2.896.0)

Client SIGKILLed 6 s into a download with an idle echo connection open.

| Question | Observed |
|---|---|
| Do the box's connections to the app survive? | Yes: 4 established ends on port 9000 (two connections) before the kill, 2 s after, 12 s after, after three `ResumeSession` calls, and after starting a plugin on the resumed session. They ended only when I terminated the session. |
| Does `ResumeSession` work for a killed client? | Yes, 3 of 3 calls returned `StreamUrl` and `TokenValue` in 0.4 s each. |
| Do `StreamUrl` and `TokenValue` change on each call? | Yes. Three calls gave three different tokens (848 characters each) and three different URLs; the URL is `wss://ssmmessages.us-east-1.amazonaws.com/v1/data-channel/<session id>?role=publish_subscribe&cell-number=<opaque value that differs per call>`. |
| Can a new plugin continue the session? | **No.** Driven by hand like the CLI does (`AWS_SSM_START_SESSION_RESPONSE` environment variable, same arguments) the plugin opens the WebSocket and the service accepts it; the agent then sends its stream at sequence number 4339 and the new plugin expects 0 (`Unexpected sequence message received. Received Sequence Number: 4339. Expected Sequence Number: 0`, hundreds of times), no handshake happens, the local port never opens (20 s) and the plugin never exits. Confirms the research's expectation that a restarted client starts from 0. |

I did not test `ResumeSession` while the old data channel is still attached.

## Case 4: how long to notice a dead connection when nothing tells the client

Observed, idle session, nothing sent by the app: the plugin's first read error was **148 s after the cut** in all three runs that lasted long enough (`net` 300 s: cut 06:40:42, error 06:43:10; `net` 900 s: 06:49:54 to 06:52:22; `drop` 200 s: about 148 s too). The error is `read: connection timed out`, which is Go's TCP keep-alive (my reading: 15 s idle + 9 probes of 15 s, Go's default) and not anything in the plugin. After it the plugin made its 6 `ResumeSession` calls: with the network still down they failed in 4 to 5 s (`net`, `reset`); under `drop` each call hung 30 s and the retries lasted 2 minutes, long enough to succeed when the rule was removed. With `newip` (back on another address after 10 s) the plugin noticed nothing in 240 s: its resend loop (one attempt every 100 ms, 2,029 attempts by the end) kept writing into the dead connection.

## Case 5: how long can a session stay disconnected and still resume

Three sessions, client SIGKILLed, then `ResumeSession` after 1, 5 and 15 min:

| Wait | `ResumeSession` | Session state at the service | Box's connections to the app | New plugin on the response |
|---|---|---|---|---|
| 1 min | ok (2 calls) | Connected | kept | no (as case 3) |
| 5 min | ok | Connected | kept | no |
| 15 min | ok | Connected | kept | no |

So the service imposed no limit within 15 min (the 20-minute idle timeout is the next bound). Separately, the **plugin** itself cannot bridge more than about 150 s plus its 5 s retry window: in the 300 s and 900 s `net` runs it gave up while the link was down and never came back (the box and the service session were still alive).

## Case 6: box freeze during a 30 MB upload (1.2.896.0)

`docker pause` of the box started 8 s into the upload; always unpaused.

| Pause | Runs recovered / total | Notes |
|---|---|---|
| 2, 3, 4 s | 4 / 4 (2 s, 3 s, 4 s twice) | upload finished, SHA-256 ok |
| 5 s | 2 / 3 | |
| 6 s | 2 / 2 | |
| 7 s | 1 / 2 | |
| 8 s | 1 / 1 | |
| 9, 10 (twice), 12, 15, 20, 25 s | **0 / 7 wedged** | stuck at 15 to 19 MB; probe on a new connection timed out; the service still showed the session `Connected` |

So the threshold is **between about 6 and 9 s, and probabilistic from 5 to 8 s**, not 5 to 30 s (the 5 s run in the load measurements recovered; here 1 of 3 wedged). What each side logs in a wedged run (10 s):
- **Client (plugin):** about 6 s after the agent stopped answering (not after the unpause) the service closed its WebSocket with `close 1003 (unsupported data): Service temporarily unavailable`; five read errors, `Trying to reconnect`, `ResumeSession` ok, `Successfully reconnected` in under a second. After that it resends the oldest unacknowledged message every 100 ms and logs `Resend stream data message N for the k attempt` (732 times in 5 s of one run) and nothing arrives.
- **Agent:** after the unpause it reads the failure of its own WebSocket (`close 1003 ... Service temporarily unavailable`, or `connection reset by peer`, `unexpected EOF`, `i/o timeout` depending on the run), logs `Reach the retry limit 5`, closes the socket, then `Opening websocket connection`, `Successfully opened`, `Starting websocket listener`, **`Ending websocket listener` in the same millisecond**, and then nothing more until my terminate arrived about a minute later (`channel_closed`). I saw no token request and no second attempt in the info-level log (inferred: the new socket is rejected at once and the agent does not retry).
- **Why the session stays Active:** the service's state is per session, not per channel. The client's channel is connected again, the agent's session worker is alive, the box's connection to the app is open, and nothing ends the session except the 20-minute idle timer or a terminate, so it stays `Connected` while carrying nothing (inferred from the above; I did not test what the service does after 20 min of such a session).

## Case 7: the idle timeout

**There is no 6-minute timeout.** The two sessions in the load measurements were ended by another agent at 04:42:26Z (the ticket thread says so); nothing I measured reproduces it. Four sessions opened at 07:09Z (1.2.896.0), nothing but the traffic noted:

| Session | Traffic | Ended after opening (service history, `Status Terminated`, `Details` empty) |
|---|---|---|
| S1 | none after opening | 20 min 05 s |
| S2 | one idle echo connection, one exchange at the start | 20 min 51 s |
| S3 | same, plus one 64-byte echo on that connection at minute 10 | 30 min 15 s |
| S4 | none, plus one new connection (1 byte, closed) at minute 10 | 30 min 26 s |

So **the default of 20 minutes is real, a trickle of application traffic restarts it (both an echo on an existing connection and a brand-new short connection did), and the end comes 5 to 50 s after the 20 minutes** (the timer seems to be checked coarsely; S2's extra 46 s is unexplained). The account has no Session Manager preferences document, as the ticket says. What each side sees: the client's `aws` exits with code 0 after `Exiting session with sessionId ...` (the same as a user ending it), local connections get EOF; the agent logs the WebSocket closed with `1003 Service temporarily unavailable` and then the cancel flag. I did not test whether an empty keep-alive (there is none at the TCP level that the plugin sends) or a `ResumeSession` resets the timer; the research says resume does; not tested. I did not look for what sets 20 minutes beyond the documented default.

## Case 8: sessions that die right after opening

- **24 of 24 sessions opened and echoed** at gaps of 1, 5, 15 and 60 s (6 rounds, interleaved, 1.2.896.0, no pre-check of the box); open time 0.88 to 1.03 s. The gap makes no difference in what I could measure.
- **The failures seen were the host's inotify limit.** Failures: my very first session (05:03Z) and the earlier runs the ticket describes. For that session the box's agent log reads `filewatcher listener encountered error when start watcher: too many open files`, `failed to create ipc channel: too many open files`, `failed to prepare outofproc executer, falling back to InProc Executer`, **`Plugin with name Port not found`**, then `session ... complete` within 20 ms, so the agent had nothing to answer with. The service then closed the data channel with code 1000 about 4 s after the upgrade: the plugin logs `websocket: close 1000 (normal)` five times, `Trying to reconnect`, and six `ResumeSession` failures with `ValidationException: Session is not in a valid state`.
- **What the AWS client reports:** `Starting session with SessionId: ...` and then nothing. The `aws` process does not exit and the local port never opens (I waited 60 s, then killed it). A client has to use its own timeout.
- **Cause (observed, with one inference).** `fs.inotify.max_user_instances` is 128 on this host, shared by every root process, and about 64 containers run here. From inside the box, a probe that creates and closes one inotify instance failed `Too many open files` for most of a 60 s test (`oFFFFFFFFFFFFFFFooooooooooooooooFFFFFFFFFFFFFFFFFFFFoooooooo`: o = ok, F = failed, one per second) and the box itself holds only 4. So whether a session starts depends on what other containers are doing at that moment; the failures I saw all had the log lines above, and when case 8 ran (06:31Z) the probe taken just before each of the 24 sessions was ok and 24 of 24 opened. The "gap of 4 s or more" pattern in the other run is probably a coincidence with this (not tested). I did not change the limit. Every session after the first used a pre-open probe (`wait_inotify`) except case 8, which did not.
- Does a failure ever happen **without** the log line? Not seen: 0 failures in 24 sessions without one, 1 failure with one.

## Claims in the reconnect research (`docs/research/2026-12-01-ssm-session-reconnect.md`)

| Claim | Verdict |
|---|---|
| Reconnect carries over sequence numbers, buffers, smux session, listener and local connections | **Confirmed**: an idle connection survived a reconnect with its echo intact (reset idle 10 s, reset write 2 s), and no local connection closed in any run. |
| Retry schedule: 6 `ResumeSession` calls in about 3 to 6 s, then nothing starts another round | **Confirmed** (6 failures in 4 to 5 s, then silence until the process was killed, 5 min later in one run). Correction: when the calls hang (`drop`), each takes 30 s, so the window is minutes. |
| Plugin has no timer of its own that notices a half-open connection | **Confirmed, with a number**: it notices after about 148 s, through Go's TCP keep-alive. With a changed address (`newip`) it did not notice at all in 4 min. |
| A write while the WebSocket is down returns an error that ends the plugin and closes every connection | **Corrected.** The send does fail (`Failed to send packet on data channel`) and the app-to-box forwarder stops (inferred), but the plugin process stays alive and no connection is closed: the tunnel hangs silently. Even after a successful reconnect the upload did not move again (reset upload 2 s). |
| Resend scheduler sends only the oldest message, so a backlog drains at about 10 KB/s | **Partly confirmed**: only the oldest is resent, every 100 ms. The drain rate itself: not measured (no run drained a backlog). |
| 3,000 resend attempts take 10 to 55 min before the plugin terminates the session | **Corrected**: attempts come every 100 ms regardless of the round-trip estimate (2,029 attempts in 203 s), so about 5 min. I did not run it to 3,000. |
| Plugin ignores a duplicate without acknowledging it, so the agent's front message stays unacknowledged for ever | **Confirmed, and it is the commonest wedge**: after reconnects the agent resent sequence 5636 about 3,250 times while the plugin expected 10223 (net download 10 s), and 5723 while it expected 5724 (reset download 2 s). Both plugin versions. |
| The agent keeps the Port plugin and the app connections while the client is away; no client-absent timer | **Confirmed** (kill, 15 min, resume calls; connections stayed until terminate). |
| `ResumeSession` resets the idle timer | **Untested.** Traffic does reset it (case 7). |
| A resume returns a new token and URL; the URL differs by the `cell-number` parameter | **Confirmed**: each of 3 calls returned a different token and a different `cell-number`. |
| A client restarted with the same session id starts at sequence 0 and the agent does not expect it | **Confirmed** (case 3). |
| No maximum disconnection time documented | **Observed**: the service resumed after 1, 5 and 15 min. |
| Agent's own data channel: 6 attempts with a fresh token, then nothing | **Not confirmed as written.** After the service dropped its WebSocket (box freeze 7 s or more) the info log shows one reconnect whose new socket closes at once and no further attempt; the agent stayed deaf with the session `Connected`. I saw neither the token fetch nor 6 attempts; they may be at debug level. |
| 1.2.835.0 makes reconnects use the fresh `StreamUrl` and credentials | **Untested**: both versions reconnected identically in sessions under a minute old (the URL and credentials were still valid). The difference would show only in a long-lived session. |
| smux keep-alive disabled with both current versions, so no smux timeout | **Consistent**: idle connections lived 20 min. |
| Max session duration, presigned URL, older client or agent | **Untested.** |

## What our client must do better than AWS's

1. **Acknowledge every message it has already processed** (any sequence number below the expected one), or use cumulative acknowledgements. This alone removes the commonest wedge (observed; both plugin versions).
2. **Detect a dead connection in seconds**: a read deadline or an application-level ping of 5 to 10 s, not 148 s of TCP keep-alive; `newip` was not detected at all.
3. **Never give up.** Retry `ResumeSession` with a capped backoff for as long as the session lives, with a short per-attempt timeout (30 s hangs under `drop`), and re-resume after every failed reconnect. AWS's client gives up after 5 s and then hangs.
4. **Treat a failed send as "queue and retry", never as the end of a forwarder.** Buffer (bounded) and apply back pressure to the app. AWS's client stops forwarding app data after one failed send and does not say so (inferred).
5. **Fail loudly when the session is lost for good**: close the local connections and exit non-zero. AWS's client keeps the listener open, the process alive and every connection hung.
6. **Resend more than the oldest message** (selective or cumulative resend) so a backlog drains at link speed.
7. **Carry its own state across restarts if a client restart must not drop connections**: a restarted AWS client cannot continue (sequence numbers start from 0 against the agent's 4339); either persist sequence numbers and buffers or accept that a restart closes the app's connections.
8. **Use the fresh `StreamUrl` and credentials from each resume** (what 1.2.835.0 fixed), and re-assume credentials before they expire.
9. **Handle the service ending the session**: after 20 minutes without traffic the client sees a normal exit. Send a trickle of traffic more often than every 20 min (it resets the timer) or reopen the session and its listener.
10. **Open sessions with its own timeout** (the AWS client prints nothing and hangs when the box cannot start the session) and retry on a fresh session.

## What an agent of ours on the box must keep or do

1. **Keep the app's TCP connections independent of the WebSocket**: the AWS agent holds them with no timer while the client is gone (checked to 15 min and through a client kill). Keep that; end them only on terminate, idle timeout, or an app-side close.
2. **Keep sequence numbers, buffers and the resend loop across its own reconnects**, and buffer app data (not drop it) when its send fails.
3. **Acknowledge duplicates** (below the expected number) so the peer can drain; AWS's agent does this (inferred from the plugin's behaviour in the wedges, which the agent cannot cure).
4. **Recover its own data channel after the service drops it, indefinitely**, with a new token each time. AWS's agent does not: after a 7 s or longer freeze its reconnect's socket closed at once and it stayed silent while the session remained `Connected`. If it cannot recover, it must end the session so the client sees it.
5. **Expect the service to close both channels about 6 s after the agent stops answering** (observed with `docker pause`; a stop-the-world pause, a CPU stall or a suspended VM would do the same) and be ready to reconnect immediately on resume.
6. **Do not depend on one inotify instance per session** (or any per-session file watcher): on a busy host that is what made sessions fail to start.
7. Treat `close 1003 Service temporarily unavailable` as the service's way of ending the channel (idle timeout or terminate), and `channel_closed` as the end of the session.

## Not done, or done only in part

- **Not tested:** `ResumeSession` while the old channel is still attached; whether a resume resets the idle timer; maximum session duration; a long-lived session reconnect where the credentials or URL expired (what 1.2.835.0 changed); the agent's own network dropping (only a process freeze on the box); a resend backlog draining after a successful reconnect (no run drained one); the 3,000-attempt termination.
- **Partly done:** plugin 1.2.779.0 only on the cases listed (idle, download 2 and 10 s, upload 10 s, reset download 10 s, reset write 10 s); the 15-minute idle runs and kill/resume were 1.2.896.0 only. Case 7 was run once per variant (four sessions). The freeze threshold has 1 to 4 runs per length and is probabilistic between 5 and 8 s.
- **Not a real network change:** `net` keeps the container's address, so it models a link outage behind a NAT that kept its table. `newip` models a change of address. Neither models a mobile client whose NAT mapping also changed.
- The box app `box_app.py` and `box_cpu.py` in the box's `/tmp` are the load harness's and were left; my two probe files were removed.

## Accounting

- Sessions opened: **86** (83 in `results/sessions.jsonl` plus the 3 smoke sessions before the ledger was reset); limit 120. Time window **2026-12-02 05:03:40Z to 08:25:06Z** (last session opened); last session ended before 08:30Z.
- Every session was ended by its own client or by `terminate-session` on its own id (I never listed and ended the account's sessions); `aws ssm describe-sessions --state Active` showed none at 08:26Z.
- The box was running, never stopped or recreated, unpaused (`docker unpause` after every freeze), and Online (`sandbox/status.sh`: `mi-09cd32c5aaffc9cdb Online 3.3.5828.0`). The client container, its image and the network `zae-tunnel-drop-net` were removed.
