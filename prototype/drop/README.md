# prototype/drop: what an app's connection sees when the link drops (ticket #23)

**Throwaway.** Measurement scripts, never merged, not product code. Results: `RESULTS.md`; raw logs (redacted): `results/`.
Built on `prototype/load` (same box app `box_app.py`, in the sandbox box on `127.0.0.1:9000`; see `sandbox/README.md`).

## Setup (once)

```sh
export AWS_PROFILE=zeroae-code/ZAEPowerUserAccess            # signed in; never run `aws sso login` from these scripts
cd prototype/drop
cp ../load/box_app.py /tmp/ && docker cp ../load/box_app.py zae-tunnel-sandbox-box:/tmp/
docker exec -d zae-tunnel-sandbox-box python3 /tmp/box_app.py 9000      # if it is not already running
docker cp inotify_probe.py zae-tunnel-sandbox-box:/tmp/
docker network create --subnet 10.211.77.0/24 zae-tunnel-drop-net
docker build -t zae-tunnel-drop-client image/                           # AWS CLI v2 + plugins 1.2.779.0 and 1.2.896.0 + python
docker run -d --name zae-tunnel-drop-client --network zae-tunnel-drop-net --ip 10.211.77.10 --cap-add NET_ADMIN zae-tunnel-drop-client
docker exec zae-tunnel-drop-client mkdir -p /var/log/plugin /w/out
docker cp resume_try.py zae-tunnel-drop-client:/w/       # (clientside.py is copied by every run)
```

`image/plugin-1.2.779.0` is the host's plugin binary (copied in before the build, not committed).
The client role's temporary credentials are assumed on the host and passed to the container as environment variables; nothing is written to disk.

## Pieces

| File | What it is |
|---|---|
| `clientside.py` | Runs inside the client container: starts `aws ssm start-session` (AWS's own client, plugin version chosen by `PATH`), then the app side of the tunnel on the container's `127.0.0.1`, driven by commands on stdin (echo, probe, bulk up/down, status, killclient). |
| `hlib.py` | Host side: runs `clientside.py` with `docker exec`, cuts the container's network, reads the box's agent log, redacts, counts sessions in `results/sessions.jsonl`, and waits for the box to have a free inotify instance before opening a session (see RESULTS.md). |
| `drop.py` | Cases 1, 2, 4, 5: cut the network for D s under an idle echo / download / upload / echo-with-writes. `--mode net` (interface removed), `drop` (iptables DROP), `reset` (outgoing TCP rejected with RST), `newip` (back with another address). |
| `killresume.py`, `resume_try.py` | Case 3: kill the client, `ResumeSession` by hand (3 calls), drive the plugin with the response like the CLI does. |
| `freeze.py` | Case 6: `docker pause` the box for P s during an upload (always unpauses). |
| `idle_timeout.py` | Case 7: four idle sessions, with and without a little traffic at minute 10. |
| `open_gaps.py` | Case 8: sessions at gaps of 1, 5, 15, 60 s, with no pre-check of the box. |
| `inotify_probe.py` | Runs in the box: can this uid still create an inotify instance? |

## Rerun

```sh
python3 drop.py --mode net   --kind idle --cut 10 --plugin 1.2.896.0      # kinds: idle down up write
python3 drop.py --mode reset --kind down --cut 2  --plugin 1.2.779.0
python3 killresume.py 1.2.896.0
python3 freeze.py --kind up --pause 5
python3 idle_timeout.py 2100              # about 37 minutes, 4 sessions
python3 open_gaps.py 6                    # about 9 minutes, 24 sessions
```

Each run appends to `results/*.jsonl` and writes `results/<case>.{json,aws.log,plugin.log,box.log,events.jsonl}`.
Each session costs about $0.05; `results/sessions.jsonl` is the ledger. Sessions are ended by their own id at the end of each case.

## Cleanup

```sh
docker rm -f zae-tunnel-drop-client; docker rmi zae-tunnel-drop-client; docker network rm zae-tunnel-drop-net
docker exec zae-tunnel-sandbox-box rm -f /tmp/inotify_probe.py     # and stop nothing else on the box
```
