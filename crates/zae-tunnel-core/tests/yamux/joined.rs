//! Two of our multiplexers, joined in memory.

use zae_tunnel_core::yamux::{Error, Event, GoAway, Limits, Multiplexer, Read, StreamId};

use crate::{events, frame, read, read_to, sent};

/// The window every stream starts with.
const WINDOW: usize = 256 * 1024;

/// Two ends of one connection.
struct Pair {
    client: Multiplexer,
    server: Multiplexer,
}

impl Pair {
    fn new() -> Pair {
        Pair {
            client: Multiplexer::client(Limits::default()),
            server: Multiplexer::server(Limits::default()),
        }
    }

    /// Carries what each end has to send to the other, until neither has any.
    fn carry(&mut self) {
        loop {
            let (out, back) = (sent(&mut self.client), sent(&mut self.server));
            if out.is_empty() && back.is_empty() {
                return;
            }
            self.server.receive(&out);
            self.client.receive(&back);
        }
    }
}

#[test]
fn a_stream_opens_and_carries_bytes_both_ways() {
    let mut pair = Pair::new();
    let stream = pair.client.open().unwrap();
    assert_eq!(pair.client.write(stream, b"hello").unwrap(), 5);
    pair.carry();

    assert_eq!(
        events(&mut pair.server),
        [Event::Opened(stream), Event::Readable(stream)]
    );
    assert_eq!(read(&mut pair.server, stream), b"hello");
    assert_eq!(pair.server.write(stream, b"hi").unwrap(), 2);
    pair.carry();

    assert_eq!(events(&mut pair.client), [Event::Readable(stream)]);
    assert_eq!(read(&mut pair.client, stream), b"hi");
}

#[test]
fn an_open_stream_is_a_syn_and_an_accepted_one_an_ack() {
    let mut pair = Pair::new();
    let stream = pair.client.open().unwrap();
    pair.client.write(stream, b"hello").unwrap();
    let out = sent(&mut pair.client);
    assert_eq!(
        out,
        [frame(1, 1, 1, 0, b""), frame(0, 0, 1, 5, b"hello")].concat()
    );

    pair.server.receive(&out);
    assert_eq!(sent(&mut pair.server), frame(1, 2, 1, 0, b""));
    pair.server.open().unwrap();
    assert_eq!(sent(&mut pair.server), frame(1, 1, 2, 0, b""));
}

#[test]
fn frames_in_pieces_of_one_byte_are_put_together() {
    let mut pair = Pair::new();
    let stream = pair.client.open().unwrap();
    pair.client.write(stream, b"hello").unwrap();
    for byte in sent(&mut pair.client) {
        pair.server.receive(&[byte]);
    }
    assert_eq!(read(&mut pair.server, stream), b"hello");
}

#[test]
fn a_half_closed_stream_still_carries_bytes_the_other_way() {
    let mut pair = Pair::new();
    let stream = pair.client.open().unwrap();
    pair.client.write(stream, b"ask").unwrap();
    pair.client.finish(stream).unwrap();
    assert_eq!(
        pair.client.write(stream, b"more"),
        Err(Error::Finished),
        "a write after the end"
    );
    pair.carry();
    assert_eq!(read_to(&mut pair.server, stream), (b"ask".to_vec(), true));

    pair.server.write(stream, b"answer").unwrap();
    pair.carry();
    assert_eq!(read(&mut pair.client, stream), b"answer");
    pair.server.finish(stream).unwrap();
    pair.carry();
    assert_eq!(read_to(&mut pair.client, stream), (Vec::new(), true));

    for end in [&mut pair.client, &mut pair.server] {
        assert_eq!(end.read(stream, &mut [0]), Err(Error::NoStream));
        assert_eq!(end.write(stream, b"x"), Err(Error::NoStream));
    }
}

#[test]
fn an_end_goes_out_with_the_last_bytes_or_alone() {
    let mut pair = Pair::new();
    let stream = pair.client.open().unwrap();
    pair.client.write(stream, b"a").unwrap();
    pair.client.finish(stream).unwrap();
    let expected = [frame(1, 1, 1, 0, b""), frame(0, 4, 1, 1, b"a")].concat();
    assert_eq!(sent(&mut pair.client), expected);

    let stream = pair.client.open().unwrap();
    sent(&mut pair.client);
    pair.client.finish(stream).unwrap();
    assert_eq!(sent(&mut pair.client), frame(0, 4, 3, 0, b""));
}

#[test]
fn an_end_is_an_event() {
    for end in [frame(0, 4, 1, 0, b""), frame(1, 4, 1, 0, b"")] {
        let mut server = Multiplexer::server(Limits::default());
        server.receive(&frame(1, 1, 1, 0, b""));
        events(&mut server);
        server.receive(&end);
        let [Event::Readable(stream)] = events(&mut server)[..] else {
            panic!("no event for {end:?}");
        };
        assert_eq!(server.read(stream, &mut [0]), Ok(Read::Ended));
    }
}

