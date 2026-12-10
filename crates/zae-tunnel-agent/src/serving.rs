//! What the agent serves, as each look finds it, for whatever says so to a person.

use std::num::NonZeroU64;

use zae_tunnel_types::{Services, TunnelId, TunnelName};

use crate::Encryption;

/// What the agent serves after a look: the most that a session sends, and each tunnel that
/// it runs with the services that it serves and what it requires of their encryption. Where
/// a tunnel's list cannot be read, they are the last ones that could, as the agent serves
/// them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Serving {
    pub rate_cap: Option<NonZeroU64>,
    /// By their brokers and names.
    pub tunnels: Vec<Served>,
}

/// A tunnel that the agent runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Served {
    pub tunnel: TunnelId,
    pub name: TunnelName,
    /// Its broker's URL.
    pub broker: String,
    pub services: Services,
    pub encryption: Encryption,
}
