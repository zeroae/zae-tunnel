//! The rate cap: how hard an end pushes, on a clock that the test owns.
//!
//! The tolerance is `ALLOWANCE` and one message: over any stretch of time, an end sends
//! the bytes that its cap allows for as long, and these beside.

mod two_cores;

use std::{collections::BTreeMap, mem, num::NonZeroU64, time::Duration};

use bytes::Bytes;
use two_cores::{
    End, TwoCores, payload,
    plain::TwoPlain,
    read,
    tunnel::{self, TwoTunnels},
};
use zae_tunnel_core::{
    grant::Refusal,
    session::{Event, Input, Settings, plain},
    tunnel::{Event as TunnelEvent, Input as TunnelInput, Settings as TunnelSettings, StreamId},
};

const ENDS: [End; 2] = [End::Client, End::Agent];

/// What an end may send at once after it was quiet, as the time it takes at the cap.
const ALLOWANCE: u64 = 100;

/// The bytes before the payload in a message of AWS's.
const HEADER: u64 = 120;

const MB: u64 = 1_000_000;

fn cap(bytes: u64) -> Option<NonZeroU64> {
    NonZeroU64::new(bytes)
}

fn settings(bytes: u64) -> Settings {
    Settings {
        rate_cap: cap(bytes),
        ..Settings::default()
    }
}

/// What an end sent of its stream, with the times.
#[derive(Default)]
struct Meter {
    sent: Vec<(u64, u64)>,
}

impl Meter {
    fn take(&mut self, now: u64, messages: &[Bytes]) {
        for message in messages {
            if read(message).kind.ends_with("_stream_data") {
                self.sent.push((now, message.len() as u64));
            }
        }
    }

    fn bytes(&self) -> u64 {
        self.sent.iter().map(|(_, bytes)| bytes).sum()
    }

    /// Over no stretch of time is it more than the cap allows.
    #[track_caller]
    fn is_within(&self, cap: u64, message: u64) {
        for (first, (began, _)) in self.sent.iter().enumerate() {
            let mut bytes = 0;
            for (at, more) in &self.sent[first..] {
                bytes += more;
                let allowed = cap * (at - began + ALLOWANCE) / 1000 + message;
                assert!(bytes <= allowed, "{bytes} in {} ms", at - began);
            }
        }
    }
}

/// Lets time pass until the next time at which a core wants to be called, or this one.
fn next_call(cores: &mut TwoCores, until: u64) {
    let calls = ENDS.map(|end| cores.core(end).next_call);
    let next = calls.into_iter().flatten().fold(until, u64::min);
    assert!(
        next > cores.now,
        "it is to be called at once, again and again"
    );
    cores.wait(next - cores.now);
}

/// Carries bytes from an end to the other, writing when it is told that there is room,
/// and gives what crossed.
fn carry(cores: &mut TwoCores, from: End, bytes: &[u8]) -> Meter {
    let (to, mut meter) = (other(from), Meter::default());
    let mut left = &bytes[cores.write(from, bytes)..];
    let until = cores.core(to).bytes.len() + bytes.len();
    loop {
        let now = cores.now;
        meter.take(now, &cores.core(from).outgoing);
        cores.run();
        let writable = mem::take(&mut cores.core(from).events);
        if writable.contains(&Event::Writable) {
            left = &left[cores.write(from, left)..];
        } else if cores.core(to).bytes.len() == until {
            return meter;
        } else {
            next_call(cores, u64::MAX);
        }
    }
}

fn other(end: End) -> End {
    match end {
        End::Client => End::Agent,
        End::Agent => End::Client,
    }
}

