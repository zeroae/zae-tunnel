//! The driver of these tests: it moves bytes between the crate and a stream.
#![allow(dead_code)]

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use zae_tunnel_http::{
    Error, Event, Exchange, Message, Response, SendError, WebSocket, WebSocketEvent,
    http::{Request, request},
};
use zae_tunnel_test_app::{Ports, TestApp};

pub fn request(method: &str, path: &str) -> Request<()> {
    builder(method, path).body(()).unwrap()
}

pub fn builder(method: &str, path: &str) -> request::Builder {
    Request::builder()
        .method(method)
        .uri(format!("http://device:8080{path}"))
}

/// A whole response: what a `fetch` whose body was read to its end gives.
#[derive(Debug)]
pub struct Answer {
    pub response: Response,
    pub body: Vec<u8>,
}

/// Runs an exchange over a stream until its response ends.
pub async fn run(
    exchange: &mut Exchange,
    stream: impl AsyncRead + AsyncWrite,
    body: &[u8],
) -> Result<Answer, Error> {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut rest = Some(body);
    let mut response = None;
    let mut received = Vec::new();
    let mut buffer = vec![0; 16 * 1024];
    loop {
        if let Some(body) = &mut rest {
            *body = &body[exchange.write_body(body)?..];
            if body.is_empty() {
                exchange.finish_body()?;
                rest = None;
            }
        }
        while let Some(event) = exchange.next_event()? {
            match event {
                Event::Response(head) => response = Some(head),
                Event::Body(bytes) => received.extend_from_slice(&bytes),
                Event::End => {
                    let response = response.unwrap();
                    return Ok(Answer {
                        response,
                        body: received,
                    });
                }
            }
        }
        let to_send = exchange.to_send();
        tokio::select! {
            count = writer.write(to_send), if !to_send.is_empty() => exchange.sent(count.unwrap()),
            count = reader.read(&mut buffer) => match count.unwrap() {
                0 => exchange.receive_end(),
                count => assert_eq!(exchange.receive(&buffer[..count]), count),
            },
        }
    }
}

/// The randomness a binding supplies.
pub type Random = Box<dyn FnMut(&mut [u8])>;

/// A source of randomness that is fit for tests only.
pub fn random() -> impl FnMut(&mut [u8]) {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    move |bytes| {
        for byte in bytes {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = state as u8;
        }
    }
}

/// A WebSocket and the stream it runs over.
pub struct Socket<S> {
    pub socket: WebSocket<Random>,
    pub stream: S,
}

/// A WebSocket to the test app, open.
pub async fn app_socket() -> Socket<TcpStream> {
    let app = TestApp::start(Ports::default()).await.unwrap();
    let stream = TcpStream::connect(app.http).await.unwrap();
    open(stream, "/websocket").await
}

pub async fn open<S: AsyncRead + AsyncWrite + Unpin>(stream: S, path: &str) -> Socket<S> {
    let random = Box::new(random()) as Random;
    let socket = WebSocket::new(&request("GET", path), &[], random).unwrap();
    let mut socket = Socket { socket, stream };
    let open = WebSocketEvent::Open { protocol: None };
    assert_eq!(socket.next().await, Ok(open));
    socket
}

impl<S: AsyncRead + AsyncWrite + Unpin> Socket<S> {
    /// The next event, with what waits sent meanwhile.
    pub async fn next(&mut self) -> Result<WebSocketEvent, Error> {
        loop {
            if let Some(event) = self.socket.next_event()? {
                return Ok(event);
            }
            self.turn().await;
        }
    }

    /// Sends a message, once there is room for it.
    pub async fn send(&mut self, mut message: Message) {
        while let Err(error) = self.socket.send(message) {
            let SendError::Full(back) = error else {
                panic!("the WebSocket is not open");
            };
            message = back;
            let count = self.stream.write(self.socket.to_send()).await.unwrap();
            self.socket.sent(count);
        }
    }

    /// Sends all that waits.
    pub async fn flush(&mut self) {
        while !self.socket.to_send().is_empty() {
            let count = self.stream.write(self.socket.to_send()).await.unwrap();
            self.socket.sent(count);
        }
    }

    async fn turn(&mut self) {
        let mut buffer = vec![0; 16 * 1024];
        let (mut reader, mut writer) = tokio::io::split(&mut self.stream);
        let to_send = self.socket.to_send();
        tokio::select! {
            count = writer.write(to_send), if !to_send.is_empty() => {
                self.socket.sent(count.unwrap());
            }
            count = reader.read(&mut buffer) => match count.unwrap() {
                0 => self.socket.receive_end(),
                count => assert_eq!(self.socket.receive(&buffer[..count]), count),
            },
        }
    }
}

/// An open WebSocket with no stream, whose peer is the test.
pub fn opened() -> WebSocket<Random> {
    let mut random = random();
    // The key of RFC 6455, section 1.3, and then masks.
    let random = Box::new(move |bytes: &mut [u8]| match bytes.len() {
        16 => bytes.copy_from_slice(b"the sample nonce"),
        _ => random(bytes),
    }) as Random;
    let mut socket = WebSocket::new(&request("GET", "/"), &[], random).unwrap();
    socket.sent(socket.to_send().len());
    socket.receive(
        b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
          Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n",
    );
    let open = WebSocketEvent::Open { protocol: None };
    assert_eq!(socket.next_event(), Ok(Some(open)));
    socket
}

/// A frame a WebSocket sent, unmasked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frame {
    pub fin: bool,
    pub opcode: u8,
    pub mask: [u8; 4],
    pub payload: Vec<u8>,
}

/// Takes all that a WebSocket sends now, and reads it as a server does.
pub fn sent_frames<R: FnMut(&mut [u8])>(socket: &mut WebSocket<R>) -> Vec<Frame> {
    let mut sent = Vec::new();
    while !socket.to_send().is_empty() {
        sent.extend_from_slice(socket.to_send());
        socket.sent(socket.to_send().len());
    }
    let mut frames = Vec::new();
    let mut rest = &sent[..];
    while let [first, second, ..] = *rest {
        assert_eq!(second & 0x80, 0x80, "a client's frame is masked");
        let (length, start) = match second & 0x7f {
            126 => (u16::from_be_bytes([rest[2], rest[3]]).into(), 4),
            127 => (u64::from_be_bytes(rest[2..10].try_into().unwrap()), 10),
            length => (length.into(), 2),
        };
        let mask: [u8; 4] = rest[start..start + 4].try_into().unwrap();
        let (payload, after) = rest[start + 4..].split_at(length as usize);
        let payload = payload.iter().zip(mask.iter().cycle());
        frames.push(Frame {
            fin: first & 0x80 != 0,
            opcode: first & 0x7f,
            mask,
            payload: payload.map(|(byte, mask)| byte ^ mask).collect(),
        });
        rest = after;
    }
    assert!(rest.is_empty());
    frames
}
