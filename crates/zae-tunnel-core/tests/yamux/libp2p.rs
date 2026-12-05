//! Our multiplexer with libp2p's `yamux`, the reference for the published format.

use std::{
    cell::RefCell,
    collections::VecDeque,
    io,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use futures::io::{AsyncRead, AsyncWrite};
use yamux::{Connection, ConnectionError, Mode, Stream};
use zae_tunnel_core::yamux::{Error, Event, GoAway, Limits, Multiplexer, Read, StreamId};

use crate::{events, read_to};

/// The channel, as libp2p's end sees it.
#[derive(Clone, Default)]
struct Channel {
    to_theirs: Rc<RefCell<VecDeque<u8>>>,
    from_theirs: Rc<RefCell<VecDeque<u8>>>,
}

impl AsyncRead for Channel {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        match io::Read::read(&mut *self.to_theirs.borrow_mut(), buffer) {
            Ok(0) => Poll::Pending,
            read => Poll::Ready(read),
        }
    }
}

impl AsyncWrite for Channel {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.from_theirs.borrow_mut().extend(bytes);
        Poll::Ready(Ok(bytes.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// Our end and theirs. The test polls theirs, so it needs no runtime.
struct Pair {
    ours: Multiplexer,
    theirs: Connection<Channel>,
    channel: Channel,
    /// The streams we opened, at their end.
    accepted: Vec<Stream>,
    /// How their end's connection ended.
    ended: Option<Result<(), ConnectionError>>,
}

impl Pair {
    /// We are the client, which opens the first stream, or the server.
    fn new(ours: Mode, limits: Limits) -> Pair {
        let channel = Channel::default();
        let (ours, theirs) = match ours {
            Mode::Client => (Multiplexer::client(limits), Mode::Server),
            Mode::Server => (Multiplexer::server(limits), Mode::Client),
        };
        Pair {
            ours,
            theirs: Connection::new(channel.clone(), yamux::Config::default(), theirs),
            channel,
            accepted: Vec::new(),
            ended: None,
        }
    }

    /// Carries what each end has to send to the other, until neither has any.
    fn carry(&mut self) {
        let mut context = Context::from_waker(Waker::noop());
        let mut buffer = [0; 16 * 1024];
        loop {
            while self.ended.is_none()
                && let Poll::Ready(polled) = self.theirs.poll_next_inbound(&mut context)
            {
                match polled {
                    Some(Ok(stream)) => self.accepted.push(stream),
                    Some(Err(error)) => self.ended = Some(Err(error)),
                    None => self.ended = Some(Ok(())),
                }
            }
            let count = self.ours.transmit(&mut buffer);
            self.channel.to_theirs.borrow_mut().extend(&buffer[..count]);
            let back = self.channel.from_theirs.take();
            if count == 0 && back.is_empty() {
                return;
            }
            self.ours.receive(&Vec::from(back));
        }
    }

    fn open_theirs(&mut self) -> Stream {
        let mut context = Context::from_waker(Waker::noop());
        match self.theirs.poll_new_outbound(&mut context) {
            Poll::Ready(stream) => stream.unwrap(),
            Poll::Pending => panic!("their end opened no stream"),
        }
    }

    /// The stream that their end opened.
    fn opened(&mut self) -> StreamId {
        match events(&mut self.ours)[..] {
            [Event::Opened(stream), ..] => stream,
            ref events => panic!("not opened: {events:?}"),
        }
    }
}

fn write(stream: &mut Stream, bytes: &[u8]) -> usize {
    let mut context = Context::from_waker(Waker::noop());
    match Pin::new(stream).poll_write(&mut context, bytes) {
        Poll::Ready(count) => count.unwrap(),
        Poll::Pending => 0,
    }
}

fn finish(stream: &mut Stream) {
    let mut context = Context::from_waker(Waker::noop());
    assert!(Pin::new(stream).poll_close(&mut context).is_ready());
}

/// Everything there is to read, with whether it ended.
fn read_theirs(stream: &mut Stream) -> (Vec<u8>, bool) {
    let mut context = Context::from_waker(Waker::noop());
    let mut bytes = Vec::new();
    let mut buffer = [0; 1000];
    loop {
        match Pin::new(&mut *stream).poll_read(&mut context, &mut buffer) {
            Poll::Ready(Ok(0)) => return (bytes, true),
            Poll::Ready(Ok(count)) => bytes.extend_from_slice(&buffer[..count]),
            Poll::Ready(Err(error)) => panic!("{error}"),
            Poll::Pending => return (bytes, false),
        }
    }
}

/// Four windows of bytes each way at once, and an end each way.
fn exchange(pair: &mut Pair, ours: StreamId, theirs: &mut Stream) {
    let bytes: Vec<u8> = (0..256 * 1024u32).flat_map(u32::to_le_bytes).collect();
    let (mut to_theirs, mut to_ours) = (0, 0);
    let (mut theirs_read, mut ours_read) = (Vec::new(), Vec::new());
    let (mut theirs_ended, mut ours_ended) = (false, false);
    let (mut theirs_finished, mut ours_finished) = (false, false);
    for _ in 0..1000 {
        if !ours_finished {
            to_theirs += pair.ours.write(ours, &bytes[to_theirs..]).unwrap();
            if to_theirs == bytes.len() {
                ours_finished = true;
                pair.ours.finish(ours).unwrap();
            }
        }
        if !theirs_finished {
            to_ours += write(theirs, &bytes[to_ours..]);
            if to_ours == bytes.len() {
                theirs_finished = true;
                finish(theirs);
            }
        }
        pair.carry();
        assert!(pair.ended.is_none(), "{:?}", pair.ended);
        if !theirs_ended {
            let (read, ended) = read_theirs(theirs);
            theirs_read.extend(read);
            theirs_ended = ended;
        }
        if !ours_ended {
            let (read, ended) = read_to(&mut pair.ours, ours);
            ours_read.extend(read);
            ours_ended = ended;
        }
        if theirs_ended && ours_ended {
            break;
        }
    }
    assert!(theirs_read == bytes && ours_read == bytes);
    assert!(theirs_ended && ours_ended);
    assert_eq!(pair.ours.read(ours, &mut [0]), Err(Error::NoStream));
}

#[test]
fn ours_opens_a_stream_to_theirs() {
    for mode in [Mode::Client, Mode::Server] {
        let mut pair = Pair::new(mode, Limits::default());
        let ours = pair.ours.open().unwrap();
        pair.carry();
        let mut theirs = pair.accepted.pop().expect("their end accepted no stream");
        exchange(&mut pair, ours, &mut theirs);
    }
}

#[test]
fn theirs_opens_a_stream_to_ours() {
    for mode in [Mode::Client, Mode::Server] {
        let mut pair = Pair::new(mode, Limits::default());
        let mut theirs = pair.open_theirs();
        assert_eq!(write(&mut theirs, b"first"), 5);
        pair.carry();
        let ours = pair.opened();
        assert_eq!(read_to(&mut pair.ours, ours), (b"first".to_vec(), false));
        exchange(&mut pair, ours, &mut theirs);
    }
}

#[test]
fn a_larger_window_of_ours_is_one_theirs_fills() {
    let limits = Limits {
        window: 1024 * 1024,
        // Room for the window to grow.
        budget: Limits::default().budget + 1024 * 1024,
        ..Limits::default()
    };
    let mut pair = Pair::new(Mode::Client, limits);
    let ours = pair.ours.open().unwrap();
    pair.carry();
    let mut theirs = pair.accepted.pop().unwrap();
    let mut fill = |pair: &mut Pair| {
        let mut written = 0;
        for _ in 0..1000 {
            written += write(&mut theirs, &[0; 16 * 1024]);
            pair.carry();
        }
        assert_eq!(read_to(&mut pair.ours, ours).0.len(), written);
        pair.carry();
        written
    };
    // The window every stream starts with, which doubles as it is read, up to ours.
    let windows = [0; 4].map(|_| fill(&mut pair));
    assert_eq!(windows, [256 * 1024, 512 * 1024, 1024 * 1024, 1024 * 1024]);
    exchange(&mut pair, ours, &mut theirs);
}

#[test]
fn many_streams_open_and_end_in_both_directions() {
    let mut pair = Pair::new(Mode::Client, Limits::default());
    for round in 0..10 {
        let ours: Vec<_> = (0..100).map(|_| pair.ours.open().unwrap()).collect();
        let mut theirs: Vec<_> = (0..100).map(|_| pair.open_theirs()).collect();
        for (index, stream) in ours.iter().enumerate() {
            pair.ours.write(*stream, &[index as u8]).unwrap();
            pair.ours.finish(*stream).unwrap();
        }
        // Theirs opens a stream when it writes, so out of the order of the ids.
        for (index, stream) in theirs.iter_mut().enumerate().rev() {
            assert_eq!(write(stream, &[index as u8]), 1);
            finish(stream);
            pair.carry();
        }
        pair.carry();
        assert!(pair.ended.is_none(), "{:?}", pair.ended);

        let mut accepted = std::mem::take(&mut pair.accepted);
        let mut seen: Vec<_> = accepted.iter_mut().map(|s| read_theirs(s).0[0]).collect();
        seen.sort();
        assert_eq!(seen, (0..100).collect::<Vec<u8>>(), "round {round}");
        accepted.iter_mut().for_each(finish);

        let mut seen = Vec::new();
        for event in events(&mut pair.ours) {
            if let Event::Opened(stream) = event {
                let (read, ended) = read_to(&mut pair.ours, stream);
                assert!(ended);
                seen.extend(read);
                pair.ours.finish(stream).unwrap();
            }
        }
        seen.sort();
        assert_eq!(seen, (0..100).collect::<Vec<u8>>(), "round {round}");
        pair.carry();
        for stream in ours {
            assert_eq!(read_to(&mut pair.ours, stream), (Vec::new(), true));
        }
        for stream in &mut theirs {
            assert_eq!(read_theirs(stream), (Vec::new(), true));
        }
    }
}

#[test]
fn a_reset_crosses_in_both_directions() {
    let mut pair = Pair::new(Mode::Client, Limits::default());
    let [first, second] = [(); 2].map(|()| pair.ours.open().unwrap());
    pair.carry();
    let mut theirs = std::mem::take(&mut pair.accepted);

    pair.ours.reset(first);
    pair.carry();
    let mut context = Context::from_waker(Waker::noop());
    let write = Pin::new(&mut theirs[0]).poll_write(&mut context, b"x");
    assert!(matches!(write, Poll::Ready(Err(_))));

    // Theirs resets a stream that is dropped.
    drop(theirs);
    pair.carry();
    assert_eq!(events(&mut pair.ours), [Event::Reset(second)]);
    assert!(pair.ended.is_none(), "{:?}", pair.ended);
}

#[test]
fn a_ping_of_ours_is_answered_by_theirs() {
    let mut pair = Pair::new(Mode::Client, Limits::default());
    pair.ours.ping(0xdecafbad);
    pair.carry();
    assert_eq!(events(&mut pair.ours), [Event::Pong(0xdecafbad)]);
    // Theirs pings at once, and ends the connection at a wrong answer.
    assert!(pair.ended.is_none(), "{:?}", pair.ended);
}

#[test]
fn a_go_away_crosses_in_both_directions() {
    let mut pair = Pair::new(Mode::Client, Limits::default());
    pair.ours.go_away();
    pair.carry();
    assert!(matches!(
        pair.ended,
        Some(Ok(()) | Err(ConnectionError::Closed))
    ));

    let mut pair = Pair::new(Mode::Client, Limits::default());
    let ours = pair.ours.open().unwrap();
    pair.carry();
    write(&mut pair.accepted[0], b"last");
    let mut context = Context::from_waker(Waker::noop());
    assert!(pair.theirs.poll_close(&mut context).is_ready());
    let bytes = Vec::from(pair.channel.from_theirs.take());
    pair.ours.receive(&bytes);
    assert_eq!(
        events_before_the_end(&mut pair.ours),
        [Event::Readable(ours)]
    );
    let mut buffer = [0; 10];
    assert_eq!(pair.ours.read(ours, &mut buffer), Ok(Read::Bytes(4)));
}

/// What happened before their end went away.
fn events_before_the_end(multiplexer: &mut Multiplexer) -> Vec<Event> {
    let mut events = Vec::new();
    loop {
        match multiplexer.next_event() {
            Ok(event) => events.push(event.expect("their end did not go away")),
            Err(error) => {
                assert_eq!(error, Error::GoAway(GoAway::Normal));
                return events;
            }
        }
    }
}