#[test]
fn a_session_sends_at_its_cap() {
    for end in ENDS {
        for (cap, bytes) in [
            (MB, 5 * MB),
            (100_000, 500_000),
            (2000, 10_000),
            (40 * MB, 8 * MB),
        ] {
            let mut cores = TwoCores::open(settings(cap));
            let sent = payload(bytes as usize);
            let began = cores.now;

            let meter = carry(&mut cores, end, &sent);

            assert!(cores.core(other(end)).bytes == sent);
            meter.is_within(cap, 1024 + HEADER);
            // Nor does it take longer than its messages do at the cap.
            let took = cores.now - began;
            let expected = meter.bytes() * 1000 / cap;
            assert!(
                took <= expected + 1,
                "{took} and not {expected} ms at {cap}"
            );
        }
    }
}

#[test]
fn with_no_cap_nothing_is_limited() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        let sent = payload(8 << 20);
        let began = cores.now;
        let meter = carry(&mut cores, end, &sent);
        assert!(cores.core(other(end)).bytes == sent);
        assert_eq!((cores.now, meter.sent.len()), (began, 8 << 10));
    }
}

/// Carries what an end writes for so long, which is as much as there is room for, and
/// gives what crossed.
fn carry_for(cores: &mut TwoCores, from: End, millis: u64) -> Meter {
    let mut meter = Meter::default();
    let until = cores.now + millis;
    while cores.now < until {
        while cores.write(from, &[7; 5000]) > 0 && cores.core(from).outgoing.len() < 1000 {}
        let now = cores.now;
        meter.take(now, &cores.core(from).outgoing);
        cores.run();
        next_call(cores, until);
    }
    meter
}

#[test]
fn a_cap_is_changed_while_a_session_runs() {
    for end in ENDS {
        let mut cores = TwoCores::open(settings(100_000));
        let mut before = 100_000;
        for cap in [100_000, MB, 20_000, MB] {
            let now = cores.now;
            let input = Input::RateCap(NonZeroU64::new(cap));
            cores.core(end).handle(now, input);
            let meter = carry_for(&mut cores, end, 5000);
            meter.is_within(cap, 1024 + HEADER);
            // What the last piece under the cap before still owed is waited for first.
            let owed = cap * (1024 + HEADER) / before;
            assert!(
                meter.bytes() >= 5 * cap - 2000 - owed,
                "{} at {cap}",
                meter.bytes()
            );
            before = cap;
        }

        let now = cores.now;
        assert!(cores.write(end, &payload(1 << 20)) < 1 << 20);
        cores.run();
        cores.core(end).handle(now, Input::RateCap(None));
        assert_eq!(cores.core(end).events.pop(), Some(Event::Writable));
        assert_eq!(cores.write(end, &payload(1 << 20)), 1 << 20);
        cores.run();
        cores.core(end).handle(now, Input::RateCap(cap(MB)));
        carry_for(&mut cores, end, 1000).is_within(MB, 1024 + HEADER);
    }
}

/// What an end owes under its old cap is still waited for under a new one: a change
/// of cap lets nothing go at once that neither cap would. With no cap, nothing is owed.
#[test]
fn a_new_cap_waits_for_what_was_owed_under_the_old_one() {
    for end in ENDS {
        let mut cores = TwoCores::open(settings(1000));
        let began = cores.now;
        assert_eq!(cores.write(end, &[7; 1024]), 1024);
        cores.run();

        let now = cores.now;
        cores.core(end).handle(now, Input::RateCap(cap(2000)));
        assert_eq!(cores.write(end, b"next"), 0);
        let meter = carry_for(&mut cores, end, 3000);
        // The first piece is paid for at the old cap, less what may be made up for.
        let (first, _) = meter.sent[0];
        let owed = (1024 + HEADER) * 1000 / 1000 - ALLOWANCE;
        assert!(
            first - began >= owed,
            "the next piece went after {} ms",
            first - began
        );
        meter.is_within(2000, 1024 + HEADER);

        let now = cores.now;
        assert!(cores.write(end, &[7; 1024]) < 1024);
        cores.core(end).handle(now, Input::RateCap(None));
        cores.core(end).handle(now, Input::RateCap(cap(1000)));
        assert!(cores.write(end, &[7; 1024]) > 0);
    }
}

