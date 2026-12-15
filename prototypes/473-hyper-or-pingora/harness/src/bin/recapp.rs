//! PROTOTYPE (#473). A raw recording app: it records every byte of every connection that
//! reaches it, frames requests the plain way (RFC 9112: chunked if said, else the first
//! Content-Length) so that it can say where it believes each one ends, and answers by path.
//! Its second port takes `log` and `reset`, one line each, and answers one line of JSON.
//!
//!   recapp <data-port> <log-port>
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time::{Duration, Instant, sleep},
};

#[derive(Default)]
struct Conn {
    raw: Vec<u8>,
    requests: Vec<Value>,
    closed_ms: Option<u128>,
    opened_ms: u128,
    leftover: usize,
    consumed: usize,
    /// a reset only moves these: an open connection goes on being logged
    raw_from: usize,
    req_from: usize,
    cons_from: usize,
}

type Log = Arc<Mutex<Vec<Conn>>>;
static RESET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let log: Log = Arc::default();
    let t0 = Instant::now();
    let data = TcpListener::bind(("127.0.0.1", args[1].parse::<u16>().unwrap())).await.unwrap();
    let ctl = TcpListener::bind(("127.0.0.1", args[2].parse::<u16>().unwrap())).await.unwrap();
    println!("recapp listening");
    let l2 = log.clone();
    tokio::spawn(async move {
        loop {
            let Ok((s, _)) = ctl.accept().await else { continue };
            let l = l2.clone();
            tokio::spawn(async move {
                let (r, mut w) = s.into_split();
                let mut lines = BufReader::new(r).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let out = match line.trim() {
                        "reset" => {
                            let mut g = l.lock().unwrap();
                            let now = t0.elapsed().as_millis();
                            for c in g.iter_mut() {
                                (c.raw_from, c.req_from, c.cons_from) = (c.raw.len(), c.requests.len(), c.consumed);
                            }
                            RESET.store(now as u64, std::sync::atomic::Ordering::SeqCst);
                            json!("ok")
                        }
                        _ => {
                            let now = t0.elapsed().as_millis();
                            let since = RESET.load(std::sync::atomic::Ordering::SeqCst) as u128;
                            Value::Array(l.lock().unwrap().iter().enumerate().filter(|(_, c)| c.raw.len() > c.raw_from || c.opened_ms >= since).map(|(i, c)| json!({
                                "conn": i, "opened_ms": c.opened_ms, "closed_ms": c.closed_ms, "now_ms": now,
                                "reused": c.opened_ms < since,
                                "bytes": c.raw.len() - c.raw_from, "raw": c.raw[c.raw_from..].escape_ascii().to_string(),
                                "requests": c.requests[c.req_from..], "leftover": c.leftover, "consumed": c.consumed - c.cons_from,
                            })).collect())
                        }
                    };
                    let _ = w.write_all(format!("{out}\n").as_bytes()).await;
                }
            });
        }
    });
    loop {
        let Ok((s, _)) = data.accept().await else { continue };
        let log = log.clone();
        let id = {
            let mut l = log.lock().unwrap();
            l.push(Conn { opened_ms: t0.elapsed().as_millis(), ..Conn::default() });
            l.len() - 1
        };
        tokio::spawn(async move {
            let _ = serve(s, &log, id).await;
            let mut l = log.lock().unwrap();
            if let Some(c) = l.get_mut(id) {
                c.closed_ms = Some(t0.elapsed().as_millis());
            }
        });
    }
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

