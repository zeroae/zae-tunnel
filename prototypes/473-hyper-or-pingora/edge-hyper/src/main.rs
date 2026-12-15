//! PROTOTYPE (#473), edge A: hyper 1.x serves the visitor, and is the client over the stream.
use std::{convert::Infallible, net::SocketAddr, sync::Arc};

use bytes::Bytes;
use edge_shared::{Edge, Forward, Framing, Head, Local, Tunnel, Verdict, for_app, for_visitor, millis};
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

#[tokio::main]
async fn main() {
    let (broker, token, port, hosts, signin, public) = edge_shared::parse_args();
    let edge = Arc::new(Edge::new(hosts, signin, public, Tunnel::new(&broker, token)));
    edge_shared::control(edge.clone());
    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    println!("edge listening {}", listener.local_addr().unwrap());
    let header_timeout = millis("EDGE_HEADER_TIMEOUT_MS", 10_000);
    loop {
        let Ok((tcp, peer)) = listener.accept().await else { continue };
        let edge = edge.clone();
        tokio::spawn(async move {
            let service = service_fn(move |req| handle(edge.clone(), peer, req));
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(header_timeout)
                .max_buf_size(16 * 1024)
                .serve_connection(TokioIo::new(tcp), service)
                .with_upgrades()
                .await;
        });
    }
}

async fn handle(edge: Arc<Edge>, peer: SocketAddr, mut req: Request<Incoming>) -> Result<Response<Body>, Infallible> {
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
            proxy(&edge, f, req, on_visitor).await.unwrap_or_else(|(s, t)| full(s, t))
        }
    })
}

async fn proxy(edge: &Edge, f: Forward, req: Request<Incoming>, on_visitor: hyper::upgrade::OnUpgrade) -> Result<Response<Body>, (u16, &'static str)> {
    let (mut parts, body) = req.into_parts();
    parts.headers = for_app(&parts.headers, &f, Framing::Drop);
    let wants_upgrade = parts.headers.contains_key(header::UPGRADE);
    let mut up = Request::builder().method(parts.method).uri(parts.uri.path_and_query().map_or("/", |p| p.as_str())).version(Version::HTTP_11);
    *up.headers_mut().unwrap() = parts.headers;
    let up = up.body(body).map_err(|_| (400, "bad request"))?;

    let stream = timeout(millis("EDGE_CONNECT_TIMEOUT_MS", 5_000), edge.tunnel.open(&f.service, &f.cancel))
        .await
        .map_err(|_| (504, "the tunnel is slow"))?
        .map_err(|_| (502, "the tunnel is down"))?;
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(|_| (502, "handshake"))?;
    tokio::spawn(conn.with_upgrades());
    let mut resp = timeout(millis("EDGE_RESPONSE_TIMEOUT_MS", 30_000), sender.send_request(up))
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
                let _ = copy_bidirectional(&mut TokioIo::new(v), &mut TokioIo::new(a)).await;
            }
        });
        return Ok(Response::from_parts(head, Empty::new().map_err(|e| match e {}).boxed()));
    }
    Ok(Response::from_parts(head, body.boxed()))
}
