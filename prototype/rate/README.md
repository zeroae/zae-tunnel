# prototype/rate: THROWAWAY measurements for issue #24

Does a larger message, with a client and an agent of our own, raise the per-session rate over SSM Session Manager port forwarding?
Answer and numbers: [RESULTS.md](RESULTS.md). Raw data: `results/*.jsonl` (one line per run, per session, per echo phase). Never merged, not product code.

Needs: Rust, Docker, the AWS CLI with `session-manager-plugin`, python3, a signed-in `zeroae-code/ZAEPowerUserAccess`, a node role `PowerUserPB-zae-tunnel-sandbox-node`.
Build with `export CARGO_BUILD_JOBS=4; nice -n 10 cargo build --release` in `agent/` and `client/`.
Each session to a node outside EC2 is billed (about $0.05). Tags are `zae-tunnel=rate`.

| Piece | What |
|---|---|
| `agent/` | our agent: `prototype/own-agent` plus payload size, coalescing, window, resend, pacing, delayed acks, split websocket, TCP_NODELAY (`agent/patch_agent*.py` are the edit scripts, in order). Env: `OWN_PAYLOAD` `OWN_WINDOW_BYTES` `OWN_RTO_MS` `OWN_RESEND_BATCH` `OWN_ACK_MS` `OWN_RATE_BPS` `OWN_BURST_BYTES` `OWN_STATS` |
| `core/`, `client/` | our client: copy of the sans-I/O core from `prototype/wasm-core` (resend, window, ack-once for out-of-order, payload size) plus a tokio host `zt-rate-client <stream.json> <port>` that listens on `127.0.0.1:<port>`. Env: `ZT_PAYLOAD` `ZT_WINDOW_BYTES` `ZT_ACK_MS` `ZT_STATS` |
| `rate_app.py` | bulk test app (`SRC n` / `SNK n` / `ECHO`), SHA-256 reply, upload progress log |
| `rate.py`, `lat.py`, `rlib.py`, `trial.py`, `summary.py` | driver, echo-latency driver, helpers, stall hunt with `nc` (no Python receiver), tables |
| `bin/fake/session-manager-plugin` | stand-in plugin: lets the AWS CLI do `StartSession` and hands its response to our client |
| `box/`, `box/up.sh` | rate box: AWS's agent 3.3.5828.0 in a container, `rate_app.py` on the box's `127.0.0.1:9000` |
| `agent_register.sh`, `agent_start.sh`, `app_start.sh` | register our agent (one-use activation), run it (forwards only to `127.0.0.1:19400`), run the app on 19400 |

Run, in this order (state goes to the git-ignored `agent/state/`):

```sh
export AWS_PROFILE=zeroae-code/ZAEPowerUserAccess
box/up.sh                                   # the rate box (AWS agent): image, volume, activation, container
./agent_register.sh; ./app_start.sh         # our agent's node, the app on 19400
OWN_STATS=1 OWN_WINDOW_BYTES=1048576 OWN_PAYLOAD=16384 ./agent_start.sh
# one command per number (each opens real sessions):
python3 rate.py --client aws --server own --plan down:50                   # step 1: AWS client <- our agent
python3 rate.py --client aws --server own --plan up:50 --runs 3            # step 2: AWS client -> our agent
python3 rate.py --client aws --server aws --plan down:50,up:50             # step 3: AWS client <-> AWS agent (rate box)
python3 rate.py --client own --server aws --plan down:50,up:50             # step 3: our client <-> AWS agent
python3 rate.py --client own --server own --payload 16384 --plan down:200,up:200 --runs 3   # step 3/4/5: ours (restart the agent with OWN_PAYLOAD=<same>)
python3 rate.py --client own --server own --payload 16384 --sessions 4 --plan down:200,up:200  # step 5: several sessions
python3 rate.py ... --ack-ms 20            # step 5 (restart the agent with OWN_ACK_MS=20)
python3 lat.py --client own --server own --payload 16384 --bulk-mb 800     # step 6
python3 summary.py S1 S4c                  # tables and per-second rates
```
Teardown (what was run: `results/teardown.txt`): stop the agent and app by PID (`agent/state/*.pid`); `docker rm -f zae-tunnel-rate-box`,
`docker volume rm zae-tunnel-rate-ssm`, `docker rmi zae-tunnel-rate-box`; `aws ssm deregister-managed-instance` for every node tagged `zae-tunnel=rate`;
`aws ssm delete-activation` for both activations.
