//! How fast one stream goes over a link whose round trip takes time, on a clock that
//! the test owns. The link carries any number of bytes at once, so what limits the
//! rate is what the two cores let be on the way: the session layer's window and the
//! stream's own.

mod two_cores;

use std::{collections::VecDeque, mem};

use bytes::Bytes;
use two_cores::{
    End,
    tunnel::{START, TwoTunnels},
};
use zae_tunnel_core::tunnel::{Input, Settings, StreamId};

/// The rate that a session carries at least, in each direction (the spec's "Speed
/// and bulk").
const LEAST_RATE: f64 = 40_000_000.0;

/// What each way of a measurement carries.
const BYTES: usize = 32 << 20;

/// A link that delivers each message a while after it was sent, in order.
struct Link {
    one_way: u64,
    on_the_way: VecDeque<(u64, End, Bytes)>,
}

/// The bytes a second that one stream carries from an end, with a round trip of so
/// many milliseconds.
fn rate(from: End, round_trip: u64) -> f64 {
    let mut cores = TwoTunnels::open(Settings::default());
    let stream = cores.client.open(cores.now, "web").unwrap();
    cores.run();
    let to = other(from);
    let mut link = Link {
        one_way: round_trip / 2,
        on_the_way: VecDeque::new(),
    };
    let payload = vec![7; BYTES];
    let (mut written, began) = (0, cores.now);
    for _ in 0..10_000_000 {
        let now = cores.now;
        while written < BYTES {
            let count = cores.core(from).write(now, stream, &payload[written..]);
            match count.unwrap() {
                0 => break,
                count => written += count,
            }
        }
        if read(&cores, to, stream) == BYTES {
            let took = (cores.now - began) as f64 / 1000.0;
            return BYTES as f64 / took;
        }
        for end in [End::Client, End::Agent] {
            let sent = mem::take(&mut cores.core(end).outgoing);
            let at = now + link.one_way;
            link.on_the_way
                .extend(sent.into_iter().map(|it| (at, end, it)));
        }
        let due = link.on_the_way.front().map(|(at, ..)| *at);
        if due.is_some_and(|due| due <= now) {
            while let Some((_, end, message)) = link.on_the_way.pop_front_if(|(at, ..)| *at <= now)
            {
                cores.core(other(end)).handle(now, Input::Message(message));
            }
            continue;
        }
        let calls = [End::Client, End::Agent].map(|end| cores.core(end).next_call);
        let next = calls.into_iter().flatten().chain(due).min();
        let next = next.expect("something waits for a time");
        let now = next.max(now + 1).max(START);
        cores.now = now;
        for end in [End::Client, End::Agent] {
            cores.core(end).poll(now);
        }
    }
    panic!("the transfer never ends");
}

fn read(cores: &TwoTunnels, end: End, stream: StreamId) -> usize {
    let core = match end {
        End::Client => &cores.client,
        End::Agent => &cores.agent,
    };
    core.read.get(&stream).map_or(0, Vec::len)
}

fn other(end: End) -> End {
    match end {
        End::Client => End::Agent,
        End::Agent => End::Client,
    }
}

/// The round trip the examples saw from the owner's machine to AWS's session service, as
/// the median of a small echo during a 1 GB transfer: 18 to 22 ms (#119).
const ROUND_TRIP: u64 = 20;

#[test]
fn a_stream_carries_the_least_rate_each_way_over_a_link_that_takes_time() {
    for from in [End::Client, End::Agent] {
        let rate = rate(from, ROUND_TRIP);
        assert!(
            rate >= LEAST_RATE,
            "{from:?} sends {rate:.0} bytes a second"
        );
    }
}
