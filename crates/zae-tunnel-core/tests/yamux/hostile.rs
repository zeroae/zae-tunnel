//! A peer that is broken or hostile.

use zae_tunnel_core::yamux::{Error, Event, Limits, Multiplexer, Read, StreamId};

use crate::{events, frame, sent};

const WINDOW: u32 = 256 * 1024;

/// An end to which its peer, a client, sent these frames.
fn server(frames: &[Vec<u8>]) -> Multiplexer {
    let mut server = Multiplexer::server(Limits::default());
    server.receive(&frames.concat());
    server
}

fn open(stream: u32) -> Vec<u8> {
    frame(1, 1, stream, 0, b"")
}

fn data(stream: u32, flags: u16, length: u32) -> Vec<u8> {
    frame(0, flags, stream, length, &vec![b'a'; length as usize])
}

/// The streams the peer opened.
fn opened(multiplexer: &mut Multiplexer) -> Vec<StreamId> {
    let opened = |event| match event {
        Event::Opened(stream) => Some(stream),
        _ => None,
    };
    events(multiplexer).into_iter().filter_map(opened).collect()
}

/// Fails unless these frames end the connection with a protocol error.
#[track_caller]
fn assert_violation(frames: &[Vec<u8>]) {
    let mut server = server(frames);
    let error = loop {
        match server.next_event() {
            Ok(Some(_)) => {}
            Ok(None) => panic!("the connection goes on"),
            Err(error) => break error,
        }
    };
    assert!(matches!(error, Error::Violation(_)), "{error:?}");
    assert_eq!(sent(&mut server), frame(3, 0, 0, 1, b""));

    // Nothing more is taken from such a peer.
    server.receive(&open(101));
    assert_eq!(server.next_event(), Err(error));
    assert_eq!(sent(&mut server), b"");
}

#[test]
fn a_version_that_is_not_zero_ends_the_connection() {
    let mut open = open(1);
    open[0] = 1;
    assert_violation(&[open]);
}

#[test]
fn a_frame_of_an_unknown_type_ends_the_connection() {
    assert_violation(&[frame(4, 0, 0, 0, b"")]);
}

#[test]
fn a_stream_that_is_the_session_ends_the_connection() {
    assert_violation(&[data(0, 0, 1)]);
    assert_violation(&[frame(1, 0, 0, 1, b"")]);
    assert_violation(&[open(0)]);
}

#[test]
fn a_ping_or_a_go_away_of_a_stream_ends_the_connection() {
    assert_violation(&[open(1), frame(2, 1, 1, 0, b"")]);
    assert_violation(&[open(1), frame(3, 0, 1, 0, b"")]);
}

#[test]
fn a_ping_that_neither_asks_nor_answers_ends_the_connection() {
    assert_violation(&[frame(2, 0, 0, 0, b"")]);
}

#[test]
fn a_stream_with_an_id_of_this_ends_ends_the_connection() {
    assert_violation(&[open(2)]);
}

#[test]
fn an_id_used_twice_ends_the_connection() {
    assert_violation(&[open(1), open(1)]);
    assert_violation(&[open(1), frame(1, 8, 1, 0, b""), open(1)]);

    let mut server = server(&[open(1), open(3), data(3, 4, 0)]);
    let [first, second] = opened(&mut server)[..] else {
        panic!("not two streams");
    };
    server.reset(first);
    server.finish(second).unwrap();
    assert_eq!(server.read(second, &mut [0]), Ok(Read::Ended));
    sent(&mut server);
    server.receive(&open(3));
    assert!(matches!(server.next_event(), Err(Error::Violation(_))));
}

#[test]
fn ids_may_come_out_of_order_but_once() {
    let mut server = server(&[open(9), open(3), open(5), open(1), open(7)]);
    assert_eq!(opened(&mut server).len(), 5);

    for used in [1, 3, 5, 7, 9] {
        assert_violation(&[
            open(9),
            open(3),
            open(5),
            open(1),
            open(7),
            frame(1, 8, used, 0, b""),
            open(used),
        ]);
    }
    assert_violation(&[open(u32::MAX), open(u32::MAX)]);
}

