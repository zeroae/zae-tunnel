//! What a peer may answer, and what it may not: scripted bytes.

mod common;

use std::collections::VecDeque;

use common::request;
use zae_tunnel_http::{Error, Event, Exchange, RequestBody};

/// The status and the body of what a peer answered, which then ended the stream.
fn answer(method: &str, bytes: &[u8]) -> Result<(u16, Vec<u8>), Error> {
    answer_in_pieces(method, bytes, usize::MAX)
}

fn answer_in_pieces(method: &str, bytes: &[u8], piece: usize) -> Result<(u16, Vec<u8>), Error> {
    let mut exchange = Exchange::new(&request(method, "/"), RequestBody::None)?;
    let mut pieces: VecDeque<&[u8]> = bytes.chunks(piece).collect();
    let mut ended = false;
    let (mut status, mut body) = (0, Vec::new());
    loop {
        while let Some(event) = exchange.next_event()? {
            match event {
                Event::Response(response) => status = response.status.as_u16(),
                Event::Body(bytes) => body.extend_from_slice(&bytes),
                Event::End => return Ok((status, body)),
            }
        }
        match pieces.pop_front() {
            Some(piece) => {
                let count = exchange.receive(piece);
                assert_ne!(count, 0, "nothing more is taken");
                if count < piece.len() {
                    pieces.push_front(&piece[count..]);
                }
            }
            None => {
                assert!(!ended, "neither an end nor an error");
                exchange.receive_end();
                ended = true;
            }
        }
    }
}

#[test]
fn a_body_with_no_length_ends_with_the_stream() {
    assert_eq!(
        answer("GET", b"HTTP/1.1 200 OK\r\n\r\nto the end"),
        Ok((200, b"to the end".to_vec())),
    );
}

#[test]
fn a_response_cut_short_is_an_error() {
    for cut in [
        &b""[..],
        b"HTTP/1.1 200 OK\r\n",
        b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\n1234",
        b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5",
        b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\n1234",
        b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\n12345",
        b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\n12345\r\n",
        b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n0\r\n",
    ] {
        assert_eq!(answer("GET", cut), Err(Error::Ended), "{cut:?}");
    }
}

#[test]
fn a_response_that_has_no_body_ends_at_its_head() {
    for (method, head, status) in [
        (
            "HEAD",
            &b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\n"[..],
            200,
        ),
        (
            "HEAD",
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n",
            200,
        ),
        ("GET", b"HTTP/1.1 204 No Content\r\n\r\n", 204),
        (
            "GET",
            b"HTTP/1.1 304 Not Modified\r\ncontent-length: 5\r\n\r\n",
            304,
        ),
    ] {
        assert_eq!(answer(method, head), Ok((status, vec![])), "{head:?}");
    }
}

#[test]
fn an_interim_response_is_passed_over() {
    let interim = b"HTTP/1.1 100 Continue\r\n\r\n\
        HTTP/1.1 103 Early Hints\r\nlink: </a>\r\n\r\n\
        HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok";
    assert_eq!(answer("GET", interim), Ok((200, b"ok".to_vec())));
}

#[test]
fn a_malformed_response_is_refused() {
    let chunked =
        |body: &str| format!("HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n{body}");
    let head = |headers: &str| format!("HTTP/1.1 200 OK\r\n{headers}\r\n\r\n12345");
    let mut accepted = Vec::new();
    for bytes in [
        "SSH-2.0-OpenSSH_9.6\r\n\r\n".to_string(),
        "\r\n\r\nHTTP/1.1 200 OK\r\n\r\n".to_string(),
        "HTTP/2.0 200 OK\r\n\r\n".to_string(),
        "HTTP/1.1 099 Low\r\n\r\n".to_string(),
        "HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\n\r\n".to_string(),
        "HTTP/1.0 200 OK\r\ntransfer-encoding: chunked\r\n\r\n0\r\n\r\n".to_string(),
        head("no colon"),
        head("spaced : name"),
        head("folded: a\r\n b"),
        head("nul: a\0b"),
        head("content-length: +5"),
        head("content-length: -5"),
        head("content-length: 0x5"),
        head("content-length:"),
        head("content-length: 99999999999999999999"),
        head("content-length: 5\r\ncontent-length: 4"),
        head("content-length: 5, 4"),
        head("content-length: 5\r\ntransfer-encoding: chunked"),
        head("transfer-encoding: gzip, chunked"),
        head("transfer-encoding: chunked, gzip"),
        head("transfer-encoding: chunked\r\ntransfer-encoding: chunked"),
        head("transfer-encoding: identity"),
        chunked("\r\n\r\n"),
        chunked("-1\r\n1\r\n0\r\n\r\n"),
        chunked("+1\r\n1\r\n0\r\n\r\n"),
        chunked("0x1\r\n1\r\n0\r\n\r\n"),
        chunked("10000000000000000\r\n"),
        chunked("1\r\n12\r\n0\r\n\r\n"),
        chunked("1\r\n1\n0\r\n\r\n"),
        chunked("0\r\nno colon\r\n\r\n"),
    ] {
        let answered = answer("GET", bytes.as_bytes());
        if !matches!(answered, Err(Error::Malformed(_))) {
            accepted.push((bytes, answered));
        }
    }
    assert!(accepted.is_empty(), "{accepted:#?}");
}

