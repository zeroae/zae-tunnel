//! The broker's one table. Its keys are `pk` and `sk`, both strings.

use std::fmt;

use serde::{Deserialize, Serialize};

use zae_tunnel_grant::{Protocol, PublicKey};

use crate::{Asked, ServiceName, Services, SessionId, TunnelId, TunnelName, service::copy};

/// Who owns a tunnel. A person is the only kind so far, and its kind is in what is
/// written of it, so another can come beside it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Owner(String);

impl Owner {
    /// A person identified by the digest of their external issuer, claim name and subject.
    pub fn oidc(digest: &[u8; 32]) -> Owner {
        use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
        Owner(format!("oidc:{}", BASE64_URL_SAFE_NO_PAD.encode(digest)))
    }

    /// A person, by their Cognito user id.
    pub fn user(id: &str) -> Owner {
        Owner(format!("user:{id}"))
    }
}

impl fmt::Display for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// An item's key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub pk: String,
    pub sk: String,
}

/// How long the table keeps an item. It is the attribute `kept` of every item, the one
/// that DynamoDB's own expiry reads: a time, in seconds since 1970, after which
/// DynamoDB removes the item, or what keeps it there for good: a tunnel's managed node,
/// what AWS calls a session, or [`SessionCounts::KEPT`].
///
/// DynamoDB passes over an item whose attribute is not a number. So writing the node
/// is all it takes to keep a registered tunnel, and it leaves no time behind.
/// DynamoDB may remove an item days after its time, so whoever reads one looks at the
/// item's own times.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Kept {
    Until(u64),
    For(String),
}

/// A tunnel's item, which also holds its name for its owner: there is one for each
/// owner and name.
///
/// It is written before the registration code is made, kept until some time after
/// the code runs out, and holds the name until `code_expires`. Whoever marks it
/// registered sets `kept` to the managed node, on the condition that `id` is still the
/// one of the code the device used, and not on the time: a code used in its last second
/// is good, and one whose name was given away since is not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelRecord {
    #[serde(flatten)]
    pub key: Key,
    pub id: TunnelId,
    pub name: TunnelName,
    /// When the registration code runs out, in seconds since 1970.
    pub code_expires: u64,
    /// The activation the registration code is of. A code that was given to anybody
    /// has it here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activation_id: Option<String>,
    /// The managed node of the device that registered the tunnel, or until when the item
    /// stays while no device has. The one attribute holds both, so that a tunnel with a
    /// node has no time at which DynamoDB removes it.
    pub kept: Kept,
    /// A copy: the device's own list is the one that counts.
    #[serde(deserialize_with = "copy")]
    pub services: Services,
    /// The tunnel's public encryption key, once its agent has reported it. Until then
    /// no session to the tunnel starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key: Option<PublicKey>,
    /// What the tunnel's agent can encrypt a session with, the best first, as it
    /// reported. Empty until then.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protocols: Vec<Protocol>,
    /// When the agent sent the report that its services, its key and its protocols are of,
    /// as [`TunnelReport`](crate::TunnelReport) has it. None is taken that it sent before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported: Option<u64>,
    /// Whether the tunnel is being removed. From then on nothing is started, granted or
    /// reported for it, and the item holds its name until the removal is done.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// What its owner asked of its services from elsewhere, the earliest first, and the
    /// device's answers, at most [`Asked::MOST`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asked: Vec<Asked>,
    /// How many times `asked` was written, so that two writes of it at once do not lose one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub asked_version: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl TunnelRecord {
    /// What the sort key of every tunnel's item begins with.
    pub const PREFIX: &str = "tunnel#";

    /// The table's index, which has the keys of every item with an `id`, by that and the
    /// sort key. A tunnel's item is found in it by what a device knows of the tunnel, which
    /// is not its owner.
    pub const INDEX: &str = "ids";

    /// The partition key of everything an owner has.
    pub fn partition(owner: &Owner) -> String {
        format!("owner#{owner}")
    }

    pub fn key(owner: &Owner, name: &TunnelName) -> Key {
        Key {
            pk: TunnelRecord::partition(owner),
            sk: format!("{}{name}", TunnelRecord::PREFIX),
        }
    }

    /// The managed node of the device that registered the tunnel.
    pub fn node_id(&self) -> Option<&str> {
        match &self.kept {
            Kept::For(node) => Some(node),
            Kept::Until(_) => None,
        }
    }

    /// Whether its device reported a service of this name.
    pub fn has(&self, service: &ServiceName) -> bool {
        self.services.target(service.as_str()).is_some()
    }
}

/// One of the registration codes an owner was given. They are counted in an item of
/// the owner's, in its set of strings `codes`, each written as its `expires`, `#` and
/// its tunnel's id. One counts until it expires, used or not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CountedCode {
    /// When it runs out, in seconds since 1970.
    pub expires: u64,
    pub tunnel: TunnelId,
}

