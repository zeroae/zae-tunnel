//! A small app that stands in for an app on a device. The examples and many tests
//! reach it through a service, and a Rust test can run it in its own process.

use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
};

use axum::{
    Router,
    body::Body,
    extract::{Path, WebSocketUpgrade, ws::Message},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
    serve::{Listener, ListenerExt},
};
use futures_util::{StreamExt, stream};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

/// The port each service binds. The system picks one where it is zero.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ports {
    pub echo: u16,
    pub source: u16,
    pub sink: u16,
    pub http: u16,
}

/// The address each service took.
#[derive(Clone, Copy, Debug)]
pub struct TestApp {
    pub echo: SocketAddr,
    pub source: SocketAddr,
    pub sink: SocketAddr,
    pub http: SocketAddr,
}

impl TestApp {
    /// Binds every service to `127.0.0.1` and runs them on the current tokio
    /// runtime, until it stops.
    pub async fn start(ports: Ports) -> io::Result<TestApp> {
        let echo = TcpListener::bind((Ipv4Addr::LOCALHOST, ports.echo)).await?;
        let source = TcpListener::bind((Ipv4Addr::LOCALHOST, ports.source)).await?;
        let sink = TcpListener::bind((Ipv4Addr::LOCALHOST, ports.sink)).await?;
        let http = TcpListener::bind((Ipv4Addr::LOCALHOST, ports.http)).await?;
        let app = TestApp {
            echo: echo.local_addr()?,
            source: source.local_addr()?,
            sink: sink.local_addr()?,
            http: http.local_addr()?,
        };
        tokio::spawn(serve(echo, self::echo));
        tokio::spawn(serve(source, self::source));
        tokio::spawn(serve(sink, self::sink));
        let http = http.tap_io(|stream| {
            let _ = stream.set_nodelay(true);
        });
        tokio::spawn(axum::serve(http, self::http()).into_future());
        Ok(app)
    }
}

/// The content the source sends: the numbers 0, 1, 2 and so on, each as eight
/// bytes, least significant first, cut off after `bytes` bytes. It comes in
/// chunks.
pub fn content(bytes: u64) -> impl Iterator<Item = Vec<u8>> {
    const CHUNK: u64 = 64 * 1024;
    (0..bytes.div_ceil(CHUNK)).map(move |index| {
        let start = index * CHUNK;
        let numbers = start / 8..(start + CHUNK) / 8;
        let mut chunk: Vec<u8> = numbers.flat_map(u64::to_le_bytes).collect();
        chunk.truncate((bytes - start).min(CHUNK) as usize);
        chunk
    })
}

async fn serve<F>(mut listener: TcpListener, service: fn(TcpStream) -> F)
where
    F: Future<Output = io::Result<()>> + Send + 'static,
{
    loop {
        let (stream, peer) = Listener::accept(&mut listener).await;
        tokio::spawn(async move {
            let ended = async {
                stream.set_nodelay(true)?;
                service(stream).await
            };
            if let Err(error) = ended.await {
                eprintln!("the connection from {peer} ended: {error}");
            }
        });
    }
}

async fn echo(mut stream: TcpStream) -> io::Result<()> {
    let (mut reader, mut writer) = stream.split();
    tokio::io::copy(&mut reader, &mut writer).await?;
    writer.shutdown().await
}

async fn source(mut stream: TcpStream) -> io::Result<()> {
    let (reader, mut writer) = stream.split();
    let bytes = read_count(&mut BufReader::new(reader)).await?;
    for chunk in content(bytes) {
        writer.write_all(&chunk).await?;
    }
    writer.shutdown().await
}

async fn sink(mut stream: TcpStream) -> io::Result<()> {
    let (reader, mut writer) = stream.split();
    let mut reader = BufReader::new(reader);
    let bytes = read_count(&mut reader).await?;
    let mut reader = reader.take(bytes);
    let mut received = Received::default();
    loop {
        let chunk = reader.fill_buf().await?;
        if chunk.is_empty() {
            break;
        }
        received.add(chunk);
        let length = chunk.len();
        reader.consume(length);
    }
    writer.write_all(received.report().as_bytes()).await?;
    writer.shutdown().await
}

fn http() -> Router {
    Router::new()
        .route("/source/{bytes}", get(http_source))
        .route("/sink", post(http_sink))
        .route("/websocket", get(websocket))
}

/// The body has no declared length, so it goes out in chunks.
async fn http_source(Path(bytes): Path<u64>) -> impl IntoResponse {
    let chunks = stream::iter(content(bytes).map(io::Result::Ok));
    (
        [(header::CONTENT_TYPE, "application/octet-stream")],
        Body::from_stream(chunks),
    )
}

async fn http_sink(body: Body) -> Result<String, StatusCode> {
    let mut received = Received::default();
    let mut chunks = body.into_data_stream();
    while let Some(chunk) = chunks.next().await {
        received.add(&chunk.map_err(|_| StatusCode::BAD_REQUEST)?);
    }
    Ok(received.report())
}

/// A frame may be as long as a message, which the framing library limits to 64
/// MiB.
const MAX_FRAME: usize = 64 * 1024 * 1024;

async fn websocket(upgrade: WebSocketUpgrade) -> Response {
    let upgrade = upgrade.max_frame_size(MAX_FRAME);
    upgrade.on_upgrade(async |mut socket| {
        while let Some(Ok(message)) = socket.recv().await {
            if matches!(message, Message::Text(_) | Message::Binary(_))
                && socket.send(message).await.is_err()
            {
                break;
            }
        }
    })
}

#[derive(Default)]
struct Received {
    count: u64,
    hash: Sha256,
}

impl Received {
    fn add(&mut self, bytes: &[u8]) {
        self.count += bytes.len() as u64;
        self.hash.update(bytes);
    }

    fn report(self) -> String {
        let mut report = format!("{} ", self.count);
        for byte in self.hash.finalize() {
            report += &format!("{byte:02x}");
        }
        report + "\n"
    }
}

/// Reads the line that says how many bytes the connection carries.
async fn read_count(reader: &mut (impl AsyncBufRead + Unpin)) -> io::Result<u64> {
    let mut line = String::new();
    reader.take(32).read_line(&mut line).await?;
    let count = line.strip_suffix('\n').unwrap_or_default().parse();
    count.map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}
