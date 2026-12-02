# Third patch: optional pacing (OWN_RATE_BPS bytes/s, OWN_BURST_BYTES) so that the highest sustainable rate can be found.
p='src/mgs.rs'; s=open(p).read()
def rep(a,b):
    global s
    assert s.count(a)==1,(a,s.count(a)); s=s.replace(a,b)
rep("    let want_stats = std::env::var(\"OWN_STATS\").is_ok();","    let want_stats = std::env::var(\"OWN_STATS\").is_ok();\n    let rate = envn(\"OWN_RATE_BPS\", 0) as f64; let burst = envn(\"OWN_BURST_BYTES\", 65536) as f64;\n    let mut tokens = burst; let mut tokt = tokio::time::interval(Duration::from_millis(10));")
rep("_ = ackt.tick(), if ack_ms > 0 =>","_ = tokt.tick(), if rate > 0.0 => { tokens = (tokens + rate / 100.0).min(burst); }\n            _ = ackt.tick(), if ack_ms > 0 =>")
rep("Some(ev) = ev_rx.recv(), if (((out.seq - 1 - out.max_acked).max(0) as usize) * out.payload) < window =>","Some(ev) = ev_rx.recv(), if (((out.seq - 1 - out.max_acked).max(0) as usize) * out.payload) < window && (rate == 0.0 || tokens > 0.0) =>")
rep("                Ev::ToClient(id, d) => { for ch","                Ev::ToClient(id, d) => { tokens -= d.len() as f64; for ch")
open(p,'w').write(s)
