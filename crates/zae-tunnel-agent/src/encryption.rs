//! What a tunnel requires of its sessions' encryption, which its device decides, and nothing
//! else (ADR-0003-001, decision 9).

use std::fmt;

use serde::{Deserialize, Serialize};
use zae_tunnel_core::{grant::Protocol, tunnel::PROTOCOLS};

/// What a tunnel requires of the encryption protocol of each of its sessions. A person at
/// its device sets it, and it is kept beside the device's own list of the tunnel's services
/// ([`OwnList`](crate::OwnList)).
///
/// The agent reports the tunnel's [`protocols`](Encryption::protocols) to its broker and
/// tells each session's core that they are what it accepts: the broker is told nothing
/// else of it, and enforces nothing, so a broker that someone else controls cannot lower
/// it. A client that shares none of them with the tunnel is refused by the broker, before
/// a session starts.
///
/// It is of the sessions with the tunnel layer alone. A plain session has none, and so no
/// encryption, whatever the tunnel requires: the agent serves one to a service with plain
/// access before it looks at this (`Server::serve`, in `server.rs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Encryption {
    /// Either encryption protocol of the core, as a tunnel has until someone sets it
    /// (ADR-0003-001, decision 11).
    #[default]
    Any,
    /// The hybrid key exchange: the encryption protocols of the core that have one, which
    /// are `Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256` alone. A session of another ends
    /// once the agent takes it up.
    Hybrid,
}

impl Encryption {
    /// The encryption protocols that the tunnel reports and its sessions' cores accept, the
    /// one it prefers first.
    pub fn protocols(self) -> Vec<Protocol> {
        match self {
            Encryption::Any => PROTOCOLS.to_vec(),
            Encryption::Hybrid => PROTOCOLS.into_iter().filter(Protocol::is_hybrid).collect(),
        }
    }
}

impl fmt::Display for Encryption {
    /// The word that `zae-tunnel set --encryption` takes for it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Encryption::Any => "any",
            Encryption::Hybrid => "hybrid",
        })
    }
}