/// The cap is a number of an end's own, for what it sends.
#[test]
fn an_end_acknowledges_at_once_whatever_its_cap() {
    for end in ENDS {
        let mut cores = TwoCores::open(Settings::default());
        let now = cores.now;
        cores.core(end).handle(now, Input::RateCap(cap(1)));
        // It waits a quarter of an hour for this.
        cores.write(end, &[7; 1024]);
        cores.run();
        assert_eq!(cores.write(end, b"late"), 0);

        let sent = payload(1 << 20);
        assert_eq!(cores.write(other(end), &sent), sent.len());
        cores.run();

        assert!(cores.core(end).bytes == sent);
        assert_eq!(cores.now, now);
        // It has room for more, so all was acknowledged.
        assert_eq!(cores.write(other(end), &sent), sent.len());
    }
}

/// What is lost on the way is sent again at the cap too.
#[test]
fn what_is_sent_again_waits_for_the_cap() {
    for end in ENDS {
        let mut cores = TwoCores::open(settings(MB));
        let sent = payload(2_000_000);
        let (mut left, mut meter) = (&sent[..], Meter::default());
        let began = cores.now;
        loop {
            left = &left[cores.write(end, left)..];
            let now = cores.now;
            let outgoing = &mut cores.core(end).outgoing;
            meter.take(now, outgoing);
            if (200..600).contains(&(now - began)) {
                outgoing.clear();
            }
            cores.run();
            if cores.core(other(end)).bytes.len() == sent.len() {
                break;
            }
            next_call(&mut cores, u64::MAX);
        }
        assert!(cores.core(other(end)).bytes == sent);
        meter.is_within(MB, 1024 + HEADER);
        // What was lost is sent twice.
        let took = cores.now - began;
        assert!((2600..3000).contains(&took), "{took}");
    }
}

/// And all that was on its way when a connection was lost, before anything new.
#[test]
fn a_new_connection_begins_at_the_cap_with_what_was_lost() {
    for end in ENDS {
        let mut cores = TwoCores::open(settings(MB));
        carry_for(&mut cores, end, 1000);
        // Nothing of this arrives.
        let mut lost = Meter::default();
        while lost.bytes() < 400_000 {
            cores.write(end, &[7; 5000]);
            let now = cores.now;
            lost.take(now, &mem::take(&mut cores.core(end).outgoing));
            next_call(&mut cores, now + 100);
        }
        let now = cores.now;
        cores.core(end).handle(now, Input::Disconnected);
        assert_eq!(cores.write(end, &[7; 5000]), 0);
        cores.wait(3000);
        assert_eq!(cores.write(end, &[7; 5000]), 0);
        let had = cores.core(other(end)).bytes.len();
        let token = "another";
        let now = cores.now;
        cores.core(end).handle(now, Input::Connected { token });

        let mut again = Meter::default();
        while again.bytes() < 400_000 {
            let now = cores.now;
            again.take(now, &cores.core(end).outgoing);
            cores.run();
            next_call(&mut cores, u64::MAX);
            cores.write(end, &[7; 5000]);
        }
        again.is_within(MB, 1024 + HEADER);
        let got = cores.core(other(end)).bytes.len() - had;
        assert!(got > 340_000, "{got}");
    }
}

/// The time for an answer runs from what was sent, and what was sent does not wait.
#[test]
fn a_dead_connection_is_noticed_in_time_whatever_the_cap() {
    for end in ENDS {
        for cap in [1, 1000, MB] {
            let settings = Settings {
                answer_timeout: Some(Duration::from_secs(5)),
                ..settings(cap)
            };
            let mut cores = TwoCores::open(settings);
            let began = cores.now;
            while cores.core(end).events.is_empty() {
                cores.write(end, &[7; 1024]);
                cores.core(end).outgoing.clear();
                cores.core(end).events.retain(|it| *it != Event::Writable);
                next_call(&mut cores, u64::MAX);
                cores.core(end).events.retain(|it| *it != Event::Writable);
            }
            assert_eq!(cores.core(end).events, [Event::Reconnect]);
            assert_eq!(cores.now - began, 5000, "{cap}");
        }
    }
}

