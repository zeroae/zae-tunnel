# Results: what a port-forwarding session delivers (ticket #9)

Throwaway measurements; see `README.md` for the command behind each row and `results/*.jsonl` for the raw data (`python3 summary.py` prints the tables).
Measured 2026-12-02 03:36 to 04:42 UTC, account `zeroae-code`, us-east-1. Client: AWS CLI 2.41.0, session-manager-plugin 1.2.779.0, Python 3.13.2, Linux 6.17 arm64, on the same machine as the box. Box: Docker container `zae-tunnel-sandbox-box` (Ubuntu 24.04 arm64), SSM agent 3.3.5828.0, node `mi-09cd32c5aaffc9cdb`. Test app: `box_app.py` (Python 3.12) on the box's `127.0.0.1:9000` (source, sink, echo).

## Headline

- **One session carries about 0.72 MB/s (5.8 Mbit/s) in each direction, and that does not change with the number of transfers sharing it.** 3 runs of 50 MB each way: box to client 0.705, 0.709, 0.716 MB/s steady; client to box 0.754, 0.725, 0.720 MB/s steady. Every transfer was checksum-verified (SHA-256) and correct.
- **Bandwidth scales with sessions, not with transfers:** 1 session 0.72 MB/s, 2 sessions 1.45, 4 sessions 2.88 MB/s (about 0.72 each). The transfers inside a session split its rate evenly.
- **A bulk transfer on the same session raises the round trip of a small echo from about 15 ms to about 280 ms** (head-of-line blocking). On a second session the echo stays at about 15 ms.
- **A session opens in about 1.9 to 2.1 s** from starting the client (median 1.93 s), of which `StartSession` to the local port accepting is about 0.9 s.
- **A pause of the box of 30 s or more during an upload wedged the session for good** (4 of 4 runs); during a download or an idle echo it recovered, even after 90 s.

## What limited the bandwidth

Not the uplink, and not CPU. Measured: the machine's uplink does at least 25 MB/s up (S3 and Cloudflare) and 84 MB/s down, 35 times the single-session rate and still 9 times the 4-session rate. During transfers `session-manager-plugin` used 6 to 11 % of one core and the agent's `ssm-session-worker` 4 to 11 % of one core. The rate was the same in both directions, the same for 1 to 8 transfers, and linear in the number of sessions. So the limit is per session, inside the protocol or the service. Inferred, not measured: roughly 700 messages a second of about 1 KB each, which fits the ticket's "1 KB messages" claim; I did not vary the message size (it is not a setting of the client) or the round-trip time, so I cannot say whether it is a window over the round trip or a rate limit.

Caveat on the uplink: client and box are the same machine, so every byte crosses the uplink twice (up to AWS and back down), and both legs share it. The highest load measured was 4 sessions at 2.9 MB/s each way, about 6 MB/s on the wire in total, well under the baseline, so the uplink did not limit any run. Baseline (`results/uplink.txt`): S3 us-east-1 download 25 to 28 MB/s (small 2.9 MB object, slow-start limited, a lower bound); Cloudflare speed test download 84 MB/s and upload 15 to 36 MB/s (not AWS); TCP connect to `ssmmessages.us-east-1.amazonaws.com:443` 5.6 to 15.8 ms (ICMP is blocked).

## Bandwidth (all transfers SHA-256 verified; "steady" = rate between 20 % and 90 % of the bytes; sampled at the client every 0.25 s)

| Direction | Transfers | Sessions | Runs | Steady MB/s | Overall MB/s | Per transfer MB/s |
|---|---|---|---|---|---|---|
| box to client | 1 | 1 | 3 | 0.705, 0.709, 0.716 | 0.706 to 0.714 | 0.71 |
| client to box | 1 | 1 | 3 | 0.754, 0.725, 0.720 | 0.715 to 0.743 | 0.72 to 0.74 |
| box to client | 2 / 4 / 8 | 1 | 1 each | 0.711 / 0.718 / 0.716 | 0.707 / 0.712 / 0.716 | 0.36 / 0.18 / 0.09 |
| client to box | 2 / 4 / 8 | 1 | 1 each | 0.748 / 0.823 / 0.874 | 0.733 / 0.731 / 0.716 | 0.37 / 0.18 / 0.09 |
| box to client | 2 | 2 | 1 | 1.45 | 1.44 | 0.72 |
| client to box | 2 | 2 | 1 | 1.46 | 1.44 | 0.72 |
| box to client | 4 | 2 | 1 | 1.43 | 1.42 | 0.36 |
| client to box | 4 | 2 | 1 | 1.43 | 1.41 | 0.36 |
| box to client | 4 | 4 | 1 | 2.88 | 2.84 | 0.72 |

