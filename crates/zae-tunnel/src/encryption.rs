//! `set --encryption`: what a tunnel requires of its sessions' encryption, set on the
//! device it is registered on, at once and with no sign-in, and nowhere else (ADR-0003-001,
//! decision 9; spec #310, decisions 11 to 14). The device keeps it beside the tunnel's
//! services, in a file that a release before 0.2.0 does not write (#324), and the agent
//! takes it up at its next look: for `hybrid` the tunnel reports the second encryption
//! protocol alone, its sessions' cores accept no other, and those of the first end. The
//! broker is told nothing of it but the list of protocols. An agent older than 0.2.0 takes
//! no notice of it, and the command says so where one runs. A plain session has no tunnel
//! layer, and so no encryption, whatever the tunnel requires: for `hybrid` the command says
//! so where a service of the tunnel has plain access (`docs/command-line.md`, "The hybrid
//! key exchange").

use std::{collections::BTreeSet, path::Path};

use clap::ValueEnum;
use zae_tunnel_agent::{Encryption, OwnListError, Tunnels};
use zae_tunnel_types::ServiceName;

use crate::{agent::status, service};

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
    let unchanged = |error| match error {
        OwnListError::Unreadable(why) => format!(
            "nothing is changed: {why}\nMend the file, or remove it to start with no services."
        ),
        OwnListError::EncryptionUnreadable(why) => {
            format!("nothing is changed: {why}\n{}", mend(&full))
        }
        error => format!("nothing is changed: {error}"),
    };
    let list = tunnels.services(&here.id);
    // Before the change: a read after it that failed would answer that nothing is changed
    // where the change was made.
    let plain_services = list.read_plain().map_err(unchanged)?;
    let before = list.set_encryption(encryption).map_err(unchanged)?;
    let runs = runs();
    // An agent older than 0.2.0 takes no notice of the setting, whatever it was before.
    let older = runs && status::knows_encryption(folder) == Some(false);
    let older = older.then(|| {
        format!(
            "The agent that runs on this machine is older than {FIRST_RELEASE}, and does not \
             take it up: until an agent of this release runs in its place, the tunnel's \
             sessions have the first encryption protocol, {}, alone.\n\
             To run this release's agent: stop that one, then zae-tunnel agent run, or where \
             it is installed, zae-tunnel agent uninstall and zae-tunnel agent install",
            without_hybrid(),
        )
    });
    let already = before == encryption;
    let said = match (already, encryption) {
        (true, Encryption::Hybrid) => format!("{full} requires the hybrid key exchange already."),
        (true, Encryption::Any) => format!("{full} takes either encryption protocol already."),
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
    let plain_notice = match encryption {
        Encryption::Hybrid => plain_notice(&full, &plain_services),
        Encryption::Any => None,
    };
    let next = match (older, already, runs) {
        (Some(older), _, _) => Some(older),
        (None, true, _) => None,
        // Of an agent that has not said yet what it serves, nothing is known but that it runs.
        (None, false, true) => {
            Some("The agent that runs on this machine takes it up within seconds.".to_owned())
        }
        (None, false, false) => {
            Some("No agent runs on this machine. To serve it: zae-tunnel agent run".to_owned())
        }
    };
    let lines: Vec<_> = [Some(said), plain_notice, next]
        .into_iter()
        .flatten()
        .collect();
    Ok(lines.join("\n"))
}

/// What a person who requires the hybrid key exchange is told of the tunnel's services with
/// plain access, if it has any. A plain session has no tunnel layer, and so no encryption,
/// whatever the tunnel requires: the agent serves one before it looks at the tunnel's
/// encryption (`Server::serve`, in `crates/zae-tunnel-agent/src/server.rs`).
fn plain_notice(full: &str, plain_services: &BTreeSet<ServiceName>) -> Option<String> {
    if plain_services.is_empty() {
        return None;
    }
    let names: Vec<_> = plain_services.iter().map(ServiceName::as_str).collect();
    let off = names.iter().map(|name| {
        format!(
            "To turn it off for {name}: zae-tunnel service set {full} {name} --plain-access off"
        )
    });
    let off: Vec<_> = off.collect();
    Some(format!(
        "A plain session has no encryption, whatever the tunnel requires, and plain access is \
         on for {}: AWS can read and alter what a plain session carries there.\n{}",
        names.join(", "),
        off.join("\n"),
    ))
}

/// What a person at the device is told of an `encryption.json` that cannot be read: removed,
/// it leaves the tunnel taking either encryption protocol, and its services as they are.
pub fn mend(full: &str) -> String {
    format!(
        "Mend the file. Removed, it leaves the tunnel taking either encryption protocol until \
         it is set again: zae-tunnel set {full} --encryption hybrid"
    )
}

/// The names of the encryption protocols with no hybrid key exchange, which an agent older
/// than 0.2.0 has alone.
fn without_hybrid() -> String {
    let protocols = Encryption::Any.protocols().into_iter();
    let named: Vec<_> = protocols
        .filter(|it| !it.is_hybrid())
        .map(|it| it.name().to_owned())
        .collect();
    named.join(", ")
}

/// The names of the encryption protocols that a tunnel accepts, as a grant names them.
fn names(encryption: Encryption) -> String {
    let protocols = encryption.protocols();
    let named: Vec<_> = protocols.iter().map(|it| it.name()).collect();
    named.join(", ")
}
