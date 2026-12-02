//! Same core, native: blocking tungstenite. Reads {StreamUrl, TokenValue} JSON from stdin.
use std::io::Read;
use tungstenite::{connect, Message};
use zt_core::demo::Tunnel;
fn main() {
    let mut s = String::new(); std::io::stdin().read_to_string(&mut s).unwrap();
    let v: serde_json::Value = serde_json::from_str(&s).unwrap();
    let mut seed = [0u8; 32]; std::fs::File::open("/dev/urandom").unwrap().read_exact(&mut seed).unwrap();
    let mut t = Tunnel::new(seed, v["TokenValue"].as_str().unwrap(), "127.0.0.1:9150");
    let (mut ws, resp) = connect(v["StreamUrl"].as_str().unwrap()).unwrap(); // no signed headers
    println!("upgrade: {}", resp.status());
    let of = String::from_utf8(t.take_open_frame().unwrap()).unwrap(); println!("open frame: {}", of.replace(v["TokenValue"].as_str().unwrap(), "<tok>"));
    if let Ok(ms) = std::env::var("DELAY_MS") { std::thread::sleep(std::time::Duration::from_millis(ms.parse().unwrap())); }
    ws.send(Message::Text(of)).unwrap();
    let msgs = ["hello from native", "second message", "third"]; let mut echoes = 0;
    loop {
        let m = match ws.read() { Ok(m) => m, Err(e) => { println!("read error: {e:?}"); return; } };
        if let Message::Close(f) = &m { println!("close frame: {f:?}"); }
        if let Message::Binary(b) = m { t.input(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64, &b); }
        while let Some(e) = t.poll_app_event() {
            println!("event: {e}");
            if e == "ws-open" { for m in msgs { t.send_text(m); } }
            if e.starts_with("text:") { echoes += 1; if echoes == msgs.len() { t.close(); } }
            if e == "stream-closed" { while let Some(f) = t.poll_transmit() { ws.send(Message::Binary(f)).unwrap(); } println!("ALL ECHOED: {}", echoes == msgs.len()); return; }
        }
        while let Some(f) = t.poll_transmit() { ws.send(Message::Binary(f)).unwrap(); }
    }
}
