use bytes::{Buf, Bytes, BytesMut};
use http::{HeaderMap, Method, Request, StatusCode, header};
use httparse::Status;

use crate::{BUFFER, Error, Response, head, input::Input};

/// How the body of a request is sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestBody {
    /// No body.
    None,
    /// A body of a length not known yet.
    Chunked,
    /// A body of this many bytes.
    Length(u64),
}

/// What came back.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    /// The head of the response. It comes once, and first.
    Response(Response),
    /// The next bytes of the response's body.
    Body(Bytes),
    /// The response is whole. Nothing follows.
    End,
}

/// One request and its response, over a stream of their own.
pub struct Exchange {
    out: BytesMut,
    outgoing: Outgoing,
    /// The request is a `HEAD`, whose response has no body.
    head_only: bool,
    input: Input,
    stream_ended: bool,
    incoming: Incoming,
    failed: Option<Error>,
}

/// What of the request's body is still to come.
enum Outgoing {
    Length(u64),
    Chunked,
}

/// What of the response is still to come.
enum Incoming {
    Head,
    /// This many bytes to the end.
    Length(u64),
    ChunkSize,
    /// This many bytes to the end of the chunk, and then its line's end.
    Chunk(u64),
    Trailers,
    /// Everything to the end of the stream.
    ToEnd,
    Ended,
}

impl Exchange {
    /// Asks for a response. The crate frames the body, and says in the request
    /// that the stream ends with its response.
    pub fn new(request: &Request<()>, body: RequestBody) -> Result<Exchange, Error> {
        let mut framing = String::from("connection: close\r\n");
        let outgoing = match body {
            RequestBody::None => Outgoing::Length(0),
            RequestBody::Length(length) => Outgoing::Length(length),
            RequestBody::Chunked => Outgoing::Chunked,
        };
        match outgoing {
            Outgoing::Chunked => framing += "transfer-encoding: chunked\r\n",
            Outgoing::Length(length) => {
                // A method that expects a body says so when it has none.
                let expects = matches!(*request.method(), Method::POST | Method::PUT);
                if body != RequestBody::None || expects {
                    framing += &format!("content-length: {length}\r\n");
                }
            }
        }
        Ok(Exchange {
            out: head::write(request, &framing)?.as_slice().into(),
            outgoing,
            head_only: request.method() == Method::HEAD,
            input: Input::default(),
            stream_ended: false,
            incoming: Incoming::Head,
            failed: None,
        })
    }

    /// Takes what fits of the request's body and says how much that was. The
    /// response may come before the body is whole, and may end first.
    pub fn write_body(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        let count = bytes.len().min(BUFFER.saturating_sub(self.out.len()));
        match &mut self.outgoing {
            Outgoing::Length(left) if bytes.len() as u64 <= *left => {
                *left -= count as u64;
                self.out.extend_from_slice(&bytes[..count]);
            }
            // An empty chunk would end the body.
            Outgoing::Chunked if count == 0 => {}
            Outgoing::Chunked => {
                let size = format!("{count:x}\r\n");
                self.out.extend_from_slice(size.as_bytes());
                self.out.extend_from_slice(&bytes[..count]);
                self.out.extend_from_slice(b"\r\n");
            }
            Outgoing::Length(_) => return Err(Error::Invalid("a longer body than it said")),
        }
        Ok(count)
    }

    /// The request's body is whole.
    pub fn finish_body(&mut self) -> Result<(), Error> {
        match self.outgoing {
            Outgoing::Length(0) => return Ok(()),
            Outgoing::Length(_) => return Err(Error::Invalid("a shorter body than it said")),
            Outgoing::Chunked => self.out.extend_from_slice(b"0\r\n\r\n"),
        }
        self.outgoing = Outgoing::Length(0);
        Ok(())
    }

    /// The bytes to write to the stream.
    pub fn to_send(&self) -> &[u8] {
        &self.out
    }

    /// The stream took this many of the bytes to send.
    pub fn sent(&mut self, count: usize) {
        self.out.advance(count);
    }

    /// Takes what fits of the bytes read from the stream and says how much that
    /// was. Once the response has ended or failed it takes all of them, so that a
    /// peer that waits to be read does not hold up what this end still sends.
    pub fn receive(&mut self, bytes: &[u8]) -> usize {
        if matches!(self.incoming, Incoming::Ended) || self.failed.is_some() {
            return bytes.len();
        }
        self.input.receive(bytes)
    }

    /// The stream has ended.
    pub fn receive_end(&mut self) {
        self.stream_ended = true;
    }

