use std::fmt;

use serde::{Deserialize, Serialize};

use crate::TunnelName;

/// A tunnel, as the broker lists it to its owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tunnel {
    pub name: TunnelName,
    /// The seconds left to use its registration code, while no box has. `None` once
    /// a box has registered it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_expires_in: Option<u64>,
    /// Its mappings, as the box last reported them.
    pub mappings: Vec<Mapping>,
}

/// One named local target that a tunnel leads to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mapping {
    pub name: String,
    pub host: String,
    pub port: u16,
}

/// Which registration a tunnel is. Another registration under the same name is
/// another tunnel, so what was given for the one means nothing for the other.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TunnelId(String);

impl TunnelId {
    pub fn new(id: impl Into<String>) -> TunnelId {
        TunnelId(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TunnelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
