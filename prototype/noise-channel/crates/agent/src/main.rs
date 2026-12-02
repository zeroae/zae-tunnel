//! PROTOTYPE, throwaway. Native end: the agent (WebSocket server on 127.0.0.1), plus a native client and a crypto-only bench for comparison.
//!   zt-agent serve <port>         env AGENT_SK, BROKER_PK (hex). Used by the browser demo.
//!   zt-agent selftest <port> <MB> everything in one process: native client against the agent, over the same WebSocket path.
//!   zt-agent bench <MB>           encrypt+decrypt only, no WebSocket.
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};
use std::{io::Read, net::TcpListener, time::{Instant, SystemTime, UNIX_EPOCH}};
use tungstenite::{protocol::{frame::coding::CloseCode, CloseFrame}, Message};
use zt_chan::{grant::{b64u_encode, verify}, Channel, PROTO_NAME};

fn urandom() -> [u8; 32] { let mut b = [0u8; 32]; std::fs::File::open("/dev/urandom").unwrap().read_exact(&mut b).unwrap(); b }
fn now_secs() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() }
fn unhex(s: &str) -> [u8; 32] { let v: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()).collect(); v.try_into().unwrap() }

// App records inside the encrypted stream: [type u8][len u32 BE][payload]
// 1 echo (agent echoes) | 2 data | 3 up-end (agent replies 4: sha256 ++ total u64) | 5 down-request (u64 size; agent sends data then 6: sha256 ++ total u64)
fn rec(t: u8, p: &[u8], out: &mut Vec<u8>) { out.push(t); out.extend_from_slice(&(p.len() as u32).to_be_bytes()); out.extend_from_slice(p); }
struct Parser(Vec<u8>);
impl Parser { fn push(&mut self, d: &[u8]) -> Vec<(u8, Vec<u8>)> {
    self.0.extend_from_slice(d); let (mut o, mut pos) = (vec![], 0);
    while self.0.len() - pos >= 5 { let l = u32::from_be_bytes(self.0[pos + 1..pos + 5].try_into().unwrap()) as usize;
        if self.0.len() - pos - 5 < l { break; } o.push((self.0[pos], self.0[pos + 5..pos + 5 + l].to_vec())); pos += 5 + l; }
    self.0.drain(..pos); o } }
const REC: usize = 65536;
fn block() -> Vec<u8> { let mut b = vec![0u8; REC]; for c in b.chunks_mut(32) { c.copy_from_slice(&urandom()[..c.len()]); } b }

