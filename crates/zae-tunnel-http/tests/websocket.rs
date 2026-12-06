//! A WebSocket over a connection to the device's test app, and over one to
//! another WebSocket implementation.

mod common;

use std::time::Duration;

use common::{Socket, app_socket, opened, sent_frames};
use futures_util::{SinkExt, StreamExt};
use tokio::io::DuplexStream;
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Message::{Close, Ping, Pong, Text},
        protocol::CloseFrame,
    },
};
use zae_tunnel_http::{Error, Message, SendError, WebSocket, WebSocketEvent};

#[tokio::test]
async fn a_websocket_carries_text_and_binary_messages() {
    let mut socket = app_socket().await;
    for message in [
        Message::Text("hello, wörld".to_owned()),
        Message::Text(String::new()),
        Message::Binary(vec![0, 255, 128]),
        Message::Binary(vec![]),
        // Around the sizes where a frame's length takes another form.
        Message::Binary(vec![1; 125]),
        Message::Binary(vec![2; 126]),
        Message::Binary(vec![3; 65_535]),
        Message::Binary(vec![4; 65_536]),
    ] {
        socket.send(message.clone()).await;
        let echoed = tokio::time::timeout(Duration::from_secs(5), socket.next()).await;
        assert_eq!(echoed, Ok(Ok(WebSocketEvent::Message(message))));
    }
}

/// The first message of RFC 6455, section 5.7, whole and then in fragments, and
/// what came of each frame.
#[test]
fn a_message_in_fragments_arrives_whole() {
    for (frames, message) in [
        (
            &b"\x81\x05\x48\x65\x6c\x6c\x6f"[..],
            Message::Text("Hello".to_owned()),
        ),
        (
            b"\x01\x03\x48\x65\x6c\x80\x02\x6c\x6f",
            Message::Text("Hello".to_owned()),
        ),
        // A character cut in two, and empty fragments.
        (
            b"\x01\x00\x00\x02h\xc3\x00\x00\x80\x01\xb6",
            Message::Text("hö".to_owned()),
        ),
        (
            b"\x02\x01a\x00\x01b\x80\x01c",
            Message::Binary(b"abc".to_vec()),
        ),
    ] {
        for piece in 1..=frames.len() {
            let mut socket = opened();
            let mut events = Vec::new();
            for piece in frames.chunks(piece) {
                socket.receive(piece);
                while let Some(event) = socket.next_event().unwrap() {
                    events.push(event);
                }
            }
            assert_eq!(events, [WebSocketEvent::Message(message.clone())]);
        }
    }
}

#[tokio::test]
async fn a_long_message_goes_out_in_fragments_and_is_answered_whole() {
    let mut socket = app_socket().await;
    for message in [
        Message::Binary((0..20_000_000_u32).map(|number| number as u8).collect()),
        Message::Text("wörld ".repeat(100_000)),
    ] {
        socket.send(message.clone()).await;
        let event = socket.next().await.unwrap();
        assert!(event == WebSocketEvent::Message(message), "another message");
    }

    let mut socket = opened();
    socket.send(Message::Binary(vec![7; 100_000])).unwrap();
    let mut frames = sent_frames(&mut socket);
    let last = frames.pop().unwrap();
    let first = frames.remove(0);
    assert_eq!((first.fin, first.opcode), (false, 2));
    assert!(frames.iter().all(|frame| !frame.fin && frame.opcode == 0));
    assert_eq!((last.fin, last.opcode), (true, 0));
}

/// The frames that carry pongs, in the order they were sent.
fn pongs(socket: &mut WebSocket<impl FnMut(&mut [u8])>) -> Vec<Vec<u8>> {
    let frames = sent_frames(socket).into_iter();
    let pongs = frames.filter(|frame| frame.fin && frame.opcode == 10);
    pongs.map(|frame| frame.payload).collect()
}

#[test]
fn a_ping_is_answered_with_its_payload() {
    let mut socket = opened();
    // The ping of RFC 6455, section 5.7.
    socket.receive(b"\x89\x05\x48\x65\x6c\x6c\x6f");
    assert_eq!(socket.next_event(), Ok(None));
    assert_eq!(pongs(&mut socket), [b"Hello"]);

    // Between two fragments of a message.
    socket.receive(b"\x01\x03Hel\x89\x00\x80\x02lo");
    let hello = Message::Text("Hello".to_owned());
    assert_eq!(
        socket.next_event(),
        Ok(Some(WebSocketEvent::Message(hello)))
    );
    assert_eq!(pongs(&mut socket), [b""]);
}

