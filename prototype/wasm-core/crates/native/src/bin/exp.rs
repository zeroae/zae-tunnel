//! PROTOTYPE (issue #19): native client with one toggle per hypothesis, env-driven.
//! SIGN=1 SigV4 headers | UA=str | ORIGIN=str | PING=1 ping before open frame | ORDER=plugin json key order
//! NOW=1 pass wall-clock ms to the core (default 0 like the original) | TRACE=1
//! NOW_OFFSET=ms shift of the wall clock passed (needs NOW=1)
//! V4=1 rewrite ids as v4 uuids | DELAY_MS | CONNECT_ONLY=1 stop after the handshake request arrives
use std::io::Read;
use sha2::{Digest, Sha256};
use tungstenite::{client::IntoClientRequest, connect, Message};
use tungstenite::http::HeaderValue;
use zt_core::demo::Tunnel;
fn hmac(key: &[u8], msg: &[u8]) -> Vec<u8> {
    let mut k = if key.len() > 64 { Sha256::digest(key).to_vec() } else { key.to_vec() }; k.resize(64, 0);
    let mut i: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect(); i.extend_from_slice(msg);
    let mut o: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect(); o.extend_from_slice(&Sha256::digest(&i)); Sha256::digest(&o).to_vec()
}
fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }
fn enc(s: &str) -> String { s.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect() }
fn dec(s: &str) -> String { let b = s.as_bytes(); let mut o = vec![]; let mut i = 0; while i < b.len() { if b[i] == b'%' { o.push(u8::from_str_radix(&s[i+1..i+3], 16).unwrap()); i += 3 } else { o.push(b[i]); i += 1 } } String::from_utf8(o).unwrap() }
/// SigV4 for GET, service ssmmessages, empty payload, signed headers host;x-amz-date;x-amz-security-token (as aws-sdk-go-v2 does in the plugin).
fn sign(url: &str, c: &serde_json::Value) -> Vec<(String, String)> {
    let u = url.splitn(2, "://").nth(1).unwrap(); let (hostpath, q) = u.split_once('?').unwrap_or((u, "")); let (host, path) = hostpath.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap();
    let mut qs: Vec<(String, String)> = q.split('&').map(|p| { let (k, v) = p.split_once('=').unwrap_or((p, "")); (enc(&dec(k)), enc(&dec(v))) }).collect(); qs.sort();
    let cq = qs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
    let now = std::process::Command::new("date").args(["-u", "+%Y%m%dT%H%M%SZ"]).output().unwrap(); let amz = String::from_utf8(now.stdout).unwrap().trim().to_string(); let day = &amz[..8];
    let (ak, sk, tok, region, svc) = (c["accessKeyId"].as_str().unwrap(), c["secretAccessKey"].as_str().unwrap(), c["sessionToken"].as_str().unwrap(), "us-east-1", "ssmmessages");
    let empty = hex(&Sha256::digest(b""));
    let canon = format!("GET\n{path}\n{cq}\nhost:{host}\nx-amz-date:{amz}\nx-amz-security-token:{tok}\n\nhost;x-amz-date;x-amz-security-token\n{empty}");
    let scope = format!("{day}/{region}/{svc}/aws4_request");
    let sts = format!("AWS4-HMAC-SHA256\n{amz}\n{scope}\n{}", hex(&Sha256::digest(canon.as_bytes())));
    let k = hmac(&hmac(&hmac(&hmac(format!("AWS4{sk}").as_bytes(), day.as_bytes()), region.as_bytes()), svc.as_bytes()), b"aws4_request");
    let sig = hex(&hmac(&k, sts.as_bytes()));
    vec![("X-Amz-Date".into(), amz), ("X-Amz-Security-Token".into(), tok.into()), ("Authorization".into(), format!("AWS4-HMAC-SHA256 Credential={ak}/{scope}, SignedHeaders=host;x-amz-date;x-amz-security-token, Signature={sig}"))]
}
fn main() {
    let mut s = String::new(); std::io::stdin().read_to_string(&mut s).unwrap();
    let v: serde_json::Value = serde_json::from_str(&s).unwrap();
    let env = |k: &str| std::env::var(k).ok();
    let port = env("PORT").unwrap_or("9150".into());
    let mut seed = [0u8; 32]; std::fs::File::open("/dev/urandom").unwrap().read_exact(&mut seed).unwrap();
    let tok = v["TokenValue"].as_str().unwrap();
    let mut t = Tunnel::new(seed, tok, &format!("127.0.0.1:{port}"));
    let url = v["StreamUrl"].as_str().unwrap();
    let mut req = url.into_client_request().unwrap();
    if env("SIGN").is_some() {
        let c: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(".creds.json").unwrap()).unwrap();
        for (k, val) in sign(url, &c) { req.headers_mut().insert(tungstenite::http::HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(&val).unwrap()); }
    }
    if let Some(u) = env("UA") { req.headers_mut().insert("User-Agent", HeaderValue::from_str(&u).unwrap()); }
    if let Some(u) = env("ORIGIN") { req.headers_mut().insert("Origin", HeaderValue::from_str(&u).unwrap()); }
    let (mut ws, resp) = connect(req).unwrap();
    println!("upgrade: {}", resp.status());
    let mut of = String::from_utf8(t.take_open_frame().unwrap()).unwrap();
    if env("ORDER").is_some() || env("V4").is_some() {
        let mut j: serde_json::Value = serde_json::from_str(&of).unwrap();
        if env("V4").is_some() { for k in ["RequestId", "ClientId"] { let mut b = [0u8; 16]; b.copy_from_slice(&Sha256::digest(j[k].as_str().unwrap())[..16]); b[6] = b[6] & 0x0f | 0x40; b[8] = b[8] & 0x3f | 0x80; let h = hex(&b); j[k] = format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]).into(); } }
        of = if env("ORDER").is_some() { format!("{{\"MessageSchemaVersion\":{},\"RequestId\":{},\"TokenValue\":{},\"ClientId\":{},\"ClientVersion\":{}}}", j["MessageSchemaVersion"], j["RequestId"], j["TokenValue"], j["ClientId"], j["ClientVersion"]) } else { j.to_string() };
    }
    println!("open frame: {}", of.replace(tok, "<tok>"));
    if let Some(ms) = env("DELAY_MS") { std::thread::sleep(std::time::Duration::from_millis(ms.parse().unwrap())); }
    if env("PING").is_some() { ws.send(Message::Ping(b"keepalive".to_vec())).unwrap(); }
    ws.send(Message::Text(of)).unwrap();
    let msgs = ["hello from native", "second message", "third"]; let mut echoes = 0;
    loop {
        let m = match ws.read() { Ok(m) => m, Err(e) => { println!("read error: {e:?}"); return; } };
        if let Message::Close(f) = &m { println!("close frame: {f:?}"); }
        if let Message::Binary(b) = m { if env("CONNECT_ONLY").as_deref() == Some("1") { println!("GOT BINARY FRAME ({} bytes): connected", b.len()); return; } if env("TRACE").is_some() { println!("binary frame {} bytes", b.len()); } let now = if env("NOW").is_some() { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64 + env("NOW_OFFSET").map(|o| o.parse::<i64>().unwrap()).unwrap_or(0) } else { 0 } as u64; t.input(now, &b); }
        while let Some(e) = t.poll_app_event() {
            println!("event: {e}");
            if e == "ws-open" { for m in msgs { t.send_text(m); } }
            if e.starts_with("text:") { echoes += 1; if echoes == msgs.len() { t.close(); } }
            if e == "stream-closed" { while let Some(f) = t.poll_transmit() { ws.send(Message::Binary(f)).unwrap(); } println!("ALL ECHOED: {}", echoes == msgs.len()); return; }
        }
        while let Some(f) = t.poll_transmit() { ws.send(Message::Binary(f)).unwrap(); }
    }
}