Runs lasted 28 to 89 s (50 to 90 MB). Multi-transfer upload "steady" figures above 0.75 are inflated by the client's socket and plugin buffering (data counted when handed to the local socket); use the overall figure, which counts until the box acknowledged. Only the single-transfer cases were repeated; the others are one run each, and they agree with each other to within 3 %.

CPU (a 5 s sample 10 s into each run; client = `session-manager-plugin`, box = `ssm-session-worker`, as % of one core): client 6.0 to 11.0 %, box 4 to 11 % per session; with 4 sessions each plugin 6.2 to 6.4 %.

## Latency of a small echo (64 bytes, one round trip every 150 ms, 60 s, long-lived TCP connection)

| Case | Runs | n | Median ms | p95 ms | p99 ms | Max ms |
|---|---|---|---|---|---|---|
| (a) idle session | 2 | 400 each | 16.3 / 13.5 | 18.4 / 15.7 | 22.8 / 19.5 | 42.0 / 21.0 |
| (b) bulk box to client on the same session (0.68 MB/s) | 1 | 207 | 291.9 | 315.5 | 333.3 | 337.9 |
| (b) bulk client to box on the same session (0.79 MB/s) | 1 | 222 | 271.7 | 286.1 | 299.9 | 314.4 |
| (c) bulk box to client on a second session (0.70 MB/s) | 1 | 400 | 15.0 | 17.2 | 23.6 | 33.6 |
| (c) bulk client to box on a second session (0.79 MB/s) | 1 | 400 | 12.9 | 14.6 | 15.1 | 42.8 |

The bulk transfer ran for 8 s before the echo started, so the echo saw a full pipe. Under same-session load the echo waits behind about 0.2 MB in flight (270 ms times 0.72 MB/s); I did not measure the queue directly. A second session avoids it completely.

## Opening a session (7 runs, `open.py`; the client CLI starts a new process each time)

| Step | Median s | Min | Max |
|---|---|---|---|
| `sts get-caller-identity` (CLI floor, about the cost of starting `aws`) | 0.30 | 0.27 | 0.71 |
| `sts assume-role` into the client role | 0.30 | 0.29 | 0.39 |
| `ssm describe-instance-information` (find the node, as `session.sh` does) | 0.40 | 0.37 | 0.45 |
| `aws ssm start-session` started until the local port accepts | 0.91 | 0.89 | 1.44 |
| Connect to first echoed byte | 0.014 | 0.013 | 0.016 |
| Total, from nothing to first byte (the sum of the above) | 1.93 | 1.87 | 2.50 |

`start-session` to port-accepting includes about 0.3 s of starting the AWS CLI. With the node id and credentials already in hand, a request waits about 0.9 s for a session; that is the part a library would pay. These runs opened the port while the plugin handled a probe connection, so the first-byte figure is for the second connection.

## Faults

**Caveat: `docker pause` freezes the box's processes, agent included, but the box's kernel keeps acknowledging TCP, so this is a process freeze at the box, not a dropped network.** I could not drop packets (the container is unprivileged, and the task says not to change its networking). Pauses were started 8 s (bulk) or 10 s (idle) into the run.

| Pause | During | Survived? | Resumed after unpause | Data |
|---|---|---|---|---|
| 5 s | idle echo | yes | first reply 0.01 s | replies complete (length checked; payload not compared) |
| 30 s | idle echo | yes | 0.16 s | same |
| 90 s | idle echo | yes | 0.16 s | same |
| 5 s | download 40 MB | yes | echo 0.24 s; bulk done at 60.6 s | SHA-256 correct |
| 30 s | download 40 MB | yes | echo 0.01 s; bulk done at 87.1 s | SHA-256 correct |
| 90 s | download 40 MB | yes | echo 0.03 s; bulk done at 146.8 s; a new connection worked | SHA-256 correct |
| 5 s | upload 40 MB | yes | echo 0.02 s; bulk done at 53.3 s | SHA-256 correct |
| 30 s | upload | **no**: wedged, 3 runs (one killed by my own timeout, two recorded) | echo reply to the message sent before the pause arrived 0.33 to 0.57 s after unpause, then nothing | upload stalled at 15.7 to 21.0 MB of 40 MB; no checksum |
| 90 s | upload | **no**: wedged, 1 run | first echo 1.2 s, then nothing | stalled at 15.7 MB |

