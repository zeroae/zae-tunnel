//! What the crate holds, counted by the allocator of this test's own process.
//! One test only: another would count in the same process.

mod common;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
};

use common::{opened, request, sent_frames};
use zae_tunnel_http::{Error, Event, Exchange, Message, RequestBody};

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

/// The most `run` held at once, over what was held before it.
fn most_held(run: impl FnOnce()) -> usize {
    let before = HELD.load(SeqCst);
    MOST.store(before, SeqCst);
    run();
    MOST.load(SeqCst) - before
}

const MEBIBYTE: usize = 1024 * 1024;

#[test]
fn memory_is_bounded() {
    let piece = vec![b'a'; 64 * 1024];

    let gibibyte = most_held(|| {
        let mut exchange = Exchange::new(&request("GET", "/"), RequestBody::None).unwrap();
        exchange.receive(b"HTTP/1.1 200 OK\r\ncontent-length: 1073741824\r\n\r\n");
        let mut received = 0;
        loop {
            match exchange.next_event().unwrap() {
                None => assert_eq!(exchange.receive(&piece), piece.len()),
                Some(Event::Body(bytes)) => received += bytes.len(),
                Some(Event::Response(_)) => {}
                Some(Event::End) => break,
            }
        }
        assert_eq!(received, 1024 * MEBIBYTE);
    });
    assert!(gibibyte < MEBIBYTE, "a response of 1 GiB held {gibibyte}");

    let unread = most_held(|| {
        let mut exchange = Exchange::new(&request("GET", "/"), RequestBody::None).unwrap();
        exchange.receive(b"HTTP/1.1 200 OK\r\n\r\n");
        for _ in 0..1000 {
            exchange.receive(&piece);
        }
        assert_eq!(exchange.receive(&piece), 0, "a full buffer takes no more");
    });
    assert!(unread < MEBIBYTE, "an unread response held {unread}");

    let unsent = most_held(|| {
        for body in [RequestBody::Chunked, RequestBody::Length(u64::MAX)] {
            let mut exchange = Exchange::new(&request("POST", "/"), body).unwrap();
            for _ in 0..1000 {
                exchange.write_body(&piece).unwrap();
            }
            assert_eq!(exchange.write_body(&piece), Ok(0));
        }
    });
    assert!(
        unsent < MEBIBYTE,
        "a request with nothing sent held {unsent}"
    );

    // A frame that says it is far longer than it is.
    let declared = most_held(|| {
        let mut socket = opened();
        socket.receive(b"\x82\x7f\x00\x00\x00\x00\x03\x00\x00\x00then a little");
        assert_eq!(socket.next_event(), Ok(None));
    });
    assert!(declared < MEBIBYTE, "a declared length held {declared}");

    // A message that never ends, in one frame or in fragments.
    for frame in [
        &b"\x82\x7f\x7f\xff\xff\xff\xff\xff\xff\xff"[..],
        b"\x02\x7f\x7f\xff\xff\xff\xff\xff\xff\xff",
    ] {
        endless(frame, b"");
    }
    let fragment = [&b"\x00\x7f\x00\x00\x00\x00\x00\x01\x00\x00"[..], &piece].concat();
    endless(b"\x02\x00", &fragment);

    let unsent = most_held(|| {
        let mut socket = opened();
        let mut taken = 0;
        for _ in 0..1_000_000 {
            taken += usize::from(socket.send(Message::Text(String::new())).is_ok());
            socket.ping(b"ping").unwrap();
        }
        assert!(taken < 64 * 1024, "{taken} messages were taken");
    });
    assert!(
        unsent < MEBIBYTE,
        "messages with nothing sent held {unsent}"
    );
}

/// Feeds a message with no end, and checks that it is refused in time.
fn endless(start: &[u8], more: &[u8]) {
    let zeros = [0; 16 * 1024];
    let more = if more.is_empty() { &zeros } else { more };
    let held = most_held(|| {
        let mut socket = opened();
        socket.receive(start);
        let refused = (0..).find_map(|_| {
            let mut rest = more;
            loop {
                if let Err(error) = socket.next_event() {
                    return Some(error);
                }
                if rest.is_empty() {
                    return None;
                }
                let count = socket.receive(rest);
                assert_ne!(count, 0, "nothing more is taken");
                rest = &rest[count..];
            }
        });
        assert_eq!(refused, Some(Error::TooLarge("a message")));
        assert_eq!(sent_frames(&mut socket)[0].payload, 1009_u16.to_be_bytes());
    });
    // The limit of 64 MiB, and as much again while its buffer grows.
    assert!(held < 256 * MEBIBYTE, "an endless message held {held}");
}
