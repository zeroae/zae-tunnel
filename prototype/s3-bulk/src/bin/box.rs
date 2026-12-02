//! THROWAWAY. The box side: registered as a managed node; ALL S3 calls and presigning use the node's role credentials.
//! usage: box register <id> <code> | serve <port> | probe | probe-old | baseline <mb> <par> | list | creds
use s3bulk::net::*;
use s3bulk::s3::*;
use s3bulk::xfer::*;
use serde_json::{json, Value};
use futures_util::StreamExt as _;
use std::sync::{atomic::Ordering::Relaxed, Arc};

fn bucket() -> String { std::fs::read_to_string("state/bucket").expect("state/bucket").trim().to_string() }
fn redact(s: &str) -> String { let mut o = String::new(); let mut run = 0; for c in s.chars() { if c.is_ascii_digit() { run += 1; o.push(c); if run == 12 { for _ in 0..12 { o.pop(); } o += "<account>"; run = 0; } } else { run = 0; o.push(c); } } o }

#[tokio::main]
async fn main() -> R<()> {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(|s| s.as_str()) {
        Some("register") => { s3bulk::ssm::register(&a[2], &a[3]).await; }
        Some("creds") => { let n = Node::start(bucket()).await?; println!("{{\"cred_secs_left\":{:.0},\"userid\":\"{}\"}}", n.cred_secs_left(), n.userid); }
        Some("cryptbench") => cryptbench(),
        Some("sweep") => { // what a receiver (or the box at start-up) can do about leftovers: list its own prefix, delete every object in it
            let n = Node::start(bucket()).await?;
            let (_, t) = raw("GET", &presign_with(&n.creds(), &n.bucket, "GET", "", &[("list-type", "2"), ("prefix", &format!("{}/", n.userid))], 300), None).await?;
            let keys: Vec<String> = t.split("<Key>").skip(1).map(|x| x.split('<').next().unwrap().to_string()).collect();
            for k in &keys { let url = presign_with(&n.creds(), &n.bucket, "DELETE", k, &[], 300); raw("DELETE", &url, None).await?; }
            println!("swept {} objects", keys.len());
        }
        Some("serve") => serve(a[2].parse()?).await?,
        Some("probe") => probe().await?,
        Some("probe-old") => probe_old().await?,
        Some("baseline") => baseline(a[2].parse()?, a[3].parse()?).await?,
        Some("list") => {
            let n = Node::start(bucket()).await?;
            let (st, t) = raw("GET", &presign_with(&n.creds(), &n.bucket, "GET", "", &[("list-type", "2"), ("prefix", &format!("{}/", n.userid))], 300), None).await?;
            println!("{st} keys={} {}", t.matches("<Key>").count(), t.split("<Key>").skip(1).map(|x| x.split('<').next().unwrap()).collect::<Vec<_>>().join(" "));
        }
        _ => eprintln!("usage: box register <id> <code> | serve <port> | probe | probe-old | baseline <mb> <par> | list | creds"),
    }
    Ok(())
}

async fn serve(port: u16) -> R<()> {
    let node = Arc::new(Node::start(bucket()).await?);
    let l = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("box serving on 127.0.0.1:{port}, creds valid {:.0}s", node.cred_secs_left());
    loop {
        let (s, _) = l.accept().await?;
        node.refresh_if_needed().await?;
        let n = node.clone();
        tokio::spawn(async move { if let Err(e) = handle(n, s).await { eprintln!("scenario failed: {e}"); } });
    }
}

fn parts_of(m: &Value) -> (usize, usize, usize, String) {
    (m["size"].as_u64().unwrap() as usize, m["part_segs"].as_u64().unwrap() as usize, m["par"].as_u64().unwrap() as usize, m["run"].as_str().unwrap().to_string())
}

