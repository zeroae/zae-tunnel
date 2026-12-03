//! A plain session whose other end is broken or hostile: its session layer is in
//! order, and what it carries is not.

mod two_cores;

use bytes::Bytes;
use two_cores::{
    Core, End, agent_role as session_role, client_role as session_client,
    plain::{self, TwoPlain, agent_role},
    random, stream, time,
};
use zae_tunnel_core::session::{
    Input, Role, Settings,
    plain::{Error, Event, Input as PlainInput, StreamId},
};

const SYN: u8 = 0;
const FIN: u8 = 1;
const PSH: u8 = 2;
const NOP: u8 = 3;

/// A frame as smux's published format has it.
fn frame(command: u8, id: u32, data: &[u8]) -> Vec<u8> {
    let length = u16::try_from(data.len()).unwrap();
    let header = [
        &[1, command][..],
        &length.to_le_bytes(),
        &id.to_le_bytes(),
        data,
    ];
    header.concat()
}

/// A core of a plain session, and a session of the other end's that carries what a
/// test writes.
struct Hostile {
    peer: Core,
    plain: plain::Core,
    now: u64,
    /// What the core sent.
    sent: Vec<u8>,
}

impl Hostile {
    /// Whose core is an agent's, and multiplexes.
    fn client() -> Hostile {
        Hostile::new(
            Core::new(session_client(), Settings::default(), random(3)),
            agent_role("3.3.5828.0"),
        )
    }

    /// Whose core is a client's, and multiplexes.
    fn agent() -> Hostile {
        let Role::Agent {
            version,
            instance_id,
            session_id,
            mut properties,
        } = session_role()
        else {
            unreachable!()
        };
        properties.insert("type".into(), "LocalPortForwarding".into());
        let role = Role::Agent {
            version,
            instance_id,
            session_id,
            properties,
        };
        let version = "1.2.896.0".into();
        Hostile::new(
            Core::new(role, Settings::default(), random(3)),
            Role::Client { version },
        )
    }

    fn new(peer: Core, role: Role) -> Hostile {
        let mut hostile = Hostile {
            peer,
            plain: plain::Core::new(role, random(4)),
            now: 1_764_633_600_000,
            sent: Vec::new(),
        };
        let token = "token";
        hostile.peer.handle(hostile.now, Input::Connected { token });
        let connected = PlainInput::Connected { token };
        hostile.plain.handle(hostile.now, connected);
        hostile.run();
        assert!(matches!(
            hostile.plain.events()[..],
            [Event::Open {
                multiplexed: true,
                ..
            }]
        ));
        hostile
    }

    /// Moves messages until neither core sends more.
    fn run(&mut self) {
        for _ in 0..100_000 {
            let from_peer = std::mem::take(&mut self.peer.outgoing);
            let from_plain = std::mem::take(&mut self.plain.outgoing);
            if from_peer.is_empty() && from_plain.is_empty() {
                return;
            }
            for message in from_peer {
                self.plain.handle(self.now, PlainInput::Message(message));
            }
            for message in stream(&from_plain) {
                if message.payload_type == 1 {
                    self.sent.extend_from_slice(&message.payload);
                }
            }
            for message in from_plain {
                self.peer.handle(self.now, Input::Message(message));
            }
        }
        panic!("the cores go on and on");
    }

    /// Writes as much as the session takes, and says how much that was.
    fn write(&mut self, bytes: &[u8]) -> usize {
        let mut taken = 0;
        for _ in 0..10_000 {
            let count = self.peer.handle(self.now, Input::Write(&bytes[taken..]));
            taken += count;
            self.run();
            if count == 0 || taken == bytes.len() {
                return taken;
            }
        }
        panic!("it takes less and less");
    }

    /// Writes frames, all of which are taken, and gives what it made of them.
    #[track_caller]
    fn events(&mut self, frames: &[Vec<u8>]) -> Vec<Event> {
        let frames = frames.concat();
        assert_eq!(self.write(&frames), frames.len());
        self.plain.events()
    }

    /// The frames that the core sent since this was last asked.
    fn sent(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.sent)
    }

    fn opened(&mut self, id: u32) -> StreamId {
        match self.events(&[frame(SYN, id, b"")])[..] {
            [Event::Opened(stream)] => stream,
            ref events => panic!("{events:?}"),
        }
    }
}

/// Fails unless these frames end a session.
#[track_caller]
fn assert_violation(mut hostile: Hostile, frames: &[Vec<u8>]) {
    let events = hostile.events(frames);
    let Some(Event::Ended(Error::Violation(_))) = events.last() else {
        panic!("{events:?}");
    };
    assert_eq!(hostile.plain.next_call, None);

    // Nothing more is taken from such an end, or sent to it.
    hostile.sent();
    assert_eq!(hostile.events(&[frame(SYN, 101, b"")]), []);
    assert_eq!(hostile.plain.session.open(time(hostile.now)), None);
    assert_eq!(hostile.sent(), b"");
}