#[test]
fn a_reset_ends_a_stream_at_both_ends_at_once() {
    let mut pair = Pair::new();
    let stream = pair.client.open().unwrap();
    let other = pair.client.open().unwrap();
    pair.client.write(stream, b"unread").unwrap();
    pair.carry();
    events(&mut pair.server);

    pair.client.write(stream, b"unsent").unwrap();
    pair.client.reset(stream);
    assert_eq!(pair.client.write(stream, b"x"), Err(Error::NoStream));
    assert_eq!(sent(&mut pair.client), frame(1, 8, 1, 0, b""));

    pair.server.receive(&frame(1, 8, 1, 0, b""));
    assert_eq!(pair.server.read(stream, &mut [0]), Err(Error::NoStream));
    assert_eq!(events(&mut pair.server), [Event::Reset(stream)]);

    pair.server.write(other, b"still here").unwrap();
    pair.carry();
    assert_eq!(read(&mut pair.client, other), b"still here");
    assert_eq!(events(&mut pair.client), [Event::Readable(other)]);
}

#[test]
fn a_stream_reset_before_it_was_seen_is_opened_and_reset() {
    let mut server = Multiplexer::server(Limits::default());
    server.receive(&[frame(0, 1, 1, 2, b"ab"), frame(0, 8, 1, 2, b"cd")].concat());
    let [Event::Opened(stream), Event::Reset(reset)] = events(&mut server)[..] else {
        panic!("not opened and reset");
    };
    assert_eq!(stream, reset);
    assert_eq!(sent(&mut server), b"");
}

#[test]
fn a_stream_reset_before_it_went_out_never_goes_out() {
    let mut client = Multiplexer::client(Limits::default());
    let stream = client.open().unwrap();
    client.reset(stream);
    assert_eq!(sent(&mut client), b"");
}

#[test]
fn bytes_for_a_stream_this_end_reset_are_dropped() {
    let mut pair = Pair::new();
    let stream = pair.client.open().unwrap();
    pair.carry();
    pair.server.write(stream, b"on their way").unwrap();
    pair.client.reset(stream);
    let on_their_way = sent(&mut pair.server);
    pair.client.receive(&on_their_way);
    pair.carry();
    pair.client.receive(&on_their_way);
    assert_eq!(events(&mut pair.client), []);
    assert_eq!(
        events(&mut pair.server),
        [Event::Opened(stream), Event::Reset(stream)]
    );
}

#[test]
fn a_write_takes_what_fits_and_an_event_says_when_there_is_room() {
    let mut pair = Pair::new();
    let stream = pair.client.open().unwrap();
    let bytes = [b'a'; 100 * 1024];
    assert_eq!(pair.client.write(stream, &bytes).unwrap(), 64 * 1024);
    assert_eq!(pair.client.write(stream, b"x").unwrap(), 0);
    assert_eq!(events(&mut pair.client), []);

    pair.carry();
    assert_eq!(events(&mut pair.client), [Event::Writable(stream)]);
    assert_eq!(pair.client.write(stream, &bytes[..10]).unwrap(), 10);
    pair.carry();
    assert_eq!(events(&mut pair.client), [], "no write was cut short");
    assert_eq!(read(&mut pair.server, stream).len(), 64 * 1024 + 10);
}

/// What an app sends, different at every place.
fn pattern(length: usize) -> Vec<u8> {
    (0..length as u32)
        .flat_map(u32::to_le_bytes)
        .take(length)
        .collect()
}

#[test]
fn a_stream_carries_a_window_of_bytes_and_more_as_they_are_read() {
    let mut pair = Pair::new();
    let stream = pair.client.open().unwrap();
    let bytes = pattern(1024 * 1024);
    let mut written = 0;
    while let count @ 1.. = pair.client.write(stream, &bytes[written..]).unwrap() {
        written += count;
        pair.carry();
    }
    let mut received = read(&mut pair.server, stream);
    assert_eq!(received.len(), WINDOW);

    while received.len() < bytes.len() {
        pair.carry();
        written += pair.client.write(stream, &bytes[written..]).unwrap();
        pair.carry();
        received.extend(read(&mut pair.server, stream));
    }
    assert!(received == bytes);
}

