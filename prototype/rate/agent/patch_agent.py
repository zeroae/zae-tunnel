# One-off script that turned own-agent's mgs.rs into the rate agent's (kept for the record).
p='src/mgs.rs'; s=open(p).read()
def rep(a,b,cnt=1):
    global s
    assert s.count(a)==cnt,(a,s.count(a)); s=s.replace(a,b)
rep("use std::{collections::{BTreeMap, HashMap}, sync::{Arc, Mutex}, time::Duration};",
    "use std::{collections::{BTreeMap, HashMap}, sync::{Arc, Mutex}, time::{Duration, Instant}};\nuse futures_util::FutureExt;")
rep("enum Ev { ToClient(u32, Vec<u8>), Fin(u32), Basic(Vec<u8>), BasicEof }", "enum Ev { ToClient(u32, Vec<u8>), Fin(u32), Basic(Vec<u8>), BasicEof }\nfn envn(k: &str, d: usize) -> usize { std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d) }")
a=s.index("struct Out {"); b=s.index("async fn data_channel")
s=s[:a]+'''// RATE PROTOTYPE additions over own-agent: payload size (OWN_PAYLOAD, default 1024), coalescing of output into full messages,
// a bound on unacknowledged bytes (OWN_WINDOW_BYTES, default 4 MiB; stops reading the local socket), a resend of every message
// unacknowledged for more than 1 s (every 100 ms tick, at most 64), optional delayed/batched acknowledgements (OWN_ACK_MS).
struct Out { ws_tx: Vec<Vec<u8>>, seq: i64, unacked: BTreeMap<i64, (Vec<u8>, Instant)>, unacked_bytes: usize, paused: bool, payload: usize, acc: Vec<u8>, ack_q: Vec<Vec<u8>>, ack_delay: bool }
impl Out {
    fn emit(&mut self, ptype: u32, ch: &[u8]) {
        let flags = if self.seq == 0 { 1 } else { 0 };
        let f = serialize("output_stream_data", self.seq, flags, new_id(), ptype, ch);
        self.unacked_bytes += ch.len();
        self.unacked.insert(self.seq, (f.clone(), Instant::now()));
        if !self.paused { self.ws_tx.push(f); }
        self.seq += 1;
    }
    fn stream(&mut self, ptype: u32, payload: &[u8]) {
        if ptype != 1 { self.flush_partial(); for ch in payload.chunks(self.payload) { self.emit(ptype, ch); } return; }
        self.acc.extend_from_slice(payload);
        let p = self.payload;
        while self.acc.len() >= p { let rest = self.acc.split_off(p); let ch = std::mem::replace(&mut self.acc, rest); self.emit(1, &ch); }
    }
    fn flush_partial(&mut self) { if !self.acc.is_empty() { let ch = std::mem::take(&mut self.acc); self.emit(1, &ch); } }
    fn ack(&mut self, m: &Msg) {
        let body = json!({"AcknowledgedMessageType":m.mtype,"AcknowledgedMessageId":uuid_str(&m.id),"AcknowledgedMessageSequenceNumber":m.seq,"IsSequentialMessage":true});
        let f = serialize("acknowledge", 0, 3, new_id(), 0, body.to_string().as_bytes());
        if self.ack_delay { self.ack_q.push(f) } else { self.ws_tx.push(f) }
    }
}

'''+s[b:]
rep("let mut out = Out { ws_tx: vec![], seq: 0, unacked: BTreeMap::new(), paused: false };\n    let mut resend = tokio::time::interval(Duration::from_secs(1));",
 "let ack_ms = envn(\"OWN_ACK_MS\", 0);\n    let window = envn(\"OWN_WINDOW_BYTES\", 4 << 20);\n    let mut out = Out { ws_tx: vec![], seq: 0, unacked: BTreeMap::new(), unacked_bytes: 0, paused: false, payload: envn(\"OWN_PAYLOAD\", 1024), acc: vec![], ack_q: vec![], ack_delay: ack_ms > 0 };\n    println!(\"[{sid}] payload {} window {window} ack_ms {ack_ms}\", out.payload);\n    let mut resend = tokio::time::interval(Duration::from_millis(100));\n    let mut ackt = tokio::time::interval(Duration::from_millis(ack_ms.max(1) as u64));")
rep("let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<Ev>();","let (ev_tx, mut ev_rx) = mpsc::channel::<Ev>(64);")
rep("for f in out.ws_tx.drain(..) { ws.send(Message::Binary(f)).await.map_err(|e| e.to_string())?; }",
    "out.flush_partial();\n        if !out.ws_tx.is_empty() { for f in out.ws_tx.drain(..) { ws.feed(Message::Binary(f)).await.map_err(|e| e.to_string())?; } ws.flush().await.map_err(|e| e.to_string())?; }")