#[test]
fn what_smux_does_not_allow_ends_the_session() {
    let version = |version| {
        let mut frame = frame(NOP, 0, b"");
        frame[0] = version;
        frame
    };
    assert_violation(Hostile::client(), &[version(0)]);
    assert_violation(Hostile::client(), &[version(2)]);
    // 4 is a command of version 2 only.
    for command in [4, 5, 255] {
        assert_violation(Hostile::client(), &[frame(command, 3, b"")]);
    }
    // An id of the other end's: the client's are odd, and the agent's even.
    assert_violation(Hostile::client(), &[frame(SYN, 2, b"")]);
    assert_violation(Hostile::agent(), &[frame(SYN, 3, b"")]);
    assert_violation(
        Hostile::agent(),
        &[frame(NOP, 0, b""), b"GET / HTTP/1.1\r\n".to_vec()],
    );
}

#[test]
fn what_means_nothing_is_passed_over() {
    let mut hostile = Hostile::client();
    let stream = hostile.opened(7);

    let events = hostile.events(&[
        frame(NOP, 0, b""),
        frame(NOP, 7, b""),
        // Streams that are not there.
        frame(FIN, 9, b""),
        frame(PSH, 9, b"nobody's"),
        frame(PSH, 0, b"nobody's"),
        frame(FIN, u32::MAX, b""),
        // One that is, again.
        frame(SYN, 7, b""),
        frame(PSH, 7, b""),
        frame(PSH, 7, b"mine"),
        // The last id there is.
        frame(SYN, u32::MAX, b""),
    ]);

    assert!(matches!(events[..], [Event::Opened(_)]), "{events:?}");
    assert_eq!(hostile.plain.bytes[&stream], b"mine");
    assert_eq!(hostile.sent(), b"");
}

#[test]
fn a_frame_may_come_byte_by_byte() {
    let mut hostile = Hostile::client();
    let frames = [
        frame(SYN, 3, b""),
        frame(PSH, 3, b"bytes"),
        frame(FIN, 3, b""),
    ];

    let mut events = Vec::new();
    for byte in frames.concat() {
        events.extend(hostile.events(&[vec![byte]]));
    }

    let [Event::Opened(stream), Event::Closed(closed)] = events[..] else {
        panic!("{events:?}");
    };
    assert_eq!(stream, closed);
    assert_eq!(hostile.plain.bytes[&stream], b"bytes");
    // It closes its own end.
    assert_eq!(hostile.sent(), frame(FIN, 3, b""));
}

#[test]
fn what_comes_after_a_stream_was_closed_is_passed_over() {
    let mut hostile = Hostile::client();
    let stream = hostile.opened(3);
    hostile.events(&[
        frame(FIN, 3, b""),
        frame(PSH, 3, b"late"),
        frame(FIN, 3, b""),
    ]);
    assert!(hostile.plain.bytes.is_empty());

    let other = hostile.opened(5);
    hostile.plain.handle(hostile.now, PlainInput::Close(other));
    assert_eq!(hostile.events(&[frame(PSH, 5, b"late")]), []);
    assert!(hostile.plain.bytes.is_empty());
    for stream in [stream, other] {
        hostile.plain.handle(hostile.now, PlainInput::Close(stream));
    }
    hostile.run();
    assert_eq!(
        hostile.sent(),
        [frame(FIN, 3, b""), frame(FIN, 5, b"")].concat(),
    );
}

#[test]
fn what_comes_on_a_stream_that_waits_to_be_closed_is_passed_over() {
    let mut hostile = Hostile::client();
    let stream = hostile.opened(3);
    // Nothing that the core sends is acknowledged, so its close has to wait.
    for _ in 0..100 {
        let bytes = &[0; 64 * 1024];
        let write = PlainInput::Write { stream, bytes };
        hostile.plain.handle(hostile.now, write);
    }
    hostile.plain.handle(hostile.now, PlainInput::Close(stream));

    let late = [frame(PSH, 3, b"late"), frame(FIN, 3, b"")].concat();
    hostile.peer.handle(hostile.now, Input::Write(&late));
    for message in std::mem::take(&mut hostile.peer.outgoing) {
        let message = PlainInput::Message(message);
        hostile.plain.handle(hostile.now, message);
    }
    assert_eq!(hostile.plain.events(), []);
    assert!(hostile.plain.bytes.is_empty());
}

#[test]
fn more_than_256_streams_are_refused() {
    let mut hostile = Hostile::client();
    let open: Vec<_> = (0..256).map(|at| frame(SYN, 3 + 2 * at, b"")).collect();
    assert_eq!(hostile.events(&open).len(), 256);

    assert_eq!(hostile.events(&[frame(SYN, 1001, b"")]), []);
    assert_eq!(hostile.sent(), frame(FIN, 1001, b""));

    // One that is closed makes room.
    hostile.events(&[frame(FIN, 3, b"")]);
    hostile.sent();
    hostile.opened(1003);
    assert_eq!(hostile.sent(), b"");
}