#[test]
fn bytes_over_a_streams_window_end_the_connection() {
    assert_violation(&[data(1, 1, WINDOW + 1)]);
    assert_violation(&[open(1), data(1, 0, WINDOW), data(1, 0, 1)]);
    // Its header is enough.
    assert_violation(&[open(1), frame(0, 0, 1, u32::MAX, b"")]);

    let mut server = server(&[open(1), data(1, 0, WINDOW)]);
    assert_eq!(events(&mut server).len(), 2);
}

#[test]
fn bytes_after_a_streams_end_end_the_connection() {
    assert_violation(&[data(1, 5, 1), data(1, 0, 1)]);

    // An end that is said twice is not more bytes.
    let mut server = server(&[data(1, 5, 1), data(1, 4, 0), frame(1, 0, 1, 9, b"")]);
    assert_eq!(events(&mut server).len(), 2);
}

#[test]
fn a_window_too_large_to_count_ends_the_connection() {
    assert_violation(&[open(1), frame(1, 0, 1, u32::MAX, b"")]);
    assert_violation(&[frame(1, 1, 1, u32::MAX, b"")]);
    assert!(
        server(&[frame(1, 1, 1, u32::MAX - WINDOW, b"")])
            .next_event()
            .is_ok()
    );
}

#[test]
fn frames_for_a_stream_that_is_not_there_are_dropped() {
    let mut server = server(&[
        data(1, 0, 100),
        frame(1, 0, 1, u32::MAX, b""),
        frame(1, 8, 1, 0, b""),
        data(1, 4, 3),
        data(2, 2, 3),
        open(1),
        data(1, 0, 1),
    ]);
    let [stream] = opened(&mut server)[..] else {
        panic!("not one stream");
    };
    let mut buffer = [0; 10];
    assert_eq!(server.read(stream, &mut buffer), Ok(Read::Bytes(1)));
}

#[test]
fn a_stream_over_the_limit_is_refused_and_the_others_go_on() {
    let limits = Limits {
        streams: 2,
        ..Limits::default()
    };
    let mut server = Multiplexer::server(limits);
    server.receive(
        &[
            open(1),
            open(3),
            data(5, 1, 3),
            data(5, 0, 3),
            data(1, 0, 1),
        ]
        .concat(),
    );
    let [first, _] = opened(&mut server)[..] else {
        panic!("not two streams");
    };
    let answers = [
        frame(1, 8, 5, 0, b""),
        frame(1, 2, 1, 0, b""),
        frame(1, 2, 3, 0, b""),
    ];
    assert_eq!(sent(&mut server), answers.concat());

    // A stream that was reset leaves its place once that went out.
    server.reset(first);
    server.receive(&open(7));
    assert_eq!(
        sent(&mut server),
        [frame(1, 8, 7, 0, b""), frame(1, 8, 1, 0, b"")].concat()
    );
    server.receive(&open(9));
    assert_eq!(sent(&mut server), frame(1, 2, 9, 0, b""));

    // So does one the peer reset, once the event was taken.
    server.receive(&[frame(1, 8, 3, 0, b""), open(11)].concat());
    assert_eq!(sent(&mut server), frame(1, 8, 11, 0, b""));
    assert_eq!(events(&mut server).len(), 2);
    server.receive(&open(13));
    assert_eq!(opened(&mut server).len(), 1);

    // An id that was refused was used.
    server.receive(&open(5));
    assert!(matches!(server.next_event(), Err(Error::Violation(_))));
}

#[test]
fn this_end_opens_no_stream_over_the_limit() {
    let limits = Limits {
        streams: 2,
        ..Limits::default()
    };
    let mut server = Multiplexer::server(limits);
    server.receive(&[open(1), open(3)].concat());
    let first = server.open().unwrap();
    server.open().unwrap();
    assert_eq!(server.open(), Err(Error::TooManyStreams));
    server.reset(first);
    assert!(server.open().is_ok());
}