#[test]
fn the_same_content_length_twice_is_one_content_length() {
    for headers in [
        "content-length: 5\r\ncontent-length: 5",
        "content-length: 5, 5",
    ] {
        let response = format!("HTTP/1.1 200 OK\r\n{headers}\r\n\r\n12345");
        assert_eq!(
            answer("GET", response.as_bytes()),
            Ok((200, b"12345".to_vec()))
        );
    }
}

#[test]
fn a_response_may_come_in_pieces_of_any_size() {
    let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked\r\n\r\n\
        3;name=\"value\"\r\nabc\r\n00A\r\ndefghijklm\r\n0\r\nchecksum: none\r\n\r\n";
    for piece in 1..response.len() {
        assert_eq!(
            answer_in_pieces("GET", response, piece),
            Ok((200, b"abcdefghijklm".to_vec())),
            "in pieces of {piece}"
        );
    }
}

#[test]
fn what_never_ends_is_refused() {
    let chunked = "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n";
    for (start, what) in [
        ("HTTP/1.1 200 OK\r\na: b", "a response head"),
        (&format!("{chunked}1;"), "a chunk's size"),
        (&format!("{chunked}1\r\n1"), "a chunk's end"),
        (&format!("{chunked}0\r\na: b"), "trailers"),
    ] {
        let mut endless = start.as_bytes().to_vec();
        endless.resize(1_000_000, b'a');
        assert_eq!(answer("GET", &endless), Err(Error::TooLarge(what)));
    }
    let headers = "a: b\r\n".repeat(1000);
    let many = format!("HTTP/1.1 200 OK\r\n{headers}\r\n");
    assert!(answer("GET", many.as_bytes()).is_err());
}

#[test]
fn a_response_says_its_status_reason_and_headers() {
    let mut exchange = Exchange::new(&request("GET", "/"), RequestBody::None).unwrap();
    exchange.receive(
        b"HTTP/1.1 418 I'm a teapot\r\nSet-Cookie: a=1\r\nSet-Cookie: b=2\r\nX: \xe9\r\n\r\n",
    );
    let Ok(Some(Event::Response(response))) = exchange.next_event() else {
        panic!("no response");
    };
    assert_eq!(response.status, 418);
    assert_eq!(response.reason, "I'm a teapot");
    let cookies: Vec<_> = response.headers.get_all("set-cookie").iter().collect();
    assert_eq!(cookies, ["a=1", "b=2"]);
    assert_eq!(response.headers["x"].as_bytes(), b"\xe9");
}

#[test]
fn a_response_that_was_refused_stays_refused() {
    let mut exchange = Exchange::new(&request("GET", "/"), RequestBody::None).unwrap();
    exchange.receive(b"HTTP/1.1 200 OK\r\ncontent-length: x\r\n\r\n");
    exchange.receive(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
    let refused = exchange.next_event();
    assert!(matches!(refused, Err(Error::Malformed(_))));
    assert_eq!(exchange.next_event(), refused);
}

#[test]
fn a_response_may_end_before_the_requests_body_does() {
    let mut exchange = Exchange::new(&request("POST", "/"), RequestBody::Chunked).unwrap();
    assert_eq!(exchange.write_body(b"some"), Ok(4));
    exchange.receive(b"HTTP/1.1 413 Too Large\r\ncontent-length: 2\r\n\r\nnoleft over");
    let mut events = std::iter::from_fn(|| exchange.next_event().unwrap());
    assert!(matches!(events.next(), Some(Event::Response(_))));
    assert_eq!(events.next(), Some(Event::Body("no".into())));
    assert_eq!(events.next(), Some(Event::End));
    assert_eq!(events.next(), None);
    exchange.receive_end();
    assert_eq!(exchange.next_event(), Ok(None));
    assert_eq!(exchange.write_body(b"more"), Ok(4));
}

#[test]
fn an_upgrade_is_refused_whatever_was_asked() {
    for method in ["GET", "HEAD", "POST"] {
        let upgrade = b"HTTP/1.1 101 Switching Protocols\r\nupgrade: h2c\r\n\r\n";
        let answered = answer(method, upgrade);
        assert!(matches!(answered, Err(Error::Malformed(_))), "{answered:?}");
    }
}

#[test]
fn an_ended_exchange_takes_what_still_comes() {
    let mut wrong = Vec::new();
    for (name, response) in [
        (
            "a length",
            &b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok"[..],
        ),
        (
            "chunked",
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n0\r\n\r\n",
        ),
        ("no body", b"HTTP/1.1 204 No Content\r\n\r\n"),
        ("a malformed head", b"nonsense\r\n\r\n"),
    ] {
        let mut exchange = Exchange::new(&request("GET", "/"), RequestBody::None).unwrap();
        exchange.receive(response);
        while let Ok(Some(_)) = exchange.next_event() {}
        let piece = [0; 64 * 1024];
        if !(0..3).all(|_| exchange.receive(&piece) == piece.len()) {
            wrong.push(name);
        }
    }
    assert!(wrong.is_empty(), "more was not taken after: {wrong:?}");
}