#[test]
fn a_ping_is_answered_between_the_fragments_of_a_long_message() {
    let mut socket = opened();
    socket.send(Message::Binary(vec![7; 1_000_000])).unwrap();
    socket.receive(b"\x89\x01a");
    assert_eq!(socket.next_event(), Ok(None));

    let frames = sent_frames(&mut socket);
    let pong = frames.iter().position(|frame| frame.opcode == 10).unwrap();
    assert_eq!(frames[pong].payload, b"a");
    assert!(pong < 3, "the pong was frame {pong} of {}", frames.len());
    let message: Vec<u8> = frames
        .into_iter()
        .filter(|frame| frame.opcode < 8)
        .flat_map(|frame| frame.payload)
        .collect();
    assert!(message == vec![7; 1_000_000]);
}

#[test]
fn pings_that_wait_for_an_answer_are_answered_once_for_the_newest() {
    let mut socket = opened();
    socket.send(Message::Binary(vec![7; 64 * 1024])).unwrap();
    for number in 0..100_000_u32 {
        let mut ping = b"\x89\x04".to_vec();
        ping.extend_from_slice(&number.to_be_bytes());
        assert_eq!(socket.receive(&ping), ping.len());
        assert_eq!(socket.next_event(), Ok(None));
    }
    assert!(socket.to_send().len() < 2 * 64 * 1024);
    assert_eq!(pongs(&mut socket), [99_999_u32.to_be_bytes()]);
}

#[tokio::test]
async fn a_ping_is_sent_and_its_pong_comes_back() {
    let mut socket = app_socket().await;
    socket.socket.ping(b"are you there").unwrap();
    assert_eq!(
        socket.next().await,
        Ok(WebSocketEvent::Pong(b"are you there".to_vec())),
    );

    assert_eq!(opened().ping(&[0; 125]), Ok(()));
    assert!(matches!(opened().ping(&[0; 126]), Err(Error::Invalid(_))));
}

#[tokio::test]
async fn pings_and_pongs_pass_to_and_from_another_implementation() {
    let (mut socket, mut server) = peers().await;

    server.send(Ping("one".into())).await.unwrap();
    server.send(Text("two".into())).await.unwrap();
    let two = WebSocketEvent::Message(Message::Text("two".to_owned()));
    assert_eq!(socket.next().await, Ok(two));
    socket.flush().await;
    assert_eq!(server.next().await.unwrap().unwrap(), Pong("one".into()));

    // A pong nobody asked for is allowed.
    server.send(Pong("three".into())).await.unwrap();
    assert_eq!(
        socket.next().await,
        Ok(WebSocketEvent::Pong(b"three".to_vec()))
    );
}

/// A WebSocket and the server it runs to, which is not of this crate.
async fn peers() -> (Socket<DuplexStream>, WebSocketStream<DuplexStream>) {
    let (near, far) = tokio::io::duplex(1024 * 1024);
    let (socket, server) = tokio::join!(
        common::open(near, "/"),
        tokio_tungstenite::accept_async(far)
    );
    (socket, server.unwrap())
}

#[tokio::test]
async fn a_close_this_end_begins_is_answered() {
    let mut socket = app_socket().await;
    let last = Message::Text("last".to_owned());
    socket.send(last.clone()).await;
    socket.socket.close(Some((1000, "done"))).unwrap();

    assert_eq!(socket.next().await, Ok(WebSocketEvent::Message(last)));
    assert_eq!(
        socket.next().await,
        Ok(closed(Some(1000), "done")),
        "the app repeats the code and the reason"
    );
    assert!(socket.socket.is_finished());
}