"Wedged" means: no byte moved on the bulk or the echo connection for the 100 to 240 s I waited after unpause (until I closed it), a new connection on the same session timed out after 15 s, yet the `aws` process stayed alive. The wedged sessions were still `Active` server side after I killed the client, and I ended three of them with `aws ssm terminate-session`. The box agent's `errors.log` shows `runResendScheduler ... Unable to send stream data message: Can't send message: Connection is closed` (and once `broken pipe`) at 04:14, 04:20, 04:25 and 04:31 UTC, at the times of these runs; so while frozen 30 s or more the agent's connection to the service was closed and its resend path did not recover. That cause is inferred from the log, not tested. During a download the same freeze recovered, so the difference is the direction (where the client is the sender and the frozen box is the receiver). I did not try other pause lengths between 5 and 30 s.

**Full resend buffer (c).** While the box was frozen, the client's local socket accepted a further 5.2 MB (5 s pause), 9.4 and 6.3 MB (30 s) and 6.3 MB (90 s) of upload before blocking; in the 30 s and 90 s runs it blocked well before the pause ended. So a stalled receiver stops the sender after about 6 to 9 MB (local socket buffers plus the plugin's buffer, which I cannot tell apart). The plugin did not close the connection or the session when it filled; the wedge above is what followed an unpause after 30 s or more of that. I could not tell a full resend buffer from the wedge, because there is no plugin log, and the 5 s upload (buffer part full) recovered fine.

**Idle timeout (b).** One run, two sessions with no traffic (A with an open idle TCP connection, B with none; each had been probed once while opening). **Both ended by themselves after 359 to 360 s (6 minutes), not 20.** The `aws` process exited with code 0 and printed `Exiting session with sessionId ...`; on A the local connection saw a clean end of stream (`b''`) at 359.4 s. So the client sees a normal close, and a library cannot tell it from a user ending the session; it must reopen. The 6 minutes is not the 20-minute account default quoted in the task: I did not read the account's Session Manager preferences to see why, and one run is not a spread. (Inferred, not tested: the wedged sessions above also vanished about 5 to 7 minutes after their last traffic, which fits the same timer.) Echo traffic every 150 ms was held open for the 60 s runs only, so I do not know that traffic resets the timer, though no session with traffic ever closed.

## Contradicts or confirms the ticket and research

- Confirms: a single ordered stream per session (the two transfers and the echo on one session shared one rate and queued behind each other).
- Contradicts nothing numerically, because the research gave limits from source and no figures; the measured per-session ceiling of about 0.72 MB/s is far below what a naive reading of "1 KB messages" suggests and is the number the spec should state, together with "scales linearly with sessions up to 4 (not tried beyond 4)".
- Not confirmed or refuted: the 100 ms resend timer and the buffer sizes. The only thing seen of them is the roughly 6 to 9 MB the client accepted into a stalled session.

## Not measured, and why

- A real network drop (no privileges to drop packets); only a process freeze.
- Sessions beyond 4, or messages of other sizes; round-trip-time dependence (client and box are on one machine, so only the 5 to 16 ms to AWS was available).
- Client to box and box to client at the same time on one session.
- Whether a quiet session is held open by the plugin or the agent when traffic is zero beyond the single idle run below.

## Accounting

- Sessions opened: 54 (`results/sessions.jsonl`; first at 2026-12-02T03:36:52Z, last at 04:36:25Z, ended 04:42:27Z). Limit was 80.
- Payload moved: 1.51 GB recorded in `results/bytes.jsonl` (0.80 GB box to client, 0.71 GB client to box), plus up to about 0.02 GB from the first wedged upload that my timeout killed before it logged; with protocol overhead and the 0.15 s echo traffic (a few hundred KB) still under 2 GB. Limit was 4 GB. Counts are application bytes; compare with the bill knowing that.
- Three wedged sessions stayed `Active` after their client died and I ended them with `terminate-session`; at the end `aws ssm describe-sessions --state Active` listed none, no `session-manager-plugin` was running, and the box was running, unpaused and Online.
- The test app `box_app.py` is still running in the box on port 9000 (the box itself was never stopped or recreated).