/// With smux and without.
#[test]
fn a_plain_session_sends_at_its_cap() {
    for end in ENDS {
        for (version, multiplexed) in [("3.3.5828.0", true), ("3.0.196.0", false)] {
            let client = if multiplexed { "1.2.896.0" } else { "1.1.69.0" };
            let mut cores = TwoPlain::versions(client, version);
            let [opened, mut events] = cores.connect();
            let plain::Event::Open {
                multiplexed: is, ..
            } = opened[0]
            else {
                panic!("{opened:?}");
            };
            assert_eq!(is, multiplexed);
            let of_client = cores.open_stream();
            cores.write(End::Client, of_client, b"first");
            cores.run();
            // One that does not multiplex opens it at once.
            events.extend(cores.agent.events());
            let Some(plain::Event::Opened(of_agent)) = events.pop() else {
                panic!("{events:?}");
            };
            cores.agent.bytes.clear();
            let stream_of = |end| match end {
                End::Client => of_client,
                End::Agent => of_agent,
            };
            let now = cores.now;
            let input = plain::Input::RateCap(cap(MB));
            cores.core(end).handle(now, input);

            let sent = payload(3_000_000);
            let mut left = &sent[cores.write(end, stream_of(end), &sent)..];
            let mut meter = Meter::default();
            let (began, stream, to) = (now, stream_of(end), stream_of(other(end)));
            loop {
                let now = cores.now;
                assert!(now - began < 10_000, "it has stopped");
                let writable = cores.core(end).events();
                if writable.contains(&plain::Event::Writable(stream)) {
                    left = &left[cores.write(end, stream, left)..];
                }
                meter.take(now, &cores.core(end).outgoing);
                cores.run();
                let got = cores.core(other(end)).bytes.get(&to);
                if got.is_some_and(|got| got.len() == sent.len()) {
                    break;
                }
                let next = ENDS.map(|end| cores.core(end).next_call);
                let next = next.into_iter().flatten().min().unwrap();
                assert!(next > now, "it is to be called again and again");
                cores.wait(next - now);
            }

            assert!(cores.core(other(end)).bytes[&to] == sent);
            meter.is_within(MB, 1024 + HEADER);
            let took = cores.now - began;
            let expected = meter.bytes() * 1000 / MB;
            assert!(took <= expected + 1, "{took} and not {expected} ms");
        }
    }
}

#[test]
fn a_small_write_is_soon_answered_in_a_plain_session_that_is_busy() {
    for end in ENDS {
        for cap_is in [100_000, MB] {
            let mut cores = TwoPlain::open();
            let streams = [cores.open_stream(), cores.open_stream()];
            let [bulk, echo] = match end {
                End::Client => streams,
                End::Agent => {
                    let events = cores.agent.events();
                    let opened = events.iter().filter_map(|event| match event {
                        plain::Event::Opened(stream) => Some(*stream),
                        _ => None,
                    });
                    opened.collect::<Vec<_>>().try_into().unwrap()
                }
            };
            let now = cores.now;
            let input = plain::Input::RateCap(cap(cap_is));
            cores.core(end).handle(now, input);
            let busy = payload(64 * 1024);
            for _ in 0..20 {
                cores.write(end, bulk, &busy);
                cores.write(end, echo, b"hello");
                let (began, had) = (cores.now, received(&mut cores, other(end), b"hello"));
                while received(&mut cores, other(end), b"hello") == had {
                    cores.write(end, bulk, &busy);
                    cores.run();
                    let next = cores.core(end).next_call.unwrap();
                    let millis = next - cores.now;
                    cores.wait(millis);
                }
                let took = cores.now - began;
                assert!(took <= 120, "{took} ms at {cap_is}");
            }
        }
    }
}

/// How often a stream of an end's is all that was written, so often.
fn received(cores: &mut TwoPlain, end: End, small: &[u8]) -> usize {
    let streams = cores.core(end).bytes.values();
    let of = streams.filter(|bytes| bytes.starts_with(small));
    of.map(|bytes| bytes.len() / small.len()).sum()
}