#[tokio::test]
async fn a_close_the_peer_begins_is_answered() {
    for (frame, closed) in [
        (None, closed(None, "")),
        (
            Some(CloseFrame {
                code: 4001.into(),
                reason: "gone für good".into(),
            }),
            closed(Some(4001), "gone für good"),
        ),
    ] {
        let (mut socket, mut server) = peers().await;
        server.send(Text("last".into())).await.unwrap();
        server.close(frame.clone()).await.unwrap();

        let last = Message::Text("last".to_owned());
        assert_eq!(socket.next().await, Ok(WebSocketEvent::Message(last)));
        assert_eq!(socket.next().await, Ok(closed));
        assert!(!socket.socket.is_finished(), "the answer has not gone out");
        socket.flush().await;
        assert!(socket.socket.is_finished());
        let answer = server.next().await.unwrap().unwrap();
        let Close(answered) = answer else {
            panic!("{answer:?}");
        };
        assert_eq!(
            answered.map(|frame| frame.code),
            frame.map(|frame| frame.code)
        );
        assert!(server.next().await.is_none(), "the close is whole");
    }
}

#[tokio::test]
async fn both_ends_may_begin_a_close_at_once() {
    let (mut socket, mut server) = peers().await;
    server.close(None).await.unwrap();
    socket.socket.close(Some((1001, ""))).unwrap();
    assert_eq!(socket.next().await, Ok(closed(None, "")));
    socket.flush().await;
    assert!(socket.socket.is_finished());
}

#[test]
fn a_closed_websocket_sends_nothing_more() {
    let mut socket = opened();
    socket.send(Message::Binary(vec![7; 1_000_000])).unwrap();
    socket.close(None).unwrap();
    let late = Message::Text("late".to_owned());
    assert_eq!(socket.send(late), Err(SendError::NotOpen));
    assert!(socket.ping(b"late").is_err());
    assert!(socket.close(None).is_err());

    // The peer's answer comes when all has gone out.
    let frames = sent_frames(&mut socket);
    let (close, message) = frames.split_last().unwrap();
    assert_eq!((close.opcode, &close.payload[..]), (8, &b""[..]));
    let sent: usize = message.iter().map(|frame| frame.payload.len()).sum();
    assert_eq!(sent, 1_000_000, "what waited goes out before the close");
    socket.receive(b"\x88\x00");
    assert_eq!(socket.next_event(), Ok(Some(closed(None, ""))));
    assert!(socket.is_finished());
    socket.receive(b"\x89\x00and more");
    assert_eq!(socket.next_event(), Ok(None));
    assert!(sent_frames(&mut socket).is_empty());
    socket.receive_end();
    assert_eq!(socket.next_event(), Ok(None), "the end is clean");
}

#[test]
fn a_peers_close_ends_a_message_that_was_going_out() {
    let mut socket = opened();
    socket.send(Message::Binary(vec![7; 1_000_000])).unwrap();
    socket.receive(b"\x88\x02\x03\xe9");
    assert_eq!(socket.next_event(), Ok(Some(closed(Some(1001), ""))));
    let frames = sent_frames(&mut socket);
    let close = frames.last().unwrap();
    assert_eq!((close.opcode, &close.payload[..]), (8, &b"\x03\xe9"[..]));
    assert!(frames.len() <= 3, "{} frames went out", frames.len());
    assert!(socket.is_finished());
}

#[test]
fn a_close_no_peer_may_be_sent_is_refused() {
    let long = "a".repeat(124);
    for close in [
        (0, ""),
        (999, ""),
        (1004, ""),
        (1005, ""),
        (1006, ""),
        (1015, ""),
        (2999, ""),
        (5000, ""),
        (1000, &long[..]),
    ] {
        let refused = opened().close(Some(close));
        assert!(matches!(refused, Err(Error::Invalid(_))), "{close:?}");
    }
    for close in [(1000, &long[..123]), (1011, ""), (3000, ""), (4999, "")] {
        assert_eq!(opened().close(Some(close)), Ok(()));
    }
}

#[test]
fn a_stream_that_ends_with_no_close_is_an_error() {
    for before in [&b""[..], b"\x81", b"\x81\x05He", b"\x01\x02He"] {
        let mut socket = opened();
        socket.receive(before);
        socket.receive_end();
        assert_eq!(socket.next_event(), Err(Error::Ended), "{before:?}");
        assert_eq!(
            socket.send(Message::Text(String::new())),
            Err(SendError::NotOpen)
        );
    }
}

fn closed(code: Option<u16>, reason: &str) -> WebSocketEvent {
    let reason = reason.to_owned();
    WebSocketEvent::Closed { code, reason }
}