async fn handle(node: Arc<Node>, s: tokio::net::TcpStream) -> R<()> {
    let (mut rd, tx, wh) = split(s);
    let m = recv(&mut rd).await.ok_or("no command")?;
    let cmd = m["cmd"].as_str().unwrap_or("").to_string();
    let r: R<Value> = async {
        match cmd.as_str() {
            "whole_down" => {
                let (size, ps, par, run) = parts_of(&m);
                let plain = Arc::new(pattern(size, 5));
                let sha = sha_hex(&plain);
                let tkey: [u8; 32] = rand::random(); let nonce: [u8; 16] = rand::random();
                let name = format!("{run}/whole");
                let t0 = now_us(); // from here: encrypt + multipart upload, then the handoff
                let uid = node.create_mpu(&name).await?;
                let urls: Vec<String> = (1..=n_parts(size, ps)).map(|p| node.part_url(&name, &uid, p)).collect();
                let etags = upload_parts(plain, tkey, nonce, name.clone(), ps, par, urls).await?;
                node.complete_mpu(&name, &uid, &etags).await?;
                let up_ms = (now_us() - t0) as f64 / 1e3;
                tx.send(json!({"type":"handoff","t0":t0,"key":hex::encode(tkey),"nonce":hex::encode(nonce),"sha256":sha,"upload_done_ms":up_ms,
                    "get":node.presign("GET",&name,&[],3600),"del":node.presign("DELETE",&name,&[],3600)}))?;
                let _ = recv(&mut rd).await; // done
                Ok(json!({"upload_done_ms":up_ms,"sha256":sha,"box_up_bytes":UP.load(Relaxed)}))
            }
            "whole_up" => {
                let (size, ps, par, run) = parts_of(&m);
                let t0 = m["t0"].as_u64().unwrap();
                let name = format!("{run}/whole");
                let uid = node.create_mpu(&name).await?;
                let urls: Vec<String> = (1..=n_parts(size, ps)).map(|p| node.part_url(&name, &uid, p)).collect();
                tx.send(json!({"type":"urls","urls":urls}))?;
                let e = recv(&mut rd).await.ok_or("no etags")?;
                let etags: Vec<String> = e["etags"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
                node.complete_mpu(&name, &uid, &etags).await?;
                let complete_ms = (now_us() - t0) as f64 / 1e3;
                let rx = download_parts(node.presign("GET", &name, &[], 3600), size, hex32(m["key"].as_str().unwrap()), hex16(m["nonce"].as_str().unwrap()), name.clone(), ps, par, t0).await?;
                let _ = delete(&node.presign("DELETE", &name, &[], 600)).await;
                let ok = rx.ok && rx.sha == m["sha256"].as_str().unwrap();
                Ok(json!({"first_byte_ms":rx.first_us as f64/1e3,"total_s":rx.last_us as f64/1e6,"mbps":size as f64/(rx.last_us as f64/1e6)/1e6,"sha_ok":ok,"sha256":rx.sha,"upload_complete_ms":complete_ms}))
            }
            "pipe_down" => {
                let (size, chunk, inflight, pace, run) = (m["size"].as_u64().unwrap() as usize, m["chunk"].as_u64().unwrap() as usize, m["inflight"].as_u64().unwrap() as usize, m["pace"].as_u64().unwrap(), m["run"].as_str().unwrap().to_string());
                let plain = Arc::new(pattern(size, 13));
                let sha = sha_hex(&plain);
                let tkey: [u8; 32] = rand::random();
                let t0 = now_us();
                let n = (size + chunk - 1) / chunk;
                tx.send(json!({"type":"start","t0":t0,"key":hex::encode(tkey),"total":size,"chunk":chunk,"n":n}))?;
                let ready = pipe_send(plain, chunk, inflight, pace, tkey, run, Put::Box(node.clone()), tx.clone(), t0).await?;
                tx.send(json!({"type":"end","n":n,"sha256":sha}))?;
                let _ = recv(&mut rd).await;
                Ok(json!({"sender_done_s":(now_us()-t0) as f64/1e6,"first_ready_ms":(ready[0]-t0) as f64/1e3,"sha256":sha}))
            }
            "pipe_up" => {
                let (size, chunk, inflight, run) = (m["size"].as_u64().unwrap() as usize, m["chunk"].as_u64().unwrap() as usize, m["inflight"].as_u64().unwrap() as usize, m["run"].as_str().unwrap().to_string());
                let t0 = m["t0"].as_u64().unwrap();
                let n = m["n"].as_u64().unwrap() as usize;
                let _ = size;
                let urls: Vec<String> = (0..n).map(|i| node.presign("PUT", &chunk_name(&run, i), &[], 3600)).collect();
                tx.send(json!({"type":"urls","urls":urls}))?;
                let ps = pipe_receive(&mut rd, Some(node.clone()), run, hex32(m["key"].as_str().unwrap()), inflight, t0, vec![]).await?;
                let exp = ps.end["sha256"].as_str().unwrap().to_string();
                Ok(pipe_json(&ps, chunk, &exp))
            }
            _ => Err("unknown cmd".into()),
        }
    }.await;
    match r {
        Ok(v) => { let _ = tx.send(json!({"type":"result","box":v,"box_cum_up":UP.load(Relaxed),"box_cum_down":DOWN.load(Relaxed)})); }
        Err(e) => { eprintln!("{cmd} failed: {e}"); let _ = tx.send(json!({"type":"result","error":e.to_string()})); }
    }
    drop(tx);
    let _ = wh.await;
    Ok(())
}

/// Item 1: what the node's own credentials can do, and where the policy stops it.
async fn probe() -> R<()> {
    let n = Node::start(bucket()).await?;
    let (uid, arn) = n.whoami().await?;
    let out = |k: &str, v: Value| println!("{}", json!({"probe":k,"v":v}));
    out("identity", json!({"userid": uid, "arn": redact(&arn), "cred_secs_left": n.cred_secs_left()}));
    // own prefix: single PUT through a presigned URL, GET through a presigned URL, list, delete
    let body = bytes::Bytes::from(vec![7u8; 1 << 20]);
    let put_url = n.presign("PUT", "probe/a", &[], 3600);
    let (st, _) = raw("PUT", &put_url, Some(body.clone())).await?;
    out("own prefix PUT (presigned)", json!(st));
    // a very long presign: ask for 7 days
    let long_get = n.presign("GET", "probe/a", &[], 604800);
    let (st, _) = raw("GET", &long_get, None).await?;
    out("GET with X-Amz-Expires=604800 (7 days), right now", json!({"status": st, "cred_secs_left": n.cred_secs_left()}));
    std::fs::write("state/long_url.txt", format!("{}\n{}\n", chrono::Utc::now().timestamp(), long_get))?; // state/ is git-ignored; URL never printed
    let exp = n.cred_secs_left();
    out("URL expiry cap", json!({"requested_s": 604800, "credentials_expire_in_s": exp, "note": "S3 stops honouring a presigned URL when the credentials that signed it expire; probe-old tests that later"}));
    let (st, _) = raw("PUT", &n.presign("PUT", "probe/b", &[], 3600), Some(body.clone())).await?;
    out("second PUT", json!(st));
    // multipart: an object is not visible before CompleteMultipartUpload
    let uid2 = n.create_mpu("probe/m").await?;
    let big = bytes::Bytes::from(vec![1u8; 5 << 20]);
    let e1 = put(&n.part_url("probe/m", &uid2, 1), big.clone()).await?;
    let (st, _) = raw("GET", &n.presign("GET", "probe/m", &[], 600), None).await?;
    out("GET of a multipart object before CompleteMultipartUpload", json!(st));
    let (st, _) = raw("GET", &n.presign("GET", "probe/m", &[("x", "y")], 600), None).await?; let _ = st;
    // list parts / list uploads
    let (st, t) = raw("GET", &presign_with(&n.creds(), &n.bucket, "GET", "", &[("uploads", ""), ("prefix", &format!("{}/", n.userid))], 300), None).await?;
    out("ListMultipartUploads own prefix", json!({"status": st, "uploads": t.matches("<UploadId>").count()}));
    n.complete_mpu("probe/m", &uid2, &[e1]).await?;
    let (st, _) = raw("GET", &n.presign("GET", "probe/m", &[], 600), None).await?;
    out("GET after complete", json!(st));
    // abort an in-progress upload
    let u3 = n.create_mpu("probe/abortme").await?;
    out("AbortMultipartUpload (own prefix)", json!(n.abort_mpu("probe/abortme", &u3).await?));
    // refusals: other prefix, bucket root, list all
    let c = n.creds();
    let other = "AROAOTHERROLEID:mi-0123456789abcdef0/x";
    for (what, method, key, extra) in [
        ("GET other node's prefix", "GET", other, vec![]),
        ("PUT other node's prefix", "PUT", other, vec![]),
        ("DELETE other node's prefix", "DELETE", other, vec![]),
        ("PUT bucket root key", "PUT", "rootfile", vec![]),
        ("GET a real object under a foreign prefix", "GET", "AROAFOREIGN:mi-foreign/seeded", vec![]),
    ] {
        let url = presign_with(&c, &n.bucket, method, key, &extra, 300);
        let (st, t) = raw(method, &url, if method == "PUT" { Some(body.clone()) } else { None }).await?;
        out(what, json!({"status": st, "code": t.split("<Code>").nth(1).and_then(|x| x.split('<').next()).unwrap_or("")}));
    }
    for (what, extra) in [("List whole bucket (no prefix)", vec![("list-type", "2")]), ("List a foreign prefix", vec![("list-type", "2"), ("prefix", "AROAFOREIGN:mi-foreign/")]), ("List own prefix", vec![("list-type", "2")]) ] {
        let mut ex = extra.clone();
        let own = format!("{}/", n.userid);
        if what == "List own prefix" { ex.push(("prefix", &own)); }
        let url = presign_with(&c, &n.bucket, "GET", "", &ex, 300);
        let (st, t) = raw("GET", &url, None).await?;
        out(what, json!({"status": st, "keys": t.matches("<Key>").count(), "code": t.split("<Code>").nth(1).and_then(|x| x.split('<').next()).unwrap_or("")}));
    }
    // a PUT that carries the expiration the lifecycle rule will apply
    let r = http().put(&n.presign("PUT", "probe/exp", &[], 600)).body(vec![1u8; 10]).send().await?;
    out("x-amz-expiration on a fresh object", json!(r.headers().get("x-amz-expiration").and_then(|v| v.to_str().ok()).unwrap_or("")));
    for k in ["probe/a", "probe/b", "probe/m", "probe/exp"] { let _ = delete(&n.presign("DELETE", k, &[], 600)).await; }
    Ok(())
}

async fn probe_old() -> R<()> {
    let s = std::fs::read_to_string("state/long_url.txt")?;
    let mut l = s.lines();
    let t: i64 = l.next().unwrap().parse()?;
    let url = l.next().unwrap();
    let (st, body) = raw("GET", url, None).await?;
    println!("{}", json!({"probe":"7-day presigned URL, used now","age_s": chrono::Utc::now().timestamp() - t, "status": st, "code": body.split("<Code>").nth(1).and_then(|x| x.split('<').next()).unwrap_or(""), "message": body.split("<Message>").nth(1).and_then(|x| x.split('<').next()).unwrap_or("")}));
    Ok(())
}

/// Item 7: raw upload/download to S3 from this machine, no encryption, multipart with `par` in parallel, 8 MiB parts.
async fn baseline(mb: usize, par: usize) -> R<()> {
    let n = Node::start(bucket()).await?;
    let size = mb * 1_000_000;
    let ps = 8 << 20;
    let plain = Arc::new(pattern(size, 3));
    let np = (size + ps - 1) / ps;
    let name = format!("baseline/{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let uid = n.create_mpu(&name).await?;
    let t1 = std::time::Instant::now();
    let r: Vec<R<String>> = futures_util::StreamExt::collect(futures_util::StreamExt::buffered(futures_util::stream::iter(0..np).map(|p| {
        let (plain, url) = (plain.clone(), n.part_url(&name, &uid, p + 1));
        async move { let b = bytes::Bytes::copy_from_slice(&plain[p * ps..((p + 1) * ps).min(plain.len())]); put(&url, b).await }
    }), par)).await;
    let etags: Vec<String> = r.into_iter().collect::<R<_>>()?;
    n.complete_mpu(&name, &uid, &etags).await?;
    let up = t1.elapsed().as_secs_f64();
    let t2 = std::time::Instant::now();
    let url = n.presign("GET", &name, &[], 600);
    let r: Vec<R<usize>> = futures_util::StreamExt::collect(futures_util::StreamExt::buffered(futures_util::stream::iter(0..np).map(|p| {
        let url = url.clone();
        async move { let b = get(&url, Some(((p * ps) as u64, (((p + 1) * ps).min(size)) as u64))).await?; Ok(b.len()) }
    }), par)).await;
    let got: usize = r.into_iter().collect::<R<Vec<_>>>()?.iter().sum();
    let down = t2.elapsed().as_secs_f64();
    let _ = delete(&n.presign("DELETE", &name, &[], 600)).await;
    println!("{}", json!({"baseline":"raw multipart, no encryption","mb":mb,"par":par,"part_mib":8,"up_s":up,"up_mbps":size as f64/up/1e6,"down_s":down,"down_mbps":got as f64/down/1e6,"up_bytes":UP.load(Relaxed),"down_bytes":DOWN.load(Relaxed)}));
    Ok(())
}

/// Item 4: what the encryption itself costs (no network, no credentials).
fn cryptbench() {
    use s3bulk::crypt::*;
    let mb = 512usize; let n = mb * 1_000_000;
    let t = std::time::Instant::now(); let p = Arc::new(pattern(n, 1)); let gen = n as f64 / t.elapsed().as_secs_f64() / 1e6;
    let t = std::time::Instant::now(); let _ = sha_hex(&p); let sha = n as f64 / t.elapsed().as_secs_f64() / 1e6;
    let key: [u8; 32] = rand::random(); let nonce: [u8; 16] = rand::random();
    let k = payload_key(&key, "x", &nonce);
    let t = std::time::Instant::now(); let ct = encrypt_segs(&k, &nonce, &p, 0, n_seg(n)); let enc = n as f64 / t.elapsed().as_secs_f64() / 1e6;
    let t = std::time::Instant::now(); let pt = decrypt_segs(&k, &ct[HDR..], n, 0).unwrap(); let dec = n as f64 / t.elapsed().as_secs_f64() / 1e6;
    assert!(pt == *p);
    let ct = Arc::new(ct);
    let threads = 8; let per = n_seg(n) / threads;
    let t = std::time::Instant::now();
    let hs: Vec<_> = (0..threads).map(|i| { let (p, k) = (p.clone(), k); std::thread::spawn(move || encrypt_segs(&k, &nonce, &p, i * per, if i == threads - 1 { n_seg(n) } else { (i + 1) * per }).len()) }).collect();
    for h in hs { h.join().unwrap(); }
    let enc8 = n as f64 / t.elapsed().as_secs_f64() / 1e6;
    let _ = ct;
    println!("{}", json!({"cryptbench_mb":mb,"pattern_gen_mbps":gen,"sha256_mbps":sha,"encrypt_1thread_mbps":enc,"decrypt_1thread_mbps":dec,"encrypt_8threads_mbps":enc8,"cpus":std::thread::available_parallelism().unwrap().get()}));
}
