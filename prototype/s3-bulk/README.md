# prototype/s3-bulk: THROWAWAY measurements for issue #28

**This is throwaway code.** It answers one question — what does a bulk transfer over S3 deliver, and what does it need? — and is never merged. Answer and numbers: [RESULTS.md](RESULTS.md). Raw data: `results/`.

Both ends run on one machine, as ordinary processes of the current user (no container, no sudo):

| Piece | What |
|---|---|
| `src/bin/box.rs` | the **box**: registered as a managed node (registration code copied from `prototype/rate/agent`: `ssm.rs`, `sign.rs`); **every S3 call and every presigned URL uses the node's role credentials**. `serve <port>` answers scenarios on the control socket; `probe`, `probe-old`, `baseline`, `cryptbench`, `list`, `sweep` are the other tests. |
| `src/bin/client.rs` | the **client**: holds no AWS credentials (it refuses to start if any `AWS_*` variable is set) and uses only presigned URLs it is handed over the control socket. Prints one JSON line per run (its half and the box's half). |
| `src/crypt.rs` | chunked authenticated encryption in the **payload format of age v1** (64 KiB STREAM segments of ChaCha20-Poly1305), RustCrypto `chacha20poly1305` + `hkdf`. |
| `src/s3.rs` | SigV4 query-string presigning for S3 (hand-written, no AWS SDK) and the multipart calls. |
| `src/xfer.rs` | the two transfer shapes: whole object (multipart, parallel parts, ranged parallel download) and a stream as a pipeline of objects. |
| `setup.sh`, `register.sh`, `teardown.sh` | the bucket, the node role and its inline policy, a one-use activation (`--registration-limit 1`, tag `zae-tunnel=bulk`) and its teardown. Names go to the git-ignored `state/`. |
| `matrix.py`, `summary.py`, `ledger.py`, `cost.py`, `ctlping.py` | driver, tables, the bytes-moved ledger, the cost arithmetic, the loopback control-socket latency. |

The control socket is `127.0.0.1:19600` (`19601` for the second box in the kill test): one JSON object per line, only the handoff messages (keys, URLs, chunk notices).

## Run it again

```sh
export CARGO_BUILD_JOBS=4; nice -n 10 cargo build --release
export AWS_PROFILE=zeroae-code/ZAEPowerUserAccess      # setup and teardown only
./setup.sh && ./register.sh
unset AWS_PROFILE AWS_REGION AWS_PAGER                  # the client refuses to run with any AWS_* variable
(nohup ./target/release/box serve 19600 > state/box.log 2>&1 & echo $! > state/box.pid)
```

One command behind each number (`results/runs.jsonl` gets one line per run; `python3 summary.py` prints the tables):

| Number | Command |
|---|---|
| node credentials, prefix, refusals, expiry | `./target/release/box probe` (`results/probe.jsonl`); later `./target/release/box probe-old` |
| whole object, each way, 10 MB / 3 x 100 MB / 1 GB | `python3 matrix.py whole` |
| part size and parallelism | `python3 matrix.py whole-var` |
| pipeline matrix (192 MB, chunk 4/8/16 MiB x 1/4/8 in flight, each way) | `python3 matrix.py matrix` |
| pipeline 1 GB | `python3 matrix.py one 19600 pipe_down pipe-1GB size_mb=1000 chunk_mb=4 inflight=8` (and `pipe_up`, and `chunk_mb=8 inflight=4`) |
| delay a byte sees (paced at 8 MB/s) | `python3 matrix.py paced`; small chunks: `python3 matrix.py one 19600 pipe_down pipe-paced-small size_mb=16 chunk_mb=0.25 inflight=4 pace_mbps=8` |
| raw S3 speed, no encryption | `./target/release/box baseline <MB> <parallel>` (`results/baseline.jsonl`) |
| encryption throughput | `./target/release/box cryptbench` (`results/cryptbench.jsonl`) |
| control socket one-way delay | `python3 ctlping.py` |
| interrupted transfers | see `results/housekeeping.txt`; kill with `timeout -s KILL <s> ./target/release/client ...` or `kill -9 <box pid>`; list with the setup profile (`aws s3api list-objects-v2`, `list-multipart-uploads`, `list-parts`) and `box list` / `box sweep` with the node's credentials |
| cost per GB | `python3 cost.py <dir with the three price lists>` (`results/cost.json`) |
| bytes moved | `python3 ledger.py` |
| teardown | `./teardown.sh` |

The scenarios (`client <port> <scenario> key=value...`): `whole_down`, `whole_up`, `pipe_down`, `pipe_up`; keys `size_mb part_segs par chunk_mb inflight pace_mbps` (a part is `part_segs` x 64 KiB of plaintext; 128 = 8 MiB).

Needs Rust, python3, `jq`, and a signed-in `zeroae-code/ZAEPowerUserAccess` for setup and teardown. Prices were read from the three price lists in a scratch directory outside the checkout. Nothing secret is written to a file that is committed: the long-lived presigned URL kept for the expiry test lives in `state/` (git-ignored).
