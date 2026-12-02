//! Plain HTTP on presigned URLs (what the client side does) plus the byte ledger, and the control-socket helpers.
use bytes::Bytes;
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub type R<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub static UP: AtomicU64 = AtomicU64::new(0);
pub static DOWN: AtomicU64 = AtomicU64::new(0);
pub static RETRIES: AtomicU64 = AtomicU64::new(0);
pub static CTL_BYTES: AtomicU64 = AtomicU64::new(0);

pub fn now_us() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros() as u64 }

pub fn http() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| reqwest::Client::builder().pool_max_idle_per_host(64).http1_only().build().unwrap())
}

async fn retry<T, F: std::future::Future<Output = R<T>>>(mut f: impl FnMut() -> F) -> R<T> {
    let mut last = None;
    for i in 0..5 {
        match f().await { Ok(v) => return Ok(v), Err(e) => { let s = e.to_string(); if s.contains(" 403") || s.contains(" 404") { return Err(e); } RETRIES.fetch_add(1, Relaxed); last = Some(e); tokio::time::sleep(std::time::Duration::from_millis(100 << i)).await; } }
    }
    Err(last.unwrap())
}

/// PUT a body; returns the ETag
pub async fn put(url: &str, body: Bytes) -> R<String> {
    retry(|| async {
        let n = body.len() as u64;
        let r = http().put(url).body(body.clone()).send().await?;
        let st = r.status();
        if !st.is_success() { return Err(format!("PUT {st} {}", r.text().await.unwrap_or_default()).into()); }
        UP.fetch_add(n, Relaxed);
        Ok(r.headers().get("etag").and_then(|v| v.to_str().ok()).unwrap_or("").to_string())
    }).await
}
pub async fn get(url: &str, range: Option<(u64, u64)>) -> R<Bytes> {
    retry(|| async {
        let mut rb = http().get(url);
        if let Some((a, b)) = range { rb = rb.header("range", format!("bytes={}-{}", a, b - 1)); }
        let r = rb.send().await?;
        let st = r.status();
        if !st.is_success() { return Err(format!("GET {st} {}", r.text().await.unwrap_or_default()).into()); }
        let b = r.bytes().await?;
        DOWN.fetch_add(b.len() as u64, Relaxed);
        Ok(b)
    }).await
}
pub async fn delete(url: &str) -> R<()> {
    retry(|| async {
        let r = http().delete(url).send().await?;
        let st = r.status();
        if !st.is_success() { return Err(format!("DELETE {st}").into()); }
        Ok(())
    }).await
}
/// one attempt, returns status and body (for refusal tests)
pub async fn raw(method: &str, url: &str, body: Option<Bytes>) -> R<(u16, String)> {
    let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
    let mut rb = http().request(m, url);
    if let Some(b) = body { rb = rb.body(b); }
    let r = rb.send().await?;
    let st = r.status().as_u16();
    Ok((st, r.text().await.unwrap_or_default()))
}

// ---- control socket: one JSON object per line ----
pub type Rd = tokio::io::Lines<BufReader<tokio::net::tcp::OwnedReadHalf>>;
pub fn split(s: tokio::net::TcpStream) -> (Rd, tokio::sync::mpsc::UnboundedSender<Value>, tokio::task::JoinHandle<()>) {
    s.set_nodelay(true).unwrap();
    let (r, mut w) = s.into_split();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let h = tokio::spawn(async move {
        while let Some(v) = rx.recv().await {
            let mut l = v.to_string(); l.push('\n');
            CTL_BYTES.fetch_add(l.len() as u64, Relaxed);
            if w.write_all(l.as_bytes()).await.is_err() { break; }
        }
        let _ = w.shutdown().await;
    });
    (BufReader::new(r).lines(), tx, h)
}
pub async fn recv(r: &mut Rd) -> Option<Value> {
    let l = r.next_line().await.ok()??;
    CTL_BYTES.fetch_add(l.len() as u64 + 1, Relaxed);
    serde_json::from_str(&l).ok()
}

pub fn pattern(len: usize, seed: u64) -> Vec<u8> {
    use rand::{RngCore, SeedableRng};
    let mut v = vec![0u8; len];
    rand::rngs::StdRng::seed_from_u64(seed).fill_bytes(&mut v);
    v
}
pub fn sha_hex(b: &[u8]) -> String { use sha2::{Digest, Sha256}; hex::encode(Sha256::digest(b)) }
pub fn hex32(s: &str) -> [u8; 32] { hex::decode(s).unwrap().try_into().unwrap() }
pub fn hex16(s: &str) -> [u8; 16] { hex::decode(s).unwrap().try_into().unwrap() }
