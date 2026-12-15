//! What an agent's core checks a client against.

use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    mem,
};

use super::{Error, PROTOCOLS, Stranger};
use crate::{
    clock::Clock,
    grant::{Grant, Keys, Protocol, PublicKey, Refusal},
};

/// The most services that a session holds a grant for.
pub(super) const GRANTS: usize = 256;

pub(super) struct Agent {
    pub(super) tunnel: String,
    pub(super) grant_keys: Keys,
    /// The services the tunnel has now.
    pub(super) services: BTreeSet<String>,
    /// The key of the client, once it has said which it is.
    pub(super) client: Option<PublicKey>,
    /// The encryption protocol of the client's handshake, once it is known.
    pub(super) protocol: Option<&'static Protocol>,
    /// The services the session holds a grant for.
    grants: BTreeMap<String, Held>,
    /// The services whose grants ran out, and then came fresh, since it was last asked.
    renewed: Vec<String>,
}

struct Held {
    /// When it runs out, in Unix seconds, as the broker signed it.
    expires: u64,
    /// The same by the time that has passed, which goes on where the date waits after a
    /// step backwards.
    runs_out: u64,
    /// What became of the service's streams.
    streams: Lapse,
}

/// What became of a service's streams as its grant ran out.
#[derive(Clone, Copy, PartialEq)]
enum Lapse {
    /// It has not run out, as far as the agent's core knows yet.
    Live,
    /// They are held, and wait for a fresh grant. Since when the client was heard after
    /// it ran out, by the time that has passed.
    Held { heard: Option<u64> },
    /// They were closed.
    Closed,
}

impl Agent {
    pub(super) fn new(tunnel: String, grant_keys: Keys, services: BTreeSet<String>) -> Agent {
        Agent {
            tunnel,
            grant_keys,
            services,
            client: None,
            protocol: None,
            grants: BTreeMap::new(),
            renewed: Vec::new(),
        }
    }

    /// Takes a grant, or says why it is refused. A reason is only for a client that the
    /// broker vouched for (ADR-0001-004, decision 8), so a stranger is told apart first.
    pub(super) fn admit(&mut self, grant: &[u8], clock: &Clock) -> Result<Option<Refusal>, Error> {
        let grant = self.grant_keys.check(grant);
        let grant = grant.map_err(|fault| Error::Stranger(Stranger::Grant(fault)))?;
        if self.client != Some(grant.client_key) {
            return Err(Error::Stranger(Stranger::AnotherKey));
        }
        if grant.tunnel != self.tunnel {
            return Err(Error::Stranger(Stranger::AnotherTunnel));
        }
        // A grant for an encryption protocol that the core speaks names the one the
        // handshake is in, as a client of ours builds it (spec #310, decision 6). One that
        // the core does not speak is refused with its reason, below.
        let spoken = PROTOCOLS.contains(&grant.protocol);
        if spoken && self.protocol != Some(&grant.protocol) {
            return Err(Error::Stranger(Stranger::AnotherProtocol));
        }
        if ran_out(grant.expires, clock.date()) {
            return Ok(Some(Refusal::GrantExpired));
        }
        if !spoken {
            return Ok(Some(Refusal::ProtocolUnsupported));
        }
        let held = self.hold(grant, clock);
        let held = held.ok_or(Error::Violation("more grants than a session holds"))?;
        Ok(held.ran_out(clock).then_some(Refusal::GrantExpired))
    }

