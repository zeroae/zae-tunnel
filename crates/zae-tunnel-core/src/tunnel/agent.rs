//! What an agent's core checks a client against.

use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    mem,
};

use super::{Error, PROTOCOLS, Stranger};
use crate::{
    clock::Clock,
    grant::{Grant, Keys, PublicKey, Refusal},
};

/// The most mappings that a session holds a grant for.
pub(super) const GRANTS: usize = 256;

pub(super) struct Agent {
    pub(super) tunnel: String,
    pub(super) grant_keys: Keys,
    /// The mappings the tunnel has now.
    pub(super) mappings: BTreeSet<String>,
    /// The key of the client, once it has said which it is.
    pub(super) client: Option<PublicKey>,
    /// The mappings the session holds a grant for.
    grants: BTreeMap<String, Held>,
}

struct Held {
    /// When it runs out, in Unix seconds, as the broker signed it.
    expires: u64,
    /// The same by the time that has passed, which goes on where the date waits after a
    /// step backwards.
    runs_out: u64,
    /// The mapping's streams were closed because it ran out.
    closed: bool,
}

impl Agent {
    pub(super) fn new(tunnel: String, grant_keys: Keys, mappings: BTreeSet<String>) -> Agent {
        Agent {
            tunnel,
            grant_keys,
            mappings,
            client: None,
            grants: BTreeMap::new(),
        }
    }

    /// Takes a grant, or says why it is refused. A reason is only for a client that the
    /// broker vouched for (ADR 0004, decision 8), so a stranger is told apart first.
    pub(super) fn admit(&mut self, grant: &[u8], clock: &Clock) -> Result<Option<Refusal>, Error> {
        let grant = self.grant_keys.check(grant);
        let grant = grant.map_err(|fault| Error::Stranger(Stranger::Grant(fault)))?;
        if self.client != Some(grant.client_key) {
            return Err(Error::Stranger(Stranger::AnotherKey));
        }
        if grant.tunnel != self.tunnel {
            return Err(Error::Stranger(Stranger::AnotherTunnel));
        }
        if ran_out(grant.expires, clock.date()) {
            return Ok(Some(Refusal::GrantExpired));
        }
        if !PROTOCOLS.contains(&grant.protocol) {
            return Ok(Some(Refusal::ProtocolUnsupported));
        }
        let held = self.hold(grant, clock);
        let held = held.ok_or(Error::Violation("more grants than a session holds"))?;
        Ok(held.ran_out(clock).then_some(Refusal::GrantExpired))
    }

    /// Keeps a grant, unless the session holds too many. The mapping then has this one, or
    /// one that expires no sooner.
    fn hold(&mut self, grant: Grant, clock: &Clock) -> Option<&Held> {
        let date = clock.date();
        if self.grants.len() == GRANTS {
            self.grants.retain(|_, held| !ran_out(held.expires, date));
        }
        if self.grants.len() == GRANTS && !self.grants.contains_key(&grant.mapping) {
            return None;
        }
        let left = grant.expires.saturating_mul(1000).saturating_sub(date);
        let fresh = Held {
            expires: grant.expires,
            runs_out: clock.elapsed().saturating_add(left),
            closed: false,
        };
        match self.grants.entry(grant.mapping) {
            Entry::Vacant(entry) => Some(entry.insert(fresh)),
            Entry::Occupied(entry) => {
                let held = entry.into_mut();
                if fresh.expires > held.expires {
                    *held = fresh;
                }
                Some(held)
            }
        }
    }

    /// The mappings whose grants ran out since it was last asked.
    pub(super) fn run_out(&mut self, clock: &Clock) -> Vec<String> {
        let mut run_out = Vec::new();
        for (mapping, held) in &mut self.grants {
            if held.ran_out(clock) && !mem::replace(&mut held.closed, true) {
                run_out.push(mapping.clone());
            }
        }
        run_out
    }

    /// When the next grant runs out, by the time that has passed.
    pub(super) fn next_run_out(&self) -> Option<u64> {
        let held = self.grants.values().filter(|held| !held.closed);
        held.map(|held| held.runs_out).min()
    }

    /// Why a stream to a mapping is refused, if it is. A client learns nothing of a
    /// mapping that it holds no grant for.
    pub(super) fn refusal(&self, mapping: &[u8], clock: &Clock) -> Option<Refusal> {
        // What is not UTF-8 is no mapping's name.
        let mapping = str::from_utf8(mapping).ok();
        let granted = mapping.and_then(|it| self.grants.get_key_value(it));
        match granted {
            None => Some(Refusal::MappingNotAllowed),
            Some((_, held)) if held.ran_out(clock) => Some(Refusal::GrantExpired),
            Some((mapping, _)) if !self.mappings.contains(mapping) => Some(Refusal::MappingUnknown),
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
