# prototype/load: SSM port-forwarding load measurements (ticket #9)

**Throwaway.** A measurement harness, never merged, not product code. Results: `RESULTS.md`; raw data: `results/*.jsonl`.

Setup (once; the sandbox from `prototype/sandbox` must be up, the SSO session valid):

```sh
export AWS_PROFILE=zeroae-code/ZAEPowerUserAccess
docker cp box_app.py zae-tunnel-sandbox-box:/tmp/ && docker cp box_cpu.py zae-tunnel-sandbox-box:/tmp/
docker exec -d zae-tunnel-sandbox-box python3 /tmp/box_app.py 9000   # source/sink/echo on the box's 127.0.0.1:9000
```

Each command opens real sessions (about $0.05 each) and logs them to `results/sessions.jsonl`, and the bytes moved to `results/bytes.jsonl`.

| Measurement | Command |
|---|---|
| Bandwidth, N transfers over S sessions | `python3 bw.py --dir down\|up --conns N --sessions S --mb <MB per transfer> --label x` |
| Latency, idle / same session / second session | `python3 lat.py --mode idle\|same-down\|same-up\|other-down\|other-up` |
| Session-open time | `python3 open.py 7` |
| Pause fault (idle echo, or during a bulk transfer) | `python3 fault.py --kind idle\|down\|up --pause 5\|30\|90` (always unpauses the box) |
| Idle timeout (about 28 min) | `python3 idle.py` |
| Tables from the raw files | `python3 summary.py` |

`fault.py` uses `docker pause`, which freezes the box's processes; see the caveat in RESULTS.md.