#[test]
fn a_window_is_updated_once_half_of_it_was_read() {
    let mut pair = Pair::new();
    let stream = pair.client.open().unwrap();
    let out = sent(&mut pair.client);
    pair.server.receive(&out);
    sent(&mut pair.server);

    let bytes = vec![0; WINDOW];
    pair.server.receive(&frame(0, 0, 1, WINDOW as u32, &bytes));
    let half = &mut vec![0; WINDOW / 2];
    pair.server.read(stream, &mut half[1..]).unwrap();
    assert_eq!(sent(&mut pair.server), b"");
    pair.server.read(stream, &mut [0]).unwrap();
    let update = frame(1, 0, 1, WINDOW as u32 / 2, b"");
    assert_eq!(sent(&mut pair.server), update);

    // A peer that sends no more needs no window.
    pair.server.receive(&frame(0, 4, 1, 10, &[0; 10]));
    read_to(&mut pair.server, stream);
    assert_eq!(sent(&mut pair.server), b"");
}

/// Two ends that let a stream's window grow to 1 MiB, out of this budget.
fn growing(budget: usize) -> Pair {
    let limits = Limits {
        window: 1024 * 1024,
        streams: 2,
        budget,
    };
    Pair {
        client: Multiplexer::client(limits),
        server: Multiplexer::server(limits),
    }
}

/// Writes to a stream until it takes no more, and says what the other end then
/// reads of it. What waited to go out goes out into the room that the read made.
fn fill(pair: &mut Pair, stream: StreamId) -> usize {
    let bytes = [0; 64 * 1024];
    while pair.client.write(stream, &bytes).unwrap() > 0 {
        pair.carry();
    }
    let received = read(&mut pair.server, stream).len();
    pair.carry();
    received
}

#[test]
fn a_window_doubles_each_time_half_of_it_was_read_up_to_the_larger() {
    let mut pair = growing(64 * 1024 * 1024);
    let stream = pair.client.open().unwrap();
    // A stream that is not read yet keeps the window every stream starts with.
    let out = sent(&mut pair.client);
    assert_eq!(out, frame(1, 1, 1, 0, b""));
    pair.server.receive(&out);
    let back = sent(&mut pair.server);
    assert_eq!(back, frame(1, 2, 1, 0, b""));
    pair.client.receive(&back);

    let windows = [0; 4].map(|_| fill(&mut pair, stream));
    assert_eq!(windows, [WINDOW, 2 * WINDOW, 4 * WINDOW, 4 * WINDOW]);
}

#[test]
fn windows_grow_no_further_than_the_budget_lets_them() {
    // The first windows of two streams, and room for one of them to grow by half.
    let mut pair = growing(2 * WINDOW + WINDOW / 2);
    let first = pair.client.open().unwrap();
    let second = pair.client.open().unwrap();
    assert_eq!(fill(&mut pair, first), WINDOW);
    assert_eq!(fill(&mut pair, second), WINDOW);
    assert_eq!(fill(&mut pair, first), WINDOW + WINDOW / 2);
    assert_eq!(fill(&mut pair, second), WINDOW);

    // What a stream grew by is the budget's again once it is over.
    pair.client.reset(first);
    pair.carry();
    assert!(events(&mut pair.server).contains(&Event::Reset(first)));
    assert_eq!(fill(&mut pair, second), WINDOW);
    assert_eq!(fill(&mut pair, second), WINDOW + WINDOW / 2);
}

#[test]
fn a_budget_below_the_first_windows_of_its_streams_counts_as_theirs() {
    // More streams than the budget that is the default has first windows for.
    let limits = Limits {
        window: 1024 * 1024,
        streams: 300,
        ..Limits::default()
    };
    let mut pair = Pair {
        client: Multiplexer::client(limits),
        server: Multiplexer::server(limits),
    };
    let streams: Vec<_> = (0..300).map(|_| pair.client.open().unwrap()).collect();
    assert_eq!(pair.client.open(), Err(Error::TooManyStreams));
    pair.carry();
    // Every one has its first window, and none has room to grow.
    for stream in streams {
        assert_eq!([0; 2].map(|_| fill(&mut pair, stream)), [WINDOW; 2]);
    }
}

#[test]
fn a_stream_whose_reader_stops_stalls_no_other() {
    let mut pair = Pair::new();
    let stopped = pair.client.open().unwrap();
    let other = pair.client.open().unwrap();
    let bytes = [0; 64 * 1024];
    for _ in 0..10 {
        pair.client.write(stopped, &bytes).unwrap();
        pair.carry();
    }
    assert_eq!(pair.client.write(stopped, b"x").unwrap(), 0);

    let mut received = 0;
    for _ in 0..100 {
        assert_eq!(pair.client.write(other, &bytes).unwrap(), bytes.len());
        pair.carry();
        received += read(&mut pair.server, other).len();
        pair.carry();
    }
    assert_eq!(received, 100 * bytes.len());
    assert_eq!(read(&mut pair.server, stopped).len(), WINDOW);
}