#[test]
fn a_malformed_frame_is_refused_and_the_peer_is_told() {
    let mut wrong = Vec::new();
    for (frames, code) in [
        // Masked, as only a client's is.
        (&b"\x81\x85\x37\xfa\x21\x3d\x7f\x9f\x4d\x51\x58"[..], 1002),
        // Reserved bits, with no extension that gives them a meaning.
        (b"\xc1\x00", 1002),
        (b"\xa1\x00", 1002),
        (b"\x91\x00", 1002),
        // Reserved opcodes.
        (b"\x83\x00", 1002),
        (b"\x87\x00", 1002),
        (b"\x8b\x00", 1002),
        (b"\x8f\x00", 1002),
        // Control frames that are fragments, or too long.
        (b"\x09\x00", 1002),
        (b"\x08\x00", 1002),
        (b"\x89\x7e\x00\x7e", 1002),
        (b"\x88\x7f\x00\x00\x00\x00\x00\x00\x00\x00", 1002),
        // Fragments out of order.
        (b"\x80\x00", 1002),
        (b"\x00\x00", 1002),
        (b"\x01\x00\x81\x00", 1002),
        (b"\x01\x00\x02\x00", 1002),
        (b"\x01\x00\x80\x00\x80\x00", 1002),
        // Lengths that are not in their shortest form, or too long to be one.
        (b"\x82\x7e\x00\x7d", 1002),
        (b"\x82\x7f\x00\x00\x00\x00\x00\x00\xff\xff", 1002),
        (b"\x82\x7f\xff\xff\xff\xff\xff\xff\xff\xff", 1002),
        // Text that is not UTF-8.
        (b"\x81\x01\xff", 1007),
        (b"\x01\x01\xc3\x80\x00", 1007),
        (b"\x81\x03\xed\xa0\x80", 1007),
        // Closes.
        (b"\x88\x01\x03", 1002),
        (b"\x88\x02\x03\xe7", 1002),
        (b"\x88\x02\x03\xed", 1002),
        (b"\x88\x02\x03\xee", 1002),
        (b"\x88\x02\x13\x88", 1002),
        (b"\x88\x03\x03\xe8\xff", 1007),
    ] {
        let mut socket = opened();
        socket.receive(frames);
        let refused = loop {
            match socket.next_event() {
                Ok(Some(_)) => {}
                refused => break refused,
            }
        };
        assert_eq!(socket.next_event(), refused);
        let told: Vec<_> = sent_frames(&mut socket)
            .into_iter()
            .map(|frame| (frame.opcode, frame.payload))
            .collect();
        let close = vec![(8, u16::to_be_bytes(code).to_vec())];
        let stopped = socket.is_finished()
            && socket.send(Message::Text(String::new())) == Err(SendError::NotOpen);
        if !matches!(refused, Err(Error::Malformed(_))) || told != close || !stopped {
            wrong.push((frames, refused, told, stopped));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[tokio::test]
async fn a_quiet_websocket_stays_open() {
    let mut socket = app_socket().await;

    // The runtime's clock jumps over the hours, firing any timer.
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(24 * 60 * 60)).await;
    tokio::time::resume();

    let message = Message::Text("still here".to_owned());
    socket.send(message.clone()).await;
    assert_eq!(socket.next().await, Ok(WebSocketEvent::Message(message)));
}

#[test]
fn a_message_there_is_no_room_for_comes_back() {
    let mut socket = opened();
    let message = Message::Binary(vec![7; 100_000]);
    assert_eq!(socket.send(message.clone()), Ok(()));
    let full = socket.send(message.clone());
    assert!(
        full == Err(SendError::Full(message.clone())),
        "it was taken"
    );

    let taken: usize = sent_frames(&mut socket)
        .iter()
        .map(|frame| frame.payload.len())
        .sum();
    assert_eq!(taken, 100_000);
    assert_eq!(socket.send(message), Ok(()));
}

#[test]
fn the_buffered_amount_counts_the_messages_that_have_not_gone_out() {
    let mut socket = opened();
    socket.receive(b"\x89\x05Hello");
    assert_eq!(socket.next_event(), Ok(None));
    assert_eq!(socket.buffered_amount(), 0, "a pong is no message");

    socket.send(Message::Text("wörld".to_owned())).unwrap();
    socket.send(Message::Binary(vec![7; 100_000])).unwrap();
    assert_eq!(socket.buffered_amount(), 100_006);

    // The pong's 11 bytes, and the first message's 12.
    socket.sent(22);
    assert_eq!(socket.buffered_amount(), 100_006);
    socket.sent(1);
    assert_eq!(socket.buffered_amount(), 100_000);
    while !socket.to_send().is_empty() {
        socket.sent(socket.to_send().len());
    }
    assert_eq!(socket.buffered_amount(), 0);

    socket.send(Message::Binary(vec![7; 100_000])).unwrap();
    socket.receive(b"\x88\x00");
    socket.next_event().unwrap();
    while !socket.to_send().is_empty() {
        socket.sent(socket.to_send().len());
    }
    // A browser's count does not fall when the close drops what had not gone.
    assert_eq!(socket.buffered_amount(), 100_000 - 64 * 1024);
}

/// Every way a WebSocket is over, each while a long message is going out.
#[test]
fn an_ended_websocket_takes_what_still_comes_and_finishes() {
    let big = b"\x82\x7f\x00\x00\x00\x00\x10\x00\x00\x00";
    let rows: [(&str, &[u8], bool, bool); 5] = [
        ("the stream ends", b"", true, false),
        ("a malformed frame", b"\x82\x81", false, true),
        ("a message too large", big, false, true),
        (
            "a malformed frame, and the stream ends",
            b"\x82\x81",
            true,
            true,
        ),
        ("the peer closes", b"\x88\x00", false, true),
    ];
    let mut wrong = Vec::new();
    for (name, bytes, ends, tells_the_peer) in rows {
        let mut socket = opened();
        socket.send(Message::Binary(vec![7; 1_000_000])).unwrap();
        socket.receive(bytes);
        if ends {
            socket.receive_end();
        }
        let _ = socket.next_event();

        // The peer does not read what is sent until what it sends is read.
        let piece = [0; 64 * 1024];
        let takes = (0..3).all(|_| socket.receive(&piece) == piece.len());
        let frames = sent_frames(&mut socket);
        let told = frames.iter().any(|frame| frame.opcode == 8);
        let sent_on = frames.iter().filter(|frame| frame.opcode < 8).count() > 1;
        if !takes || told != tells_the_peer || sent_on || !socket.is_finished() {
            wrong.push((name, takes, told, sent_on, socket.is_finished()));
        }
    }
    assert!(
        wrong.is_empty(),
        "name, takes, told, sent on, finished: {wrong:#?}"
    );
}

#[test]
fn the_key_and_each_mask_come_from_the_callers_randomness() {
    let mut next = 0;
    let counting = move |bytes: &mut [u8]| {
        bytes.iter_mut().for_each(|byte| {
            *byte = next;
            next += 1;
        });
    };
    let mut socket = WebSocket::new(&common::request("GET", "/"), &[], counting).unwrap();
    let head = String::from_utf8(socket.to_send().to_vec()).unwrap();
    // The bytes 0 to 15 in base64, and the answer to them, made with Python.
    assert!(head.contains("sec-websocket-key: AAECAwQFBgcICQoLDA0ODw==\r\n"));
    socket.sent(head.len());
    socket.receive(
        b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
          Sec-WebSocket-Accept: Bz3qJYTGdOe8gUSpLosEdiLKDrk=\r\n\r\n",
    );
    socket.next_event().unwrap();

    socket.send(Message::Text("one".to_owned())).unwrap();
    socket.send(Message::Text("two".to_owned())).unwrap();
    socket.ping(b"three").unwrap();
    socket.close(None).unwrap();
    let masks: Vec<_> = sent_frames(&mut socket)
        .iter()
        .map(|frame| frame.mask)
        .collect();
    assert_eq!(
        masks,
        [
            [16, 17, 18, 19],
            [20, 21, 22, 23],
            [24, 25, 26, 27],
            [28, 29, 30, 31]
        ],
    );
}

#[test]
fn a_write_under_way_when_the_stream_ends_may_still_be_counted() {
    let mut socket = opened();
    socket.send(Message::Binary(vec![7; 1000])).unwrap();
    let under_way = socket.to_send().len();
    socket.receive_end();
    assert_eq!(socket.next_event(), Err(Error::Ended));
    assert_eq!(socket.to_send(), b"");

    socket.sent(under_way);

    assert!(socket.is_finished());
}