/// The payload of a message that is full, in a session with the tunnel layer.
const FULL: u64 = 16 * 1024;

fn tunnel_settings(bytes: u64) -> TunnelSettings {
    let mut settings = TunnelSettings::default();
    settings.session.rate_cap = cap(bytes);
    settings
}

/// Streams that the client opened, and that the agent knows.
fn streams<const N: usize>(cores: &mut TwoTunnels) -> [StreamId; N] {
    let now = cores.now;
    let streams = [(); N].map(|()| cores.client.open(now, "web").unwrap());
    for _ in 0..10 {
        cores.run();
        wait(cores, cores.now + 1000);
    }
    cores.run();
    assert_eq!(cores.agent.events.len(), N);
    cores.agent.events.clear();
    streams
}

/// Lets time pass until the next time at which a core wants to be called, or this one.
fn wait(cores: &mut TwoTunnels, until: u64) {
    let calls = ENDS.map(|end| cores.core(end).next_call);
    let next = calls.into_iter().flatten().fold(until, u64::min);
    assert!(
        next > cores.now,
        "it is to be called at once, again and again"
    );
    cores.now = next;
    for end in ENDS {
        cores.core(end).poll(next);
    }
}

/// What an end carries on some of its streams.
struct Carried<'a> {
    from: End,
    left: BTreeMap<StreamId, &'a [u8]>,
    meter: Meter,
}

