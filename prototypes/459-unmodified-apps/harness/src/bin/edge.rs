//! PROTOTYPE (#459), way B: a small reverse proxy that is a client of the tunnel. It takes
//! HTTPS from a browser (hyper, rustls), opens one stream through `zae-tunnel-client` for each
//! request, and speaks to the app over it with `zae-tunnel-http`'s `Exchange` (HTTP) and
//! `WebSocket` (WebSockets). No retries, no timers, no health checks: the least that carries.
//!
//!   edge <broker> <token> <port> <cert.pem> <key.pem> [--rewrite <host:port>] <public-host>=<service>...
use std::{convert::Infallible, io, net::SocketAddr, sync::Arc};

use bytes::{Buf, Bytes};
use futures_util::{SinkExt, StreamExt, stream};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, header};
use http_body_util::{BodyExt, StreamBody, combinators::BoxBody};
use hyper::{body::{Frame, Incoming}, service::service_fn, upgrade};
use hyper_util::rt::TokioIo;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, split},
    net::TcpListener,
    sync::{mpsc, oneshot},
};
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message as Wire, handshake::derive_accept_key, protocol::Role},
};
use zae_tunnel_client::{AccessToken, Client};
use zae_tunnel_http::{Event, Exchange, Message, RequestBody, WebSocket, WebSocketEvent};
use zae_tunnel_native::driver::random;

type Body = BoxBody<Bytes, Infallible>;

struct Edge {
    client: Client,
    /// public host -> service of the tunnel `home`
    hosts: Vec<(String, String, String)>,
    /// What the Host (and Origin) the app sees are, if the proxy rewrites them.
    rewrite: bool,
    /// With `--rewrite-host`, only the Host is rewritten, and the Origin goes as the browser sent it.
    host_only: bool,
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let token = args[1].clone();
    let client = Client::new(&args[0], move || {
        std::future::ready(Ok(AccessToken::new(token.clone())))
    })
    .unwrap();
    let port: u16 = args[2].parse().unwrap();
    let certs: Vec<CertificateDer> = CertificateDer::pem_file_iter(&args[3]).unwrap().map(|c| c.unwrap()).collect();
    let key = PrivateKeyDer::from_pem_file(&args[4]).unwrap();
    let mut rewrite = false;
    let mut host_only = false;
    let mut hosts = Vec::new();
    let mut rest = args[5..].iter();
    while let Some(arg) = rest.next() {
        if arg == "--rewrite-host" {
            rewrite = true;
            host_only = true;
        } else if arg == "--rewrite" {
            rewrite = true;
        } else if let Some((host, service)) = arg.split_once('=') {
            let (service, own) = service.split_once('@').unwrap();
            hosts.push((host.to_owned(), service.to_owned(), format!("127.0.0.1:{own}")));
        }
    }
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .unwrap();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let edge = Arc::new(Edge { client, hosts, rewrite, host_only });
    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    println!("edge listening {}", listener.local_addr().unwrap());
    loop {
        let Ok((tcp, peer)) = listener.accept().await else { continue };
        let (acceptor, edge) = (acceptor.clone(), edge.clone());
        tokio::spawn(async move {
            let Ok(tls) = acceptor.accept(tcp).await else { return };
            let service = service_fn(move |req| handle(edge.clone(), peer, req));
            let served = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(tls), service)
                .with_upgrades()
                .await;
            if let Err(error) = served {
                eprintln!("connection from {peer}: {error}");
            }
        });
    }
}

fn plain(status: u16, text: &str) -> Response<Body> {
    let body = http_body_util::Full::new(Bytes::from(text.to_owned())).map_err(|e| match e {});
    Response::builder().status(status).body(body.boxed()).unwrap()
}

const HOP: [&str; 9] = [
    "connection", "keep-alive", "proxy-connection", "transfer-encoding", "upgrade", "te",
    "trailer", "content-length", "expect",
];

/// The request's headers for the app: what the browser sent, less what frames a message,
/// with the public host passed on, or the app's own where the edge rewrites.
fn forwarded(edge: &Edge, own: &str, peer: SocketAddr, host: &str, from: &HeaderMap, websocket: bool) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (name, value) in from {
        let n = name.as_str();
        if HOP.contains(&n) || n == "host" {
            continue;
        }
        if websocket && (n.starts_with("sec-websocket-") ) {
            continue;
        }
        out.append(name.clone(), value.clone());
    }
    out.insert("x-forwarded-for", peer.ip().to_string().parse().unwrap());
    out.insert("x-forwarded-proto", HeaderValue::from_static("https"));
    out.insert("x-forwarded-host", host.parse().unwrap());
    if edge.rewrite && !edge.host_only {
        if out.contains_key(header::ORIGIN) {
            out.insert(header::ORIGIN, format!("http://{own}").parse().unwrap());
        }
        if let Some(referer) = out.get(header::REFERER).and_then(|r| r.to_str().ok()).map(str::to_owned) {
            let path = url::Url::parse(&referer).map(|u| u[url::Position::BeforePath..].to_owned()).unwrap_or_default();
            out.insert(header::REFERER, format!("http://{own}{path}").parse().unwrap());
        }
    }
    out
}

