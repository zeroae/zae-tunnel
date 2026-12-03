//! What an agent's core checks a client against.

use std::collections::{BTreeMap, BTreeSet};

use super::{Error, PROTOCOLS, Stranger};
use crate::grant::{Grant, Keys, PublicKey, Refusal};

/// The most mappings that a session holds a grant for.
pub(super) const GRANTS: usize = 256;

pub(super) struct Agent {
    pub(super) tunnel: String,
    pub(super) grant_keys: Keys,
    /// The mappings the tunnel has now.
    pub(super) mappings: BTreeSet<String>,
    /// The key of the client, once it has said which it is.
    pub(super) client: Option<PublicKey>,
    /// The mappings the session holds a grant for, and when each grant runs out, in
    /// Unix seconds.
    grants: BTreeMap<String, u64>,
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

    /// Takes a grant, at a date in Unix milliseconds, or says why it is refused. A
    /// reason is only for a client that the broker vouched for (ADR 0004, decision
    /// 8), so a stranger is told apart first.
    pub(super) fn admit(&mut self, grant: &[u8], date: u64) -> Result<Option<Refusal>, Error> {
        let grant = self.grant_keys.check(grant);
        let grant = grant.map_err(|fault| Error::Stranger(Stranger::Grant(fault)))?;
        if self.client != Some(grant.client_key) {
            return Err(Error::Stranger(Stranger::AnotherKey));
        }
        if grant.tunnel != self.tunnel {
            return Err(Error::Stranger(Stranger::AnotherTunnel));
        }
        if ran_out(grant.expires, date) {
            return Ok(Some(Refusal::GrantExpired));
        }
        if !PROTOCOLS.contains(&grant.protocol) {
            return Ok(Some(Refusal::ProtocolUnsupported));
        }
        match self.hold(grant, date) {
            true => Ok(None),
            false => Err(Error::Violation("more grants than a session holds")),
        }
    }

    /// Keeps a grant, unless the session holds too many.
    fn hold(&mut self, grant: Grant, date: u64) -> bool {
        if self.grants.len() == GRANTS {
            self.grants.retain(|_, expires| !ran_out(*expires, date));
        }
        if self.grants.len() == GRANTS && !self.grants.contains_key(&grant.mapping) {
            return false;
        }
        let expires = self.grants.entry(grant.mapping).or_default();
        *expires = grant.expires.max(*expires);
        true
    }

    /// Why a stream to a mapping is refused, if it is. A client learns nothing of a
    /// mapping that it holds no grant for.
    pub(super) fn refusal(&self, mapping: &[u8], date: u64) -> Option<Refusal> {
        // What is not UTF-8 is no mapping's name.
        let mapping = str::from_utf8(mapping).ok();
        let granted = mapping.and_then(|it| self.grants.get_key_value(it));
        match granted {
            None => Some(Refusal::MappingNotAllowed),
            Some((_, expires)) if ran_out(*expires, date) => Some(Refusal::GrantExpired),
            Some((mapping, _)) if !self.mappings.contains(mapping) => Some(Refusal::MappingUnknown),
            Some(_) => None,
        }
    }
}

pub(super) fn ran_out(expires: u64, date: u64) -> bool {
    expires.saturating_mul(1000) <= date
}