impl<'a> Carried<'a> {
    fn new(from: End, streams: &[StreamId], bytes: &'a [u8]) -> Carried<'a> {
        Carried {
            from,
            left: streams.iter().map(|stream| (*stream, bytes)).collect(),
            meter: Meter::default(),
        }
    }

    /// Writes what there is room for, and moves it, until there is no more room.
    fn turn(&mut self, cores: &mut TwoTunnels) {
        let now = cores.now;
        loop {
            let mut any = false;
            for (stream, left) in &mut self.left {
                let count = cores.core(self.from).write(now, *stream, left).unwrap();
                *left = &left[count..];
                any |= count > 0;
            }
            self.meter.take(now, &cores.core(self.from).outgoing);
            cores.run();
            if !any {
                return;
            }
        }
    }

    /// Does so until all of it is there.
    fn all(&mut self, cores: &mut TwoTunnels, total: usize) {
        let until = cores.now + 100_000;
        loop {
            self.turn(cores);
            let read = cores.core(other(self.from)).read.values();
            if read.map(Vec::len).sum::<usize>() >= total {
                return;
            }
            assert!(cores.now < until, "it has stopped");
            wait(cores, until);
        }
    }
}

#[test]
fn the_streams_of_a_session_share_its_cap() {
    for end in ENDS {
        for (cap, each) in [
            (MB, 1_500_000),
            (100_000, 150_000),
            (20_000, 30_000),
            (40 * MB, 2_000_000),
        ] {
            let mut cores = TwoTunnels::open(tunnel_settings(cap));
            let streams = streams::<3>(&mut cores);
            let (sent, began) = (payload(each), cores.now);

            let mut carried = Carried::new(end, &streams, &sent);
            carried.all(&mut cores, 3 * each);

            for stream in streams {
                assert!(cores.core(other(end)).read[&stream] == sent);
            }
            let message = FULL.min((cap / 20).max(1024)) + HEADER;
            carried.meter.is_within(cap, message);
            // What the messages carry beside is little.
            let took = cores.now - began;
            let expected = 3 * each as u64 * 1000 / cap;
            let over = if cap < MB { 115 } else { 102 };
            assert!(
                took + ALLOWANCE + message * 1000 / cap >= expected,
                "{took} of {expected}"
            );
            assert!(
                took <= expected * over / 100,
                "{took} and not {expected} ms at {cap}"
            );
        }
    }
}

/// Both ends are busy, and the small write goes there and back. Each way it waits for two
/// messages of the transfer at most, which are small where the cap is.
#[test]
fn a_small_echo_is_soon_answered_while_a_capped_transfer_runs() {
    for (cap, most) in [(MB, 70), (100_000, 210), (20_000, 240)] {
        let mut cores = TwoTunnels::open(tunnel_settings(cap));
        let [bulk, echo] = streams(&mut cores);
        let busy = vec![7; 64 << 20];
        let mut carried = ENDS.map(|end| Carried::new(end, &[bulk], &busy));
        let mut answered = 0;
        for _ in 0..20 {
            // Wherever in the transfer that is.
            let until = cores.now + 313;
            while cores.now < until {
                carried.iter_mut().for_each(|it| it.turn(&mut cores));
                wait(&mut cores, until);
            }
            cores.write_to(End::Client, echo, b"hello");
            answered += 5;
            let began = cores.now;
            let mut sent_back = 0;
            let got =
                |cores: &mut TwoTunnels, end| cores.core(end).read.get(&echo).map_or(0, Vec::len);
            loop {
                carried.iter_mut().for_each(|it| it.turn(&mut cores));
                if got(&mut cores, End::Agent) == answered && sent_back == 0 {
                    cores.write_to(End::Agent, echo, b"hello");
                    sent_back = 5;
                    continue;
                }
                if got(&mut cores, End::Client) == answered {
                    break;
                }
                assert!(cores.now - began <= most, "over {most} ms at {cap}");
                wait(&mut cores, u64::MAX);
            }
        }
        for carried in carried {
            carried.meter.is_within(cap, FULL + HEADER);
        }
    }
}

/// Ends that have sent all that a cap of a byte a second allows for a quarter of an hour,
/// and the one stream that is open.
fn in_debt() -> (TwoTunnels, StreamId) {
    let mut cores = TwoTunnels::open(TunnelSettings::default());
    let [stream] = streams(&mut cores);
    for end in ENDS {
        let now = cores.now;
        cores.core(end).handle(now, TunnelInput::RateCap(cap(1)));
        cores.core(end).write(now, stream, &[7; 64 * 1024]).unwrap();
    }
    cores.run();
    (cores, stream)
}

#[test]
fn a_quiet_end_is_pinged_and_found_dead_in_time_whatever_the_cap() {
    for end in ENDS {
        let (mut cores, _) = in_debt();
        let began = cores.now;
        // It is there, and then it is not.
        while cores.now < began + 60_000 {
            wait(&mut cores, began + 60_000);
            cores.run();
            for end in ENDS {
                assert_eq!(cores.core(end).events, []);
            }
        }
        while cores.core(end).events.is_empty() {
            assert!(cores.now <= began + 80_000);
            wait(&mut cores, began + 100_000);
            cores.core(other(end)).outgoing.clear();
            cores.core(end).outgoing.clear();
        }
        assert_eq!(cores.core(end).events, [TunnelEvent::Reconnect]);
        assert_eq!(cores.now - began, 80_000);
    }
}

#[test]
fn the_tunnel_layers_own_messages_wait_for_no_cap() {
    let (mut cores, stream) = in_debt();
    let now = cores.now;
    let grant = tunnel::broker().sign(&cores.grant_for("db"));
    cores.further_grant(&grant).unwrap();
    cores.run();
    let mapping = "db".into();
    assert_eq!(cores.client.events, [TunnelEvent::Granted { mapping }]);
    assert_eq!(cores.now, now);

    let core = &mut cores.agent.tunnel;
    core.refuse(two_cores::time(now), stream, Refusal::MappingUnknown)
        .unwrap();
    cores.agent.poll(now);
    cores.run();
    let reason = Refusal::MappingUnknown;
    assert_eq!(
        cores.client.events[1..],
        [TunnelEvent::Refused { stream, reason }]
    );
}

/// Of what comes in, the window updates are, and they are many.
#[test]
fn what_comes_in_costs_an_end_none_of_its_cap() {
    for end in ENDS {
        let mut cores = TwoTunnels::open(TunnelSettings::default());
        let [bulk, echo] = streams(&mut cores);
        let now = cores.now;
        cores.core(end).handle(now, TunnelInput::RateCap(cap(1000)));

        let sent = payload(8 << 20);
        Carried::new(other(end), &[bulk], &sent).all(&mut cores, sent.len());
        assert_eq!(cores.now, now);
        cores.write_to(end, echo, b"hello");
        cores.run();

        assert_eq!(cores.core(other(end)).read[&echo], b"hello");
        assert!(cores.core(end).read[&bulk] == sent);
    }
}

#[test]
fn a_channel_opens_at_once_whatever_the_cap() {
    let cores = TwoTunnels::open(tunnel_settings(1));
    assert_eq!(cores.now, tunnel::START);
}

/// Where a frame was on its way out in part, the rest of it is.
#[test]
fn a_cap_is_set_and_lifted_while_streams_are_busy() {
    for end in ENDS {
        let mut cores = TwoTunnels::open(TunnelSettings::default());
        let streams = streams::<6>(&mut cores);
        let sent = payload(1_000_000);
        let mut carried = Carried::new(end, &streams, &sent);
        for number in [MB, 50_000, 3 * MB] {
            // As much as there is room for, which ends within a frame.
            let now = cores.now;
            for (stream, left) in &mut carried.left {
                let mut count = 1;
                while count > 0 {
                    count = cores.core(end).write(now, *stream, left).unwrap();
                    *left = &left[count..];
                }
            }
            cores
                .core(end)
                .handle(now, TunnelInput::RateCap(cap(number)));
            cores.run();

            carried.meter = Meter::default();
            while cores.now < now + 500 {
                carried.turn(&mut cores);
                wait(&mut cores, now + 500);
            }
            carried.meter.is_within(number, FULL + HEADER);
            let carried = carried.meter.bytes();
            assert!(carried >= number / 2 - FULL, "{carried} at {number}");
            cores.core(end).handle(now, TunnelInput::RateCap(None));
        }
        carried.all(&mut cores, 6 * sent.len());
        for stream in streams {
            assert!(cores.core(other(end)).read[&stream] == sent);
        }
    }
}

#[test]
fn what_was_lost_is_sent_before_anything_new_of_the_streams() {
    for end in ENDS {
        let mut cores = TwoTunnels::open(tunnel_settings(MB));
        let streams = streams::<6>(&mut cores);
        // No one stream's window is what keeps new bytes back.
        let busy = vec![7; 16 << 20];
        let mut carried = Carried::new(end, &streams, &busy);
        let began = cores.now;
        let mut had = 0;
        // Nothing arrives for a while, and then the connection is gone.
        while cores.now < began + 2000 {
            let now = cores.now;
            if now < began + 1000 || now >= began + 1300 {
                carried.turn(&mut cores);
            } else {
                had = cores.core(other(end)).bytes().len();
                for (stream, left) in &mut carried.left {
                    let count = cores.core(end).write(now, *stream, left).unwrap();
                    *left = &left[count..];
                }
                cores.core(end).outgoing.clear();
            }
            let steps = [began + 1000, began + 1300, began + 2000];
            let until = steps.into_iter().find(|step| *step > now).unwrap();
            wait(&mut cores, until);
            if cores.now == began + 1300 {
                cores.core(end).outgoing.clear();
                let now = cores.now;
                cores.core(end).handle(now, TunnelInput::Disconnected);
                let token = "another";
                cores
                    .core(end)
                    .handle(now, TunnelInput::Connected { token });
                cores
                    .core(end)
                    .events
                    .retain(|it| *it != TunnelEvent::Reconnect);
            }
        }
        carried.meter.is_within(MB, FULL + HEADER);
        // Of the 0.7 seconds since, all that crossed is read, and not kept for its turn.
        let got = cores.core(other(end)).bytes().len() - had;
        assert!(got > 600_000, "{got}");
    }
}