    /// The next thing that came back, or `None` until more is received. An
    /// error stays.
    pub fn next_event(&mut self) -> Result<Option<Event>, Error> {
        if let Some(error) = &self.failed {
            return Err(error.clone());
        }
        let event = match self.step() {
            Ok(None) if self.stream_ended && !matches!(self.incoming, Incoming::Ended) => {
                Err(Error::Ended)
            }
            event => event,
        };
        self.failed = event.as_ref().err().cloned();
        event
    }

    fn step(&mut self) -> Result<Option<Event>, Error> {
        loop {
            match self.incoming {
                Incoming::Head => {
                    let Some(response) = head::read(&mut self.input)? else {
                        return Ok(None);
                    };
                    self.incoming = framing(&response, self.head_only)?;
                    return Ok(Some(Event::Response(response)));
                }
                Incoming::Length(0) => {
                    self.incoming = Incoming::Ended;
                    return Ok(Some(Event::End));
                }
                Incoming::Length(left) => {
                    return Ok(self.body(left, Incoming::Length));
                }
                Incoming::ChunkSize => {
                    let Some(line) = self.input.take_line("a chunk's size")? else {
                        return Ok(None);
                    };
                    // The parser takes a line without a digit for zero.
                    if !line[0].is_ascii_hexdigit() {
                        return Err(Error::Malformed("a malformed chunk's size"));
                    }
                    self.incoming = match httparse::parse_chunk_size(&line) {
                        Ok(Status::Complete((_, 0))) => Incoming::Trailers,
                        Ok(Status::Complete((_, size))) => Incoming::Chunk(size),
                        _ => return Err(Error::Malformed("a malformed chunk's size")),
                    };
                }
                Incoming::Chunk(0) => {
                    let Some(line) = self.input.take_line("a chunk's end")? else {
                        return Ok(None);
                    };
                    if line != "\r\n" {
                        return Err(Error::Malformed("a chunk longer than its size"));
                    }
                    self.incoming = Incoming::ChunkSize;
                }
                Incoming::Chunk(left) => {
                    return Ok(self.body(left, Incoming::Chunk));
                }
                Incoming::Trailers => {
                    let Some(trailers) = self.input.take_section("trailers")? else {
                        return Ok(None);
                    };
                    head::check_trailers(&trailers)?;
                    self.incoming = Incoming::Ended;
                    return Ok(Some(Event::End));
                }
                Incoming::ToEnd => {
                    if let Some(body) = self.body(u64::MAX, |_| Incoming::ToEnd) {
                        return Ok(Some(body));
                    }
                    if !self.stream_ended {
                        return Ok(None);
                    }
                    self.incoming = Incoming::Ended;
                    return Ok(Some(Event::End));
                }
                Incoming::Ended => return Ok(None),
            }
        }
    }

    /// What is here of the `left` bytes that are the body's.
    fn body(&mut self, left: u64, then: fn(u64) -> Incoming) -> Option<Event> {
        let body = self.input.take_up_to(left);
        self.incoming = then(left - body.len() as u64);
        (!body.is_empty()).then_some(Event::Body(body))
    }
}

/// How the body of a response is framed.
fn framing(response: &Response, head_only: bool) -> Result<Incoming, Error> {
    if response.status == StatusCode::SWITCHING_PROTOCOLS {
        return Err(Error::Malformed("an upgrade nobody asked for"));
    }
    let no_body = [StatusCode::NO_CONTENT, StatusCode::NOT_MODIFIED];
    if head_only || no_body.contains(&response.status) {
        return Ok(Incoming::Length(0));
    }
    let length = content_length(&response.headers)?;
    let mut encodings = response.headers.get_all(header::TRANSFER_ENCODING).iter();
    let Some(encoding) = encodings.next() else {
        return Ok(length.map_or(Incoming::ToEnd, Incoming::Length));
    };
    if length.is_some() {
        return Err(Error::Malformed("a length beside a transfer encoding"));
    }
    if encodings.next().is_some() || !encoding.as_bytes().eq_ignore_ascii_case(b"chunked") {
        return Err(Error::Malformed("a transfer encoding that is not chunked"));
    }
    Ok(Incoming::ChunkSize)
}

/// The content length, which may be repeated and must then be the same.
fn content_length(headers: &HeaderMap) -> Result<Option<u64>, Error> {
    const MALFORMED: Error = Error::Malformed("a malformed content length");
    let mut length = None;
    for value in headers.get_all(header::CONTENT_LENGTH) {
        for item in value.to_str().map_err(|_| MALFORMED)?.split(',') {
            let item = item.trim_matches([' ', '\t']);
            if !item.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(MALFORMED);
            }
            let item: u64 = item.parse().map_err(|_| MALFORMED)?;
            if length.replace(item).is_some_and(|other| other != item) {
                return Err(MALFORMED);
            }
        }
    }
    Ok(length)
}
