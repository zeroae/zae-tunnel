//! Shared transfer logic (both ends use it): whole-object multipart with parallel parts, and a stream as a pipeline of objects.
use crate::crypt::*;
use crate::net::*;
use crate::s3::Node;
use bytes::Bytes;
use futures_util::{stream, StreamExt};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio::sync::{mpsc::UnboundedSender, Semaphore};

pub fn n_parts(pt_len: usize, part_segs: usize) -> usize { (n_seg(pt_len) + part_segs - 1) / part_segs }

/// Encrypt and PUT each part (urls[p] is the presigned UploadPart URL), `par` at a time. Returns ETags in order.
pub async fn upload_parts(plain: Arc<Vec<u8>>, tkey: [u8; 32], nonce: [u8; 16], name: String, part_segs: usize, par: usize, urls: Vec<String>) -> R<Vec<String>> {
    let k = payload_key(&tkey, &name, &nonce);
    let total = n_seg(plain.len());
    let r: Vec<R<String>> = stream::iter(urls.into_iter().enumerate()).map(|(p, url)| {
        let plain = plain.clone();
        async move {
            let ct = tokio::task::spawn_blocking(move || encrypt_segs(&k, &nonce, &plain, p * part_segs, ((p + 1) * part_segs).min(total))).await?;
            put(&url, Bytes::from(ct)).await
        }
    }).buffered(par).collect().await;
    r.into_iter().collect()
}

pub struct Rx { pub first_us: u64, pub last_us: u64, pub sha: String, pub bytes: u64, pub ok: bool }

/// Ranged GETs of the parts, `par` at a time, decrypted, delivered in order, hashed in order. Times are µs since `t0`.
pub async fn download_parts(url: String, pt_len: usize, tkey: [u8; 32], nonce: [u8; 16], name: String, part_segs: usize, par: usize, t0: u64) -> R<Rx> {
    let k = payload_key(&tkey, &name, &nonce);
    let total = n_seg(pt_len);
    let np = n_parts(pt_len, part_segs);
    let (htx, hrx) = std::sync::mpsc::channel::<Vec<u8>>();
    let hasher = std::thread::spawn(move || { let mut h = Sha256::new(); for b in hrx { h.update(&b); } hex::encode(h.finalize()) });
    let mut s = stream::iter(0..np).map(|p| {
        let url = url.clone();
        tokio::spawn(async move {
            let s0 = p * part_segs; let s1 = ((p + 1) * part_segs).min(total);
            let (a, b) = seg_range(pt_len, s0, s1);
            let ct = get(&url, Some((a as u64, b as u64))).await?;
            let body = if s0 == 0 { ct.slice(HDR..) } else { ct };
            let pt = tokio::task::spawn_blocking(move || decrypt_segs(&k, &body, pt_len, s0)).await?;
            R::Ok(pt?)
        })
    }).buffered(par);
    let (mut first, mut bytes, mut ok) = (0u64, 0u64, true);
    let mut last = 0;
    while let Some(r) = s.next().await {
        match r? { Ok(pt) => { if first == 0 { first = now_us() - t0; } bytes += pt.len() as u64; last = now_us() - t0; htx.send(pt).unwrap(); } Err(e) => { eprintln!("part failed: {e}"); ok = false; } }
    }
    drop(htx);
    Ok(Rx { first_us: first, last_us: last, sha: hasher.join().unwrap(), bytes, ok })
}

// ------------------------------------------------------------------ pipeline

pub fn chunk_name(run: &str, i: usize) -> String { format!("{run}/chunk-{i:06}") }

pub enum Put { Box(Arc<Node>), Urls(Vec<String>) }

/// Sender: cut `plain` into chunks, encrypt, upload each as its own object (at most `inflight` at once), send one handoff
/// message per uploaded chunk. `pace_bps` > 0 releases chunks no faster than that rate (a source that produces data at that speed).
/// Returns (stream sha256, per-chunk t_ready µs).
pub async fn pipe_send(plain: Arc<Vec<u8>>, chunk: usize, inflight: usize, pace_bps: u64, tkey: [u8; 32], run: String, put_to: Put, ctl: UnboundedSender<Value>, t0: u64) -> R<Vec<u64>> {
    let n = (plain.len() + chunk - 1) / chunk;
    let sem = Arc::new(Semaphore::new(inflight));
    let mut hs = vec![];
    let mut ready = vec![0u64; n];
    for i in 0..n {
        if pace_bps > 0 { // the source finishes chunk i at t0 + (end of chunk i)/rate
            let due = t0 + ((((i + 1) * chunk).min(plain.len())) as u64 * 1_000_000 / pace_bps);
            let now = now_us(); if due > now { tokio::time::sleep(std::time::Duration::from_micros(due - now)).await; }
        }
        let permit = sem.clone().acquire_owned().await?;
        let t_ready = now_us();
        ready[i] = t_ready;
        let (plain, ctl) = (plain.clone(), ctl.clone());
        let name = chunk_name(&run, i);
        let (node, url) = match &put_to { Put::Box(n) => (Some(n.clone()), None), Put::Urls(u) => (None, Some(u[i].clone())) };
        hs.push(tokio::spawn(async move {
            let (lo, hi) = (i * chunk, ((i + 1) * chunk).min(plain.len()));
            let nm = name.clone();
            let ct = tokio::task::spawn_blocking(move || encrypt_obj(&tkey, &nm, &plain[lo..hi])).await?;
            let clen = ct.len();
            let msg = match (&node, url) {
                (Some(node), _) => {
                    put(&node.presign("PUT", &name, &[], 3600), Bytes::from(ct)).await?;
                    json!({"type":"chunk","i":i,"t_ready":t_ready,"len":hi-lo,"get":node.presign("GET", &name, &[], 3600),"del":node.presign("DELETE", &name, &[], 3600)})
                }
                (None, Some(u)) => { put(&u, Bytes::from(ct)).await?; json!({"type":"chunk","i":i,"t_ready":t_ready,"len":hi-lo}) }
                _ => unreachable!(),
            };
            let _ = clen;
            drop(permit);
            let _ = ctl.send(msg);
            R::Ok(())
        }));
    }
    for h in hs { h.await??; }
    Ok(ready)
}

