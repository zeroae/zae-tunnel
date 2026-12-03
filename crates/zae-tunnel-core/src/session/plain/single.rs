//! A session with no multiplexing: one stream and then another, as AWS's client
//! and agent have it where one of them is too old for smux.
//!
//! The agent connects to the app as soon as the session is open, and again when
//! the client sends more after that connection is over. A client says that it
//! closed its connection, and an agent says nothing of its own.

use std::{collections::VecDeque, mem};

use bytes::Bytes;

use super::{Event, StreamId};

struct Stream {
    id: StreamId,
    /// Whether what comes in is put out.
    reading: bool,
    /// A write was cut short, and no event has said that there is room.
    blocked: bool,
    /// Whether what comes in is its own. The app speaks first only on the first.
    /// Until a client has written on a later one, it is what was on its way when
    /// the one before was closed.
    own: bool,
}

pub(super) struct Single {
    client: bool,
    /// Whether more than one stream may be.
    again: bool,
    next_id: u32,
    stream: Option<Stream>,
    /// The other end has to be told that a stream was closed.
    disconnect: bool,
    events: VecDeque<Event>,
}

impl Single {
    pub(super) fn new(client: bool, again: bool) -> Single {
        let mut single = Single {
            client,
            again,
            next_id: 0,
            stream: None,
            disconnect: false,
            events: VecDeque::new(),
        };
        if !client {
            single.begin();
        }
        single
    }

    /// Opens a client's stream, unless one is open.
    pub(super) fn open(&mut self) -> Option<StreamId> {
        self.client.then(|| self.begin()).flatten()
    }

    fn begin(&mut self) -> Option<StreamId> {
        if self.stream.is_some() || self.next_id > 0 && !self.again {
            return None;
        }
        let id = StreamId(self.next_id);
        self.stream = Some(Stream {
            id,
            reading: true,
            blocked: false,
            own: !self.client || self.next_id == 0,
        });
        self.next_id = self.next_id.wrapping_add(1).max(1);
        if !self.client {
            self.events.push_back(Event::Opened(id));
        }
        Some(id)
    }

    /// Whether the session is to take a write on a stream.
    pub(super) fn writes(&mut self, id: StreamId) -> bool {
        let disconnect = self.disconnect;
        let Some(stream) = self.named(id) else {
            return false;
        };
        stream.blocked |= disconnect;
        stream.own |= !disconnect;
        !disconnect
    }

    /// The session did not take all of a write.
    pub(super) fn cut_short(&mut self) {
        if let Some(stream) = &mut self.stream {
            stream.blocked = true;
        }
    }

    /// The session can take more.
    pub(super) fn writable(&mut self) {
        if let Some(stream) = &mut self.stream
            && mem::take(&mut stream.blocked)
        {
            self.events.push_back(Event::Writable(stream.id));
        }
    }

    pub(super) fn reading(&mut self, id: StreamId, reading: bool) {
        if let Some(stream) = self.named(id) {
            stream.reading = reading;
        }
    }

    pub(super) fn close(&mut self, id: StreamId) {
        if self.named(id).is_some() {
            self.stream = None;
            self.disconnect |= self.client && self.again;
        }
    }

    /// Whether the other end has to be told that a stream was closed. It is told
    /// once.
    pub(super) fn disconnects(&mut self) -> bool {
        mem::take(&mut self.disconnect)
    }

    /// The client closed its stream.
    pub(super) fn disconnected(&mut self) {
        if !self.client
            && let Some(stream) = self.stream.take()
        {
            self.events.push_back(Event::Closed(stream.id));
        }
    }

    /// Whether what comes in may be read.
    pub(super) fn reads(&self) -> bool {
        match &self.stream {
            Some(stream) => stream.reading,
            // What the app says first waits for the first stream.
            None => !self.client || self.next_id > 0,
        }
    }

    pub(super) fn receive(&mut self, bytes: Bytes) {
        if !self.client {
            self.begin();
        }
        if let Some(stream) = &self.stream
            && stream.own
        {
            let stream = stream.id;
            self.events.push_back(Event::Bytes { stream, bytes });
        }
    }

    pub(super) fn next_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    fn named(&mut self, id: StreamId) -> Option<&mut Stream> {
        self.stream.as_mut().filter(|stream| stream.id == id)
    }
}
