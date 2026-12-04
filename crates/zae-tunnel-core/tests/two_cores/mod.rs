//! Two cores joined in memory, with a test in place of both drivers: it moves
//! their messages, and owns the clock and the randomness.
#![allow(dead_code)]

pub mod plain;
pub mod tunnel;

use std::collections::BTreeMap;

use bytes::Bytes;
use zae_tunnel_core::{
    UnixMillis,
    session::{Event, Frame, Input, Output, Role, Session, Settings},
};

/// More turns than any test needs, so that one that would not end fails.
pub const MANY: usize = 100_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum End {
    Client,
    Agent,
}

/// The randomness a binding supplies.
pub type Random = Box<dyn FnMut(&mut [u8])>;

/// A source of randomness that is fit for tests only.
pub fn random(seed: u64) -> Random {
    let mut state = 0x2545_f491_4f6c_dd1d ^ seed;
    Box::new(move |bytes| {
        for byte in bytes {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = state as u8;
        }
    })
}

pub fn client_role() -> Role {
    let version = "1.2.896.0".into();
    Role::Client { version }
}

pub fn agent_role() -> Role {
    Role::Agent {
        version: "3.3.5828.0".into(),
        instance_id: "mi-0123".into(),
        session_id: "session-0123".into(),
        properties: BTreeMap::from([("portNumber".into(), "9101".into())]),
    }
}

/// A core and what came out of it.
pub struct Core {
    pub session: Session<Random>,
    /// The first frames of its connections.
    pub texts: Vec<String>,
    /// The messages it sent and that were not moved yet.
    pub outgoing: Vec<Bytes>,
    /// Its events, but for the bytes.
    pub events: Vec<Event>,
    /// The bytes it got from the other end.
    pub bytes: Vec<u8>,
    /// The time at which it wants to be called.
    pub next_call: Option<u64>,
}

impl Core {
    pub fn new(role: Role, settings: Settings, random: Random) -> Core {
        Core {
            session: Session::new(role, settings, random),
            texts: Vec::new(),
            outgoing: Vec::new(),
            events: Vec::new(),
            bytes: Vec::new(),
            next_call: None,
        }
    }

    /// Gives a core some input, and takes all that comes out.
    pub fn handle(&mut self, now: u64, input: Input<'_>) -> usize {
        let count = self.session.handle(time(now), input);
        self.poll(now);
        count
    }

    /// Takes all that comes out.
    pub fn poll(&mut self, now: u64) {
        for _ in 0..MANY {
            match self.session.poll(time(now)) {
                Output::Send(Frame::Text(text)) => self.texts.push(text),
                Output::Send(Frame::Binary(message)) => self.outgoing.push(message),
                Output::Event(Event::Bytes(bytes)) => self.bytes.extend_from_slice(&bytes),
                Output::Event(event) => self.events.push(event),
                Output::Wait(next_call) => {
                    self.next_call = next_call.map(UnixMillis::get);
                    return;
                }
            }
        }
        panic!("more and more comes out");
    }
}

/// Bytes that differ from place to place.
pub fn payload(length: usize) -> Vec<u8> {
    (0..length)
        .map(|at| (at / 251 * 31 + at / 7 + at) as u8)
        .collect()
}

pub fn time(millis: u64) -> UnixMillis {
    UnixMillis::new(millis).unwrap()
}

/// What a message is, read as AWS's source lays it out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Read {
    pub kind: String,
    pub date: u64,
    pub sequence: i64,
    pub payload_type: u32,
    pub payload: Bytes,
}

pub fn read(message: &Bytes) -> Read {
    let long = |at: usize| u64::from_be_bytes(message[at..at + 8].try_into().unwrap());
    Read {
        kind: str::from_utf8(&message[4..36]).unwrap().trim_end().into(),
        date: long(40),
        sequence: long(48) as i64,
        payload_type: u32::from_be_bytes(message[112..116].try_into().unwrap()),
        payload: message.slice(120..),
    }
}

/// A message with another number, and another payload. No end reads a digest, so
/// the one it has does not matter.
pub fn forge(message: &Bytes, sequence: i64, payload: &[u8]) -> Bytes {
    let mut forged = message[..116].to_vec();
    forged[48..56].copy_from_slice(&sequence.to_be_bytes());
    forged.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    forged.extend_from_slice(payload);
    forged.into()
}

/// The messages of a stream among others.
pub fn stream(messages: &[Bytes]) -> Vec<Read> {
    let messages = messages.iter().map(read);
    messages
        .filter(|message| message.kind.ends_with("_stream_data"))
        .collect()
}

pub struct TwoCores {
    pub client: Core,
    pub agent: Core,
    pub now: u64,
}

impl TwoCores {
    pub fn new(settings: Settings) -> TwoCores {
        TwoCores {
            client: Core::new(client_role(), settings.clone(), random(1)),
            agent: Core::new(agent_role(), settings, random(2)),
            now: 1_764_633_600_000,
        }
    }

    /// Two cores whose handshake is complete.
    pub fn open(settings: Settings) -> TwoCores {
        let mut cores = TwoCores::new(settings);
        cores.connect();
        cores.run();
        for core in [&mut cores.client, &mut cores.agent] {
            assert!(
                matches!(core.events[..], [Event::Open { .. }]),
                "{:?}",
                core.events,
            );
            core.events.clear();
        }
        cores
    }

    /// Both WebSockets open.
    pub fn connect(&mut self) {
        let token = "token";
        self.agent.handle(self.now, Input::Connected { token });
        self.client.handle(self.now, Input::Connected { token });
    }

    /// How long it is until a core wants to be called.
    pub fn until_call(&mut self, end: End) -> Option<u64> {
        let now = self.now;
        self.core(end).next_call.map(|time| time - now)
    }

    pub fn core(&mut self, end: End) -> &mut Core {
        match end {
            End::Client => &mut self.client,
            End::Agent => &mut self.agent,
        }
    }

    pub fn write(&mut self, end: End, bytes: &[u8]) -> usize {
        let now = self.now;
        self.core(end).handle(now, Input::Write(bytes))
    }

    /// Lets time pass, and calls both cores at the end of it.
    pub fn wait(&mut self, millis: u64) {
        self.now += millis;
        for end in [End::Client, End::Agent] {
            let now = self.now;
            self.core(end).poll(now);
        }
    }

    /// Moves messages until neither core sends more.
    pub fn run(&mut self) {
        self.run_over(|_, messages| messages);
    }

    /// Moves messages over a link, which says what arrives of the messages an
    /// end sent, until neither core sends more.
    pub fn run_over(&mut self, mut link: impl FnMut(End, Vec<Bytes>) -> Vec<Bytes>) {
        for _ in 0..MANY {
            if !(self.turn(End::Agent, &mut link) | self.turn(End::Client, &mut link)) {
                return;
            }
        }
        panic!("the cores go on and on");
    }

    fn turn(&mut self, from: End, link: &mut impl FnMut(End, Vec<Bytes>) -> Vec<Bytes>) -> bool {
        let sent = std::mem::take(&mut self.core(from).outgoing);
        if sent.is_empty() {
            return false;
        }
        let (now, to) = match from {
            End::Client => (self.now, &mut self.agent),
            End::Agent => (self.now, &mut self.client),
        };
        for message in link(from, sent) {
            to.handle(now, Input::Message(message));
        }
        true
    }
}
