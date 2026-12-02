# Second patch: the AWS plugin never re-acknowledges a duplicate, and acks get lost under load (see RESULTS.md), so the window is
# measured from the highest acknowledged sequence number, and a message is forgotten after 3 unanswered resends.
p='src/mgs.rs'; s=open(p).read()
def rep(a,b):
    global s
    assert s.count(a)==1,(a,s.count(a)); s=s.replace(a,b)
rep("unacked: BTreeMap<i64, (Vec<u8>, Instant)>, unacked_bytes: usize,","unacked: BTreeMap<i64, (Vec<u8>, Instant, u32)>, unacked_bytes: usize, max_acked: i64, forgotten: u64,")
rep("self.unacked.insert(self.seq, (f.clone(), Instant::now()));","self.unacked.insert(self.seq, (f.clone(), Instant::now(), 0));")
rep("unacked_bytes: 0, paused: false,","unacked_bytes: 0, max_acked: -1, forgotten: 0, paused: false,")
rep("""let now = Instant::now(); let mut n = 0; for (_, (f, t)) in out.unacked.iter_mut() { if now.duration_since(*t) > Duration::from_secs(1) { out.ws_tx.push(f.clone()); *t = now; n += 1; if n >= 64 { break } } } if n > 0 { println!(\"[{sid}] resent {n}\"); } }""",
"""let now = Instant::now(); let mut n = 0; let mut drop_: Vec<i64> = vec![]; for (k, (f, t, c)) in out.unacked.iter_mut() { if now.duration_since(*t) > Duration::from_secs(1) { if *c >= 3 { drop_.push(*k); continue } out.ws_tx.push(f.clone()); *t = now; *c += 1; n += 1; if n >= 64 { break } } } for k in drop_ { if let Some((f, _, _)) = out.unacked.remove(&k) { out.unacked_bytes -= f.len() - 120; out.forgotten += 1; } } if want_stats && n > 0 { println!(\"[{sid}] resent {n}\"); } }""")
rep("Some(ev) = ev_rx.recv(), if out.unacked_bytes < window =>","Some(ev) = ev_rx.recv(), if (((out.seq - 1 - out.max_acked).max(0) as usize) * out.payload) < window =>")
rep("stats.acks += 1; if let Some((f, _)) = out.unacked.remove(&n) {","stats.acks += 1; if n > out.max_acked { out.max_acked = n } if let Some((f, _, _)) = out.unacked.remove(&n) {")
rep("let now = Instant::now(); for (f, t) in out.unacked.values_mut() { out.ws_tx.push(f.clone()); *t = now; } }","let now = Instant::now(); for (f, t, _) in out.unacked.values_mut() { out.ws_tx.push(f.clone()); *t = now; } }")
rep("unacked={} min_unacked={:?} unacked_bytes={} paused={}\", ","unacked={} min_unacked={:?} unacked_bytes={} max_acked={} forgotten={} paused={}\", ")
rep("out.unacked_bytes, out.paused);","out.unacked_bytes, out.max_acked, out.forgotten, out.paused);")
open(p,'w').write(s)
