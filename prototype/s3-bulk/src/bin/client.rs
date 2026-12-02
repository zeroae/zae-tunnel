//! THROWAWAY. The client side: holds NO AWS credentials (refuses to start if AWS_* is in the environment), uses presigned
//! URLs handed to it over the control socket, prints one JSON line (client half + box half).
//! usage: client <port> <scenario> key=value ...    scenarios: whole_down whole_up pipe_down pipe_up
use s3bulk::net::*;
use s3bulk::xfer::*;
use serde_json::{json, Value};
use std::sync::Arc;

fn arg(a: &[String], k: &str, d: &str) -> String { a.iter().find_map(|x| x.strip_prefix(&format!("{k}="))).unwrap_or(d).to_string() }

#[tokio::main]
async fn main() -> R<()> {
    let a: Vec<String> = std::env::args().collect();
    assert!(std::env::vars().all(|(k, _)| !k.starts_with("AWS_")), "client must hold no AWS credentials");
    if !std::path::Path::new("/proc/self/environ").exists() {}
    let port: u16 = a[1].parse()?;
    let sc = a[2].clone();
    let size = arg(&a, "size_mb", "100").parse::<f64>()? * 1e6;
    let size = size as usize;
    let part_segs: usize = arg(&a, "part_segs", "128").parse()?; // 128 segments = 8 MiB of plaintext per part
    let par: usize = arg(&a, "par", "8").parse()?;
    let chunk = (arg(&a, "chunk_mb", "8").parse::<f64>()? * 1048576.0) as usize;
    let inflight: usize = arg(&a, "inflight", "4").parse()?;
    let pace = (arg(&a, "pace_mbps", "0").parse::<f64>()? * 1e6) as u64;
    let run = format!("r{}", &uuid::Uuid::new_v4().simple().to_string()[..10]);
    let s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
    let (mut rd, tx, wh) = split(s);
    let mut cl = json!({});
    let t_start;
    match sc.as_str() {
        "whole_down" => {
            tx.send(json!({"cmd":sc,"size":size,"part_segs":part_segs,"par":par,"run":run}))?;
            let h = recv(&mut rd).await.ok_or("closed")?;
            let t0 = h["t0"].as_u64().unwrap();
            t_start = t0;
            let rx = download_parts(h["get"].as_str().unwrap().into(), size, hex32(h["key"].as_str().unwrap()), hex16(h["nonce"].as_str().unwrap()), format!("{run}/whole"), part_segs, par, t0).await?;
            let t_done = now_us() - t0;
            let ok = rx.ok && rx.sha == h["sha256"].as_str().unwrap();
            delete(h["del"].as_str().unwrap()).await?;
            tx.send(json!({"type":"done"}))?;
            cl = json!({"first_byte_ms": rx.first_us as f64/1e3, "total_s": t_done as f64/1e6, "mbps": size as f64/(t_done as f64/1e6)/1e6, "sha_ok": ok, "sha256": rx.sha, "bytes": rx.bytes, "box_upload_done_ms": h["upload_done_ms"]});
        }
        "whole_up" => {
            let plain = Arc::new(pattern(size, 7));
            let sha = sha_hex(&plain);
            let key: [u8; 32] = rand::random(); let nonce: [u8; 16] = rand::random();
            let t0 = now_us(); t_start = t0;
            tx.send(json!({"cmd":sc,"size":size,"part_segs":part_segs,"par":par,"run":run,"t0":t0,"key":hex::encode(key),"nonce":hex::encode(nonce),"sha256":sha}))?;
            let u = recv(&mut rd).await.ok_or("closed")?;
            let urls: Vec<String> = u["urls"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
            let etags = upload_parts(plain, key, nonce, format!("{run}/whole"), part_segs, par, urls).await?;
            let up_done = now_us() - t0;
            tx.send(json!({"type":"etags","etags":etags}))?;
            cl = json!({"upload_done_ms": up_done as f64/1e3});
        }
        "pipe_down" => {
            tx.send(json!({"cmd":sc,"size":size,"chunk":chunk,"inflight":inflight,"pace":pace,"run":run}))?;
            let st = recv(&mut rd).await.ok_or("closed")?;
            let t0 = st["t0"].as_u64().unwrap(); t_start = t0;
            let tkey = hex32(st["key"].as_str().unwrap());
            let ps = pipe_receive(&mut rd, None, run.clone(), tkey, inflight, t0, vec![]).await?;
            let exp = ps.end["sha256"].as_str().unwrap().to_string();
            cl = pipe_json(&ps, chunk, &exp);
            tx.send(json!({"type":"done"}))?;
        }
        "pipe_up" => {
            let plain = Arc::new(pattern(size, 11));
            let sha = sha_hex(&plain);
            let n = (size + chunk - 1) / chunk;
            let key: [u8; 32] = rand::random();
            let t0 = now_us(); t_start = t0;
            tx.send(json!({"cmd":sc,"size":size,"chunk":chunk,"inflight":inflight,"run":run,"t0":t0,"key":hex::encode(key),"n":n}))?;
            let u = recv(&mut rd).await.ok_or("closed")?;
            let urls: Vec<String> = u["urls"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
            let ready = pipe_send(plain, chunk, inflight, pace, key, run.clone(), Put::Urls(urls), tx.clone(), t0).await?;
            tx.send(json!({"type":"end","n":n,"sha256":sha}))?;
            cl = json!({"sender_done_s": (now_us()-t0) as f64/1e6, "first_ready_ms": (ready[0]-t0) as f64/1e3});
        }
        _ => return Err("unknown scenario".into()),
    }
    let _ = t_start;
    let res = recv(&mut rd).await.unwrap_or(json!({"error":"no result"}));
    let _ = tx.send(json!({"type":"bye"}));
    drop(tx);
    let _ = wh.await;
    let mut out = json!({"scenario":sc,"run":run,"size":size,"part_segs":part_segs,"par":par,"chunk":chunk,"inflight":inflight,"pace_bps":pace,
        "client":cl,"box":res["box"],"box_cum_up":res["box_cum_up"],"box_cum_down":res["box_cum_down"],"client_up_bytes":UP.load(std::sync::atomic::Ordering::Relaxed),"client_down_bytes":DOWN.load(std::sync::atomic::Ordering::Relaxed),
        "retries":RETRIES.load(std::sync::atomic::Ordering::Relaxed),"ctl_bytes":CTL_BYTES.load(std::sync::atomic::Ordering::Relaxed),"t_utc":chrono_now()});
    if res["error"].is_string() { out["error"] = res["error"].clone(); }
    println!("{out}");
    Ok(())
}
fn chrono_now() -> String { let s = now_us() / 1_000_000; format!("{s}") }
#[allow(dead_code)]
fn _unused(_: Value) {}