/// How many bytes of `buf` the body takes, if all of it is there.
fn body_len(buf: &[u8], chunked: bool, cl: usize) -> Option<usize> {
    if !chunked {
        return (buf.len() >= cl).then_some(cl);
    }
    let mut at = 0;
    loop {
        let eol = find(&buf[at..], b"\r\n")? + at;
        let size = usize::from_str_radix(std::str::from_utf8(&buf[at..eol]).ok()?.split(';').next()?.trim(), 16).ok()?;
        if size == 0 {
            // trailers, to the empty line
            let mut t = eol + 2;
            loop {
                let e = find(&buf[t..], b"\r\n")? + t;
                if e == t {
                    return Some(e + 2);
                }
                t = e + 2;
            }
        }
        let end = eol + 2 + size + 2;
        if buf.len() < end {
            return None;
        }
        at = end;
    }
}

async fn serve(mut s: TcpStream, log: &Log, id: usize) -> std::io::Result<()> {
    let mut pending: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 16 * 1024];
    let mut early_sent = false;
    loop {
        let n = s.read(&mut buf).await?;
        if n == 0 {
            log.lock().unwrap()[id].leftover = pending.len();
            return Ok(());
        }
        log.lock().unwrap()[id].raw.extend_from_slice(&buf[..n]);
        pending.extend_from_slice(&buf[..n]);
        while let Some(end) = find(&pending, b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&pending[..end]).into_owned();
            let mut lines = head.split("\r\n");
            let line = lines.next().unwrap_or("").to_owned();
            let headers: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':').map(|(a, b)| (a.to_ascii_lowercase(), b.trim().to_owned()))).collect();
            let get = |n: &str| headers.iter().find(|(a, _)| a == n).map(|(_, v)| v.clone());
            let chunked = get("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
            let cl = get("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
            let path = line.split(' ').nth(1).unwrap_or("/").to_owned();
            if path == "/early" && !early_sent {
                early_sent = true;
                s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nearly").await?;
            }
            let Some(blen) = body_len(&pending[end + 4..], chunked, cl) else { break };
            let total = end + 4 + blen;
            log.lock().unwrap()[id].requests.push(json!({
                "line": line, "headers": headers, "body_bytes": blen,
                "body": String::from_utf8_lossy(&pending[end + 4..total]).chars().take(200).collect::<String>(),
            }));
            log.lock().unwrap()[id].consumed += total;
            pending.drain(..total);
            let upgrade = get("upgrade").is_some();
            let reply: Vec<u8> = match path.as_str() {
                _ if upgrade && path.starts_with("/refuse") => b"HTTP/1.1 403 Forbidden\r\nContent-Length: 6\r\n\r\ndenied".to_vec(),
                _ if upgrade && path.starts_with("/upgrade") => {
                    s.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: x\r\n\r\n").await?;
                    // raw from here: record and echo
                    s.write_all(&pending).await?;
                    log.lock().unwrap()[id].leftover = 0;
                    loop {
                        let n = s.read(&mut buf).await?;
                        if n == 0 {
                            return Ok(());
                        }
                        log.lock().unwrap()[id].raw.extend_from_slice(&buf[..n]);
                        s.write_all(&buf[..n]).await?;
                    }
                }
                "/early" => continue,
                "/both" => b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n".to_vec(),
                "/two-cl" => b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Length: 7\r\n\r\nhello!!".to_vec(),
                "/cookie-edge" => b"HTTP/1.1 200 OK\r\nSet-Cookie: __Host-zae=evil; Path=/; Secure\r\nSet-Cookie: sid=1; Path=/\r\nContent-Length: 2\r\n\r\nok".to_vec(),
                "/cookie-domain" => b"HTTP/1.1 200 OK\r\nSet-Cookie: a=b; Domain=tunnels.test; Path=/\r\nContent-Length: 2\r\n\r\nok".to_vec(),
                "/hang" => {
                    s.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n").await?;
                    loop {
                        s.write_all(b"5\r\nhello\r\n").await?;
                        sleep(Duration::from_millis(200)).await;
                    }
                }
                "/silent" => {
                    sleep(Duration::from_secs(3600)).await;
                    continue;
                }
                _ => b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec(),
            };
            s.write_all(&reply).await?;
            early_sent = false;
        }
    }
}
