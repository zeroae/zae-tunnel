//! What a core sends of app connections, byte for byte: the fixtures in `aws` are
//! what AWS's own agent and client sent each other (`aws/README.md`).

mod aws;

use std::collections::BTreeMap;

use aws::{End, Sent, exchange, random};
use bytes::Bytes;
use serde_json::Value;
use zae_tunnel_core::{
    UnixMillis,
    session::{
        Frame, Role, Settings,
        plain::{Error, Event, Input, Output, PlainSession, StreamId},
    },
};

const MUX: &str = include_str!("aws/mux.txt");
const KEEP_ALIVE: &str = include_str!("aws/keep_alive.txt");
const BASIC: &str = include_str!("aws/basic.txt");

/// A frame as smux's published format has it: a version, a command, the length of
/// the data and the stream's id, with the numbers little-endian.
#[derive(Debug, Eq, PartialEq)]
enum Smux {
    Open(u32),
    Close(u32),
    Data(u32, Bytes),
}

/// The frames that AWS's end put into a message, whole.
fn frames(mut bytes: Bytes) -> Vec<Smux> {
    let mut frames = Vec::new();
    while !bytes.is_empty() {
        let header = bytes.split_to(8);
        let length = u16::from_le_bytes([header[2], header[3]]);
        let id = u32::from_le_bytes(header[4..8].try_into().unwrap());
        let data = bytes.split_to(length.into());
        frames.push(match header[..2] {
            [1, 0] => Smux::Open(id),
            [1, 1] => Smux::Close(id),
            [1, 2] => Smux::Data(id, data),
            _ => panic!("{header:?}"),
        });
    }
    frames
}

/// What AWS's other end said in the handshake: the version of the client, or of the
/// agent with what it says of the port.
fn handshake(exchange: &[Sent], by: End) -> Value {
    let mut messages = exchange.iter().filter(|sent| sent.by == by);
    let bytes = messages.find_map(|sent| {
        sent.binary()
            .filter(|bytes| matches!(bytes[115], 5 | 6))
            .cloned()
    });
    serde_json::from_slice(&bytes.unwrap()[120..]).unwrap()
}

/// A core at one end of an exchange: it is given what AWS's other end sent, and
/// has to send what AWS's own end sent, byte for byte.
struct Replay<R> {
    core: PlainSession<R>,
    by: End,
    events: Vec<Event>,
    multiplexed: bool,
    /// The streams that were opened, by what smux calls them.
    streams: BTreeMap<u32, StreamId>,
    /// The one stream that is open, where there is no smux.
    current: Option<StreamId>,
    now: UnixMillis,
}

impl Replay<()> {
    fn new(by: End, exchange: &[Sent]) -> Replay<impl FnMut(&mut [u8]) + use<>> {
        let said = handshake(exchange, by);
        let role = match by {
            End::Client => Role::Client {
                version: said["ClientVersion"].as_str().unwrap().into(),
            },
            End::Agent => {
                let action = &said["RequestedClientActions"][0]["ActionParameters"];
                Role::Agent {
                    version: said["AgentVersion"].as_str().unwrap().into(),
                    instance_id: "mi-0123".into(),
                    session_id: "session-0123".into(),
                    properties: serde_json::from_value(action["Properties"].clone()).unwrap(),
                }
            }
        };
        Replay {
            core: PlainSession::new(role, Settings::default(), random(by, exchange)),
            by,
            events: Vec::new(),
            multiplexed: false,
            streams: BTreeMap::new(),
            current: None,
            now: exchange.iter().find_map(Sent::date).unwrap(),
        }
    }
}

impl<R: FnMut(&mut [u8])> Replay<R> {
    fn run(&mut self, exchange: &[Sent]) -> Vec<Event> {
        let mut rest = exchange;
        while let [sent, after @ ..] = rest {
            // AWS's end made its next message at this time.
            let mut own = rest.iter().filter(|sent| sent.by == self.by);
            self.now = own.find_map(Sent::date).unwrap_or(self.now);
            if sent.by == self.by {
                let frame = self.until_sent().or_else(|| {
                    self.act(sent);
                    self.until_sent()
                });
                assert_eq!(frame.as_ref(), Some(&sent.frame));
            } else if let Some(message) = sent.binary() {
                let message = Input::Message(message.clone());
                self.core.handle(self.now, message);
            }
            rest = after;
        }
        assert_eq!(self.until_sent(), None);
        std::mem::take(&mut self.events)
    }

    /// Does what makes a core send what AWS's end sent.
    fn act(&mut self, sent: &Sent) {
        if let Frame::Text(text) = &sent.frame {
            let token = text.split('"').nth(11).unwrap();
            self.core.handle(self.now, Input::Connected { token });
        }
        let payload = sent.app_bytes().map(Bytes::copy_from_slice);
        match payload {
            Some(payload) if self.multiplexed => self.act_frames(frames(payload)),
            Some(payload) => {
                let stream = self.current.or_else(|| self.core.open(self.now));
                self.current = stream;
                self.write(stream.unwrap(), &payload);
            }
            None if sent.flag() == Some(1) => {
                let close = Input::Close(self.current.take().unwrap());
                self.core.handle(self.now, close);
            }
            None => {}
        }
    }

