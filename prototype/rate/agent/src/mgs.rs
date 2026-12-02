//! ssmmessages: control channel, data channel, handshake, Port session (smux server or basic) to ONE allowed host:port.
use crate::msg::*;
use crate::ssm::{self, Creds, Reg};
use crate::sign::{sign, Key};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{collections::{BTreeMap, HashMap}, sync::{Arc, Mutex}, time::{Duration, Instant}};
use futures_util::FutureExt;
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::TcpStream, sync::mpsc};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

const HOST: &str = "ssmmessages.us-east-1.amazonaws.com";
pub type SharedCreds = Arc<Mutex<Creds>>;
fn creds(c: &SharedCreds) -> Creds { c.lock().unwrap().clone() }

fn signed_headers(method: &str, url: &url::Url, body: &[u8], c: &Creds, extra: Vec<(String, String)>) -> Vec<(String, String)> {
    sign(method, url, extra, body, ssm::REGION, "ssmmessages", &c.ak, Key::Secret(&c.sk, Some(&c.token)))
}

async fn create_channel(kind: &str, id: &str, body: Value, c: &Creds) -> Result<String, String> {
    let url = url::Url::parse(&format!("https://{HOST}/v1/{kind}/{id}")).unwrap();
    let bytes = serde_json::to_vec(&body).unwrap();
    let h = signed_headers("POST", &url, &bytes, c, vec![("content-type".into(), "application/json".into())]);
    let mut rb = reqwest::Client::new().post(url.as_str()).body(bytes);
    for (k, v) in h { rb = rb.header(k, v); }
    let r = rb.send().await.map_err(|e| e.to_string())?;
    let st = r.status(); let t = r.text().await.unwrap_or_default();
    println!("  <- Create{} HTTP {st}{}", if kind == "control-channel" { "ControlChannel" } else { "DataChannel" }, if st.as_u16() == 201 { " (XML with TokenValue, masked)".to_string() } else { format!(": {t}") });
    if st.as_u16() != 201 { return Err(t); }
    let a = t.find("<TokenValue>").ok_or("no TokenValue")? + 12;
    Ok(t[a..a + t[a..].find("</TokenValue>").unwrap()].to_string())
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;
async fn open_ws(path: &str, query: &str, c: &Creds) -> Result<Ws, String> {
    let url = url::Url::parse(&format!("https://{HOST}{path}?{query}")).unwrap();
    let h = signed_headers("GET", &url, b"", c, vec![]);
    let mut req = format!("wss://{HOST}{path}?{query}").into_client_request().unwrap();
    for (k, v) in h { req.headers_mut().insert(tokio_tungstenite::tungstenite::http::HeaderName::from_bytes(k.as_bytes()).unwrap(), v.parse().unwrap()); }
    let (ws, resp) = tokio_tungstenite::connect_async_with_config(req, None, true).await.map_err(|e| e.to_string())?;
    println!("  <- websocket {path} upgraded: HTTP {}", resp.status());
    Ok(ws)
}

pub fn parse_target(s: &str) -> (String, u16) { let (h, p) = s.rsplit_once(':').unwrap(); (h.to_string(), p.parse().unwrap()) }

/// Control channel loop: reconnects forever.
pub async fn control_loop(reg: Reg, c: SharedCreds, allowed: String) {
    loop {
        if let Err(e) = control_once(&reg, &c, &allowed).await { println!("control channel ended: {e}"); }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

async fn control_once(reg: &Reg, c: &SharedCreds, allowed: &str) -> Result<(), String> {
    println!("== control channel for {}", reg.instance_id);
    let mut ws = open_ws(&format!("/v1/control-channel/{}", reg.instance_id), "role=subscribe&stream=input", &creds(c)).await?;
    let rid = uuid::Uuid::new_v4().to_string();
    println!("-> CreateControlChannel");
    let token = create_channel("control-channel", &reg.instance_id, json!({"MessageSchemaVersion":"1.0","RequestId":rid}), &creds(c)).await?;
    let open = json!({"MessageSchemaVersion":"1.0","RequestId":uuid::Uuid::new_v4().to_string(),"TokenValue":token,"AgentVersion":ssm::agent_version(),"PlatformType":ssm::platform_type()});
    ws.send(Message::Text(open.to_string())).await.map_err(|e| e.to_string())?;
    println!("-> OpenControlChannel sent (AgentVersion {})", ssm::agent_version());
    let mut ping = tokio::time::interval(Duration::from_secs(54));
    loop {
        tokio::select! {
            _ = ping.tick() => { ws.send(Message::Ping(vec![])).await.map_err(|e| e.to_string())?; }
            m = ws.next() => {
                let m = m.ok_or("closed")?.map_err(|e| e.to_string())?;
                match m {
                    Message::Binary(b) => {
                        let msg = match parse(&b) { Ok(m) => m, Err(e) => { println!("bad control frame: {e}"); continue } };
                        println!("<- control message type={} seq={} flags={} payload={} bytes", msg.mtype, msg.seq, msg.flags, msg.payload.len());
                        match msg.mtype.as_str() {
                            "interactive_shell" => {
                                let reply = handle_session_start(&msg, reg, c, allowed).await;
                                if let Some((typ, body)) = reply { // refusal
                                    ws.send(Message::Binary(serialize(typ, 0, 0, new_id(), 0, body.to_string().as_bytes()))).await.map_err(|e| e.to_string())?;
                                    println!("-> {typ} sent: {body}");
                                }
                            }
                            "agent_job" => {
                                let v: Value = serde_json::from_slice(&msg.payload).unwrap_or(Value::Null);
                                println!("   agent_job topic={} jobId={} (Run Command)", v["topic"], v["jobId"]);
                                if std::env::var("OWN_REFUSE_JOBS").is_ok() {
                                    let ack = json!({"jobId":v["jobId"],"acknowledgedMessageId":uuid_str(&msg.id),"createdDate":chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),"statusCode":"51403","errorMessage":"UnexpectedDocumentType"});
                                    ws.send(Message::Binary(serialize("agent_job_ack", 0, 0, new_id(), 0, ack.to_string().as_bytes()))).await.map_err(|e| e.to_string())?;
                                    println!("-> agent_job_ack sent: {ack}");
                                }
                            }
                            other => println!("   (ignored) {other}: {}", String::from_utf8_lossy(&msg.payload).chars().take(300).collect::<String>()),
                        }
                    }
                    Message::Text(t) => println!("<- control text: {t}"),
                    Message::Close(f) => return Err(format!("close frame {f:?}")),
                    _ => {}
                }
            }
        }
    }
}

fn resolve(v: &Value, params: &Value) -> Option<String> {
    let s = match v { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), _ => return None };
    let t = s.trim();
    if let Some(name) = t.strip_prefix("{{").and_then(|x| x.strip_suffix("}}")) {
        let p = &params[name.trim()];
        return p.as_str().map(|x| x.to_string());
    }
    Some(s)
}

/// Returns Some((message type, body)) to send as a refusal; None if a session was started.
async fn handle_session_start(msg: &Msg, reg: &Reg, c: &SharedCreds, allowed: &str) -> Option<(&'static str, Value)> {
    println!("   RAW start-session payload: {}", String::from_utf8_lossy(&msg.payload));
    let outer: Value = serde_json::from_slice(&msg.payload).unwrap_or(Value::Null);
    let task_id = outer["taskId"].as_str().unwrap_or("").to_string();
    let topic = outer["topic"].as_str().unwrap_or("").to_string();
    let content: Value = outer["content"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
    println!("   start-session payload (outer without Content): TaskId={task_id} Topic={topic} SchemaVersion={}", outer["schemaVersion"]);
    println!("   start-session Content: {content}");
    let sid = content["SessionId"].as_str().unwrap_or(&task_id).to_string();
    let doc = &content["DocumentContent"];
    let stype = doc["sessionType"].as_str().unwrap_or("");
    let props = &doc["properties"];
    let params = if content["Parameters"].is_null() { &doc["parameters"] } else { &content["Parameters"] };
    let (ahost, aport) = parse_target(allowed);
    let port = resolve(&props["portNumber"], &content["Parameters"]);
    let host = props.get("host").and_then(|h| resolve(h, &content["Parameters"])).unwrap_or_default();
    let ptype = props.get("type").and_then(|h| resolve(h, &content["Parameters"])).unwrap_or_default();
    let _ = params;
    println!("   decision input: document={} sessionType={stype:?} host={host:?} port={port:?} type={ptype:?}", content["DocumentName"]);
    let refuse = |why: String| -> Option<(&'static str, Value)> {
        println!("   REFUSING session {sid}: {why}");
        if std::env::var("OWN_REFUSE_VIA_DATACHANNEL").is_ok() { let (c, sid2) = (c.clone(), sid.clone()); let inst = reg.instance_id.clone(); tokio::spawn(async move { if let Err(e) = refuse_on_datachannel(&inst, &c, &sid2).await { println!("[{sid2}] refuse-on-datachannel failed: {e}"); } }); }
        Some(("agent_task_complete", json!({"SchemaVersion":1,"TaskId":if std::env::var("OWN_REFUSE_TASKID_FULL").is_ok() { task_id.clone() } else { sid.clone() },"Topic":"agent_task_complete","FinalTaskStatus":"Failed","IsRoutingFailure":false,"AwsAccountId":"","InstanceId":reg.instance_id,"Output":why,"S3Bucket":"","S3UrlSuffix":"","CwlGroup":"","CwlStream":"","RetryNumber":0})))
    };
    if stype != "Port" { return refuse(format!("only Port sessions are served, got {stype:?}")); }
    if !host.is_empty() && host != ahost && host != "localhost" { return refuse(format!("host {host} not allowed")); }
    if port.as_deref() != Some(&aport.to_string()) { return refuse(format!("port {port:?} not allowed")); }
    let lport = props.get("localPortNumber").and_then(|h| resolve(h, &content["Parameters"])).unwrap_or_default();
    let hs_props = json!({"portNumber":port,"localPortNumber":lport,"type":ptype});
    let (reg, c, allowed) = (reg.clone(), c.clone(), allowed.to_string());
    tokio::spawn(async move { if let Err(e) = data_channel(&reg, &c, &sid, &allowed, &ptype, hs_props).await { println!("[{sid}] data channel ended: {e}"); } });
    None
}

fn mux_supported(agent_version: &str) -> bool { // plugin: smux only if agent > 3.0.196.0 (four numeric parts)
    let p: Vec<u32> = agent_version.split('.').filter_map(|x| x.parse().ok()).collect();
    p.len() == 4 && p > vec![3, 0, 196, 0]
}

enum Ev { ToClient(u32, Vec<u8>), Fin(u32), Basic(Vec<u8>), BasicEof }
fn envn(k: &str, d: usize) -> usize { std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d) }

// RATE PROTOTYPE additions over own-agent: payload size (OWN_PAYLOAD, default 1024), coalescing of output into full messages,
// a bound on unacknowledged bytes (OWN_WINDOW_BYTES, default 4 MiB; stops reading the local socket), a resend of every message
// unacknowledged for more than 1 s (every 100 ms tick, at most 64), optional delayed/batched acknowledgements (OWN_ACK_MS).
struct Stats { acks: u64, in_msgs: u64, last: (u64, u64, i64), frames: u64, acks_sent: u64 }
struct Out { ws_tx: Vec<Vec<u8>>, seq: i64, unacked: BTreeMap<i64, (Vec<u8>, Instant, u32)>, unacked_bytes: usize, max_acked: i64, forgotten: u64, paused: bool, payload: usize, acc: Vec<u8>, ack_q: Vec<Vec<u8>>, ack_delay: bool }
impl Out {
    fn emit(&mut self, ptype: u32, ch: &[u8]) {
        let flags = if self.seq == 0 { 1 } else { 0 };
        let f = serialize("output_stream_data", self.seq, flags, new_id(), ptype, ch);
        self.unacked_bytes += ch.len();
        self.unacked.insert(self.seq, (f.clone(), Instant::now(), 0));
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

async fn data_channel(reg: &Reg, c: &SharedCreds, sid: &str, allowed: &str, ptype: &str, hs_props: Value) -> Result<(), String> {
    println!("[{sid}] == data channel");
    let client_id = uuid::Uuid::new_v4().to_string();
    println!("[{sid}] -> CreateDataChannel");
    let token = create_channel("data-channel", sid, json!({"MessageSchemaVersion":"1.0","RequestId":uuid::Uuid::new_v4().to_string(),"ClientId":client_id}), &creds(c)).await?;
    let mut ws = open_ws(&format!("/v1/data-channel/{sid}"), "role=publish_subscribe", &creds(c)).await?;
    let open = json!({"MessageSchemaVersion":"1.0","RequestId":uuid::Uuid::new_v4().to_string(),"TokenValue":token,"ClientInstanceId":reg.instance_id,"ClientId":client_id});
    ws.send(Message::Text(open.to_string())).await.map_err(|e| e.to_string())?;
    println!("[{sid}] -> OpenDataChannel sent");
    let (mut ws_sink, mut ws_stream) = ws.split();
    let (wtx, mut wrx) = mpsc::unbounded_channel::<Vec<Message>>();
    tokio::spawn(async move { while let Some(batch) = wrx.recv().await { for m in batch { if ws_sink.feed(m).await.is_err() { return } } if ws_sink.flush().await.is_err() { return } } });
    let ack_ms = envn("OWN_ACK_MS", 0);
    let window = envn("OWN_WINDOW_BYTES", 4 << 20);
    let mut out = Out { ws_tx: vec![], seq: 0, unacked: BTreeMap::new(), unacked_bytes: 0, max_acked: -1, forgotten: 0, paused: false, payload: envn("OWN_PAYLOAD", 1024), acc: vec![], ack_q: vec![], ack_delay: ack_ms > 0 };
    println!("[{sid}] payload {} window {window} ack_ms {ack_ms}", out.payload);
    let mut resend = tokio::time::interval(Duration::from_millis(100));
    let mut stats = Stats { acks: 0, in_msgs: 0, last: (0, 0, 0), frames: 0, acks_sent: 0 };
    let mut statt = tokio::time::interval(Duration::from_secs(1));
    let want_stats = std::env::var("OWN_STATS").is_ok();
    let rto_ms = envn("OWN_RTO_MS", 500); let resend_batch = envn("OWN_RESEND_BATCH", 256);
    let rate = envn("OWN_RATE_BPS", 0) as f64; let burst = envn("OWN_BURST_BYTES", 65536) as f64;
    let mut tokens = burst; let mut tokt = tokio::time::interval(Duration::from_millis(10));
    let mut ackt = tokio::time::interval(Duration::from_millis(ack_ms.max(1) as u64));
    let state = json!({"SchemaVersion":1,"SessionState":"Connected","SessionId":sid});
    out.ws_tx.push(serialize("agent_session_state", 0, 3, new_id(), 0, state.to_string().as_bytes()));
    let hv = std::env::var("OWN_HANDSHAKE_VERSION").unwrap_or(ssm::agent_version());
    let mux = mux_supported(&hv) && ptype == "LocalPortForwarding";
    println!("[{sid}] -> agent_session_state Connected; handshake request AgentVersion={hv} type={ptype:?} => {}", if mux { "smux" } else { "basic (no smux)" });
    let hs = json!({"AgentVersion":hv,"RequestedClientActions":[{"ActionType":"SessionType","ActionParameters":{"SessionType":"Port","Properties":hs_props}}]});
    out.stream(5, hs.to_string().as_bytes());

    let (ev_tx, mut ev_rx) = mpsc::channel::<Ev>(64);
    let mut expect: i64 = 0;
    let mut early: BTreeMap<i64, Msg> = BTreeMap::new();
    let mut handshake_done = false;
    let mut buf: Vec<u8> = vec![]; // smux parser
    let mut streams: HashMap<u32, mpsc::UnboundedSender<Option<Vec<u8>>>> = HashMap::new();
    let mut basic: Option<mpsc::UnboundedSender<Option<Vec<u8>>>> = None;
    let mut ping = tokio::time::interval(Duration::from_secs(54));
    let (ahost, aport) = parse_target(allowed);
    let target = format!("{ahost}:{aport}"); // the ONLY address this agent ever dials
    loop {
        out.flush_partial();
        if !out.ws_tx.is_empty() { let b: Vec<Message> = out.ws_tx.drain(..).map(Message::Binary).collect(); wtx.send(b).map_err(|e| e.to_string())?; }
        tokio::select! {
            _ = ping.tick() => { wtx.send(vec![Message::Ping(vec![])]).map_err(|e| e.to_string())?; }
            _ = tokt.tick(), if rate > 0.0 => { tokens = (tokens + rate / 100.0).min(burst); }
            _ = ackt.tick(), if ack_ms > 0 => { let q = std::mem::take(&mut out.ack_q); out.ws_tx.extend(q); }
            _ = statt.tick(), if want_stats => { println!("[{sid}] {} stats sent_msgs={} (+{}) acks={} (+{}) in_msgs={} (+{}) unacked={} min_unacked={:?} unacked_bytes={} max_acked={} forgotten={} paused={} frames_in={}", chrono::Utc::now().format("%H:%M:%S"), out.seq, out.seq - stats.last.2, stats.acks, stats.acks - stats.last.0, stats.in_msgs, stats.in_msgs - stats.last.1, out.unacked.len(), out.unacked.keys().next(), out.unacked_bytes, out.max_acked, out.forgotten, out.paused, stats.frames); stats.last = (stats.acks, stats.in_msgs, out.seq); }
            _ = resend.tick() => { if !out.paused { let now = Instant::now(); let mut n = 0; let mut drop_: Vec<i64> = vec![]; for (k, (f, t, c)) in out.unacked.iter_mut() { if now.duration_since(*t) > Duration::from_millis(rto_ms as u64) { if *c >= 3 { drop_.push(*k); continue } out.ws_tx.push(f.clone()); *t = now; *c += 1; n += 1; if n >= resend_batch { break } } } for k in drop_ { if let Some((f, _, _)) = out.unacked.remove(&k) { out.unacked_bytes -= f.len() - 120; out.forgotten += 1; } } if want_stats && n > 0 { println!("[{sid}] resent {n}"); } } }
            Some(ev) = ev_rx.recv(), if (((out.seq - 1 - out.max_acked).max(0) as usize) * out.payload) < window && (rate == 0.0 || tokens > 0.0) => {
                let mut evs = vec![ev];
                while evs.len() < 64 { match ev_rx.recv().now_or_never() { Some(Some(e)) => evs.push(e), _ => break } }
                for ev in evs { match ev {
                Ev::ToClient(id, d) => { tokens -= d.len() as f64; for ch in d.chunks(32768) { out.stream(1, &frame(2, id, ch)); } }
                Ev::Fin(id) => { out.stream(1, &frame(1, id, &[])); streams.remove(&id); }
                Ev::Basic(d) => out.stream(1, &d),
                Ev::BasicEof => { println!("[{sid}] local connection closed"); basic = None; }
                } }
            },
            m = ws_stream.next() => {
              let mut batch = vec![m.ok_or("ws closed")?.map_err(|e| e.to_string())?];
              while batch.len() < 128 { match ws_stream.next().now_or_never() { Some(Some(Ok(m))) => batch.push(m), _ => break } }
              for m in batch {
                stats.frames += 1;
                let b = match m { Message::Binary(b) => b, Message::Close(f) => return Err(format!("close frame {f:?}")), Message::Text(t) => { println!("[{sid}] <- text {t}"); continue } _ => continue };
                let msg = match parse(&b) { Ok(m) => m, Err(e) => { println!("[{sid}] bad frame {e}"); continue } };
                match msg.mtype.as_str() {
                    "acknowledge" => {
                        if let Ok(v) = serde_json::from_slice::<Value>(&msg.payload) { if let Some(n) = v["AcknowledgedMessageSequenceNumber"].as_i64() { if v["AcknowledgedMessageType"] == "output_stream_data" { stats.acks += 1; if n > out.max_acked { out.max_acked = n } if let Some((f, _, _)) = out.unacked.remove(&n) { out.unacked_bytes -= f.len() - 120; } } } }
                    }
                    "channel_closed" => { println!("[{sid}] {} <- channel_closed {}", chrono::Utc::now().format("%H:%M:%S%.3f"), String::from_utf8_lossy(&msg.payload)); return Ok(()) }
                    "pause_publication" => { println!("[{sid}] {} <- pause_publication (sent_msgs={} max_acked={})", chrono::Utc::now().format("%H:%M:%S%.3f"), out.seq, out.max_acked); out.paused = true }
                    "start_publication" => { println!("[{sid}] {} <- start_publication: resending {} unacked (sent_msgs={} max_acked={})", chrono::Utc::now().format("%H:%M:%S%.3f"), out.unacked.len(), out.seq, out.max_acked); out.paused = false; let now = Instant::now(); for (f, t, _) in out.unacked.values_mut() { out.ws_tx.push(f.clone()); *t = now; } }
                    "input_stream_data" => {
                        stats.in_msgs += 1;
                        if msg.seq < expect { out.ack(&msg); continue }
                        early.insert(msg.seq, msg);
                        let pend: Vec<_> = early.values().map(|m| (m.id, m.seq, m.mtype.clone())).collect();
                        while let Some(m) = early.remove(&expect) {
                            expect += 1;
                            out.ack(&m);
                            match m.ptype {
                                6 => {
                                    println!("[{sid}] <- HandshakeResponse {}", String::from_utf8_lossy(&m.payload));
                                    out.stream(7, json!({"HandshakeTimeToComplete":100000000i64,"CustomerMessage":""}).to_string().as_bytes());
                                    handshake_done = true;
                                    println!("[{sid}] -> HandshakeComplete");
                                }
                                1 if !handshake_done => println!("[{sid}] dropped output before handshake complete"),
                                1 if mux => {
                                    buf.extend_from_slice(&m.payload);
                                    while buf.len() >= 8 {
                                        let (cmd, len, id) = (buf[1], u16::from_le_bytes([buf[2], buf[3]]) as usize, u32::from_le_bytes(buf[4..8].try_into().unwrap()));
                                        if buf.len() < 8 + len { break }
                                        let data: Vec<u8> = buf[8..8 + len].to_vec(); buf.drain(..8 + len);
                                        match cmd {
                                            0 => { println!("[{sid}] smux SYN stream {id}: dialing {target}"); streams.insert(id, dial(&target, ev_tx.clone(), Some(id)).await); }
                                            2 => if let Some(s) = streams.get(&id) { s.send(Some(data)).ok(); },
                                            1 => if let Some(s) = streams.remove(&id) { println!("[{sid}] smux FIN stream {id}"); s.send(None).ok(); },
                                            3 => {}
                                            x => println!("[{sid}] smux unknown cmd {x}"),
                                        }
                                    }
                                }
                                1 => { // basic mode: bytes go to the one local connection, dialled on demand
                                    if basic.is_none() { println!("[{sid}] basic mode: dialing {target}"); basic = Some(dial(&target, ev_tx.clone(), None).await); }
                                    basic.as_ref().unwrap().send(Some(m.payload.clone())).ok();
                                }
                                10 => { let f = u32::from_be_bytes(m.payload[..4].try_into().unwrap_or([0; 4])); println!("[{sid}] <- flag {f}"); if f == 1 { if let Some(b) = basic.take() { b.send(None).ok(); } } if f == 2 { return Ok(()) } }
                                t => println!("[{sid}] <- stream data payload type {t}: {} bytes", m.payload.len()),
                            }
                        }
                        for (id, seq, t) in pend { if seq >= expect { out.ack(&Msg { mtype: t, seq, flags: 0, id, ptype: 0, payload: vec![] }); } }
                    }
                    t => println!("[{sid}] <- unexpected {t}"),
                }
              }
            }
        }
    }
}

fn frame(cmd: u8, id: u32, d: &[u8]) -> Vec<u8> {
    let mut v = vec![1, cmd]; v.extend_from_slice(&(d.len() as u16).to_le_bytes()); v.extend_from_slice(&id.to_le_bytes()); v.extend_from_slice(d); v
}

/// Dial the allowed target; returns the sender for bytes to write (None = close write side).
async fn dial(target: &str, ev: mpsc::Sender<Ev>, id: Option<u32>) -> mpsc::UnboundedSender<Option<Vec<u8>>> {
    let (tx, mut rx) = mpsc::unbounded_channel::<Option<Vec<u8>>>();
    match TcpStream::connect(target).await {
        Ok(s) => {
            let (mut r, mut w) = s.into_split();
            tokio::spawn(async move { while let Some(Some(d)) = rx.recv().await { if w.write_all(&d).await.is_err() { break } } let _ = w.shutdown().await; });
            tokio::spawn(async move {
                let mut b = vec![0u8; 65536];
                loop { match r.read(&mut b).await { Ok(n) if n > 0 => { if ev.send(match id { Some(i) => Ev::ToClient(i, b[..n].to_vec()), None => Ev::Basic(b[..n].to_vec()) }).await.is_err() { break } } _ => break } }
                ev.send(match id { Some(i) => Ev::Fin(i), None => Ev::BasicEof }).await.ok();
            });
        }
        Err(e) => { println!("dial {target} failed: {e}"); ev.send(match id { Some(i) => Ev::Fin(i), None => Ev::BasicEof }).await.ok(); }
    }
    tx
}

/// Variant for step 5: open the data channel anyway, say Connected then Terminating, close.
async fn refuse_on_datachannel(inst: &str, c: &SharedCreds, sid: &str) -> Result<(), String> {
    let client_id = uuid::Uuid::new_v4().to_string();
    let token = create_channel("data-channel", sid, json!({"MessageSchemaVersion":"1.0","RequestId":uuid::Uuid::new_v4().to_string(),"ClientId":client_id}), &creds(c)).await?;
    let mut ws = open_ws(&format!("/v1/data-channel/{sid}"), "role=publish_subscribe", &creds(c)).await?;
    ws.send(Message::Text(json!({"MessageSchemaVersion":"1.0","RequestId":uuid::Uuid::new_v4().to_string(),"TokenValue":token,"ClientInstanceId":inst,"ClientId":client_id}).to_string())).await.map_err(|e| e.to_string())?;
    for st in ["Connected", "Terminating"] {
        ws.send(Message::Binary(serialize("agent_session_state", 0, 3, new_id(), 0, json!({"SchemaVersion":1,"SessionState":st,"SessionId":sid}).to_string().as_bytes()))).await.map_err(|e| e.to_string())?;
        println!("[{sid}] -> agent_session_state {st}");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let _ = ws.close(None).await;
    Ok(())
}
