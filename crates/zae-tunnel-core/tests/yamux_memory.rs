//! What the multiplexer holds for a peer that sends what it likes, counted by the
//! allocator of this test's own process. One test only: another would count in
//! the same process.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
};

use zae_tunnel_core::yamux::{Error, Event, Limits, Multiplexer};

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

/// The most an end held at once, over what was held before it.
fn most_held(run: impl FnOnce(&mut Multiplexer)) -> usize {
    let before = HELD.load(SeqCst);
    MOST.store(before, SeqCst);
    run(&mut Multiplexer::server(Limits::default()));
    MOST.load(SeqCst) - before
}

fn frame(kind: u8, flags: u8, stream: u32, length: u32) -> [u8; 12] {
    let [s0, s1, s2, s3] = stream.to_be_bytes();
    let [l0, l1, l2, l3] = length.to_be_bytes();
    [0, kind, 0, flags, s0, s1, s2, s3, l0, l1, l2, l3]
}

const KIBIBYTE: usize = 1024;

#[test]
fn memory_is_bounded() {
    let pings = most_held(|server| {
        for _ in 0..100_000 {
            server.receive(&frame(2, 1, 0, 0));
        }
        assert!(matches!(server.next_event(), Err(Error::Violation(_))));
    });
    assert!(pings < 64 * KIBIBYTE, "unread pongs held {pings}");

    let updates = most_held(|server| {
        server.receive(&frame(1, 1, 1, 0));
        for _ in 0..100_000 {
            server.receive(&frame(1, 0, 1, 1));
            server.receive(&frame(1, 0, 3, 1));
            server.receive(&frame(1, 8, 3, 0));
            server.receive(&frame(2, 2, 0, 1));
        }
        assert!(server.next_event().is_ok());
    });
    assert!(updates < 64 * KIBIBYTE, "window updates held {updates}");

    let byte_by_byte = most_held(|server| {
        server.receive(&frame(1, 1, 1, 0));
        for _ in 0..256 * KIBIBYTE {
            server.receive(&frame(0, 0, 1, 1));
            server.receive(&[0]);
        }
        assert!(server.next_event().is_ok());
    });
    assert!(
        byte_by_byte < 1024 * KIBIBYTE,
        "a stream held {byte_by_byte}"
    );

    let piece = [0; 16 * KIBIBYTE];
    let unread = most_held(|server| {
        for id in (1..).step_by(2).take(256) {
            server.receive(&frame(1, 1, id, 0));
            for _ in 0..16 {
                server.receive(&frame(0, 0, id, 16 * 1024));
                server.receive(&piece);
            }
        }
        assert!(server.next_event().is_ok());
        for id in (1..).step_by(2).take(256 + 1024) {
            // Streams that are refused, and their bytes.
            server.receive(&frame(0, 1, 512 + id, 16 * 1024));
            server.receive(&piece);
        }
    });
    // One buffer at a time may be held twice, while it grows.
    assert!(
        unread < 256 * 256 * KIBIBYTE + 1024 * KIBIBYTE,
        "unread streams held {unread}"
    );

    let reset_and_bytes = most_held(|server| {
        server.receive(&frame(1, 1, 1, 0));
        let Ok(Some(Event::Opened(stream))) = server.next_event() else {
            panic!("not opened");
        };
        server.reset(stream);
        for _ in 0..1000 {
            server.receive(&frame(0, 0, 1, 16 * 1024));
            server.receive(&piece);
        }
    });
    assert!(
        reset_and_bytes < 64 * KIBIBYTE,
        "a reset stream held {reset_and_bytes}"
    );

    let resets = most_held(|server| {
        for id in (1..).step_by(2).take(10_000) {
            server.receive(&frame(1, 1, id, 0));
            server.receive(&frame(1, 8, id, 0));
        }
        while let Ok(Some(_)) = server.next_event() {}
    });
    assert!(resets < 256 * KIBIBYTE, "resets held {resets}");

    let reset_here = most_held(|server| {
        for id in (1..).step_by(2).take(10_000) {
            server.receive(&frame(1, 1, id, 0));
            while let Ok(Some(event)) = server.next_event() {
                if let Event::Opened(stream) = event {
                    server.reset(stream);
                }
            }
        }
    });
    assert!(
        reset_here < 256 * KIBIBYTE,
        "resets that did not go out held {reset_here}"
    );

    let gaps = most_held(|server| {
        let mut buffer = [0; 1024];
        for id in (1..).step_by(4).take(100_000) {
            server.receive(&frame(1, 1, id, 0));
            server.receive(&frame(1, 8, id, 0));
            while server.next_event().unwrap().is_some() {}
            server.transmit(&mut buffer);
        }
    });
    assert!(gaps < 128 * KIBIBYTE, "ids passed by held {gaps}");

    let half_headers = most_held(|server| server.receive(&frame(1, 1, 1, 0)[..11]));
    assert!(half_headers < KIBIBYTE, "half a header held {half_headers}");
}
