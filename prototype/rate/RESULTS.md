# Results: what sets the per-session rate, and does a larger message raise it? (issue #24)

Throwaway measurements, 2026-12-02 05:12 to 06:09 UTC, account `<account>`, us-east-1, one Linux/arm64 machine that was busy with other work (load average about 20 on 20 cores) and holds both ends of every session. Client: AWS CLI 2.41.0 with `session-manager-plugin` 1.2.779.0, or our own client. Agent: AWS's 3.3.5828.0 (in the container `zae-tunnel-rate-box`) or our own, which reports **3.3.5828.0** and which the service accepted for port forwarding. Every transfer was SHA-256 verified at both ends (the sender's pattern is deterministic; the receiver hashes what it gets); a row marked `ok=False` is a failure, not a result. Raw: `results/runs.jsonl`; `python3 summary.py` prints every run.

## Headline

1. **The 0.72 MB/s is the pacing of AWS's sender code, not the service.** Whenever AWS's client or AWS's agent is the *sender*, one session carries 0.7 to 0.8 MB/s (1,024-byte messages), whatever is on the other end: AWS client to our agent 0.81, AWS client to AWS agent 0.71, AWS agent to AWS client 0.71, AWS agent to **our** client 0.79 MB/s. When *our* code sends, the same service carried 21.6 MB/s (our client to AWS's agent, 1 KB messages), 53 to 98 MB/s (our client to AWS's agent at 16 to 65 KB), and 40 to 100 MB/s between our own client and agent. Inferred, not isolated: AWS's senders read 1,024 bytes and sleep 1 ms per message (the research note, section 3.5), which is about 770 messages a second.
2. **Per session, at the best safe setting (our client and our agent, 16,384-byte messages, 1 MiB window): 64 to 76 MB/s down and 41 to 100 MB/s up** (3 runs each, 200 MB, all verified; worst run 64 down, 41 up). It is not a ceiling: 4 sessions together reached about 100 MB/s on this machine, and a single session was still at 100 MB/s, so the limit seen at the top is probably this machine, not the service (not isolated). The service carried **up to 65,000-byte messages and refused 65,536**.
3. **Is 19 MB/s real? Not as a sustained figure at 1,024-byte messages through AWS's client.** The first 15 to 40 MB did go at 35 to 55 MB/s, but 9 of 21 sessions then stalled or crawled: of 21 downloads of 50 MB (our agent to AWS's client, 1 KB, 1 MiB window) 12 ran at 34 to 53 MB/s, 4 completed at 0.8 to 3.4 MB/s after pauses of 4.5 to 17 s, and 5 made no progress for 20 s or more and failed. A 500 MB download delivered 369 MB at 35 to 44 MB/s in 9 s and then nothing for 50 s. The same stalls appeared with our own client at 1 KB (a 200 MB download at 9 MB/s with an 11.5 s pause; a service close, see below). **At 2 KB and above none of 34 transfers paused for more than half a second.** So the failure follows the *message rate*, which a larger message avoids.
4. **A larger message raises the rate when our code is the sender; it does nothing for AWS's own sender, because AWS's code never sends a larger one.** AWS's client accepted 16,384 and 65,000-byte messages from our agent (200 MB at 67 and 68 MB/s) and AWS's agent accepted 16,384 and 65,000-byte messages from our client (200 MB at 53 and 98 MB/s).

## The 2x2 table (1,024-byte messages, 50 MB, MB/s per session, verified)