    /// Keeps a grant, unless the session holds too many. The service then has this one, or
    /// one that expires no sooner.
    fn hold(&mut self, grant: Grant, clock: &Clock) -> Option<&Held> {
        let date = clock.date();
        if self.grants.len() == GRANTS {
            // One whose streams wait for a fresh grant stays.
            let waits = |held: &Held| matches!(held.streams, Lapse::Held { .. });
            self.grants
                .retain(|_, held| !ran_out(held.expires, date) || waits(held));
        }
        if self.grants.len() == GRANTS && !self.grants.contains_key(&grant.service) {
            return None;
        }
        let left = grant.expires.saturating_mul(1000).saturating_sub(date);
        let fresh = Held {
            expires: grant.expires,
            runs_out: clock.elapsed().saturating_add(left),
            streams: Lapse::Live,
        };
        match self.grants.entry(grant.service) {
            Entry::Vacant(entry) => Some(entry.insert(fresh)),
            Entry::Occupied(entry) => {
                let service = entry.key().clone();
                let held = entry.into_mut();
                if fresh.expires > held.expires {
                    let was = mem::replace(held, fresh);
                    if matches!(was.streams, Lapse::Held { .. }) && !held.ran_out(clock) {
                        self.renewed.push(service);
                    }
                }
                Some(held)
            }
        }
    }

    /// The services whose grants ran out since it was last asked and that have streams,
    /// as `has_streams` says, whose streams are to be held. One with none has nothing to
    /// wait for, and leaves its place, as one does whose held streams have all ended: the
    /// client then counts it no more among the grants the session holds.
    pub(super) fn run_out(
        &mut self,
        clock: &Clock,
        has_streams: impl Fn(&str) -> bool,
    ) -> Vec<String> {
        let mut run_out = Vec::new();
        for (service, held) in &mut self.grants {
            match held.streams {
                Lapse::Held { .. } if !has_streams(service) => held.streams = Lapse::Closed,
                Lapse::Live if held.ran_out(clock) => {
                    held.streams = match has_streams(service) {
                        true => Lapse::Held { heard: None },
                        false => Lapse::Closed,
                    };
                    run_out.push(service.clone());
                }
                _ => {}
            }
        }
        run_out
    }

    /// The services whose grants ran out and came fresh since it was last asked, whose
    /// streams are to be let go.
    pub(super) fn renewed(&mut self) -> Vec<String> {
        mem::take(&mut self.renewed)
    }

    /// The services whose streams are to be closed now: no fresh grant came for them in
    /// the `grace` that the client had, in milliseconds, from when it was heard after their
    /// grants ran out. `heard` is when it was last heard, by the time that has passed.
    pub(super) fn overdue(&mut self, clock: &Clock, heard: u64, grace: u64) -> Vec<String> {
        let mut overdue = Vec::new();
        for (service, held) in &mut self.grants {
            let Lapse::Held { heard: since } = &mut held.streams else {
                continue;
            };
            if since.is_none() && heard >= held.runs_out {
                *since = Some(heard);
            }
            if since.is_some_and(|since| since.saturating_add(grace) <= clock.elapsed()) {
                held.streams = Lapse::Closed;
                overdue.push(service.clone());
            }
        }
        overdue
    }

    /// When there is next something to do about a grant, by the time that has passed: one
    /// runs out, or the `grace` a client had for a fresh one is over.
    pub(super) fn next_run_out(&self, grace: u64) -> Option<u64> {
        let due = |held: &Held| match held.streams {
            Lapse::Live => Some(held.runs_out),
            Lapse::Held { heard } => heard.map(|heard| heard.saturating_add(grace)),
            Lapse::Closed => None,
        };
        self.grants.values().filter_map(due).min()
    }

    /// Why a stream to a service is refused, if it is. A client learns nothing of a
    /// service that it holds no grant for.
    pub(super) fn refusal(&self, service: &[u8], clock: &Clock) -> Option<Refusal> {
        // What is not UTF-8 is no service's name.
        let service = str::from_utf8(service).ok();
        let granted = service.and_then(|it| self.grants.get_key_value(it));
        match granted {
            None => Some(Refusal::ServiceNotAllowed),
            Some((_, held)) if held.ran_out(clock) => Some(Refusal::GrantExpired),
            Some((service, _)) if !self.services.contains(service) => Some(Refusal::ServiceUnknown),
            Some(_) => None,
        }
    }
}

impl Held {
    fn ran_out(&self, clock: &Clock) -> bool {
        self.runs_out <= clock.elapsed()
    }
}

pub(super) fn ran_out(expires: u64, date: u64) -> bool {
    expires.saturating_mul(1000) <= date
}