pub struct PipeStats { pub first_us: u64, pub last_us: u64, pub bytes: u64, pub sha: String, pub delays_us: Vec<u64>, pub deliver_us: Vec<u64>, pub end: Value }

/// Receiver: reads chunk handoffs from the control socket until "end", downloads (at most `inflight` at once), decrypts,
/// delivers in order (hash), and deletes each object (presigned DELETE from the handoff, or the node's own credentials).
pub async fn pipe_receive(rd: &mut Rd, node: Option<Arc<Node>>, run: String, tkey: [u8; 32], inflight: usize, t0: u64, mut first_msgs: Vec<Value>) -> R<PipeStats> {
    let sem = Arc::new(Semaphore::new(inflight));
    let (dtx, mut drx) = tokio::sync::mpsc::unbounded_channel::<(usize, Vec<u8>, u64)>();
    let mut dels: Vec<()> = vec![];
    let mut gets = vec![];
    // delivery task: in order, hash, record
    let deliver = tokio::spawn(async move {
        let mut h = Sha256::new();
        let mut buf: std::collections::BTreeMap<usize, (Vec<u8>, u64)> = Default::default();
        let (mut next, mut bytes) = (0usize, 0u64);
        let (mut delays, mut times) = (vec![], vec![]);
        let mut first = 0u64;
        while let Some((i, pt, tr)) = drx.recv().await {
            buf.insert(i, (pt, tr));
            while let Some((pt, tr)) = buf.remove(&next) {
                let t = now_us();
                if first == 0 { first = t - t0; }
                delays.push(t.saturating_sub(tr)); times.push(t - t0);
                bytes += pt.len() as u64; h.update(&pt); next += 1;
            }
        }
        (hex::encode(h.finalize()), bytes, first, delays, times)
    });
    let mut end: Option<Value> = None;
    let mut queue: std::collections::VecDeque<Value> = first_msgs.drain(..).collect();
    loop {
        let m = match queue.pop_front() { Some(m) => m, None => match recv(rd).await { Some(m) => m, None => return Err("control socket closed before end".into()) } };
        match m["type"].as_str() {
            Some("chunk") => {
                let i = m["i"].as_u64().unwrap() as usize;
                let tr = m["t_ready"].as_u64().unwrap();
                let permit = sem.clone().acquire_owned().await?;
                let (get_url, del_url) = match &node {
                    Some(n) => (n.presign("GET", &chunk_name(&run, i), &[], 3600), n.presign("DELETE", &chunk_name(&run, i), &[], 3600)),
                    None => (m["get"].as_str().unwrap().to_string(), m["del"].as_str().unwrap().to_string()),
                };
                let dtx = dtx.clone();
                let name = chunk_name(&run, i);
                gets.push(tokio::spawn(async move {
                    let ct = get(&get_url, None).await?;
                    let pt = tokio::task::spawn_blocking(move || decrypt_obj(&tkey, &name, &ct)).await??;
                    drop(permit);
                    let _ = dtx.send((i, pt, tr));
                    delete(&del_url).await?; // receiver deletes after it has the data
                    R::Ok(())
                }));
            }
            Some("end") => { end = Some(m); break; }
            _ => {}
        }
    }
    for g in gets { g.await??; }
    drop(dtx);
    let (sha, bytes, first, delays, times) = deliver.await?;
    let _ = &mut dels;
    Ok(PipeStats { first_us: first, last_us: *times.last().unwrap_or(&0), bytes, sha, delays_us: delays, deliver_us: times, end: end.unwrap() })
}

pub fn pct(v: &[u64], p: f64) -> u64 { if v.is_empty() { return 0; } let mut s = v.to_vec(); s.sort(); s[((s.len() - 1) as f64 * p) as usize] }
/// MB/s between the 25th and 75th percentile chunk delivery times
pub fn steady_rate(times: &[u64], chunk: usize) -> f64 {
    let n = times.len(); if n < 8 { return 0.0; }
    let (a, b) = (n / 4, 3 * n / 4);
    ((b - a) * chunk) as f64 / ((times[b] - times[a]) as f64 / 1e6) / 1e6
}

pub fn pipe_json(st: &PipeStats, chunk: usize, expect_sha: &str) -> Value {
    json!({"first_byte_ms": st.first_us as f64/1e3, "total_s": st.last_us as f64/1e6, "bytes": st.bytes,
        "mbps": st.bytes as f64 / (st.last_us as f64/1e6) / 1e6, "steady_mbps": steady_rate(&st.deliver_us, chunk),
        "delay_ms_p50": pct(&st.delays_us,0.5) as f64/1e3, "delay_ms_p95": pct(&st.delays_us,0.95) as f64/1e3, "delay_ms_max": pct(&st.delays_us,1.0) as f64/1e3,
        "sha_ok": st.sha == expect_sha, "sha256": st.sha, "chunks": st.delays_us.len()})
}
