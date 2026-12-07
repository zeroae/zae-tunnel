use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Asked, Services, TunnelName, asked::readable, service::copy};

/// What an owner asks the broker to remove a tunnel with, by its name, and what the
/// broker answers once it is gone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removal {
    pub tunnel: TunnelName,
}

/// What a tunnel's device asks the broker to remove it with, by its id, as a node knows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deregistration {
    pub tunnel: TunnelId,
}

/// A tunnel, as the broker lists it to its owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tunnel {
    /// Which registration it is: a device's record of it holds the same id, and a new
    /// tunnel of its name has another.
    pub id: TunnelId,
    pub name: TunnelName,
    /// The seconds left to use its registration code, while no device has. `None` once
    /// a device has registered it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_expires_in: Option<u64>,
    /// Whether its device is online, as AWS last heard from it, once a device has
    /// registered it. `None` before that, and where AWS did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub online: Option<bool>,
    /// Its services, as the device last reported them.
    #[serde(deserialize_with = "copy")]
    pub services: Services,
    /// What its owner asked of its services from elsewhere, the earliest first, each with
    /// the device's answer once it has one.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "readable"
    )]
    pub asked: Vec<Asked>,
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