#[test]
fn a_small_write_goes_out_beside_a_large_transfer() {
    let mut pair = Pair::new();
    let large = pair.client.open().unwrap();
    let small = pair.client.open().unwrap();
    pair.carry();
    pair.client.write(large, &[b'l'; 64 * 1024]).unwrap();
    let mut buffer = [0; 100];
    assert_eq!(pair.client.transmit(&mut buffer), 100);
    pair.server.receive(&buffer);

    pair.client.write(small, b"small").unwrap();
    let mut buffer = vec![0; 2 * 16 * 1024];
    assert_eq!(pair.client.transmit(&mut buffer), buffer.len());
    pair.server.receive(&buffer);
    assert_eq!(read(&mut pair.server, small), b"small");
}

#[test]
fn a_ping_is_answered() {
    let mut pair = Pair::new();
    pair.client.ping(0x01020304);
    let out = sent(&mut pair.client);
    assert_eq!(out, frame(2, 1, 0, 0x01020304, b""));
    pair.server.receive(&out);
    let back = sent(&mut pair.server);
    assert_eq!(back, frame(2, 2, 0, 0x01020304, b""));
    pair.client.receive(&back);
    assert_eq!(events(&mut pair.client), [Event::Pong(0x01020304)]);
    assert_eq!(events(&mut pair.server), []);
}

#[test]
fn only_the_latest_ping_has_an_answer() {
    let mut client = Multiplexer::client(Limits::default());
    client.ping(1);
    sent(&mut client);
    client.ping(2);
    client.receive(&frame(2, 2, 0, 1, b""));
    assert_eq!(events(&mut client), []);
    client.receive(&frame(2, 2, 0, 2, b"").repeat(2));
    assert_eq!(events(&mut client), [], "it has not gone out");
    sent(&mut client);
    client.receive(&frame(2, 2, 0, 2, b"").repeat(2));
    assert_eq!(events(&mut client), [Event::Pong(2)]);
}

#[test]
fn a_go_away_ends_the_connection_and_what_came_in_stays_readable() {
    let mut pair = Pair::new();
    let stream = pair.client.open().unwrap();
    let ended = pair.client.open().unwrap();
    pair.client.write(stream, b"before").unwrap();
    pair.client.write(ended, b"all of it").unwrap();
    pair.client.finish(ended).unwrap();
    pair.carry();
    pair.client.write(stream, b"after").unwrap();
    pair.client.go_away();
    pair.client.go_away();
    let out = sent(&mut pair.client);
    assert_eq!(out, frame(3, 0, 0, 0, b""));
    pair.server.receive(&out);

    let server = &mut pair.server;
    for _ in 0..4 {
        assert!(server.next_event().unwrap().is_some());
    }
    let gone = Error::GoAway(GoAway::Normal);
    assert_eq!(server.next_event(), Err(gone));
    assert_eq!(server.next_event(), Err(gone));
    assert_eq!(server.open(), Err(gone));
    assert_eq!(server.write(stream, b"x"), Err(gone));
    let mut buffer = [0; 6];
    assert_eq!(server.read(stream, &mut buffer), Ok(Read::Bytes(6)));
    assert_eq!(&buffer, b"before");
    assert_eq!(server.read(stream, &mut buffer), Err(gone));
    assert_eq!(read_to(server, ended), (b"all of it".to_vec(), true));
    assert_eq!(sent(server), b"");

    assert_eq!(pair.client.next_event(), Err(Error::Closed));
    assert_eq!(pair.client.open(), Err(Error::Closed));
    pair.client.receive(&frame(1, 1, 2, 0, b""));
    assert_eq!(pair.client.next_event(), Err(Error::Closed));
}

#[test]
fn a_go_away_follows_the_whole_frame_that_is_going_out() {
    let mut pair = Pair::new();
    let stream = pair.client.open().unwrap();
    pair.client.write(stream, &[b'a'; 1000]).unwrap();
    let mut out = vec![0; 100];
    assert_eq!(pair.client.transmit(&mut out), 100);
    pair.client.go_away();
    out.extend(sent(&mut pair.client));
    pair.server.receive(&out);
    assert_eq!(out.len(), 12 + 12 + 1000 + 12);
    let mut buffer = [0; 1000];
    assert_eq!(pair.server.read(stream, &mut buffer), Ok(Read::Bytes(1000)));
}

#[test]
fn a_go_away_carries_its_code() {
    for (code, expected) in [
        (0, GoAway::Normal),
        (1, GoAway::ProtocolError),
        (2, GoAway::InternalError),
        (3, GoAway::Unknown(3)),
    ] {
        let mut server = Multiplexer::server(Limits::default());
        server.receive(&frame(3, 0, 0, code, b""));
        assert_eq!(server.next_event(), Err(Error::GoAway(expected)));
    }
}
