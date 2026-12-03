//! What a plain session holds for an end that sends what it likes, counted by the
//! allocator of this test's own process. One test only: another would count in the
//! same process.

mod two_cores;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
};

use bytes::Bytes;
use two_cores::{End, forge, plain::TwoPlain, time};
use zae_tunnel_core::session::plain::{Error, Event, Input, Output, StreamId};

struct Counting;

static HELD: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let held = HELD.fetch_add(layout.size(), SeqCst) + layout.size();
        MOST.fetch_max(held, SeqCst);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size(), SeqCst);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// An agent's core, and a client that sends it messages no end made.
struct Attack {
    cores: TwoPlain,
    /// A message to forge others of.
    message: Bytes,
    sequence: i64,
    /// The streams that the agent has.
    opened: Vec<StreamId>,
    ended: Option<Error>,
    /// What it does with a stream that is opened.
    reading: bool,
}

impl Attack {
    /// An attack on an agent that multiplexes or does not.
    fn new(multiplexes: bool) -> Attack {
        let mut cores = match multiplexes {
            true => TwoPlain::open(),
            false => TwoPlain::versions("1.1.69.0", "3.0.196.0"),
        };
        if !multiplexes {
            let [_, agent] = cores.connect();
            let [_, Event::Opened(app)] = agent[..] else {
                panic!("{agent:?}");
            };
            cores.reading(End::Agent, app, false);
        }
        let stream = cores.client.session.open(time(cores.now)).unwrap();
        cores.write(End::Client, stream, b".");
        let message = cores.client.outgoing.remove(0);
        Attack {
            cores,
            message,
            sequence: 1,
            opened: Vec::new(),
            ended: None,
            reading: false,
        }
    }

    /// Sends a message of a type, and takes all that comes out.
    fn send(&mut self, payload_type: u32, payload: &[u8]) {
        let mut message = forge(&self.message, self.sequence, payload).to_vec();
        message[112..116].copy_from_slice(&payload_type.to_be_bytes());
        self.sequence += 1;
        let now = time(self.cores.now);
        let agent = &mut self.cores.agent.session;
        agent.handle(now, Input::Message(message.into()));
        for _ in 0..10_000 {
            match agent.poll(now) {
                Output::Wait(_) => return,
                Output::Event(Event::Opened(stream)) => {
                    let reading = self.reading;
                    agent.handle(now, Input::Reading { stream, reading });
                    self.opened.push(stream);
                }
                Output::Event(Event::Ended(error)) => self.ended = Some(error),
                _ => {}
            }
        }
        panic!("more and more comes out");
    }
}

/// A frame as smux's published format has it.
fn frame(command: u8, id: u32, data: &[u8]) -> Vec<u8> {
    let length = u16::try_from(data.len()).unwrap().to_le_bytes();
    [&[1, command][..], &length, &id.to_le_bytes(), data].concat()
}

/// The most an agent held at once, over what was held before.
fn most_held(multiplexes: bool, run: impl FnOnce(&mut Attack)) -> usize {
    let mut attack = Attack::new(multiplexes);
    let before = HELD.load(SeqCst);
    MOST.store(before, SeqCst);
    run(&mut attack);
    MOST.load(SeqCst) - before
}

const MEBIBYTE: usize = 1 << 20;

#[test]
fn memory_is_bounded() {
    let piece = [0; 60_000];
    let unread = most_held(true, |attack| {
        attack.send(1, &frame(0, 3, b""));
        for _ in 0..2000 {
            attack.send(1, &frame(2, 3, &piece));
        }
        assert_eq!((attack.opened.len(), &attack.ended), (1, &None));
    });
    // What smux holds, twice while its buffer grows, and what the session does.
    assert!(unread < 16 * MEBIBYTE, "an unread stream held {unread}");
    assert!(unread > 4 * MEBIBYTE, "only {unread}");

    let byte_by_byte = most_held(true, |attack| {
        for id in (3..).step_by(2).take(256) {
            attack.send(1, &frame(0, id, b""));
        }
        let frames: Vec<u8> = (0..256).flat_map(|at| frame(2, 3 + 2 * at, &[0])).collect();
        for _ in 0..20_000 {
            attack.send(1, &frames);
        }
    });
    assert!(
        byte_by_byte < 16 * MEBIBYTE,
        "streams byte by byte held {byte_by_byte}"
    );

    let opened_and_closed = most_held(true, |attack| {
        attack.reading = true;
        let mut frames = Vec::new();
        for id in (3..).step_by(2).take(20_000) {
            frames.clear();
            frames.extend(frame(0, id, b""));
            frames.extend(frame(2, id, &[0; 100]));
            frames.extend(frame(1, id, b""));
            attack.send(1, &frames);
        }
        assert!(attack.opened.len() > 256);
        attack.opened.clear();
    });
    assert!(
        opened_and_closed < 2 * MEBIBYTE,
        "streams that are over held {opened_and_closed}"
    );

    let opened = most_held(true, |attack| {
        for id in (3..).step_by(2).take(100_000) {
            attack.send(1, &frame(0, id, b""));
        }
        assert!(matches!(attack.ended, Some(Error::Violation(_))));
    });
    assert!(opened < 2 * MEBIBYTE, "streams held {opened}");

    for multiplexes in [true, false] {
        let nothings = most_held(multiplexes, |attack| {
            for _ in 0..100_000 {
                attack.send(1, &frame(3, 0, b""));
                attack.send(1, b"");
                attack.send(10, &[0, 0, 0, 1]);
                attack.send(10, &[0, 0, 0, 9]);
            }
        });
        assert!(nothings < 4 * MEBIBYTE, "nothings held {nothings}");
    }

    let single = most_held(false, |attack| {
        for _ in 0..2000 {
            attack.send(1, &piece);
            attack.send(10, &[0, 0, 0, 9]);
        }
        assert!(attack.opened.is_empty());
    });
    assert!(single < 4 * MEBIBYTE, "an unread stream held {single}");

    // A close that the client says again and again, and the bytes that open one.
    let again = most_held(false, |attack| {
        attack.reading = true;
        attack.send(1, b".");
        for _ in 0..20_000 {
            attack.send(10, &[0, 0, 0, 1]);
            attack.send(10, &[0, 0, 0, 1]);
            attack.send(1, b".");
        }
        attack.opened.clear();
    });
    assert!(again < 4 * MEBIBYTE, "streams that are over held {again}");
}
