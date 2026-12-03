//! What an agent's core holds for a client that has a good grant and sends what it
//! likes, counted by the allocator of this test's own process, so what the test
//! holds counts too. One test only: another would count in the same process.

mod two_cores;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
};

use two_cores::{
    time,
    tunnel::{Broker, RawChannel, broker, raw_grant},
};
use zae_tunnel_core::{
    session,
    tunnel::{Error, Event, Input},
    yamux,
};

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

/// The most that was held at once while a client sent what it likes, over what was
/// held before. Its reserved stream, which has the id 1, is open.
fn most_held(run: impl FnOnce(&mut RawChannel)) -> usize {
    let mut raw = RawChannel::client(&broker().sign(&raw_grant()));
    raw.put(&frame(1, 1, 1, 0));
    raw.core.events.clear();
    let before = HELD.load(SeqCst);
    MOST.store(before, SeqCst);
    run(&mut raw);
    MOST.load(SeqCst) - before
}

fn frame(kind: u8, flags: u8, stream: u32, length: u32) -> [u8; 12] {
    let [s0, s1, s2, s3] = stream.to_be_bytes();
    let [l0, l1, l2, l3] = length.to_be_bytes();
    [0, kind, 0, flags, s0, s1, s2, s3, l0, l1, l2, l3]
}

/// A data frame.
fn data(stream: u32, bytes: &[u8]) -> Vec<u8> {
    [&frame(0, 0, stream, bytes.len() as u32), bytes].concat()
}

const KIBIBYTE: usize = 1024;

#[test]
fn memory_is_bounded() {
    // Streams that are refused and reset, and refusals that are not read.
    let refusals = most_held(|raw| {
        let mut ids = (3..).step_by(2);
        for _ in 0..400 {
            let (mut opened, mut reset) = (Vec::new(), Vec::new());
            for id in ids.by_ref().take(200) {
                opened.extend_from_slice(&frame(1, 1, id, 0));
                opened.extend_from_slice(&data(id, b"\x02db"));
                reset.extend_from_slice(&frame(1, 8, id, 0));
            }
            raw.put(&opened);
            raw.put(&reset);
            raw.take();
        }
        assert_eq!(raw.core.events, []);
    });
    assert!(refusals < 1024 * KIBIBYTE, "refusals held {refusals}");

    // Messages that are passed over, and one that is not whole.
    let passed_over = most_held(|raw| {
        let message = [&[200, 0xff, 0xff][..], &[0; 0xffff]].concat();
        for _ in 0..40 {
            for piece in message.chunks(16 * KIBIBYTE) {
                raw.put(&data(1, piece));
                raw.take();
            }
        }
        raw.put(&data(1, &message[..60_000]));
        assert_eq!(raw.core.events, []);
    });
    assert!(passed_over < 1024 * KIBIBYTE, "messages held {passed_over}");

    // Names that are not whole, of as many streams as there may be.
    let names = most_held(|raw| {
        for id in (3..).step_by(2).take(1000) {
            let begun = [&[255][..], &[b'm'; 254]].concat();
            raw.put(&[&frame(1, 1, id, 0)[..], &data(id, &begun)].concat());
            raw.take();
        }
        assert_eq!(raw.core.events, []);
    });
    assert!(names < 1024 * KIBIBYTE, "names held {names}");

    // Grants whose key is not known, while the driver gets the keys.
    let unknown = most_held(|raw| {
        let grant = Broker::new("key-2", 2).sign(&raw_grant());
        let length = (grant.len() as u16).to_be_bytes();
        let message = [&[2], &length[..], grant.as_bytes()].concat();
        // As much as the window of the stream lets it send.
        for _ in 0..(256 * KIBIBYTE / message.len()) {
            raw.put(&data(1, &message));
            raw.take();
        }
        assert_eq!(raw.core.events, [Event::GrantKeysNeeded]);
        raw.put(&data(1, &[0; 600]));
        let over = Event::Ended(Error::Streams(yamux::Error::Violation(
            "bytes over a stream's window",
        )));
        assert_eq!(raw.core.events[1..], [over]);
    });
    assert!(unknown < 1536 * KIBIBYTE, "grants held {unknown}");

    // A driver that does not take what comes out.
    let not_taken = most_held(|raw| {
        for id in (3..).step_by(2).take(10_000) {
            let opened = [&frame(1, 1, id, 0)[..], &data(id, b"\x03web")].concat();
            let message = raw.seal(&opened);
            let write = session::Input::Write(&message);
            raw.session.session.handle(time(raw.now), write);
            raw.session.poll(raw.now);
            for message in std::mem::take(&mut raw.session.outgoing) {
                let now = time(raw.now);
                raw.core.tunnel.handle(now, Input::Message(message));
            }
        }
    });
    assert!(
        not_taken < 4096 * KIBIBYTE,
        "a driver's delay held {not_taken}"
    );

    // A client that lets the agent send as much as it likes, and goes away.
    let gone = most_held(|raw| {
        for id in (3..).step_by(2).take(255) {
            let opened = [&frame(1, 1, id, 0)[..], &data(id, b"\x03web")].concat();
            let window = frame(1, 0, id, 0x4000_0000);
            raw.put(&[&opened[..], &window].concat());
        }
        let opened = raw.core.events.iter().filter_map(|event| match event {
            Event::Opened { stream, .. } => Some(*stream),
            _ => None,
        });
        let streams: Vec<_> = opened.collect();
        assert_eq!(streams.len(), 255);
        raw.core.events.clear();

        let bytes = [0; 16 * KIBIBYTE];
        for hour in 0..10 {
            for stream in &streams {
                for _ in 0..20 {
                    let written = raw.core.write(raw.now, *stream, &bytes);
                    assert!(written.is_ok(), "{hour}: {written:?}");
                }
            }
            // What was sent went out, and the driver reconnects when it is asked to.
            for _ in 0..40 {
                raw.core.outgoing.clear();
                if raw.core.events.contains(&Event::Reconnect) {
                    let token = "token";
                    raw.core.handle(raw.now, Input::Connected { token });
                }
                raw.core.events.clear();
                raw.now += 500;
                raw.core.poll(raw.now);
            }
        }
        assert_eq!(raw.core.next_call, None);
        assert_eq!(raw.core.outgoing.len(), 0);
    });
    // Of each stream what waits to go out, and of the session what is on its way.
    assert!(
        gone < 20 * 1024 * KIBIBYTE,
        "a client that went held {gone}"
    );
    println!("a client that went held {gone}");
}