rep("_ = resend.tick() => { if !out.paused { if let Some(f) = out.unacked.values().next() { out.ws_tx.push(f.clone()); } } }",
    "_ = ackt.tick(), if ack_ms > 0 => { let q = std::mem::take(&mut out.ack_q); out.ws_tx.extend(q); }\n            _ = resend.tick() => { if !out.paused { let now = Instant::now(); let mut n = 0; for (_, (f, t)) in out.unacked.iter_mut() { if now.duration_since(*t) > Duration::from_secs(1) { out.ws_tx.push(f.clone()); *t = now; n += 1; if n >= 64 { break } } } if n > 0 { println!(\"[{sid}] resent {n}\"); } } }")
rep("Some(ev) = ev_rx.recv() => match ev {\n                Ev::ToClient(id, d) => { for ch in d.chunks(30000) { out.stream(1, &frame(2, id, ch)); } }\n                Ev::Fin(id) => { out.stream(1, &frame(1, id, &[])); streams.remove(&id); }\n                Ev::Basic(d) => out.stream(1, &d),\n                Ev::BasicEof => { println!(\"[{sid}] local connection closed\"); basic = None; }\n            },",
 "Some(ev) = ev_rx.recv(), if out.unacked_bytes < window => {\n                let mut evs = vec![ev];\n                while evs.len() < 64 { match ev_rx.recv().now_or_never() { Some(Some(e)) => evs.push(e), _ => break } }\n                for ev in evs { match ev {\n                Ev::ToClient(id, d) => { for ch in d.chunks(32768) { out.stream(1, &frame(2, id, ch)); } }\n                Ev::Fin(id) => { out.stream(1, &frame(1, id, &[])); streams.remove(&id); }\n                Ev::Basic(d) => out.stream(1, &d),\n                Ev::BasicEof => { println!(\"[{sid}] local connection closed\"); basic = None; }\n                } }\n            },")
rep("""            m = ws.next() => {
                let m = m.ok_or("ws closed")?.map_err(|e| e.to_string())?;
                let b = match m {""","""            m = ws.next() => {
              let mut batch = vec![m.ok_or("ws closed")?.map_err(|e| e.to_string())?];
              while batch.len() < 128 { match ws.next().now_or_never() { Some(Some(Ok(m))) => batch.push(m), _ => break } }
              for m in batch {
                let b = match m {""")
rep("""                    t => println!("[{sid}] <- unexpected {t}"),
                }
            }""","""                    t => println!("[{sid}] <- unexpected {t}"),
                }
              }
            }""")
rep("""                        println!("[{sid}] <- acknowledge {}", String::from_utf8_lossy(&msg.payload));
                        if let Ok(v) = serde_json::from_slice::<Value>(&msg.payload) { if let Some(n) = v["AcknowledgedMessageSequenceNumber"].as_i64() { if v["AcknowledgedMessageType"] == "output_stream_data" { out.unacked.remove(&n); } } }""",
"""                        if let Ok(v) = serde_json::from_slice::<Value>(&msg.payload) { if let Some(n) = v["AcknowledgedMessageSequenceNumber"].as_i64() { if v["AcknowledgedMessageType"] == "output_stream_data" { if let Some((f, _)) = out.unacked.remove(&n) { out.unacked_bytes -= f.len() - 120; } } } }""")
rep("out.ws_tx.extend(out.unacked.values().cloned()); }","let now = Instant::now(); for (f, t) in out.unacked.values_mut() { out.ws_tx.push(f.clone()); *t = now; } }")
rep("ev: mpsc::UnboundedSender<Ev>, id: Option<u32>","ev: mpsc::Sender<Ev>, id: Option<u32>")
rep("let mut b = vec![0u8; 16384];","let mut b = vec![0u8; 65536];")
rep("ev.send(match id { Some(i) => Ev::ToClient(i, b[..n].to_vec()), None => Ev::Basic(b[..n].to_vec()) }).ok(); }","if ev.send(match id { Some(i) => Ev::ToClient(i, b[..n].to_vec()), None => Ev::Basic(b[..n].to_vec()) }).await.is_err() { break } }")
rep("ev.send(match id { Some(i) => Ev::Fin(i), None => Ev::BasicEof }).ok();\n            });","ev.send(match id { Some(i) => Ev::Fin(i), None => Ev::BasicEof }).await.ok();\n            });")
rep("failed: {e}\"); ev.send(match id { Some(i) => Ev::Fin(i), None => Ev::BasicEof }).ok(); }","failed: {e}\"); ev.send(match id { Some(i) => Ev::Fin(i), None => Ev::BasicEof }).await.ok(); }")
open(p,'w').write(s)