| | AWS agent (rate box) | our agent |
|---|---|---|
| **AWS client** | down **0.705**, up **0.708** (one run each, today's conditions) | down: 43.3 / 3.4 / **failed** (3 runs, `S1`; 21 runs in all, see headline 3), up **0.808, 0.810, 0.806** (200 MB: 0.805) |
| **our client** | down **0.792**, up **21.6** | down **53.5, 57.6**, up **74.9** (a fourth transfer was cut when the service closed the channel, see below) |

"Down" is agent to client, "up" is client to agent. The cap follows the sender: the two cells where AWS's agent or AWS's client sends (one for each direction) sit at 0.7 to 0.8; every cell where our code sends is 20 to 75.

## Message size against rate (our client and our agent, 200 MB each way, one session, MB/s)

| Payload (bytes) | Carried? | Down | Up | Longest pause | Notes |
|---|---|---|---|---|---|
| 1,024 | yes | 9.1 (also 53.5, 57.6 at 50 MB) | 4.9 (also 74.9) | 11.5 s down, 3.5 s up | stalls; with a faster resend the service closed both channels (1003) |
| 2,048 | yes | 46.9 | 35.1 | 0.5 s | |
| 4,096 | yes | 50.9 | 52.4 | 0.5 s | |
| 16,384 | yes | 72.9; 74.1, 76.1, 64.3 | 97.2; 40.7, 91.5, 100.5 | 0.5 s | best safe setting (two sets of runs, 7 verified transfers each way) |
| 32,768 | yes | 69.7 | 40.9 | 0.5 s | |
| 65,000 | yes | 67.5 | 44.4 | 0.5 s | |
| 65,536 | **refused** | | | | the service closed the client's channel (close code 1003 "Service temporarily unavailable") and reset the agent's; no data, no truncation seen |

The 0.5 s is my sampling step. Above 2 KB the rate is **flat within the noise** (35 to 100 MB/s, a spread larger than the difference between sizes), so a bigger message than 4 KB did not raise it further on this machine: the limit there is not messages per second. I did not find the exact boundary: 65,000 passed, 65,536 failed; **inferred** that the limit is 64 KiB for a whole message, header included (65,536 minus the 120-byte header is 65,416). With one run per size I cannot rank the sizes above 4 KB.

Mixed pairs (200 MB, one run each): AWS client from our agent at 16,384 bytes 66.8 MB/s and at 65,000 bytes 68.2 MB/s; our client to AWS's agent at 16,384 bytes 53.1 and at 65,000 bytes 97.8 MB/s. So the answer to "does AWS's client accept larger messages from our agent, and AWS's agent from our client": **yes, up to 65,000 bytes; neither checks a 1,024 limit.** AWS's agent *sending* to our client stays at 1,024-byte messages; I cannot change that.

## What the cap really is

- **Messages per second of AWS's sender**: constant 0.71 to 0.81 MB/s, independent of size of file (50 and 200 MB), of the receiver (ours or AWS's) and of the direction. CPU of the plugin or the agent was 4 to 11 % of a core. Matches about 770 one-KB messages a second.
- **Not the service's bytes per second or messages per second per session**: one session took 50,000 messages a second (1 KB, bursts) and 100 MB/s.
- **Not acknowledgement pacing**: delaying all acknowledgements by 20 ms at both ends changed the upload not at all (85 MB/s) and lowered the download from about 74 to 45 MB/s, which a 1 MiB window explains (1 MiB per about 35 ms is 30 MB/s; the measured 45 is the same order; **inferred**, the window was not varied here). AWS's plugin never acknowledged all messages under load (see below), yet throughput held, so acks are not what paces it.
- **Several sessions** (our client and agent, 16,384 bytes, 200 MB each): 1 session 74 down / 92 up (median of 3), 2 sessions 40.4 + 40.4 = **80.9** down and 77.3 up in total, 4 sessions 25.9 each = **103.5** down and 92.6 up in total. The total does not grow past about 100 MB/s; with AWS's clients the load results (ticket #9) already showed it grows linearly at 0.72 per session.
- **At 1 KB the service sheds load.** Observed: pauses of 5 to 60 s with no data and no acknowledgements; the service closing a data channel with code 1003 "Service temporarily unavailable" (agent side twice: a stalled AWS-client download and run `S4b`; client side three times: the fourth transfer of `S3`, `S4b`, and the 65,536-byte run); and acknowledgements that never arrive (see below). It happened to 9 of 21 sessions at 1 KB (AWS's client) and in none of 34 transfers at 2 KB or more, which says the trigger is the message (and acknowledgement) rate, **not shown to be a fixed number**. At 4 sessions (about 6,000 messages a second per session at 16 KB) nothing happened.

### What the stalls looked like (rate over time, MB/s per second at the receiving end; `results/rate_over_time.txt`)

```
S1 50 MB   (fail)  36.0, 1.6, 0, 0, 0 ... (no progress for 60 s, 37.7 MB delivered)
S1 50 MB   (slow)  22.4, 0, 0, 0, 0, 10.3, 0, 0, 0, 0.7, 12.1, 0, 0, 1.1, 0.8      (14.7 s, 3.4 MB/s)
S1 50 MB   (fast)  42.1                                                              (1.2 s, 43 MB/s)
S1 200 MB  (ok)    23.1, 29.0, 30.8, 33.1, 35.5, 37.8                               (6.3 s, 32 MB/s)
S1 500 MB  (fail)  38.4, 35.4, 42.4, 40.1, 42.1, 42.4, 44.1, 44.2, 39.5, 0 x 51     (369 MB, then nothing)
S1-paced3 200 MB   4.3, 4.2, 4.2, 0, 4.2, 4.2, 0, ...   (agent paced to 3 MB/s: 66 s, 3.05 MB/s, longest pause 1.5 s)
S4c 16 KB 200 MB   66.7, 75.6, 41.7 / 78.0, 75.3, 37.0 / 65.6, 65.9, 60.9           (our client)
S4d 16 KB 200 MB   59.7, 71.9, 68.5 (AWS client from our agent)
```
The first 0.5 to 1 s is a burst of 15 to 20 MB; that is where the 19 MB/s of the own-agent prototype came from (3 MB in 0.16 s). Pacing our agent to 2 and 3 MB/s ran 100 and 200 MB cleanly (2/2); 5 MB/s ran once cleanly and once stalled at 66 MB, 10 MB/s once cleanly and once stalled at 32 MB (the stalled ones with an earlier build of the agent). No safe sustained ceiling for AWS's client at 1 KB above about 3 MB/s was found.

AWS's plugin acknowledged only 60 to 70 % of our 1 KB messages at high rates (all data still arrived, SHA-verified) and **never re-acknowledges a duplicate** (confirms research section 3.9 point 2), so the unacknowledged ones can never be cleared. Cause of the acknowledgements not arriving: not found (the plugin or the service); inferred from the agent's counters (`OWN_STATS`).

## What I added to our agent and client to keep data intact, and what each cost

None of these existed in `prototype/own-agent`. All are in `agent/src/mgs.rs`, `core/src/proto.rs`, `client/src/main.rs`.
1. **Payload size knob** (`OWN_PAYLOAD`, `ZT_PAYLOAD`), and coalescing of reads into full messages (reads of 64 KiB, smux frames of at most 32,768 bytes, cut into messages of the chosen size, the rest flushed when nothing more is queued).
2. **A bound on unacknowledged data**, counted **from the highest acknowledged sequence number** (1 MiB by default), and the local socket is not read while it is full. A first version counted unacknowledged bytes and **deadlocked against AWS's plugin** (acknowledgements that never come fill it; 3 of 3 early runs stalled at 16 to 21 MB). A second, a single event loop that awaited a socket write while nobody read acknowledgements, was rebuilt with a writer task (it did not remove the stalls, but it removes a possible deadlock).
3. **Resend**: every message unacknowledged for more than 500 ms is sent again (at most 256 per 100 ms, at most 3 times, then forgotten), plus a resend of all of them on `start_publication`. Forgetting is needed because the plugin never re-acknowledges; the cost is that a message that was really lost three times would be lost for good (SHA-256 would show it; none was). A faster resend (300 ms, 4,096 per tick) made it worse: the resend storm got both channels closed by the service (run `S4b`, `ok=False`).
4. **Out-of-order acknowledgement once** in the client core (the first version re-acknowledged every buffered message on each arrival: 37,500 acknowledgements for 20,154 messages), a cap of 10,000 buffered out-of-order messages like the plugin's.
5. **TCP_NODELAY on the websocket** (found at step 6: idle echo 75 ms without it, 13.5 ms with). Only the two last echo runs used it; every other number here was taken without it. The bulk transfers inside those two runs (73 and 62 MB/s at 1 MiB, 63 and 48 at 256 KiB) are within the spread of the earlier 16 KB runs, so it does not look like it matters for bulk, but I did not repeat the table with it.
6. Test aids only: pacing (`OWN_RATE_BPS`), delayed acknowledgements (`OWN_ACK_MS`, `ZT_ACK_MS`), per-second counters.
The agent still has no per-connection backpressure on its writes to the target (an unbounded channel), no key rotation, no reconnect of the data channel; the client has no keep-alive.

## CPU

Our client or agent, 1-second window right after the start (cores, 100 % = one core): our client 10 to 58 %, our agent 14 to 49 % at 40 to 100 MB/s (16 KB messages and 1 KB messages alike). AWS's plugin receiving our 16,384-byte messages at 67 MB/s: **68 to 90 %** of a core; our agent sending: 22 to 26 %. In the stalled 500 MB download, 6 s in: plugin 63 %, agent 21.6 %. In the paced 3 MB/s run: plugin 5.8 %, agent 2.4 %. In the 0.8 MB/s uploads: plugin 7 to 10 %, our agent 4 to 5 %. AWS's agent (rate box) at 0.7 MB/s: 7 to 10 % of a core. So AWS's code is not CPU-bound at 0.7 MB/s; at 67 MB/s the plugin is close to a core.

## What it does to everything else: a small echo sharing the session with a bulk transfer

Our client and agent, 16,384-byte messages, 800 MB bulk on a second connection, 64-byte echo every 50 ms (round trip, ms):

| Case | n | median | p95 | p99 | max |
|---|---|---|---|---|---|
| idle (1 MiB window, TCP_NODELAY) | 134 | 13.5 | 15.6 | 16.9 | 21.9 |
| during bulk download, 1 MiB window (73 MB/s) | 67 | **149.5** | 178.9 | 187.9 | 189.0 |
| during bulk upload, 1 MiB window (62 MB/s) | 76 | **124.2** | 188.6 | 284.6 | 574.9 |
| during bulk download, 256 KiB window (63 MB/s) | 79 | 134.8 | 158.6 | 167.4 | 259.1 |
| during bulk upload, 256 KiB window (48 MB/s) | 83 | 163.0 | 225.7 | 309.5 | 489.1 |
| idle, without TCP_NODELAY (first run) | 68 | 75.0 | 89.7 | 90.0 | 90.1 |

So head-of-line blocking is about 10 times the idle round trip, as in ticket #9 (15 ms to 280 ms with AWS's clients), at 100 times the rate. A smaller window did not reduce it (4x smaller window, no change), so the queue is not our window; **inferred, not isolated**: the local socket buffers and channels, and the service's queue. A second session for the interactive traffic is the remedy ticket #9 found; I did not re-test it.

## Uplink baseline measured today (`results/uplink.txt`, 06:04 UTC)

Cloudflare speed test (not AWS): download 25 MB: 81.7 and 83.7 MB/s; upload 50 MB: 33.7 and 38.3 MB/s (a 100 MB download request was refused by the test). TCP connect to `ssmmessages.us-east-1.amazonaws.com:443` 7 ms. Client and agent share this machine, so each byte crosses the uplink in both directions; our single-session upload rate at times (100 MB/s) was above the single-connection upload figure, so that figure is a lower bound, not the capacity.

## What could not be measured, or is weak

- **Step 2 at 500 MB (AWS client upload)** was not run: 0.8 MB/s would take 10 minutes; 50 MB (x3) and 200 MB give 0.806 to 0.810 MB/s, constant. Per-second sink rates are in `results/rate_over_time.txt`.
- Step 4 has one run per size except 16,384 (3 runs, plus the earlier one). The 1 KB cell with our code is unreliable, so its numbers are single runs: take them as "a range of 5 to 75 MB/s with pauses".
- The exact message-size limit (65,000 passes, 65,536 refused), and whether it is the message or the frame.
- **Why the plugin does not acknowledge, and why a session stalls** (plugin or service): the plugin's log is not available to me (its seelog config is root-owned), the one stall I traced in our agent's log was the service closing the channel with 1003; others were not traced.
- Whether more than about 100 MB/s per session is possible: this machine's own network and CPU were the end of the range, and it was busy with other work, so single-run rates have a spread of about 2x.
- Windows (other than 256 KiB and 1 MiB for the echo, and 64 KiB to 4 MiB for early AWS-client downloads), RTT dependence (RTT here is about 14 ms), smaller or no resend, a window of 1 MiB per message size, another region, and AWS's agent sending larger messages (it cannot).
- A second echo session on the best setting, and echo against AWS's agent.
- Mixed-size runs with one session each; the `payload` column of `runs.jsonl` for AWS-client rows shows 1,024 while the note gives the agent's payload.

## What bandwidth figure the spec should state

**"One session carries at least 40 MB/s in each direction (measured 41 to 100 MB/s, 64 to 76 down) between our own client and our own agent, using 16,384-byte messages (any size from 2 KB to 64 KiB less the 120-byte header worked; 65,536 is refused), a 1 MiB window and resend, with about 14 ms to the service; several sessions on one machine together reached about 100 MB/s."** That is what we can promise only if **both ends are ours**. State separately: with AWS's client or AWS's agent as the sender the figure is **0.7 to 0.8 MB/s per session in that direction**, and that is the number for any user who brings the stock plugin. State the conditions the figure depends on: message size of 2 KB or more (at 1,024 bytes the service shed load and one session in four stalled or failed), our resend and window, and no more than the message size the service refuses (keep 16 KiB, a quarter of the limit). Do **not** state 19 MB/s; it was a burst. Marked inferred: that 16 KiB is better than 4 KiB (the runs overlap), that the limit is 64 KiB for a whole message, and that AWS's 1 ms sleep is the cause of its cap.

## Accounting

- **Sessions: 95** (limit 100): 91 to our agent's node and 4 to the rate box, as the service lists them (`describe-sessions`, History) and as `results/sessions.jsonl` has them. Window **2026-12-02 05:12:56Z (first StartSession) to 06:07:31Z (last), last one ended about 06:08:30Z**. Only 33 of the 95 are the runs reported in the tables (`S1` 5, `S2` 2, `S3` 3, `S4` 7, `S4b` to `S4e` 5, `S5` 7, `S6` 3 and `S1-paced3` 1); the other 62 went into finding out why downloads stalled: 25 for a stall hunt with `nc` (`trial.py`; 8 were lost to a wrong `nc` option, of the 12 valid downloads 10 took 0.9 to 1.6 s and 2 took 16 and 20 s, so the stalls do not need the Python receiver), 18 for three builds of the agent (`s1-*`) and the rest debugging runs.
- **Data: about 15.6 GB, which is over the 15 GB limit by about 0.6 GB.** Payload bytes counted once per direction as the receiving end saw them: 10.2 GB in `runs.jsonl` (including failed runs' partial bytes), 4.8 GB in the six 800 MB echo-phase bulk transfers (my mistake: 300 MB each would have been enough), 0.6 GB in the `nc` trials. The wire carries each byte once up and once down, and framing adds about 12 % at 1 KB. I did not stop in time; I noticed it when summing at the end.
- Cost at the quoted $0.05 per session: about $4.75.
- Teardown (`results/teardown.txt`, 06:08:59 to 06:09:09 UTC): our agent and the app stopped by PID; container `zae-tunnel-rate-box`, volume `zae-tunnel-rate-ssm` and image removed; the two nodes (`zae-tunnel-rate-agent`, `zae-tunnel-rate-box`) deregistered and both activations deleted. Listing afterwards: 0 nodes tagged `zae-tunnel=rate`, 0 activations named `zae-tunnel-rate*`, 0 containers, volumes or images, 0 leftover processes. `zae-tunnel-sandbox-box` untouched and still running; one active session to it belongs to someone else.
