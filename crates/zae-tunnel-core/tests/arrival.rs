//! An agent's core of a session whose client may speak the tunnel layer or carry an app's
//! bytes with none, joined in memory with a client of either kind.

mod aws;
mod two_cores;

use std::mem;

use bytes::Bytes;
use two_cores::{MANY, payload, plain, random, time, tunnel};
use zae_tunnel_core::{
    UnixMillis,
    arrival::{Arrival, Event, Input, Output, Speaks},
    session::{self, Frame, Role},
    tunnel::{Event as TunnelEvent, Settings},
};

const START: u64 = tunnel::START;

/// The agent's role, in a session whose document says what one of a deployment does.
fn role() -> Role {
    let mut role = two_cores::agent_role();
    let Role::Agent { properties, .. } = &mut role else {
        unreachable!()
    };
    properties.insert("type".into(), "LocalPortForwarding".into());
    role
}

/// An agent's core before it is known what its client speaks.
struct Agent {
    core: Arrival<two_cores::Random>,
    outgoing: Vec<Bytes>,
    events: Vec<Event>,
    next_call: Option<u64>,
}

impl Agent {
    fn new(role: Role) -> Agent {
        Agent {
            core: Arrival::new(role, session::Settings::default(), random(2)),
            outgoing: Vec::new(),
            events: Vec::new(),
            next_call: None,
        }
    }

    fn handle(&mut self, now: u64, input: Input<'_>) {
        self.core.handle(time(now), input);
        self.poll(now);
    }

    /// Takes all that comes out, until it is known what the client speaks.
    fn poll(&mut self, now: u64) {
        for _ in 0..MANY {
            match self.core.poll(time(now)) {
                Output::Send(Frame::Text(_)) => {}
                Output::Send(Frame::Binary(message)) => self.outgoing.push(message),
                Output::Event(event) => self.events.push(event),
                Output::Wait(next_call) => {
                    self.next_call = next_call.map(UnixMillis::get);
                    return;
                }
            }
        }
        panic!("it never waits");
    }

    /// The core of a session with no tunnel layer, and what came out meanwhile.
    fn into_plain(self, now: u64) -> plain::Core {
        let mut core = plain::Core::of(self.core.into_plain());
        core.outgoing = self.outgoing;
        core.poll(now);
        core
    }

    fn into_tunnel(self, now: u64) -> tunnel::Core {
        let role = tunnel::agent_role();
        let tunnel = self.core.into_tunnel(time(now), role, Settings::default());
        let mut core = tunnel::Core::of(tunnel);
        core.outgoing = self.outgoing;
        core.poll(now);
        core
    }
}

/// An agent's core with a client's that speaks no tunnel layer.
struct Plain {
    client: plain::Core,
    agent: Agent,
}

impl Plain {
    fn connected(version: &str) -> Plain {
        Plain::between(version, role())
    }

    fn between(version: &str, role: Role) -> Plain {
        let version = version.into();
        let client = session::Role::Client { version };
        let mut both = Plain {
            client: plain::Core::new(client, random(1)),
            agent: Agent::new(role),
        };
        let token = "token";
        both.agent.handle(START, Input::Connected { token });
        let connected = session::plain::Input::Connected { token };
        both.client.handle(START, connected);
        both.run(START);
        both
    }

    fn run(&mut self, now: u64) {
        for _ in 0..MANY {
            let from_agent = mem::take(&mut self.agent.outgoing);
            let from_client = mem::take(&mut self.client.outgoing);
            if from_agent.is_empty() && from_client.is_empty() {
                return;
            }
            for message in from_agent {
                let input = session::plain::Input::Message(message);
                self.client.handle(now, input);
            }
            for message in from_client {
                self.agent.handle(now, Input::Message(message));
            }
        }
        panic!("the cores go on and on");
    }

    /// The two, once the agent's is known to be a plain session's.
    fn into_two(self, now: u64) -> plain::TwoPlain {
        assert_eq!(self.agent.events, [Event::Speaks(Speaks::Plain)]);
        plain::TwoPlain {
            client: self.client,
            agent: self.agent.into_plain(now),
            now,
        }
    }
}

#[test]
fn a_client_that_opens_a_smux_stream_has_a_plain_session_with_nothing_lost() {
    let mut both = Plain::connected("1.2.896.0");
    assert_eq!(both.agent.events, []);
    let stream = both.client.session.open(time(START)).unwrap();
    let sent = payload(5000);
    let write = session::plain::Input::Write {
        stream,
        bytes: &sent,
    };
    both.client.handle(START, write);
    both.run(START);

    let mut cores = both.into_two(START);

    let opened = session::plain::Event::Open {
        peer_version: "1.2.896.0".into(),
        multiplexed: true,
    };
    let events = [opened, session::plain::Event::Opened(stream)];
    assert_eq!(cores.agent.events(), events);
    cores.run();
    assert_eq!(cores.agent.bytes[&stream], sent);
    cores.write(two_cores::End::Agent, stream, &sent);
    let lengths = cores.agent.outgoing.iter().map(|it| it.len() - 120);
    assert_eq!(lengths.max(), Some(1024));
    cores.run();
    assert_eq!(cores.client.bytes[&stream], sent);
}

