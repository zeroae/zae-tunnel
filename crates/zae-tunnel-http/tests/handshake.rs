//! How a WebSocket opens, against the example of RFC 6455, section 1.3.

mod common;

use common::{builder, request};
use zae_tunnel_http::{Error, WebSocket, WebSocketEvent};

/// The bytes whose base64 is the RFC's key, `dGhlIHNhbXBsZSBub25jZQ==`.
fn sample(bytes: &mut [u8]) {
    bytes.copy_from_slice(&b"the sample nonce"[..bytes.len()]);
}

#[test]
fn a_websocket_asks_for_an_upgrade_and_opens_on_the_answer_to_its_key() {
    let get = builder("GET", "/chat")
        .header("Origin", "http://example.com")
        .body(())
        .unwrap();
    let mut socket = WebSocket::new(&get, &["chat", "superchat"], sample).unwrap();
    assert_eq!(
        String::from_utf8(socket.to_send().to_vec()).unwrap(),
        "GET /chat HTTP/1.1\r\nhost: device:8080\r\n\
         connection: upgrade\r\nupgrade: websocket\r\n\
         sec-websocket-version: 13\r\n\
         sec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         sec-websocket-protocol: chat, superchat\r\n\
         origin: http://example.com\r\n\r\n",
    );

    socket.receive(
        b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: WebSocket\r\n\
          Connection: keep-alive, Upgrade\r\n\
          Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\
          Sec-WebSocket-Protocol: chat\r\n\r\n",
    );
    assert_eq!(
        socket.next_event(),
        Ok(Some(WebSocketEvent::Open {
            protocol: Some("chat".to_owned())
        })),
    );
    assert_eq!(socket.next_event(), Ok(None));
}

/// What a WebSocket that asked for `chat` makes of an answer.
fn opened(protocols: &[&str], response: &str) -> Result<Option<WebSocketEvent>, Error> {
    let mut socket = WebSocket::new(&request("GET", "/"), protocols, sample)?;
    socket.receive(response.as_bytes());
    let event = socket.next_event();
    if event.is_err() {
        assert_eq!(socket.next_event(), event, "an error stays");
    }
    event
}

const ACCEPT: &str = "Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n";
const SWITCHING: &str =
    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n";

#[test]
fn a_websocket_opens_with_no_protocol_when_it_asked_for_none() {
    assert_eq!(
        opened(&[], &format!("{SWITCHING}{ACCEPT}\r\n")),
        Ok(Some(WebSocketEvent::Open { protocol: None })),
    );
}

#[test]
fn an_answer_that_does_not_upgrade_gives_its_response() {
    let answer = "HTTP/1.1 403 Forbidden\r\nX-Why: no\r\n\r\n";
    let Err(Error::NotUpgraded(response)) = opened(&[], answer) else {
        panic!("it opened");
    };
    assert_eq!(response.status, 403);
    assert_eq!(response.headers["x-why"], "no");
}

#[test]
fn a_malformed_handshake_is_refused() {
    let mut accepted = Vec::new();
    for (protocols, answer) in [
        (&[][..], SWITCHING.to_string()),
        (
            &[],
            format!("{SWITCHING}Sec-WebSocket-Accept: AAAALMBiTxaQ9kYGzzhZRbK+xOo=\r\n"),
        ),
        (&[], format!("{SWITCHING}{ACCEPT}{ACCEPT}")),
        (
            &[],
            format!("HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\n{ACCEPT}"),
        ),
        (
            &[],
            format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n{ACCEPT}"),
        ),
        (
            &[],
            format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: h2c\r\n\
                 Connection: Upgrade\r\n{ACCEPT}"
            ),
        ),
        (&[], SWITCHING.replace("1.1", "1.0") + ACCEPT),
        (
            &[],
            format!("{SWITCHING}{ACCEPT}Sec-WebSocket-Extensions: permessage-deflate\r\n"),
        ),
        (
            &[],
            format!("{SWITCHING}{ACCEPT}Sec-WebSocket-Protocol: chat\r\n"),
        ),
        (
            &["chat"],
            format!("{SWITCHING}{ACCEPT}Sec-WebSocket-Protocol: other\r\n"),
        ),
        (
            &["chat"],
            format!("{SWITCHING}{ACCEPT}Sec-WebSocket-Protocol: \u{e9}\r\n"),
        ),
        (&["chat"], format!("{SWITCHING}{ACCEPT}")),
    ] {
        let opened = opened(protocols, &format!("{answer}\r\n"));
        if !matches!(opened, Err(Error::Malformed(_))) {
            accepted.push((answer, opened));
        }
    }
    assert!(accepted.is_empty(), "{accepted:#?}");
}

#[test]
fn a_handshake_cut_short_or_endless_is_an_error() {
    let mut socket = WebSocket::new(&request("GET", "/"), &[], sample).unwrap();
    socket.receive(SWITCHING.as_bytes());
    assert_eq!(socket.next_event(), Ok(None));
    socket.receive_end();
    assert_eq!(socket.next_event(), Err(Error::Ended));

    let mut socket = WebSocket::new(&request("GET", "/"), &[], sample).unwrap();
    socket.receive(&[b'a'; 100_000]);
    assert_eq!(socket.next_event(), Err(Error::TooLarge("a response head")));
}

#[test]
fn a_request_that_cannot_open_a_websocket_is_refused() {
    let with = |name: &str| builder("GET", "/").header(name, "1").body(()).unwrap();
    for (request, protocols) in [
        (request("POST", "/"), &[][..]),
        (with("sec-websocket-key"), &[]),
        (with("sec-websocket-version"), &[]),
        (with("sec-websocket-protocol"), &[]),
        (with("sec-websocket-extensions"), &[]),
        (with("upgrade"), &[]),
        (request("GET", "/"), &["two words"]),
        (request("GET", "/"), &["a\r\nb: c"]),
        (request("GET", "/"), &[""]),
        (request("GET", "/"), &["twice", "twice"]),
    ] {
        let opened = WebSocket::new(&request, protocols, sample).map(|_| ());
        assert!(
            matches!(opened, Err(Error::Invalid(_))),
            "{request:?} {protocols:?} gave {opened:?}"
        );
    }
}
