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

/// A tunnel's item, which also holds its name for its owner: there is one for each
/// owner and name.
///
/// It is written before the registration code is made, with nothing in `node_id`,
/// and holds the name until `code_expires`. Whoever marks it registered sets
/// `node_id` on the condition that `id` is still the one of the code the box used,
/// and not on the time: a code used in its last second is good, and one whose name
/// was given away since is not.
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
    /// The managed node of the box that registered the tunnel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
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
}
