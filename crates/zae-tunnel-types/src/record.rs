//! The broker's one table. Its keys are `pk` and `sk`, both strings.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Mapping, TunnelId, TunnelName};

/// Who owns a tunnel. A person is the only kind so far, and its kind is in what is
/// written of it, so another can come beside it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Owner(String);

impl Owner {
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
/// DynamoDB removes the item, or the managed node that keeps it there for good.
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
/// one of the code the box used, and not on the time: a code used in its last second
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
    /// The managed node of the box that registered the tunnel, or until when the item
    /// stays while no box has. The one attribute holds both, so that a tunnel with a
    /// node has no time at which DynamoDB removes it.
    pub kept: Kept,
    /// A copy: the box's own list is the one that counts.
    pub mappings: Vec<Mapping>,
}

impl TunnelRecord {
    /// What the sort key of every tunnel's item begins with.
    pub const PREFIX: &str = "tunnel#";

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

    /// The managed node of the box that registered the tunnel.
    pub fn node_id(&self) -> Option<&str> {
        match &self.kept {
            Kept::For(node) => Some(node),
            Kept::Until(_) => None,
        }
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
