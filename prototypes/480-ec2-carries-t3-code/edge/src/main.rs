//! PROTOTYPE (#480): #479's edge on a stopped EC2 machine. Changed: a public name leads to a tunnel
//! and a service, and `/__health` answers once a session to the device carries a request.
mod shared;
use std::{collections::HashMap, convert::Infallible, net::SocketAddr, sync::Arc, sync::atomic::{AtomicI64, AtomicU64, Ordering::Relaxed}};

use bytes::Bytes;
use shared::{Edge, Forward, Framing, Head, Local, Tunnel, Verdict, for_app, for_visitor, millis};
use http::{Request, Response, StatusCode, Version, header};
use http_body_util::{BodyExt, Empty, Full, combinators::BoxBody};
use hyper::{body::Incoming, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::{io::copy_bidirectional, net::TcpListener, time::timeout};

type Body = BoxBody<Bytes, hyper::Error>;

fn full(status: u16, text: &str) -> Response<Body> {
    Response::builder().status(status).body(Full::new(Bytes::from(format!("{text}\n"))).map_err(|e| match e {}).boxed()).unwrap()
}

fn answer(l: Local) -> Response<Body> {
    let mut r = Response::builder().status(l.status);
    for (n, v) in l.headers {
        r = r.header(n, v);
    }
    r.body(Full::new(l.body).map_err(|e| match e {}).boxed()).unwrap()
}

static REQUESTS: AtomicU64 = AtomicU64::new(0);
static ERRORS: AtomicU64 = AtomicU64::new(0);
static CONNS: AtomicI64 = AtomicI64::new(0);
static PEAK: AtomicI64 = AtomicI64::new(0);
static UPGRADED: AtomicI64 = AtomicI64::new(0);

/// EDGE_HOSTS="t3.example.com=desk/t3 probe.example.com=desk/probe", EDGE_BROKER, PROTO_SECRET.
#[tokio::main]
async fn main() {
    let env = |n: &str| std::env::var(n).unwrap_or_else(|_| panic!("{n} is not set"));
    let hosts: HashMap<_, _> = env("EDGE_HOSTS")
        .split_whitespace()
        .map(|p| {
            let (h, s) = p.split_once('=').unwrap();
            (h.to_owned(), shared::Service { name: s.to_owned(), audience: shared::Audience::All })
        })
        .collect();
    let secret: Arc<str> = env("PROTO_SECRET").into();
    assert!(secret.len() >= 32);
    let tunnel = Tunnel::new(&env("EDGE_BROKER"));
    let edge = Arc::new(Edge::new(hosts, "signin.invalid".into(), String::new(), tunnel));
    let listener = TcpListener::bind(("0.0.0.0", 80)).await.unwrap();
    log(&format!("edge listening, uptime {:.3}", uptime()));
    STARTED.set(uptime()).ok();
    // A stop of the machine sends SIGTERM: end the sessions, or they stay live until the agent gives up on them.
    let stopping = edge.clone();
    tokio::spawn(async move {
        use tokio::signal::unix::{SignalKind, signal};
        signal(SignalKind::terminate()).expect("SIGTERM").recv().await;
        log("SIGTERM: closing the sessions");
        let _ = timeout(std::time::Duration::from_secs(10), stopping.tunnel.close()).await;
        log("closed");
        std::process::exit(0);
    });
    loop {
        let Ok((tcp, peer)) = listener.accept().await else { continue };
        let (edge, secret) = (edge.clone(), secret.clone());
        tokio::spawn(async move {
            let now = CONNS.fetch_add(1, Relaxed) + 1;
            PEAK.fetch_max(now, Relaxed);
            let service = service_fn(move |req| handle(edge.clone(), secret.clone(), peer, req));
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(std::time::Duration::from_secs(70))
                .max_buf_size(64 * 1024)
                .serve_connection(TokioIo::new(tcp), service)
                .with_upgrades()
                .await;
            CONNS.fetch_sub(1, Relaxed);
        });
    }
}

fn stats() -> String {
    let mem = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kb = |n: &str| mem.lines().find_map(|l| l.strip_prefix(n)).and_then(|v| v.split_whitespace().next()).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let cpu: Vec<u64> = std::fs::read_to_string("/proc/stat").unwrap_or_default().lines().next().unwrap_or("").split_whitespace().skip(1).filter_map(|v| v.parse().ok()).collect();
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let rss = status.lines().find_map(|l| l.strip_prefix("VmRSS:")).and_then(|v| v.split_whitespace().next()).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    serde_json::json!({
        "requests": REQUESTS.load(Relaxed), "errors": ERRORS.load(Relaxed), "conns": CONNS.load(Relaxed), "peakConns": PEAK.load(Relaxed), "upgraded": UPGRADED.load(Relaxed),
        "edgeRssKB": rss, "memTotalMB": kb("MemTotal:") >> 10, "memAvailMB": kb("MemAvailable:") >> 10,
        "cpuBusy": cpu.get(0).unwrap_or(&0) + cpu.get(1).unwrap_or(&0) + cpu.get(2).unwrap_or(&0) + cpu.get(5).unwrap_or(&0) + cpu.get(6).unwrap_or(&0),
        "cpuAll": cpu.iter().take(8).sum::<u64>(),
    })
    .to_string()
}

/// What the CloudFront function said of how it found this MicroVM goes back on the answer.
async fn handle(edge: Arc<Edge>, secret: Arc<str>, peer: SocketAddr, mut req: Request<Incoming>) -> Result<Response<Body>, Infallible> {
    let how = req.headers_mut().remove("x-proto-how");
    let mut r = handle_inner(edge, secret, peer, req).await?;
    if let Some(v) = how {
        r.headers_mut().insert("x-proto-how", v);
    }
    Ok(r)
}

async fn handle_inner(edge: Arc<Edge>, secret: Arc<str>, peer: SocketAddr, mut req: Request<Incoming>) -> Result<Response<Body>, Infallible> {
    let h = req.headers_mut();
    if h.get("x-proto-secret").is_none_or(|v| v.as_bytes() != secret.as_bytes()) {
        return Ok(full(403, "no"));
    }
    // the secret, the MicroVM's token and the function's own headers never go on to the app
    for n in ["x-proto-secret"] {
        h.remove(n);
    }
    let cookies: Vec<String> = h.get_all(header::COOKIE).iter().flat_map(|v| v.to_str().unwrap_or("").split(';').map(|p| p.trim().to_owned()).collect::<Vec<_>>()).filter(|p| !p.is_empty() && !p.starts_with("__Host-proto480=") && !p.starts_with("__Host-zt-awake=")).collect();
    h.remove(header::COOKIE);
    if !cookies.is_empty() {
        if let Ok(v) = cookies.join("; ").parse() {
            h.insert(header::COOKIE, v);
        }
    }
    if let Some(host) = h.remove("x-proto-host") {
        h.insert(header::HOST, host);
    }
    if req.uri().path() == "/__stats" {
        return Ok(full(200, &stats()));
    }
    if req.uri().path() == "/__health" {
        return Ok(health(&edge, &req).await);
    }
    REQUESTS.fetch_add(1, Relaxed);
    let verdict = {
        let head = Head {
            method: req.method().as_str(),
            authority: req.uri().authority().map(|a| a.as_str()),
            target: req.uri().path_and_query().map_or("/", |p| p.as_str()),
            headers: req.headers(),
            peer: peer.ip(),
        };
        edge.check(&head)
    };
    Ok(match verdict {
        Verdict::Local(l) => answer(l),
        Verdict::SignIn => match http_body_util::Limited::new(req.into_body(), 4096).collect().await {
            Ok(b) => answer(edge.sign_in(&b.to_bytes())),
            Err(_) => full(413, "too much"),
        },
        Verdict::Forward(f) => {
            let on_visitor = hyper::upgrade::on(&mut req);
            proxy(&edge, f, req, on_visitor).await.unwrap_or_else(|(s, t)| {
                ERRORS.fetch_add(1, Relaxed);
                log(&format!("{s} {t}"));
                full(s, t)
            })
        }
    })
}

static STARTED: std::sync::OnceLock<f64> = std::sync::OnceLock::new();

pub fn uptime() -> f64 {
    std::fs::read_to_string("/proc/uptime").ok().and_then(|s| s.split(' ').next().and_then(|v| v.parse().ok())).unwrap_or(0.0)
}

pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64()
}