async fn handle(edge: Arc<Edge>, peer: SocketAddr, mut req: Request<Incoming>) -> Result<Response<Body>, Infallible> {
    let host_header = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("").to_owned();
    let bare = host_header.split(':').next().unwrap_or("").to_owned();
    let Some((_, service, own)) = edge.hosts.iter().find(|(h, _, _)| *h == bare) else {
        return Ok(plain(404, "no such public name\n"));
    };
    let (service, own) = (service.clone(), own.clone());
    let upstream_host = if edge.rewrite { own.clone() } else { host_header.clone() };
    let path = req.uri().path_and_query().map(|p| p.as_str().to_owned()).unwrap_or("/".into());
    let is_ws = req.headers().get(header::UPGRADE).is_some_and(|u| u.as_bytes().eq_ignore_ascii_case(b"websocket"));
    let headers = forwarded(&edge, &own, peer, &host_header, req.headers(), is_ws);
    let mut head = Request::builder().method(req.method().clone()).uri(format!("http://{upstream_host}{path}"));
    *head.headers_mut().unwrap() = headers;
    let head = head.header(header::HOST, upstream_host.as_str()).body(()).unwrap();

    let stream = match edge.client.connect("home", &service).await {
        Ok(s) => s,
        Err(error) => return Ok(plain(502, &format!("the tunnel: {error}\n"))),
    };

    if is_ws {
        let key = req.headers().get(header::SEC_WEBSOCKET_KEY).map(|k| k.as_bytes().to_vec());
        let protocols: Vec<String> = req.headers().get_all(header::SEC_WEBSOCKET_PROTOCOL).iter()
            .filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
        let Some(key) = key else { return Ok(plain(400, "no key\n")) };
        let wanted: Vec<&str> = protocols.iter().map(String::as_str).collect();
        let mut upstream = match WebSocket::new(&head, &wanted, random as fn(&mut [u8])) {
            Ok(w) => w,
            Err(e) => return Ok(plain(400, &format!("{e}\n"))),
        };
        let (mut read, mut write) = split(stream);
        // Open it first, so that the browser is told what the app said.
        let mut buf = vec![0u8; 16 * 1024];
        let opened = loop {
            while !upstream.to_send().is_empty() {
                let n = write.write(upstream.to_send()).await.unwrap_or(0);
                if n == 0 { return Ok(plain(502, "tunnel closed\n")); }
                upstream.sent(n);
            }
            match upstream.next_event() {
                Ok(Some(WebSocketEvent::Open { protocol })) => break protocol,
                Ok(Some(_)) => {}
                Ok(None) => {
                    let n = read.read(&mut buf).await.unwrap_or(0);
                    if n == 0 { upstream.receive_end(); } else { upstream.receive(&buf[..n]); }
                }
                Err(e) => return Ok(plain(502, &format!("the app refused the WebSocket: {e}\n"))),
            }
        };
        let on = upgrade::on(&mut req);
        tokio::spawn(async move {
            let Ok(upgraded) = on.await else { return };
            let browser = WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, None).await;
            relay(browser, upstream, read, write).await;
        });
        let mut response = Response::builder()
            .status(101)
            .header(header::UPGRADE, "websocket")
            .header(header::CONNECTION, "Upgrade")
            .header(header::SEC_WEBSOCKET_ACCEPT, derive_accept_key(&key));
        if let Some(p) = opened { response = response.header(header::SEC_WEBSOCKET_PROTOCOL, p); }
        return Ok(response.body(http_body_util::Empty::new().map_err(|e| match e {}).boxed()).unwrap());
    }

    // Plain HTTP over one stream.
    let kind = match (req.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()),
                      req.headers().contains_key(header::TRANSFER_ENCODING)) {
        (Some(0), _) if req.method() != Method::POST => RequestBody::None,
        (Some(n), _) => RequestBody::Length(n),
        (None, true) => RequestBody::Chunked,
        _ => RequestBody::None,
    };
    let Ok(exchange) = Exchange::new(&head, kind) else { return Ok(plain(400, "bad request\n")) };
    let (head_tx, head_rx) = oneshot::channel();
    let (body_tx, body_rx) = mpsc::channel::<Bytes>(4);
    let incoming = req.into_body();
    tokio::spawn(async move {
        if let Err(e) = exchange_loop(exchange, kind, stream, incoming, head_tx, body_tx).await {
            eprintln!("exchange: {e}");
        }
    });
    let Ok(head) = head_rx.await else { return Ok(plain(502, "the app said nothing\n")) };
    let mut response = Response::builder().status(head.status);
    for (name, value) in &head.headers {
        if !matches!(name.as_str(), "connection" | "keep-alive" | "transfer-encoding" | "upgrade") {
            response = response.header(name, value);
        }
    }
    let frames = stream::unfold(body_rx, |mut rx| async move {
        rx.recv().await.map(|b| (Ok::<_, Infallible>(Frame::data(b)), rx))
    });
    Ok(response.body(BodyExt::boxed(StreamBody::new(frames))).unwrap())
}

