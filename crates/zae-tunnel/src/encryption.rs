//! `set --encryption`: what a tunnel requires of its sessions' encryption, set on the
//! device it is registered on, at once and with no sign-in, and nowhere else (ADR 0011,
//! decision 9; spec #310, decisions 11 to 14). The device keeps it with the tunnel's
//! services, and the agent takes it up at its next look: for `hybrid` the tunnel reports
//! the second encryption protocol alone, its sessions' cores accept no other, and those of
//! the first end. The broker is told nothing of it but the list of protocols.

use std::path::Path;

use clap::ValueEnum;
use zae_tunnel_agent::{Encryption, OwnListError, Tunnels};

use crate::service;

/// The first release whose client has the second encryption protocol (spec #310, Further
/// Notes: the release this goes in is 0.2.0).
const FIRST_RELEASE: &str = "0.2.0";

/// What `--encryption` takes.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Required {
    /// The hybrid key exchange, and no other
    Hybrid,
    /// Either encryption protocol, as a tunnel has until you set it
    Any,
}

impl From<Required> for Encryption {
    fn from(required: Required) -> Encryption {
        match required {
            Required::Hybrid => Encryption::Hybrid,
            Required::Any => Encryption::Any,
        }
    }
}

/// Sets what a tunnel registered here requires of its sessions' encryption, and says what
/// it did. `runs` says whether the agent does.
pub async fn set(
    given: &str,
    required: Required,
    folder: &Path,
    tunnels: &Tunnels,
    runs: impl Fn() -> bool,
) -> Result<String, String> {
    let encryption = Encryption::from(required);
    let (_, named, full) = service::resolved(given, folder, tunnels).await?;
    let Some(here) = &named.here else {
        return Err(format!(
            "{full} is not registered on this machine: the encryption that a tunnel requires is \
             set at the device it is registered on alone, and nothing was asked of its broker\n\
             At the device: zae-tunnel set {full} --encryption {encryption}"
        ));
    };
    let before = tunnels.services(&here.id).set_encryption(encryption);
    let before = before.map_err(|error| match error {
        OwnListError::Unreadable(why) => format!(
            "nothing is changed: {why}\nMend the file, or remove it to start with no services."
        ),
        error => format!("nothing is changed: {error}"),
    })?;
    let said = match (before == encryption, encryption) {
        (true, Encryption::Hybrid) => {
            return Ok(format!("{full} requires the hybrid key exchange already."));
        }
        (true, Encryption::Any) => {
            return Ok(format!("{full} takes either encryption protocol already."));
        }
        (false, Encryption::Hybrid) => format!(
            "Set {full} on this machine to require the hybrid key exchange: its sessions are \
             encrypted with {} alone, and those of the other encryption protocol end. A client \
             older than {FIRST_RELEASE} can no longer reach it.\n\
             To take either encryption protocol again: zae-tunnel set {full} --encryption any",
            names(encryption),
        ),
        (false, Encryption::Any) => format!(
            "Set {full} on this machine to take a session of either encryption protocol: a \
             client older than {FIRST_RELEASE} can reach it again."
        ),
    };
    let next = match runs() {
        true => "The agent that runs on this machine takes it up within seconds.",
        false => "No agent runs on this machine. To serve it: zae-tunnel agent run",
    };
    Ok(format!("{said}\n{next}"))
}

/// The names of the encryption protocols that a tunnel accepts, as a grant names them.
fn names(encryption: Encryption) -> String {
    let named = serde_json::to_value(encryption.protocols()).unwrap_or_default();
    let named = named.as_array().into_iter().flatten();
    let named: Vec<_> = named.filter_map(|it| it.as_str()).collect();
    named.join(", ")
}