#[test]
fn a_client_refuses_a_stream_of_the_agents() {
    let mut hostile = Hostile::agent();

    let events = hostile.events(&[frame(SYN, 2, b""), frame(PSH, 2, b"bytes")]);

    assert_eq!(events, []);
    assert!(hostile.plain.bytes.is_empty());
    assert_eq!(hostile.sent(), frame(FIN, 2, b""));
}

#[test]
fn a_client_opens_no_more_than_256_streams() {
    let mut cores = TwoPlain::open();
    let streams: Vec<_> = (0..256).map(|_| cores.open_stream()).collect();
    assert_eq!(cores.client.session.open(time(cores.now)), None);

    cores.close(End::Client, streams[7]);
    cores.run();

    cores.open_stream();
    assert_eq!(cores.client.session.open(time(cores.now)), None);
}

#[test]
fn refusals_that_cannot_be_sent_are_not_kept_without_end() {
    let mut hostile = Hostile::client();
    let open: Vec<_> = (0..256).map(|at| frame(SYN, 3 + 2 * at, b"")).collect();
    let events = hostile.events(&open);
    let Event::Opened(stream) = events[0] else {
        panic!("{events:?}");
    };
    // Nothing that the core sends is acknowledged, so it can send no more.
    for _ in 0..100 {
        let bytes = &[0; 64 * 1024];
        let write = PlainInput::Write { stream, bytes };
        hostile.plain.handle(hostile.now, write);
    }

    let mut ended = false;
    for at in 0..2000 {
        let refused = frame(SYN, 1001 + 2 * at, b"");
        hostile.peer.handle(hostile.now, Input::Write(&refused));
        for message in std::mem::take(&mut hostile.peer.outgoing) {
            let message = PlainInput::Message(message);
            hostile.plain.handle(hostile.now, message);
        }
        for message in std::mem::take(&mut hostile.plain.outgoing) {
            if two_cores::read(&message).kind == "acknowledge" {
                hostile.peer.handle(hostile.now, Input::Message(message));
            }
        }
        let events = hostile.plain.events();
        ended = matches!(events.last(), Some(Event::Ended(Error::Violation(_))));
        if ended {
            assert_eq!(at, 1024);
            break;
        }
    }
    assert!(ended);
}

#[test]
fn a_flag_that_means_nothing_is_passed_over() {
    let mut cores = TwoPlain::open();
    let stream = cores.open_stream();
    cores.agent.events();
    cores.write(End::Client, stream, b"one");
    let message = cores.client.outgoing.remove(0);
    for (at, flag) in [&[0, 0, 0][..], &[], &[0, 0, 0, 1], &[0, 0, 0, 3], &[255; 9]]
        .iter()
        .enumerate()
    {
        // Its sequence numbers begin at 2: the handshake's response, and the stream.
        let mut flag = two_cores::forge(&message, 2 + at as i64, flag).to_vec();
        flag[112..116].copy_from_slice(&10u32.to_be_bytes());
        let message = PlainInput::Message(flag.into());
        cores.agent.handle(cores.now, message);
    }
    assert_eq!(cores.agent.outgoing.len(), 5);
    assert_eq!(cores.agent.events(), []);

    let write = two_cores::forge(&message, 7, &frame(PSH, 3, b"after"));
    cores.agent.handle(cores.now, PlainInput::Message(write));
    assert_eq!(cores.agent.bytes[&stream], b"after");
}

/// A session's client says that it is done.
fn terminate(cores: &mut TwoPlain, message: &Bytes, sequence: i64) {
    let mut flag = two_cores::forge(message, sequence, &[0, 0, 0, 2]).to_vec();
    flag[112..116].copy_from_slice(&10u32.to_be_bytes());
    let message = PlainInput::Message(flag.into());
    cores.agent.handle(cores.now, message);
}

#[test]
fn a_client_that_is_done_ends_the_session_after_all_it_wrote() {
    let mut cores = TwoPlain::open();
    let stream = cores.open_stream();
    cores.agent.events();
    cores.reading(End::Agent, stream, false);
    cores.write(End::Client, stream, b"not read yet");
    let message = cores.client.outgoing[0].clone();
    cores.run();
    assert!(cores.agent.bytes.is_empty());

    terminate(&mut cores, &message, 3);

    assert_eq!(cores.agent.bytes[&stream], b"not read yet");
    assert_eq!(cores.agent.events(), [Event::Ended(Error::Terminated)]);
    // It is acknowledged all the same.
    assert_eq!(cores.agent.outgoing.len(), 1);
    assert_eq!(cores.write(End::Agent, stream, b"too late"), 0);
    assert_eq!(cores.agent.next_call, None);
}