async fn exchange_loop(
    mut exchange: Exchange,
    kind: RequestBody,
    stream: zae_tunnel_client::Stream,
    mut incoming: Incoming,
    head_tx: oneshot::Sender<zae_tunnel_http::Response>,
    body_tx: mpsc::Sender<Bytes>,
) -> io::Result<()> {
    let (mut read, mut write) = split(stream);
    let mut head_tx = Some(head_tx);
    let mut pending = Bytes::new();
    let mut body_done = kind == RequestBody::None;
    let (mut buf, mut unread) = (vec![0u8; 32 * 1024], 0..0);
    loop {
        loop {
            while !pending.is_empty() {
                let n = exchange.write_body(&pending).map_err(io::Error::other)?;
                if n == 0 { break; }
                pending.advance(n);
            }
            if exchange.to_send().is_empty() { break; }
            let n = write.write(exchange.to_send()).await?;
            exchange.sent(n);
        }
        while let Some(event) = exchange.next_event().map_err(io::Error::other)? {
            match event {
                Event::Response(r) => { if let Some(tx) = head_tx.take() { let _ = tx.send(r); } }
                Event::Body(b) => { if body_tx.send(b).await.is_err() { return Ok(()); } }
                Event::End => return Ok(()),
            }
        }
        if unread.is_empty() {
            tokio::select! {
                n = read.read(&mut buf) => {
                    let n = n?;
                    if n == 0 { exchange.receive_end(); } else { unread = 0..n; }
                }
                frame = incoming.frame(), if pending.is_empty() && !body_done => match frame {
                    Some(Ok(f)) => { if let Ok(d) = f.into_data() { pending = d; } }
                    _ => { body_done = true; if kind == RequestBody::Chunked { exchange.finish_body().map_err(io::Error::other)?; } }
                },
            }
        }
        if !unread.is_empty() {
            unread.start += exchange.receive(&buf[unread.clone()]);
        }
    }
}

async fn relay(
    mut browser: WebSocketStream<TokioIo<upgrade::Upgraded>>,
    mut upstream: WebSocket<fn(&mut [u8])>,
    mut read: tokio::io::ReadHalf<zae_tunnel_client::Stream>,
    mut write: tokio::io::WriteHalf<zae_tunnel_client::Stream>,
) {
    let mut buf = vec![0u8; 32 * 1024];
    let mut unread = 0..0;
    let mut to_app: Option<Message> = None;
    loop {
        // Out to the app.
        if let Some(m) = to_app.take() {
            if let Err(zae_tunnel_http::SendError::Full(m)) = upstream.send(m) { to_app = Some(m); }
        }
        while !upstream.to_send().is_empty() {
            match write.write(upstream.to_send()).await { Ok(n) if n > 0 => upstream.sent(n), _ => return }
        }
        // From the app, to the browser.
        loop {
            match upstream.next_event() {
                Ok(Some(WebSocketEvent::Message(Message::Text(t)))) => { if browser.send(Wire::text(t)).await.is_err() { return; } }
                Ok(Some(WebSocketEvent::Message(Message::Binary(b)))) => { if browser.send(Wire::binary(b)).await.is_err() { return; } }
                Ok(Some(WebSocketEvent::Closed { .. })) | Err(_) => { let _ = browser.close(None).await; return; }
                Ok(Some(_)) => {}
                Ok(None) => break,
            }
        }
        if !unread.is_empty() {
            unread.start += upstream.receive(&buf[unread.clone()]);
            continue;
        }
        tokio::select! {
            n = read.read(&mut buf) => match n {
                Ok(0) | Err(_) => { upstream.receive_end(); unread = 0..0; }
                Ok(n) => unread = 0..n,
            },
            m = browser.next(), if to_app.is_none() => match m {
                Some(Ok(Wire::Text(t))) => to_app = Some(Message::Text(t.to_string())),
                Some(Ok(Wire::Binary(b))) => to_app = Some(Message::Binary(b.to_vec())),
                Some(Ok(Wire::Close(_))) | None | Some(Err(_)) => { let _ = upstream.close(Some((1000, ""))); loop { while !upstream.to_send().is_empty() { match write.write(upstream.to_send()).await { Ok(n) if n > 0 => upstream.sent(n), _ => return } } break; } return; }
                Some(Ok(_)) => {}
            },
        }
        let _: Option<HeaderName> = None;
    }
}
