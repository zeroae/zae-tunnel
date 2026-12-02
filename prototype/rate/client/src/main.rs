//! THROWAWAY (ticket #24). Our own client: the sans-I/O core (copy with resend and a window) plus a local TCP listener.
//! Every accepted local connection becomes one smux stream to the agent. usage: zt-rate-client <stream.json> <listen-port>
//! env: ZT_PAYLOAD (bytes per message, default 1024), ZT_WINDOW_BYTES (unacknowledged bytes allowed, default 4 MiB), ZT_ACK_MS (delay acks)
use futures_util::{FutureExt, SinkExt, StreamExt};
use std::{collections::HashMap, time::{SystemTime, UNIX_EPOCH}};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream}, sync::mpsc};
use tokio_tungstenite::tungstenite::Message;
use zt_core_rate::{Event, Session};

enum Local { New(TcpStream), Data(u32, Vec<u8>), Eof(u32) }
fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64 } // never 0
fn envn(k: &str, d: usize) -> usize { std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d) }

#[tokio::main]
async fn main() {
    rustls::crypto::ring::default_provider().install_default().ok();
    let a: Vec<String> = std::env::args().collect();
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&a[1]).unwrap()).unwrap();
    let port: u16 = a[2].parse().unwrap();
    let (payload, window, ack_ms) = (envn("ZT_PAYLOAD", 1024), envn("ZT_WINDOW_BYTES", 4 << 20), envn("ZT_ACK_MS", 0));
    let mut seed = [0u8; 32]; std::io::Read::read_exact(&mut std::fs::File::open("/dev/urandom").unwrap(), &mut seed).unwrap();
    let mut sess = Session::new(seed, v["TokenValue"].as_str().unwrap(), "1.2.779.0", payload, ack_ms > 0);
    let (mut ws, resp) = tokio_tungstenite::connect_async_with_config(v["StreamUrl"].as_str().unwrap(), None, true).await.unwrap();
    println!("upgrade {} payload {payload} window {window} ack_ms {ack_ms}", resp.status());
    let open = String::from_utf8(sess.take_open_frame().unwrap()).unwrap();
    ws.send(Message::Text(open)).await.unwrap();
    // a writer task owns the sink, so that a blocked socket write never stops us reading acknowledgements (the stalls of the first runs)
    let (mut ws_sink, mut ws_stream) = ws.split();
    let (wtx, mut wrx) = mpsc::unbounded_channel::<Vec<Message>>();
    tokio::spawn(async move { while let Some(batch) = wrx.recv().await { for m in batch { if ws_sink.feed(m).await.is_err() { return } } if ws_sink.flush().await.is_err() { return } } });
    let (ltx, mut lrx) = mpsc::channel::<Local>(64);
    let mut writers: HashMap<u32, mpsc::UnboundedSender<Option<Vec<u8>>>> = HashMap::new();
    let mut listener = None;
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(100));
    let mut ackt = tokio::time::interval(std::time::Duration::from_millis(ack_ms.max(1) as u64));
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(54));
    let mut statt = tokio::time::interval(std::time::Duration::from_secs(1));
    let want_stats = std::env::var("ZT_STATS").is_ok();
    loop {
        tokio::select! {
            _ = ping.tick() => { wtx.send(vec![Message::Ping(vec![])]).ok(); }
            _ = statt.tick(), if want_stats => { println!("stats data_out={} acks_recv={} data_in={} acks_sent={} unacked_bytes={} resent={} gaps={} expect/pending={:?}", sess.data_out, sess.acks_recv, sess.data_in, sess.acks_sent, sess.unacked_bytes(), sess.resent, sess.gaps, sess.expect_pending()); }
            _ = tick.tick() => { sess.poll_timers(now_ms()); }
            _ = ackt.tick(), if ack_ms > 0 => { sess.release_acks(); }
            m = ws_stream.next() => {
                let mut batch = vec![m.expect("ws closed").expect("ws error")];
                while batch.len() < 128 { match ws_stream.next().now_or_never() { Some(Some(Ok(m))) => batch.push(m), _ => break } }
                for m in batch { match m {
                    Message::Binary(b) => sess.handle_input(now_ms(), &b),
                    Message::Close(f) => { println!("close frame {f:?}"); return }
                    _ => {} } }
            }
            Some(ev) = lrx.recv(), if sess.unacked_bytes() < window => {
                let mut evs = vec![ev];
                while evs.len() < 64 { match lrx.recv().now_or_never() { Some(Some(e)) => evs.push(e), _ => break } }
                for ev in evs { match ev {
                    Local::New(s) => {
                        s.set_nodelay(true).ok();
                        let id = sess.open_stream();
                        let (mut r, mut w) = s.into_split();
                        let (wtx, mut wrx) = mpsc::unbounded_channel::<Option<Vec<u8>>>();
                        writers.insert(id, wtx);
                        tokio::spawn(async move { while let Some(Some(d)) = wrx.recv().await { if w.write_all(&d).await.is_err() { break } } let _ = w.shutdown().await; });
                        let ltx = ltx.clone();
                        tokio::spawn(async move {
                            let mut b = vec![0u8; 65536];
                            loop { match r.read(&mut b).await { Ok(n) if n > 0 => { if ltx.send(Local::Data(id, b[..n].to_vec())).await.is_err() { break } } _ => break } }
                            ltx.send(Local::Eof(id)).await.ok();
                        });
                    }
                    Local::Data(id, d) => sess.stream_write(id, &d),
                    Local::Eof(id) => sess.stream_close(id),
                } }
            }
        }
        sess.flush_partial();
        let mut b: Vec<Message> = vec![];
        while let Some(f) = sess.poll_transmit() { b.push(Message::Binary(f)); }
        if !b.is_empty() { wtx.send(b).ok(); }
        while let Some(e) = sess.poll_event() { match e {
            Event::Ready => {
                println!("ready");
                let l = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
                let ltx = ltx.clone();
                listener = Some(tokio::spawn(async move { loop { if let Ok((s, _)) = l.accept().await { if ltx.send(Local::New(s)).await.is_err() { break } } } }));
                println!("listening 127.0.0.1:{port}");
            }
            Event::StreamData(id, d) => { if let Some(w) = writers.get(&id) { w.send(Some(d)).ok(); } }
            Event::StreamClosed(id) => { if let Some(w) = writers.remove(&id) { w.send(None).ok(); } }
            Event::Closed(why) => { println!("closed: {why}"); return }
        } }
        let _ = &listener;
    }
}