    fn act_frames(&mut self, frames: Vec<Smux>) {
        for frame in frames {
            match frame {
                Smux::Open(id) => {
                    let stream = self.core.open(self.now).unwrap();
                    self.streams.insert(id, stream);
                }
                Smux::Data(id, bytes) => self.write(self.streams[&id], &bytes),
                Smux::Close(id) => {
                    let close = Input::Close(self.streams[&id]);
                    self.core.handle(self.now, close);
                }
            }
        }
    }

    fn write(&mut self, stream: StreamId, bytes: &[u8]) {
        let input = Input::Write { stream, bytes };
        assert_eq!(self.core.handle(self.now, input), bytes.len());
    }

    fn until_sent(&mut self) -> Option<Frame> {
        loop {
            match self.core.poll(self.now) {
                Output::Send(frame) => return Some(frame),
                Output::Event(event) => {
                    match event {
                        Event::Open { multiplexed, .. } => self.multiplexed = multiplexed,
                        Event::Opened(stream) => {
                            // AWS's client's streams have the ids 3, 5 and so on.
                            let id = 3 + 2 * self.streams.len() as u32;
                            self.streams.insert(id, stream);
                            self.current = Some(stream);
                        }
                        _ => {}
                    }
                    self.events.push(event);
                }
                Output::Wait(_) => return None,
            }
        }
    }
}

fn bytes(stream: StreamId, bytes: &'static str) -> Event {
    Event::Bytes {
        stream,
        bytes: bytes.into(),
    }
}

#[test]
fn the_client_multiplexes_with_awss_agent_as_awss_client_does() {
    let mut exchange = exchange(MUX);
    // Its last message says that it is done with the session.
    exchange.truncate(exchange.len() - 2);
    let mut replay = Replay::new(End::Client, &exchange);

    let events = replay.run(&exchange);

    let [first, second, _] = [3, 5, 7].map(|id| replay.streams[&id]);
    assert_eq!(
        events[1..],
        [
            bytes(second, "from the second app"),
            bytes(first, "from the first app"),
            Event::Closed(second),
        ]
    );
}

#[test]
fn the_agent_multiplexes_with_awss_client_as_awss_agent_does() {
    let exchange = exchange(MUX);
    let mut replay = Replay::new(End::Agent, &exchange);

    let events = replay.run(&exchange);

    let [first, second, third] = [3, 5, 7].map(|id| replay.streams[&id]);
    assert_eq!(
        events[1..],
        [
            Event::Opened(first),
            bytes(first, "one"),
            Event::Opened(second),
            bytes(second, "two"),
            Event::Closed(first),
            Event::Opened(third),
            bytes(third, "three"),
            Event::Ended(Error::Terminated),
        ]
    );
}

#[test]
fn the_client_carries_one_connection_after_another_with_awss_agent_as_awss_client_does() {
    let mut exchange = exchange(BASIC);
    exchange.truncate(exchange.len() - 2);
    let mut replay = Replay::new(End::Client, &exchange);

    let events = replay.run(&exchange);

    let Event::Bytes { stream: first, .. } = events[1] else {
        panic!("{events:?}");
    };
    let second = replay.current.unwrap();
    assert_ne!(first, second);
    // The agent's app closed its end of the second, of which AWS's agent says
    // nothing.
    assert_eq!(
        events,
        [
            Event::Open {
                peer_version: "3.0.196.0".into(),
                multiplexed: false,
            },
            bytes(first, "the app speaks first"),
            bytes(second, "to two"),
        ]
    );
}

#[test]
fn the_agent_carries_one_connection_after_another_with_awss_client_as_awss_agent_does() {
    let exchange = exchange(BASIC);
    let mut replay = Replay::new(End::Agent, &exchange);
    let said = |sent: &Sent| sent.app_bytes() == Some(b"three");
    let (before, after) = exchange.split_at(exchange.iter().position(said).unwrap());

    let mut events = replay.run(before);
    // The app closes the second connection.
    let close = Input::Close(replay.current.unwrap());
    replay.core.handle(replay.now, close);
    events.extend(replay.run(after));

    let [first, second, third] = [3, 5, 7].map(|id| replay.streams[&id]);
    assert_eq!(
        events,
        [
            Event::Open {
                peer_version: "1.1.69.0".into(),
                multiplexed: false,
            },
            Event::Opened(first),
            bytes(first, "one"),
            Event::Closed(first),
            Event::Opened(second),
            bytes(second, "two"),
            Event::Opened(third),
            bytes(third, "three"),
            Event::Ended(Error::Terminated),
        ]
    );
}

#[test]
fn both_ends_keep_smux_alive_with_the_frame_that_awss_ends_do() {
    let exchange = exchange(KEEP_ALIVE);
    for by in [End::Client, End::Agent] {
        let sent = |sent: &&Sent| sent.by == by && sent.app_bytes().is_some();
        let [frame] = &exchange.iter().filter(sent).collect::<Vec<_>>()[..] else {
            panic!("not one frame");
        };
        let mut replay = Replay::new(by, &exchange);
        let before = exchange.iter().position(|it| it.app_bytes().is_some());
        replay.run(&exchange[..before.unwrap()]);

        let later = replay.now.get() + 10_000;
        replay.now = UnixMillis::new(later).unwrap();
        // Its id is the next that AWS's end drew.
        assert_eq!(replay.until_sent().unwrap(), {
            let Frame::Binary(mut bytes) = frame.frame.clone() else {
                panic!("not a message");
            };
            let mut dated = bytes.split_to(40).to_vec();
            dated.extend(later.to_be_bytes());
            dated.extend(&bytes[8..]);
            Frame::Binary(dated.into())
        });
    }
}
