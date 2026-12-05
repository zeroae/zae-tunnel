# Where a 1 GB transfer spends its time (issue #119)

Measured 2026-12-05 from 03:00 to 04:01 UTC, on the owner's machine (Linux, arm64, 20 cores), which held both ends of every session. All runs used release builds. The live runs went against the test deployment `zae-tunnel-test` in us-east-1, with `node scripts/examples/run.mjs --full --only rate target/release`: 1 GB to the test app's sink and 1 GB from its source, at the same time over one session, with a small echo timed every 100 ms. Every live transfer's checksum matched, and every run started exactly one session.

## Answer

The time went into waiting for the other end to make room. A stream of the tunnel layer may have only its window on the way, and that window was yamux's 256 KiB, so one stream carried 256 KiB per round trip. The client-to-agent round trip through AWS's session service is about 18 to 22 ms from this machine, so that came to about 13 MB/s at best. The measured rates were 9.3 MB/s sent and 11.6 MB/s received. Neither the CPU, nor Noise, nor yamux, nor the session layer's own window was the limit.

With a stream window of 2 MiB the same run carried 47 to 53 MB/s sent and 45 to 50 MB/s received, with the echo's median at 20 to 22 ms, and `--enforce-speed` passed, twice. The limit is then the session layer's window of 1 MiB, or this machine's link to AWS, which carries about 100 MB/s in total with both ends on it. A larger session window gained nothing and doubled the echo's delay, so it stays at 1 MiB.

## The measurements

### 1. Two cores over a link that takes time (offline)

`crates/zae-tunnel-core/tests/round_trip.rs` joins a client's core and an agent's core over a link that delivers each message half a round trip after it was sent, with no limit on bytes, on a clock the test owns. What limits the rate there is only what the cores let be on the way. The table gives the rate of one stream, 32 MiB each way, in MB/s, from a run with temporary overrides of the two windows. Both directions gave the same rate.

| Session window | Stream window | 10 ms | 20 ms | 30 ms |
| -------------- | ------------- | ----- | ----- | ----- |
| 1 MiB          | 256 KiB (was) | 26.3  | 13.2  | 8.8   |
| 1 MiB          | 1 MiB         | 79.0  | 39.5  | 26.3  |
| 1 MiB          | 2 MiB (now)   | 84.9  | 42.5  | 28.3  |
| 1 MiB          | 4 MiB         | 84.9  | 42.5  | 28.3  |
| 4 MiB          | 256 KiB       | 26.3  | 13.2  | 8.8   |
| 4 MiB          | 4 MiB         | 231.4 | 115.7 | 77.1  |

With the old window, the rate is exactly 256 KiB per round trip (262,144 bytes / 20 ms = 13.1 MB/s), and a larger session window changes nothing. From 2 MiB up, the stream's window no longer limits, and the session layer's 1 MiB does. A stream window of 1 MiB loses a little because yamux makes room again only once half of the window has been read.

### 2. Both drivers on loopback (CPU)

The joined tests' broker and agent (`crates/zae-tunnel/tests/joined`), with the Rust example's `transfer` sending 200 MB each way, one direction after the other, through real drivers, Noise and yamux, on one machine with no network in between:

| Stream window               | Sent     | Received |
| --------------------------- | -------- | -------- |
| 256 KiB                     | 20, 23   | 200, 203 |
| 4 MiB                       | 179      | 254      |
| 256 KiB, with `TCP_NODELAY` | 173, 197 | 215, 222 |

MB/s, one transfer per value. The slow sending at 256 KiB was the test harness, not the client: the stand-in's own end of the client's connection had Nagle's algorithm on, so the agent's small acknowledgements waited. With `TCP_NODELAY` set there (the last row, a temporary change), sending ran at 173 and 197 MB/s. The client and the agent set `TCP_NODELAY` on their connections to AWS: it is the default of reqwest 0.13.5, the version in `Cargo.lock`, and `crates/zae-tunnel-native/src/https.rs` keeps it. So encryption, multiplexing and the session layer together take 170 to 250 MB/s each way, about four times the target. CPU is not where the time goes.

### 3. The live runs (the deployment, from this machine)

| Run (UTC)                | Session window | Stream window | Sent (MB/s) | Received (MB/s) | Echo median (ms) | Echoes |
| ------------------------ | -------------- | ------------- | ----------- | --------------- | ---------------- | ------ |
| 03:44, as it was         | 1 MiB          | 256 KiB       | 9.3         | 11.6            | 18               | 852    |
| next                     | 1 MiB          | 4 MiB         | 51.9        | 49.3            | 20               | 161    |
| next                     | 2 MiB          | 4 MiB         | 50.1        | 47.8            | 39               | 145    |
| next, `--enforce-speed`  | 1 MiB          | 2 MiB, set    | 52.8        | 49.8            | 20               | 161    |
| 04:00, `--enforce-speed` | 1 MiB          | 2 MiB (now)   | 47.3        | 45.5            | 22               | 173    |

The first four rows used temporary overrides of the two windows, read from the environment by a build made for the purpose. The last row is a build of the change itself, with no override. The first row reproduces the figures of #88 (7.6 to 8.8 sent, 10.3 to 12.0 received, 18 to 22 ms). The echo's median is close to the round trip itself. A TCP connection to `ssmmessages.us-east-1.amazonaws.com` took 7 to 9 ms (`curl`'s `time_connect`, five tries; one took 18). A byte from the client to the agent crosses that link twice, up to AWS and back down, so 18 to 22 ms is the round trip of the session, as expected.

Once the stream's window was out of the way, sending and receiving each ran at about 50 MB/s at the same time: about 100 MB/s in total, the figure at which the rate prototype (#24, `prototype/rate`'s `RESULTS.md`) also saw several sessions together stop growing. A session window of 2 MiB did not raise it, and the echo's median went from 20 to 39 ms: the extra mebibyte waited in a queue on the way and did not travel faster. So the session window stays at 1 MiB. At a round trip of 20 ms, 1 MiB a round trip is about 52 MB/s, close to what the link gives.

## What was changed

The tunnel layer gives each stream a window of 2 MiB instead of yamux's starting 256 KiB (`crates/zae-tunnel-core/src/tunnel/streams.rs`). Both ends are ours, and each says its window to the other in yamux's published way, with a window update on a stream's first frame, so nothing else changes on the wire. What a stream that is not read can hold grows with its window: up to 2 MiB of the stream and 64 KiB waiting to go out, instead of 256 and 64 KiB.

Changed since (2026-12-05, #129): a stream's window starts at yamux's 256 KiB and doubles each time half of it was read, up to 2 MiB, out of a budget of 72 MiB that an end keeps for all of a session's streams, as libp2p's yamux keeps one for a connection. The first windows of the 256 streams a session may have take 64 MiB of it, and the 8 MiB left lets about four streams have the whole 2 MiB at once. So a stream that is never read holds 256 KiB, and an end holds at most 72 MiB unread however many streams there are, where with 2 MiB from the first frame it could hold about 512 MiB. `round_trip.rs` still measures 40 MB/s each way at 20 ms.

## What was not measured

- A round trip much longer than 20 ms: a client on another continent from its region, or a slow link. At 30 ms the session window allows about 28 MB/s (table 1), below the target. The target holds for this machine, not for every machine.
- The two ends on separate machines, so that a byte crosses each machine's link once.
- A rate per session above about 50 MB/s each way, which this machine's link did not allow.
- Windows or macOS, or the npm and Python clients, which run the same core.
