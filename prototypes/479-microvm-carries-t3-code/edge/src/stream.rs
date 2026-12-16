//! The tunnel's stream as an edge opens it, ended from outside when its session ends.
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};
use zae_tunnel_client::{AccessToken, Client, Stream};

pub struct Tunnel {
    client: Client,
    name: String,
}

impl Tunnel {
    /// The access token is the command line's, from the sign-in folder copied into the image.
    pub fn new(broker: &str, name: &str) -> Tunnel {
        let at = broker.to_owned();
        let cache: Arc<Mutex<Option<(String, Instant)>>> = Arc::default();
        let client = Client::new(broker, move || {
            let (at, cache) = (at.clone(), cache.clone());
            async move {
                let mut held = cache.lock().await;
                if let Some((t, until)) = held.as_ref() {
                    if Instant::now() < *until && SystemTime::now() < UNIX_EPOCH + Duration::from_secs(*WALL.lock().unwrap()) {
                        return Ok(AccessToken::new(t.clone()));
                    }
                }
                let out = tokio::process::Command::new("/opt/edge/zae-tunnel").args(["auth", "token", "--json", &at]).output().await;
                let out = out.expect("auth token");
                if !out.status.success() {
                    eprintln!("auth token failed: {}", String::from_utf8_lossy(&out.stderr).trim());
                    panic!("no token");
                }
                let j: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
                let t = j["access_token"].as_str().expect("token").to_owned();
                let left = j["expires_in"].as_u64().unwrap_or(600).saturating_sub(120);
                // both clocks: a suspended MicroVM's monotonic clock stands still
                *WALL.lock().unwrap() = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() + left;
                *held = Some((t.clone(), Instant::now() + Duration::from_secs(left)));
                Ok(AccessToken::new(t))
            }
        })
        .unwrap();
        Tunnel { client, name: name.to_owned() }
    }

    pub async fn open(&self, service: &str, cancel: &CancellationToken) -> io::Result<Guarded> {
        let t = Instant::now();
        let inner = self.client.connect(self.name.as_str(), service).await.map_err(|e| {
            eprintln!("connect {service} failed after {} ms: {e}", t.elapsed().as_millis());
            io::Error::other(e)
        })?;
        if t.elapsed() > Duration::from_millis(300) {
            eprintln!("connect {service} took {} ms", t.elapsed().as_millis());
        }
        Ok(Guarded { inner, cancelled: Box::pin(cancel.clone().cancelled_owned()) })
    }
}

static WALL: std::sync::Mutex<u64> = std::sync::Mutex::new(0);

/// A stream that fails, whatever is asked of it, once its session has ended.
pub struct Guarded {
    inner: Stream,
    cancelled: Pin<Box<WaitForCancellationFutureOwned>>,
}

impl std::fmt::Debug for Guarded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Guarded")
    }
}

impl Guarded {
    fn ended(&mut self, cx: &mut Context<'_>) -> Poll<io::Error> {
        self.cancelled.as_mut().poll(cx).map(|_| io::Error::new(io::ErrorKind::ConnectionAborted, "the session ended"))
    }
}

impl AsyncRead for Guarded {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        if let Poll::Ready(e) = self.ended(cx) {
            return Poll::Ready(Err(e));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for Guarded {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        if let Poll::Ready(e) = self.ended(cx) {
            return Poll::Ready(Err(e));
        }
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

use std::future::Future;
