//! PROTOTYPE (#473), edge B: Pingora (pingora-proxy 0.9.1) serves the visitor and proxies over
//! the stream through `custom_l4` and `VirtualSocketStream`.
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use async_trait::async_trait;
use bytes::Bytes;
use edge_shared::{CancellationToken, Edge, Forward, Framing, Guarded, Head, Local, Tunnel, Verdict, for_app, for_visitor, millis};
use pingora_core::{
    connectors::L4Connect,
    prelude::HttpPeer,
    protocols::l4::{
        socket::SocketAddr as L4Addr,
        stream::Stream,
        virt::{VirtualSockOpt, VirtualSocket, VirtualSocketStream},
    },
    server::{RunArgs, Server, configuration::ServerConf},
    upstreams::peer::{PeerOptions, Scheme},
};
use pingora_error::{Error, ErrorType, Result};
use pingora_proxy::{ProxyHttp, Session, http_proxy_service_with_name};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// The tunnel's stream as a virtual socket: the delegation is all of it.
#[derive(Debug)]
struct Tun(Guarded);

impl AsyncRead for Tun {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}
impl AsyncWrite for Tun {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}
impl VirtualSocket for Tun {
    fn set_socket_option(&self, _: VirtualSockOpt) -> std::io::Result<()> {
        Ok(())
    }
}

/// One for each request: it knows the service and the session that it is for.
#[derive(Debug)]
struct Connector {
    edge: Arc<Edge>,
    service: String,
    cancel: CancellationToken,
}

#[async_trait]
impl L4Connect for Connector {
    async fn connect(&self, _addr: &L4Addr) -> Result<Stream> {
        let open = self.edge.tunnel.open(&self.service, &self.cancel);
        // `connection_timeout` is not applied to a `custom_l4` connect: with EDGE_OWN=1 we time it
        let s = if self.edge.own() {
            tokio::time::timeout(millis("EDGE_CONNECT_TIMEOUT_MS", 5_000), open).await.map_err(|_| Error::explain(ErrorType::ConnectTimedout, "the tunnel is slow"))?
        } else {
            open.await
        };
        let s = s.map_err(|e| Error::because(ErrorType::ConnectError, "the tunnel", e))?;
        Ok(Stream::from(VirtualSocketStream::new(Box::new(Tun(s)))))
    }
}

struct Proxy {
    edge: Arc<Edge>,
}

#[derive(Default)]
struct Ctx {
    forward: Option<Forward>,
}

async fn answer(session: &mut Session, l: Local) -> Result<()> {
    let mut head = pingora_http::ResponseHeader::build(l.status, None)?;
    for (n, v) in l.headers {
        head.append_header(n, v)?;
    }
    head.insert_header("content-length", l.body.len().to_string())?;
    session.write_response_header(Box::new(head), false).await?;
    session.write_response_body(Some(l.body), true).await
}

#[async_trait]
impl ProxyHttp for Proxy {
    type CTX = Ctx;
    fn new_ctx(&self) -> Ctx {
        Ctx::default()
    }

    async fn request_filter(&self, session: &mut Session, ctx: &mut Ctx) -> Result<bool> {
        let verdict = {
            let req = session.req_header();
            let peer = session.client_addr().and_then(|a| a.as_inet()).map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |a| a.ip());
            let head = Head {
                method: req.method.as_str(),
                authority: req.uri.authority().map(|a| a.as_str()),
                target: req.uri.path_and_query().map_or("/", |p| p.as_str()),
                headers: &req.headers,
                peer,
            };
            self.edge.check(&head)
        };
        match verdict {
            Verdict::Local(l) => {
                answer(session, l).await?;
                Ok(true)
            }
            Verdict::SignIn => {
                let mut body = Vec::new();
                while let Some(b) = session.read_request_body().await? {
                    body.extend_from_slice(&b);
                    if body.len() > 4096 {
                        answer(session, Local { status: 413, headers: vec![], body: Bytes::from_static(b"too much\n") }).await?;
                        return Ok(true);
                    }
                }
                answer(session, self.edge.sign_in(&body)).await?;
                Ok(true)
            }
            Verdict::Forward(f) => {
                ctx.forward = Some(f);
                Ok(false)
            }
        }
    }

    async fn upstream_peer(&self, _session: &mut Session, ctx: &mut Ctx) -> Result<Box<HttpPeer>> {
        let f = ctx.forward.as_ref().unwrap();
        let mut options = PeerOptions::new();
        options.custom_l4 = Some(Arc::new(Connector { edge: self.edge.clone(), service: f.service.clone(), cancel: f.cancel.clone() }));
        options.connection_timeout = Some(millis("EDGE_CONNECT_TIMEOUT_MS", 5_000));
        options.read_timeout = Some(millis("EDGE_RESPONSE_TIMEOUT_MS", 30_000));
        Ok(Box::new(HttpPeer {
            _address: L4Addr::Inet(SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)), 80)),
            scheme: Scheme::HTTP,
            sni: String::new(),
            proxy: None,
            client_cert_key: None,
            // a pooled stream is for one service and one session alone
            group_key: {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                f.service.hash(&mut h);
                f.session.hash(&mut h);
                h.finish()
            },
            options,
        }))
    }

    async fn upstream_request_filter(&self, _session: &mut Session, req: &mut pingora_http::RequestHeader, ctx: &mut Ctx) -> Result<()> {
        // the header type has no way to give its map whole: out with every header, then in with the new
        let new = for_app(&req.headers, ctx.forward.as_ref().unwrap(), Framing::Keep);
        let old: Vec<_> = req.headers.keys().cloned().collect();
        for n in old {
            req.remove_header(&n);
        }
        for (n, v) in new.iter() {
            req.append_header(n.clone(), v.clone())?;
        }
        Ok(())
    }

    async fn response_filter(&self, _session: &mut Session, resp: &mut pingora_http::ResponseHeader, _ctx: &mut Ctx) -> Result<()> {
        let upgraded = resp.status.as_u16() == 101;
        let new = for_visitor(&resp.headers, Framing::Keep, upgraded);
        let old: Vec<_> = resp.headers.keys().cloned().collect();
        for n in old {
            resp.remove_header(&n);
        }
        for (n, v) in new.iter() {
            resp.append_header(n.clone(), v.clone())?;
        }
        Ok(())
    }
}

fn main() {
    let (broker, token, port, hosts, signin, public) = edge_shared::parse_args();
    let edge = Arc::new(Edge::new(hosts, signin, public, Tunnel::new(&broker, token)));
    edge_shared::control(edge.clone());
    let conf = Arc::new(ServerConf::default());
    let mut svc = http_proxy_service_with_name(&conf, Proxy { edge }, "edge");
    svc.add_tcp(&format!("127.0.0.1:{port}"));
    let mut server = Server::new(None).unwrap();
    server.add_service(svc);
    println!("edge listening 127.0.0.1:{port}");
    server.run(RunArgs::default());
}