fn serve(port: u16, sk: [u8; 32], broker_pk: [u8; 32]) {
    let l = TcpListener::bind(("127.0.0.1", port)).unwrap();
    eprintln!("agent listening on 127.0.0.1:{port}");
    for s in l.incoming() { let s = s.unwrap(); std::thread::spawn(move || { if let Err(e) = handle(s, sk, broker_pk) { eprintln!("conn ended: {e}"); } }); }
}
fn refuse(ws: &mut tungstenite::WebSocket<std::net::TcpStream>, why: String) -> Result<(), String> {
    eprintln!("REFUSED {why}");
    let _ = ws.close(Some(CloseFrame { code: CloseCode::Library(4403), reason: format!("refused: {why}").into() }));
    let _ = ws.flush(); Err(format!("refused: {why}"))
}
fn handle(s: std::net::TcpStream, sk: [u8; 32], broker_pk: [u8; 32]) -> Result<(), String> {
    s.set_nodelay(true).ok();
    let mut ws = tungstenite::accept(s).map_err(|e| e.to_string())?;
    let hello = match ws.read().map_err(|e| e.to_string())? { Message::Binary(b) => b, _ => return Err("not binary".into()) };
    eprintln!("hello: {} bytes (first Noise message, framed)", hello.len());
    let (mut ch, rs, payload) = match Channel::agent_read_hello(urandom(), &sk, &hello) { Ok(x) => x, Err(e) => return refuse(&mut ws, format!("handshake failed ({e})")) };
    match verify(&payload, &broker_pk, now_secs(), &rs, PROTO_NAME) { Ok(c) => eprintln!("ACCEPTED tun={} own={} grant={} bytes", c.tun, c.own, payload.len()), Err(r) => return refuse(&mut ws, r.to_string()) }
    ws.send(Message::Binary(ch.agent_accept()?.into())).map_err(|e| e.to_string())?;
    let (mut p, mut sha, mut total) = (Parser(vec![]), Sha256::new(), 0u64);
    loop {
        let m = match ws.read() { Ok(Message::Binary(b)) => b, Ok(Message::Close(_)) => return Ok(()), Ok(_) => continue, Err(e) => return Err(e.to_string()) };
        let plain = ch.decrypt(&m)?;
        for (t, body) in p.push(&plain) { match t {
            1 => { let mut o = vec![]; rec(1, &body, &mut o); ws.send(Message::Binary(ch.encrypt(&o)?.into())).map_err(|e| e.to_string())?; }
            2 => { sha.update(&body); total += body.len() as u64; }
            3 => { let mut o = vec![]; let mut d = sha.finalize_reset().to_vec(); d.extend_from_slice(&total.to_be_bytes()); total = 0; rec(4, &d, &mut o); ws.send(Message::Binary(ch.encrypt(&o)?.into())).map_err(|e| e.to_string())?; }
            5 => { let size = u64::from_be_bytes(body[..8].try_into().unwrap()); let blk = block(); let (mut sent, mut h, mut i) = (0u64, Sha256::new(), 0u64);
                while sent < size { let mut o = vec![]; for _ in 0..16 { if sent >= size { break; } let n = REC.min((size - sent) as usize);
                        let mut b = blk[..n].to_vec(); if n >= 8 { b[..8].copy_from_slice(&i.to_be_bytes()); } i += 1; h.update(&b); rec(2, &b, &mut o); sent += n as u64; }
                    ws.send(Message::Binary(ch.encrypt(&o)?.into())).map_err(|e| e.to_string())?; }
                let mut d = h.finalize().to_vec(); d.extend_from_slice(&sent.to_be_bytes()); let mut o = vec![]; rec(6, &d, &mut o); ws.send(Message::Binary(ch.encrypt(&o)?.into())).map_err(|e| e.to_string())?; }
            _ => {} } }
    }
}