#[test]
fn a_stream_the_budget_has_no_first_window_for_is_refused() {
    // The first windows of three streams, for streams of both ends.
    let limits = Limits {
        budget: 3 * 256 * 1024,
        ..Limits::default()
    };
    let mut server = Multiplexer::server(limits);
    server.receive(&[open(1), open(3)].concat());
    let mine = server.open().unwrap();
    assert_eq!(server.open(), Err(Error::TooManyStreams));
    server.receive(&open(5));
    assert_eq!(opened(&mut server).len(), 2);
    let answers = [
        frame(1, 8, 5, 0, b""),
        frame(1, 2, 1, 0, b""),
        frame(1, 2, 3, 0, b""),
        frame(1, 1, 2, 0, b""),
    ];
    assert_eq!(sent(&mut server), answers.concat());

    // A stream that is over leaves its first window to another.
    server.reset(mine);
    assert_eq!(sent(&mut server), frame(1, 8, 2, 0, b""));
    server.receive(&open(7));
    assert_eq!(opened(&mut server).len(), 1);
}

#[test]
fn more_to_answer_than_is_kept_ends_the_connection() {
    let ping = frame(2, 1, 0, 7, b"");
    assert_violation(&[ping.repeat(1025)]);

    let mut server = server(&[ping.repeat(1024)]);
    assert_eq!(sent(&mut server), frame(2, 2, 0, 7, b"").repeat(1024));
    server.receive(&ping.repeat(1024));
    assert_eq!(server.next_event(), Ok(None));

    let opens = (0..256 + 1025).map(|index| open(1 + 2 * index));
    assert_violation(&opens.collect::<Vec<_>>());
}

#[test]
fn hostile_bytes_are_taken_or_end_the_connection() {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut pick = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 32) as usize % below
    };
    let (mut violations, mut goes_on) = (0, 0);
    for _ in 0..20_000 {
        let limits = Limits {
            streams: 4,
            ..Limits::default()
        };
        let mut server = Multiplexer::server(limits);
        let ours = server.open().unwrap();
        for _ in 0..20 {
            let length = [0, 1, 5, 40, WINDOW, u32::MAX][[pick(4), pick(6)][pick(8) / 7]];
            let payload = vec![b'a'; (length as usize).min(pick(50))];
            let stream = [1, 2, 3, 5, 7, 9, 0, u32::MAX][[pick(6), pick(8)][pick(8) / 7]];
            let flags = [0, 1, 2, 4, 8, 5, 0xffff][pick(7)];
            let mut bytes = frame(pick(4) as u8, flags, stream, length, &payload);
            if pick(40) == 0 {
                let place = pick(bytes.len());
                bytes[place] = pick(256) as u8;
            }
            bytes.truncate(if pick(20) == 0 { 11 } else { bytes.len() });
            for piece in bytes.chunks(1 + pick(20)) {
                server.receive(piece);
            }
            let mut streams = vec![ours];
            while let Ok(Some(event)) = server.next_event() {
                if let Event::Opened(stream) = event {
                    streams.push(stream);
                }
            }
            for stream in streams {
                match pick(5) {
                    0 => {
                        server.reset(stream);
                    }
                    1 => drop(server.finish(stream)),
                    2 => drop(server.write(stream, &[0; 100])),
                    _ => drop(server.read(stream, &mut [0; 100])),
                }
            }
            server.transmit(&mut [0; 64][..pick(64)]);
        }
        match server.next_event() {
            Ok(_) => goes_on += 1,
            Err(Error::Violation(_)) => violations += 1,
            Err(_) => {}
        }
        sent(&mut server);
    }
    assert!(
        violations > 1000 && goes_on > 100,
        "{violations}, {goes_on}"
    );
}

/// The bytes of a frame go to the stream that was there at its header, or nowhere.
#[test]
fn bytes_for_a_stream_that_this_end_has_not_opened_never_reach_it() {
    let mut client = Multiplexer::client(Limits::default());
    client.receive(&frame(0, 0, 1, u32::MAX, b""));
    let stream = client.open().unwrap();
    for _ in 0..32 {
        client.receive(&[b'a'; 16 * 1024]);
    }
    assert_eq!(client.read(stream, &mut [0; 16]), Ok(Read::Waiting));
    assert_eq!(events(&mut client), []);
}