#[test]
fn a_client_with_the_tunnel_layer_has_its_channel_and_its_streams() {
    let mut client = tunnel::Core::new(tunnel::client_role(), Settings::default(), random(1));
    let grant = tunnel::grant(client.tunnel.client_key().unwrap());
    let grant = tunnel::broker().sign(&grant);
    let tunnel_key = tunnel::tunnel_key().public();
    let granted = zae_tunnel_core::tunnel::Input::Grant {
        grant: &grant,
        tunnel_key,
    };
    client.handle(START, granted);
    let mut agent = Agent::new(role());
    let token = "token";
    agent.handle(START, Input::Connected { token });
    let connected = zae_tunnel_core::tunnel::Input::Connected { token };
    client.handle(START, connected);
    for _ in 0..10 {
        for message in mem::take(&mut agent.outgoing) {
            let input = zae_tunnel_core::tunnel::Input::Message(message);
            client.handle(START, input);
        }
        for message in mem::take(&mut client.outgoing) {
            agent.handle(START, Input::Message(message));
        }
    }
    assert_eq!(agent.events, [Event::Speaks(Speaks::Tunnel)]);

    let agent = agent.into_tunnel(START);
    let mut cores = tunnel::TwoTunnels::of(client, agent);
    cores.run();

    for core in [&mut cores.client, &mut cores.agent] {
        let events = mem::take(&mut core.events);
        assert!(
            matches!(events[..], [TunnelEvent::Open { .. }]),
            "{events:?}"
        );
    }
    let sent = payload(100_000);
    cores.write_all(two_cores::End::Client, &sent);
    assert!(cores.agent.bytes() == sent);
    cores.write_all(two_cores::End::Agent, &sent);
    assert!(cores.client.bytes() == sent);

    // It sends as one does that was a tunnel's from its start: a mebibyte at most in
    // messages of 16 KiB, before the client has any of it.
    let streams = [(); 20].map(|()| cores.client.open(START, "web").unwrap());
    cores.run();
    cores.agent.events.clear();
    for stream in streams {
        cores.agent.write(START, stream, &payload(1 << 20)).unwrap();
    }
    let outgoing = &cores.agent.outgoing;
    let lengths: Vec<_> = outgoing.iter().map(|it| it.len() - 120).collect();
    assert_eq!(lengths.iter().max(), Some(&(16 * 1024)));
    assert_eq!(lengths.len(), 64);
    // And it notices that nothing is answered.
    cores.agent.poll(START + 5_000);
    let events = &cores.agent.events;
    assert_eq!(events.last(), Some(&TunnelEvent::Reconnect));
}

#[test]
fn a_client_that_says_nothing_is_waited_for_however_long() {
    let mut both = Plain::connected("1.2.896.0");

    let hour = START + 60 * 60 * 1000;
    both.agent.poll(hour);
    both.run(hour);

    assert_eq!(both.agent.events, []);
    both.client.session.open(time(hour)).unwrap();
    both.client.poll(hour);
    both.run(hour);
    let mut cores = both.into_two(hour);
    assert!(matches!(
        cores.agent.events()[..],
        [_, session::plain::Event::Opened(_)]
    ));
}

#[test]
fn a_session_that_does_not_multiplex_is_plain_before_its_client_says_anything() {
    // As its ends take each other, where the agent says that it is as old.
    let mut role = role();
    let Role::Agent { version, .. } = &mut role else {
        unreachable!()
    };
    *version = "3.0.196.0".into();
    let both = Plain::between("1.1.69.0", role);

    let mut cores = both.into_two(START);

    let [open, opened] = &cores.agent.events()[..] else {
        panic!("{:?}", cores.agent.events);
    };
    let expected = session::plain::Event::Open {
        peer_version: "1.1.69.0".into(),
        multiplexed: false,
    };
    assert_eq!(*open, expected);
    // The app may speak first.
    let &session::plain::Event::Opened(stream) = opened else {
        panic!("{opened:?}");
    };
    cores.write(two_cores::End::Agent, stream, b"a banner");
    let app = cores.client.session.open(time(START)).unwrap();
    cores.run();
    assert_eq!(cores.client.bytes[&app], b"a banner");
}

#[test]
fn a_client_that_ends_a_session_it_did_not_use_has_a_plain_one() {
    // What AWS's client sends as it stops: its flag for that.
    let mut both = Plain::connected("1.2.896.0");
    let mut other = Plain::connected("1.2.896.0");
    other.client.session.open(time(START)).unwrap();
    other.client.poll(START);
    let mut flag = two_cores::forge(&other.client.outgoing[0], 1, &2u32.to_be_bytes()).to_vec();
    flag[112..116].copy_from_slice(&10u32.to_be_bytes());

    both.agent.handle(START, Input::Message(flag.into()));

    let mut cores = both.into_two(START);
    let ended = session::plain::Event::Ended(session::plain::Error::Terminated);
    assert_eq!(cores.agent.events().last(), Some(&ended));
}