fn grant(broker: &SigningKey, tun: &str, cnf_pk: &[u8; 32]) -> Vec<u8> {
    let h = b64u_encode(br#"{"alg":"EdDSA","typ":"JWT"}"#);
    let c = format!(r#"{{"tun":"{tun}","own":"owner-1","exp":{},"cnf":{{"jwk":{{"kty":"OKP","crv":"X25519","x":"{}"}}}},"proto":"{PROTO_NAME}"}}"#, now_secs() + 300, b64u_encode(cnf_pk));
    let m = format!("{h}.{}", b64u_encode(c.as_bytes())); let s = broker.sign(m.as_bytes());
    format!("{m}.{}", b64u_encode(&s.to_bytes())).into_bytes()
}
fn mbs(mb: f64, t: Instant) -> f64 { mb / t.elapsed().as_secs_f64() }

fn selftest(port: u16, mb: u64) {
    let broker = SigningKey::from_bytes(&urandom());
    let (ask, apk) = zt_chan::keypair(urandom()).unwrap();
    let bpk = broker.verifying_key().to_bytes();
    std::thread::spawn(move || serve(port, ask, bpk)); std::thread::sleep(std::time::Duration::from_millis(300));
    let (csk, cpk) = zt_chan::keypair(urandom()).unwrap();
    let g = grant(&broker, "tun-1", &cpk);
    let t0 = Instant::now();
    let (mut ch, hello) = Channel::client(urandom(), &csk, &apk, &g).unwrap();
    let (mut ws, _) = tungstenite::connect(format!("ws://127.0.0.1:{port}")).unwrap();
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws.get_mut() { s.set_nodelay(true).ok(); }
    ws.send(Message::Binary(hello.clone().into())).unwrap();
    let m2 = ws.read().unwrap().into_data(); ch.client_finish(&m2).unwrap();
    println!("native: handshake (connect + 2 messages) {:.2} ms; hello {} bytes, grant {} bytes", t0.elapsed().as_secs_f64() * 1e3, hello.len(), g.len());
    let mut p = Parser(vec![]);
    let mut rd = |ws: &mut tungstenite::WebSocket<_>, ch: &mut Channel, p: &mut Parser| -> Vec<(u8, Vec<u8>)> { loop { let m = ws.read().unwrap().into_data(); let r = p.push(&ch.decrypt(&m).unwrap()); if !r.is_empty() { return r; } } };
    // echo RTT
    let mut rtts = vec![];
    for _ in 0..1000 { let mut o = vec![]; rec(1, &[7u8; 64], &mut o); let t = Instant::now(); ws.send(Message::Binary(ch.encrypt(&o).unwrap().into())).unwrap(); rd(&mut ws, &mut ch, &mut p); rtts.push(t.elapsed().as_secs_f64() * 1e3); }
    rtts.sort_by(|a, b| a.partial_cmp(b).unwrap()); println!("native: echo RTT (64 B, n=1000) median {:.3} ms, p95 {:.3} ms", rtts[500], rtts[950]);
    // upload
    let size = mb * 1_000_000; let blk = block(); let (mut sent, mut h, mut i) = (0u64, Sha256::new(), 0u64); let t = Instant::now();
    while sent < size { let mut o = vec![]; for _ in 0..16 { if sent >= size { break; } let n = REC.min((size - sent) as usize); let mut b = blk[..n].to_vec(); b[..8].copy_from_slice(&i.to_be_bytes()); i += 1; h.update(&b); rec(2, &b, &mut o); sent += n as u64; }
        ws.send(Message::Binary(ch.encrypt(&o).unwrap().into())).unwrap(); }
    let mut o = vec![]; rec(3, &[], &mut o); ws.send(Message::Binary(ch.encrypt(&o).unwrap().into())).unwrap();
    let r = rd(&mut ws, &mut ch, &mut p); let up = mbs(mb as f64, t); let mine = h.finalize().to_vec();
    println!("native: upload {mb} MB: {:.1} MB/s; sha256 match = {}", up, r[0].1[..32] == mine[..]);
    // download
    let mut o = vec![]; rec(5, &size.to_be_bytes(), &mut o); let t = Instant::now(); ws.send(Message::Binary(ch.encrypt(&o).unwrap().into())).unwrap();
    let (mut h, mut got) = (Sha256::new(), 0u64); let mut ok = None;
    while ok.is_none() { for (ty, b) in rd(&mut ws, &mut ch, &mut p) { if ty == 2 { h.update(&b); got += b.len() as u64; } else if ty == 6 { ok = Some(b); } } }
    println!("native: download {mb} MB: {:.1} MB/s; sha256 match = {} ({} bytes)", mbs(mb as f64, t), ok.unwrap()[..32] == h.finalize()[..], got);
    let _ = ws.close(None);
}
fn bench(mb: u64) {
    let (ask, apk) = zt_chan::keypair(urandom()).unwrap(); let (csk, _) = zt_chan::keypair(urandom()).unwrap();
    let (mut a, hello) = Channel::client(urandom(), &csk, &apk, b"").unwrap(); let (mut b, _, _) = Channel::agent_read_hello(urandom(), &ask, &hello).unwrap();
    let m2 = b.agent_accept().unwrap(); a.client_finish(&m2).unwrap();
    let data = vec![0x5au8; 65519]; let n = mb * 1_000_000 / 65519; let mb = (n * 65519) as f64 / 1e6;
    let t = Instant::now(); let q: Vec<_> = (0..n).map(|_| a.encrypt(&data).unwrap()).collect(); println!("native crypto-only: encrypt {:.0} MB/s", mbs(mb, t));
    let t = Instant::now(); for w in &q { b.decrypt(w).unwrap(); } println!("native crypto-only: decrypt {:.0} MB/s", mbs(mb, t));
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(|s| s.as_str()) {
        Some("serve") => serve(a[2].parse().unwrap(), unhex(&std::env::var("AGENT_SK").unwrap()), unhex(&std::env::var("BROKER_PK").unwrap())),
        Some("selftest") => selftest(a[2].parse().unwrap(), a[3].parse().unwrap()),
        Some("bench") => bench(a[2].parse().unwrap()),
        _ => eprintln!("usage: zt-agent serve <port> | selftest <port> <MB> | bench <MB>"),
    }
}
