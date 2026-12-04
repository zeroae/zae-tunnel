//! Two cores of a plain session.

use std::{collections::BTreeMap, mem};

use bytes::Bytes;
use zae_tunnel_core::{
    UnixMillis,
    session::{
        Frame, Role, Settings,
        plain::{Event, Input, Output, PlainSession, StreamId},
    },
};

use super::{End, MANY, Random, random, time};

/// What a session's document says of the port, as the ones do that AWS's client
/// multiplexes.
pub fn agent_role(version: &str) -> Role {
    let properties = [("portNumber", "9101"), ("type", "LocalPortForwarding")];
    Role::Agent {
        version: version.into(),
        instance_id: "mi-0123".into(),
        session_id: "session-0123".into(),
        properties: properties
            .map(|(name, value)| (name.into(), value.into()))
            .into(),
    }
}

/// A core and what came out of it.
pub struct Core {
    pub session: PlainSession<Random>,
    /// The messages it sent and that were not moved yet.
    pub outgoing: Vec<Bytes>,
    /// Its events, but for the bytes.
    pub events: Vec<Event>,
    /// The bytes it got of each stream.
    pub bytes: BTreeMap<StreamId, Vec<u8>>,
    /// The time at which it wants to be called.
    pub next_call: Option<u64>,
}

impl Core {
    pub fn new(role: Role, random: Random) -> Core {
        Core::of(PlainSession::new(role, Settings::default(), random))
    }

    pub fn of(session: PlainSession<Random>) -> Core {
        Core {
            session,
            outgoing: Vec::new(),
            events: Vec::new(),
            bytes: BTreeMap::new(),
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
                Output::Send(Frame::Text(_)) => {}
                Output::Send(Frame::Binary(message)) => self.outgoing.push(message),
                Output::Event(Event::Bytes { stream, bytes }) => {
                    self.bytes.entry(stream).or_default().extend(bytes);
                }
                Output::Event(event) => self.events.push(event),
                Output::Wait(next_call) => {
                    self.next_call = next_call.map(UnixMillis::get);
                    return;
                }
            }
        }
        panic!("more and more comes out");
    }

    pub fn events(&mut self) -> Vec<Event> {
        mem::take(&mut self.events)
    }
}

pub struct TwoPlain {
    pub client: Core,
    pub agent: Core,
    pub now: u64,
}

impl TwoPlain {
    /// Two cores whose versions multiplex.
    pub fn new() -> TwoPlain {
        TwoPlain::versions("1.2.896.0", "3.3.5828.0")
    }

    pub fn versions(client: &str, agent: &str) -> TwoPlain {
        let version = client.into();
        TwoPlain::roles(Role::Client { version }, agent_role(agent))
    }

    pub fn roles(client: Role, agent: Role) -> TwoPlain {
        TwoPlain {
            client: Core::new(client, random(1)),
            agent: Core::new(agent, random(2)),
            now: 1_764_633_600_000,
        }
    }

    /// Two cores whose handshake is complete, and what they said of it.
    pub fn connect(&mut self) -> [Vec<Event>; 2] {
        let token = "token";
        self.agent.handle(self.now, Input::Connected { token });
        self.client.handle(self.now, Input::Connected { token });
        self.run();
        [self.client.events(), self.agent.events()]
    }

    /// Two cores that multiplex, whose handshake is complete.
    pub fn open() -> TwoPlain {
        let mut cores = TwoPlain::new();
        cores.connect();
        cores
    }

    pub fn core(&mut self, end: End) -> &mut Core {
        match end {
            End::Client => &mut self.client,
            End::Agent => &mut self.agent,
        }
    }

    /// The client opens a stream, which reaches the agent.
    pub fn open_stream(&mut self) -> StreamId {
        let stream = self.client.session.open(time(self.now)).unwrap();
        self.client.poll(self.now);
        self.run();
        stream
    }

    pub fn write(&mut self, end: End, stream: StreamId, bytes: &[u8]) -> usize {
        let now = self.now;
        self.core(end).handle(now, Input::Write { stream, bytes })
    }

    pub fn close(&mut self, end: End, stream: StreamId) {
        let now = self.now;
        self.core(end).handle(now, Input::Close(stream));
    }

    pub fn reading(&mut self, end: End, stream: StreamId, reading: bool) {
        let now = self.now;
        let input = Input::Reading { stream, reading };
        self.core(end).handle(now, input);
    }

    /// The service closes the agent's channel.
    pub fn close_channel(&mut self) {
        let payload = br#"{"Output":"over"}"#;
        let mut message = vec![0, 0, 0, 116];
        message.extend(format!("{:<32}", "channel_closed").bytes());
        message.extend(1u32.to_be_bytes());
        message.extend(self.now.to_be_bytes());
        message.resize(116, 0);
        message.extend((payload.len() as u32).to_be_bytes());
        message.extend(payload);
        let message = Input::Message(message.into());
        self.agent.handle(self.now, message);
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
        for _ in 0..MANY {
            let from_agent = mem::take(&mut self.agent.outgoing);
            let from_client = mem::take(&mut self.client.outgoing);
            if from_agent.is_empty() && from_client.is_empty() {
                return;
            }
            for message in from_agent {
                self.client.handle(self.now, Input::Message(message));
            }
            for message in from_client {
                self.agent.handle(self.now, Input::Message(message));
            }
        }
        panic!("the cores go on and on");
    }
}