/// What an agent's core makes of a client that multiplexes and says this first, in pieces.
fn speaks(pieces: &[&[u8]]) -> Vec<Event> {
    let version = "1.2.896.0".into();
    let mut client = two_cores::Core::new(
        session::Role::Client { version },
        session::Settings::default(),
        random(1),
    );
    let mut agent = Agent::new(role());
    let token = "token";
    agent.handle(START, Input::Connected { token });
    client.handle(START, session::Input::Connected { token });
    let carry = |client: &mut two_cores::Core, agent: &mut Agent| {
        for _ in 0..4 {
            for message in mem::take(&mut agent.outgoing) {
                client.handle(START, session::Input::Message(message));
            }
            for message in mem::take(&mut client.outgoing) {
                agent.handle(START, Input::Message(message));
            }
        }
    };
    carry(&mut client, &mut agent);
    for piece in pieces {
        client.handle(START, session::Input::Write(piece));
        carry(&mut client, &mut agent);
    }
    agent.events
}

#[test]
fn what_a_client_says_first_tells_what_it_speaks_in_pieces_of_any_size() {
    let plain = [Event::Speaks(Speaks::Plain)];
    let tunnel = [Event::Speaks(Speaks::Tunnel)];
    // The frames of smux's published format that a client may send first.
    let open = [1, 0, 0, 0, 3, 0, 0, 0];
    let alive = [1, 3, 0, 0, 0, 0, 0, 0];
    for frame in [open, alive] {
        assert_eq!(speaks(&[&frame]), plain);
        assert_eq!(speaks(&[&frame[..1], &frame[1..2], &frame[2..]]), plain);
        for count in 0..4 {
            assert_eq!(speaks(&[&frame[..count]]), [], "{count}");
        }
    }
    for first in [
        // What opens a stream in the tunnel layer's channel begins with its length.
        &[2, 0x40, 0, 0][..],
        &[1, 0, 0x7f, 3],
        // smux of another version, and frames that no client begins with.
        &[2, 0, 0, 0],
        &[1, 1, 0, 0],
        &[1, 2, 0, 0],
        &[1, 4, 0, 0],
        b"GET / HTTP/1.1",
        b"G",
        &[1, 0, 1],
    ] {
        assert_eq!(speaks(&[first]), tunnel, "{first:?}");
    }
    assert_eq!(speaks(&[&[1], &[0x40]]), tunnel);
}

#[test]
fn a_session_that_is_not_to_be_plain_any_more_refuses_a_client_that_speaks_no_tunnel_layer() {
    // Before it spoke, and after.
    for spoke in [false, true] {
        let mut both = Plain::connected("1.2.896.0");
        if spoke {
            both.client.session.open(time(START)).unwrap();
            both.client.poll(START);
            both.run(START);
        }
        let mut agent = both.agent.into_tunnel(START);

        agent.poll(START + 14_999);
        assert_eq!(agent.events, []);
        agent.poll(START + 15_000);

        let ended = TunnelEvent::Ended(zae_tunnel_core::tunnel::Error::TimedOut);
        assert_eq!(agent.events, [ended]);
    }
}

#[test]
fn a_session_goes_on_over_another_connection_before_its_client_spoke() {
    let mut both = Plain::connected("1.2.896.0");

    both.agent.handle(START, Input::Disconnected);
    assert_eq!(both.agent.events, [Event::Reconnect]);
    both.agent.events.clear();
    both.agent
        .handle(START, Input::Connected { token: "token" });
    both.client.session.open(time(START)).unwrap();
    both.client.poll(START);
    both.run(START);

    both.into_two(START);
}

#[test]
fn a_session_that_is_gone_before_its_client_spoke_ends() {
    let mut both = Plain::connected("1.2.896.0");
    both.agent.handle(START, Input::Lost);
    assert_eq!(both.agent.events, [Event::Ended(session::Error::Lost)]);

    // Or whose client never came.
    let mut agent = Agent::new(role());
    agent.handle(START, Input::Connected { token: "token" });
    agent.poll(START + 15_000);
    let ended = Event::Ended(session::Error::HandshakeTimedOut);
    assert_eq!(agent.events, [ended]);
}

#[test]
fn awss_own_client_is_taken_for_one_with_no_tunnel_layer() {
    for fixture in [
        include_str!("aws/mux.txt"),
        include_str!("aws/keep_alive.txt"),
        include_str!("aws/basic.txt"),
    ] {
        let exchange = aws::exchange(fixture);
        let mut agent = Agent::new(role());
        agent.handle(START, Input::Connected { token: "token" });
        let by_client = exchange.iter().filter(|sent| sent.by == aws::End::Client);
        for sent in by_client {
            if let Some(message) = sent.binary() {
                agent.handle(START, Input::Message(message.clone()));
            }
        }
        assert_eq!(agent.events, [Event::Speaks(Speaks::Plain)]);
    }
}