pub fn log(s: &str) {
    println!("{:.3} {s}", now());
}

/// Opens a stream to the tunnel of the request's name: the edge "answers" once the device does.
async fn health(edge: &Edge, req: &Request<Incoming>) -> Response<Body> {
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    let Some(service) = edge.hosts.get(host) else { return full(404, "no such name") };
    let asked = uptime();
    let ok = timeout(std::time::Duration::from_secs(25), edge.tunnel.open(&service.name, &shared::CancellationToken::new())).await;
    if !matches!(ok, Ok(Ok(_))) {
        return full(502, "no tunnel yet");
    }
    full(200, &serde_json::json!({ "now": now(), "uptime": uptime(), "started": STARTED.get(), "asked": asked, "openMs": ((uptime() - asked) * 1000.0).round() }).to_string())
}

async fn proxy(edge: &Edge, f: Forward, req: Request<Incoming>, on_visitor: hyper::upgrade::OnUpgrade) -> Result<Response<Body>, (u16, &'static str)> {
    let (mut parts, body) = req.into_parts();
    parts.headers = for_app(&parts.headers, &f, Framing::Drop);
    let wants_upgrade = parts.headers.contains_key(header::UPGRADE);
    let mut up = Request::builder().method(parts.method).uri(parts.uri.path_and_query().map_or("/", |p| p.as_str())).version(Version::HTTP_11);
    *up.headers_mut().unwrap() = parts.headers;
    let up = up.body(body).map_err(|_| (400, "bad request"))?;

    let stream = timeout(millis("EDGE_CONNECT_TIMEOUT_MS", 25_000), edge.tunnel.open(&f.service, &f.cancel))
        .await
        .map_err(|_| (504, "the tunnel is slow"))?
        .map_err(|_| (502, "the tunnel is down"))?;
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|_| (502, "handshake"))?;
    tokio::spawn(conn.with_upgrades());
    let mut resp = timeout(millis("EDGE_RESPONSE_TIMEOUT_MS", 50_000), sender.send_request(up))
        .await
        .map_err(|_| (504, "the app is slow"))?
        .map_err(|_| (502, "the app broke the exchange"))?;

    let upgraded = wants_upgrade && resp.status() == StatusCode::SWITCHING_PROTOCOLS;
    let on_app = upgraded.then(|| hyper::upgrade::on(&mut resp));
    let (mut head, body) = resp.into_parts();
    head.headers = for_visitor(&head.headers, Framing::Drop, upgraded);
    if let Some(on_app) = on_app {
        tokio::spawn(async move {
            if let (Ok(v), Ok(a)) = (on_visitor.await, on_app.await) {
                UPGRADED.fetch_add(1, Relaxed);
                let _ = copy_bidirectional(&mut TokioIo::new(v), &mut TokioIo::new(a)).await;
                UPGRADED.fetch_sub(1, Relaxed);
            }
        });
        return Ok(Response::from_parts(head, Empty::new().map_err(|e| match e {}).boxed()));
    }
    Ok(Response::from_parts(head, body.boxed()))
}
