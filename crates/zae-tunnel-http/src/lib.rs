//! HTTP/1.1 and WebSocket over a stream, for the `fetch` and `WebSocket`
//! stand-ins of the bindings. It speaks plain HTTP, in the client's role.
//!
//! The crate does no I/O (ADR-0001-004). An [`Exchange`] or a [`WebSocket`] has a
//! stream of its own, and its caller moves the bytes between the two:
//!
//! ```
//! use std::io::{self, Read, Write};
//! use zae_tunnel_http::{Event, Exchange, RequestBody, http::Request};
//!
//! fn status_and_body(stream: &mut (impl Read + Write)) -> io::Result<(u16, Vec<u8>)> {
//!     let request = Request::get("http://device/path").body(()).unwrap();
//!     let mut exchange = Exchange::new(&request, RequestBody::None).unwrap();
//!     let (mut status, mut body) = (0, Vec::new());
//!     let (mut buffer, mut unread) = ([0; 4096], 0..0);
//!     loop {
//!         while !exchange.to_send().is_empty() {
//!             let count = stream.write(exchange.to_send())?;
//!             exchange.sent(count);
//!         }
//!         while let Some(event) = exchange.next_event().map_err(io::Error::other)? {
//!             match event {
//!                 Event::Response(response) => status = response.status.as_u16(),
//!                 Event::Body(bytes) => body.extend_from_slice(&bytes),
//!                 Event::End => return Ok((status, body)),
//!             }
//!         }
//!         if unread.is_empty() {
//!             unread = 0..stream.read(&mut buffer)?;
//!         }
//!         match &buffer[unread.clone()] {
//!             [] => exchange.receive_end(),
//!             // Every event was taken, so there is room for some of it.
//!             bytes => unread.start += exchange.receive(bytes),
//!         }
//!     }
//! }
//! # let app = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
//! # let mut near = std::net::TcpStream::connect(app.local_addr().unwrap()).unwrap();
//! # let mut far = app.accept().unwrap().0;
//! # far.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok").unwrap();
//! # assert_eq!(status_and_body(&mut near).unwrap(), (200, b"ok".to_vec()));
//! # let mut near = std::net::TcpStream::connect(app.local_addr().unwrap()).unwrap();
//! # let mut far = app.accept().unwrap().0;
//! # far.write_all(&[b'a'; 100_000]).unwrap();
//! # assert!(status_and_body(&mut near).is_err());
//! ```
//!
//! Every buffer is bounded. `write_body` and `send` take what fits, and a caller
//! that takes no events is a caller whose `receive` takes no more bytes: it
//! stops reading from the stream, and the peer waits. Nothing here has a timer,
//! so nothing cuts a quiet WebSocket.

mod error;
mod exchange;
mod frame;
mod handshake;
mod head;
mod input;
mod websocket;

pub use error::Error;
pub use exchange::{Event, Exchange, RequestBody};
pub use head::Response;
pub use http;
pub use websocket::{Message, SendError, WebSocket, WebSocketEvent};

/// The bytes at which a buffer of this crate takes no more: what came in and was
/// not read yet, and what waits to go out. What waits to go out may pass it by
/// one frame or one chunk's framing.
const BUFFER: usize = 64 * 1024;