impl CountedCode {
    /// The key of the item. It is no tunnel's, so nothing that lists tunnels reads it.
    pub fn key(owner: &Owner) -> Key {
        Key {
            pk: TunnelRecord::partition(owner),
            sk: "codes".into(),
        }
    }

    /// The code that a member of the set is of.
    pub fn read(text: &str) -> Option<CountedCode> {
        let (expires, tunnel) = text.split_once('#')?;
        Some(CountedCode {
            expires: expires.parse().ok()?,
            tunnel: TunnelId::new(tunnel),
        })
    }
}

impl fmt::Display for CountedCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.expires, self.tunnel)
    }
}

/// A session's item. It is beside its owner's tunnels, so one read of a key says
/// whether a session is the caller's, and one query for all that begin with `PREFIX`
/// has the owner's sessions, and among them those to one tunnel.
///
/// It is written before AWS is asked to start the session, with the time to go, and
/// `kept` is set to AWS's id for the session once AWS has answered. So there is an item
/// for every session that AWS may have started, and one with AWS's id for every session
/// that a client was given. One with a time is of a start under way, or of one that
/// nobody knows the outcome of: no client has that session's token, and its agent, where
/// it holds the session's channel, ends it once no client is heard for its `away`, since
/// AWS's idle timeout does not (`docs/research/2026-12-04-aws-session-behaviour.md`, facts 1
/// and 8). It can be told from others by its
/// `Reason`, which is this session's id.
///
/// Whoever learns that a session ended deletes its item, and its place among
/// [`SessionCounts`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRecord {
    #[serde(flatten)]
    pub key: Key,
    pub id: SessionId,
    /// The tunnel it is to.
    pub tunnel: TunnelId,
    /// The tunnel's name.
    pub name: TunnelName,
    /// The tunnel's managed node.
    pub node: String,
    /// The client's key, which a further grant for the session is bound to.
    pub client_key: PublicKey,
    /// What encrypts the session, which a further grant names.
    pub protocol: Protocol,
    /// When it was asked for, in seconds since 1970.
    pub started: u64,
    /// AWS's id for the session, or until when the item stays while there is none.
    pub kept: Kept,
}

impl SessionRecord {
    /// What the sort key of every session's item begins with.
    pub const PREFIX: &str = "session#";

    pub fn key(owner: &Owner, id: &SessionId) -> Key {
        Key {
            pk: TunnelRecord::partition(owner),
            sk: format!("{}{id}", SessionRecord::PREFIX),
        }
    }

    /// What AWS calls the session, once it is known to have started.
    pub fn aws_id(&self) -> Option<&str> {
        match &self.kept {
            Kept::For(id) => Some(id),
            Kept::Until(_) => None,
        }
    }
}

/// What sessions are counted in, for the caps of a deployment: an item of each owner's,
/// beside their tunnels, and one of the deployment's. Each member of their sets is a
/// session, written as [`CountedSession`] is.
///
/// An owner's has the set of strings `live`, with each of their sessions that holds a
/// place: from when AWS is about to be asked to start it until the broker learns that it
/// ended. Both have the set `starts`, with each session that AWS was asked to start, for a
/// day from then, whether or not it lasts.
///
/// They are kept for good, and each set holds no more than a cap: whoever finds one full
/// removes what no longer counts.
pub struct SessionCounts;

impl SessionCounts {
    /// What `kept` holds in each.
    pub const KEPT: &str = "counts";

    /// The key of an owner's.
    pub fn key(owner: &Owner) -> Key {
        SessionCounts::in_partition(TunnelRecord::partition(owner))
    }

    /// The key of the owner's whose session this is.
    pub fn of(session: &SessionRecord) -> Key {
        SessionCounts::in_partition(session.key.pk.clone())
    }

    /// The key of the deployment's, which is no owner's.
    pub fn deployment() -> Key {
        SessionCounts::in_partition("deployment".into())
    }

    fn in_partition(pk: String) -> Key {
        Key {
            pk,
            sk: "session-counts".into(),
        }
    }
}

/// A session, as it is counted: its `started`, `#` and its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CountedSession {
    /// When it was asked for, in seconds since 1970.
    pub started: u64,
    pub session: SessionId,
}

impl CountedSession {
    /// The session of a record.
    pub fn of(record: &SessionRecord) -> CountedSession {
        CountedSession {
            started: record.started,
            session: record.id.clone(),
        }
    }

    /// The session that a member of a set is.
    pub fn read(text: &str) -> Option<CountedSession> {
        let (started, session) = text.split_once('#')?;
        Some(CountedSession {
            started: started.parse().ok()?,
            session: SessionId::new(session),
        })
    }
}

impl fmt::Display for CountedSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.started, self.session)
    }
}
