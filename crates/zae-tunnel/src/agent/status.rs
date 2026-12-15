//! `agent status`: whether the agent of this machine runs, whether it is installed, and
//! what it serves (ADR-0001-006, decision 8; spec #151, decision 34). The agent that runs
//! writes what it serves to the status file, which the command reads: there is no socket
//! between the two, as there is none for anything else that the agent learns.

use std::{
    fs, io,
    num::NonZeroU64,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use zae_tunnel_agent::{Configuration, Encryption, Serving};
use zae_tunnel_native::files::Draft;
use zae_tunnel_types::{Services, TunnelId};

use super::{
    failed,
    listening::{Listened, State},
    runs, system,
};
use crate::{auth, name, plain, saved, service};

/// The status file, in the configuration folder.
const STATUS: &str = "agent-status.json";

/// What the status file holds: what the agent serves, as of its last look. A part that a
/// later release adds is a key of its own, which a release that does not know it passes
/// over, as one before the saved listeners passes over `listeners`.
#[derive(Serialize, Deserialize)]
struct Status {
    rate_cap: Option<NonZeroU64>,
    tunnels: Vec<Kept>,
    /// The saved listeners, each with whether its port is open.
    #[serde(default)]
    listeners: Vec<Listened>,
}

/// A tunnel that the agent runs, in the status file.
#[derive(Serialize, Deserialize)]
struct Kept {
    id: TunnelId,
    /// Its broker's URL.
    broker: String,
    name: String,
    services: Services,
    /// What it requires of its sessions' encryption. An agent of a release before it wrote
    /// none.
    #[serde(default)]
    encryption: Encryption,
}

/// A tunnel as `agent status` says it.
struct Tunnel {
    full_name: String,
    /// Its services and what it requires of their encryption, or why they cannot be read.
    services: Result<(Services, Encryption), String>,
}

pub fn status() -> Result<String, String> {
    let folder = crate::folder()?;
    // It has the lock for a moment, which an agent that starts waits for.
    let running = runs(&folder);
    let mut lines = vec![match running {
        true => "The agent of this machine runs.".to_owned(),
        false => "The agent of this machine does not run. To run it: zae-tunnel agent run".into(),
    }];
    lines.push(match system::installed() {
        Ok(Some(set)) => format!("It is installed, and starts when you log in.\n  {set}"),
        Ok(None) => "It is not installed, so it does not start when you log in. To install it: \
                     zae-tunnel agent install"
            .into(),
        Err(why) => format!("Whether it is installed is not known: {why}"),
    });
    if running {
        match read(&status_file(&folder)) {
            Ok(Some(status)) => {
                lines.push(rate_cap(status.rate_cap));
                let mut tunnels: Vec<_> = status.tunnels.into_iter().map(Tunnel::from).collect();
                tunnels.sort_by(|a, b| a.full_name.cmp(&b.full_name));
                match tunnels.is_empty() {
                    // A tunnel registered here may be one that it cannot run.
                    true => lines.push("It serves no tunnel.".into()),
                    false => {
                        lines.push("It serves:".into());
                        lines.extend(tunnels.iter().flat_map(Tunnel::lines));
                    }
                }
                if !status.listeners.is_empty() {
                    lines.push("Saved on this machine:".into());
                    for it in &status.listeners {
                        lines.push(format!("  {}  {}", it.saved.said(), it.state));
                        if let State::SignInNeeded(_) = it.state {
                            let command = crate::sign_in_command(&it.saved.broker);
                            lines.push(format!("    To sign in: {command}"));
                        }
                    }
                }
                // What it has not taken up yet: one saved since its last look, or a file
                // that it cannot read, which it says in its own output alone.
                match saved::read(&folder) {
                    Ok(saved) => {
                        let listened = |it: &&saved::Saved| {
                            status.listeners.iter().any(|each| &each.saved == *it)
                        };
                        let new: Vec<_> = saved.iter().filter(|it| !listened(it)).collect();
                        if !new.is_empty() {
                            lines.push(
                                "Saved on this machine, which it opens at its next look:".into(),
                            );
                            lines.extend(new.iter().map(|it| format!("  {}", it.said())));
                        }
                    }
                    Err(why) => lines.push(format!("Its saved listeners cannot be read: {why}")),
                }
                return Ok(lines.join("\n"));
            }
            Ok(None) => lines.push(
                "It has not said yet what it serves, which it does within seconds of its start."
                    .into(),
            ),
            Err(why) => lines.push(format!("What it serves cannot be read: {why}")),
        }
    }
    let file = folder.join(crate::CONFIGURATION);
    lines.push(match Configuration::read_rate_cap(&file) {
        Ok(cap) => rate_cap(cap),
        Err(why) => format!("Its rate cap cannot be read: {why}"),
    });
    let tunnels = registered(&folder)?;
    if tunnels.is_empty() {
        lines.push("No tunnel is registered on this machine.".into());
    } else {
        lines.push(
            match running {
                true => "Registered on this machine:",
                false => "Registered on this machine, which it serves when it runs:",
            }
            .into(),
        );
        lines.extend(tunnels.iter().flat_map(Tunnel::lines));
    }
    match saved::read(&folder) {
        Ok(listeners) if listeners.is_empty() => {}
        Ok(listeners) => {
            lines.push(
                match running {
                    true => "Saved on this machine:",
                    false => "Saved on this machine, which it opens when it runs:",
                }
                .into(),
            );
            lines.extend(listeners.iter().map(|it| format!("  {}", it.said())));
        }
        Err(why) => lines.push(format!("Its saved listeners cannot be read: {why}")),
    }
    Ok(lines.join("\n"))
}

/// The tunnels registered on this machine, as its files have them, by their full names.
fn registered(folder: &Path) -> Result<Vec<Tunnel>, String> {
    let tunnels = crate::tunnels(folder);
    let kept = tunnels.list().map_err(|error| error.to_string())?;
    // One whose record cannot be read is no tunnel that a name can be.
    let mut registered: Vec<_> = kept
        .into_iter()
        .filter_map(|(id, registration)| {
            let registration = registration.ok()?;
            let list = tunnels.services(&id);
            let read = list
                .read()
                .and_then(|all| Ok((all, list.read_encryption()?)));
            Some(Tunnel {
                full_name: name::full(&auth::url(&registration.broker), registration.name.as_str()),
                services: read.map_err(|error| error.to_string()),
            })
        })
        .collect();
    registered.sort_by(|a, b| a.full_name.cmp(&b.full_name));
    Ok(registered)
}

impl Tunnel {
    /// Its name with what it requires of its sessions' encryption, and its services under
    /// it.
    fn lines(&self) -> Vec<String> {
        let (named, services) = match &self.services {
            Ok((services, encryption)) => (
                format!("  {}  encryption {encryption}", self.full_name),
                service::lines(services),
            ),
            Err(why) => (
                format!("  {}", self.full_name),
                vec![format!("  not readable: {why}")],
            ),
        };
        let services = services.into_iter().map(|line| format!("  {line}"));
        [named].into_iter().chain(services).collect()
    }
}

fn rate_cap(cap: Option<NonZeroU64>) -> String {
    match cap {
        Some(cap) => format!("It sends at most {cap} bytes a second in each session."),
        None => "It sends with no rate cap.".into(),
    }
}

impl From<Kept> for Tunnel {
    fn from(kept: Kept) -> Tunnel {
        Tunnel {
            full_name: name::full(&auth::url(&kept.broker), &kept.name),
            services: Ok((kept.services, kept.encryption)),
        }
    }
}

fn status_file(folder: &Path) -> PathBuf {
    folder.join(STATUS)
}

/// What the agent wrote, or nothing where it wrote nothing.
fn read(file: &Path) -> Result<Option<Status>, String> {
    let text = match fs::read(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        text => text.map_err(failed(file))?,
    };
    let status = serde_json::from_slice(&text);
    let why =
        |error: serde_json::Error| format!("{}: {}", super::shown(file), plain(&error.to_string()));
    status.map(Some).map_err(why)
}

/// Whether the agent that wrote what it serves knows what a tunnel requires of its sessions'
/// encryption: an agent older than 0.2.0 names each tunnel with no `encryption`, and one of a
/// later release names each with one. It is the agent's release that says, so a tunnel it has
/// not named yet is judged by the others. `None` where nothing it wrote that can be read
/// names a tunnel.
///
/// It reads the file's JSON as it is, since [`Kept`] takes a missing `encryption` as `any`.
pub fn knows_encryption(folder: &Path) -> Option<bool> {
    let text = fs::read(status_file(folder)).ok()?;
    let status: serde_json::Value = serde_json::from_slice(&text).ok()?;
    let tunnels = status.get("tunnels")?.as_array()?;
    let said = |it: &serde_json::Value| it.get("encryption").is_some();
    (!tunnels.is_empty()).then(|| tunnels.iter().all(said))
}

/// Removes what an agent before this one wrote, which is not what this one serves. The
/// one that runs holds the lock.
pub fn forget(folder: &Path) {
    let _ = fs::remove_file(status_file(folder));
}

/// Writes what the agent serves at each look that finds it another, while it runs, and
/// says what cannot be written. What could not be written is tried again at each look
/// until it is, so that what `agent status` reads is never older than the last look.
pub async fn tell(
    folder: &Path,
    mut serving: watch::Receiver<Option<Serving>>,
    mut listened: watch::Receiver<Vec<Listened>>,
    look: Duration,
    report: impl Fn(&str),
) {
    let file = status_file(folder);
    let mut unwritten: Option<Vec<u8>> = None;
    let mut said: Option<String> = None;
    let mut listening = true;
    loop {
        tokio::select! {
            changed = serving.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            changed = listened.changed(), if listening => listening = changed.is_ok(),
            () = tokio::time::sleep(look), if unwritten.is_some() => {}
        }
        // What the tunnels' part serves is said from its first look on.
        if let Some(now) = serving.borrow_and_update().clone() {
            unwritten = Some(text(now, listened.borrow_and_update().clone()));
        }
        let Some(text) = &unwritten else {
            continue;
        };
        let written = Draft::new(folder).and_then(|mut draft| {
            draft.write(text)?;
            draft.keep(&file)
        });
        match written {
            Ok(()) => {
                unwritten = None;
                said = None;
            }
            Err(error) => {
                let why = failed(&file)(error);
                // Once, and not at each look that tries again.
                if said.as_ref() != Some(&why) {
                    report(&format!("what it serves cannot be written: {why}"));
                    said = Some(why);
                }
            }
        }
    }
}

/// What the status file holds for what the agent serves.
fn text(now: Serving, listeners: Vec<Listened>) -> Vec<u8> {
    let status = Status {
        listeners,
        rate_cap: now.rate_cap,
        tunnels: now
            .tunnels
            .into_iter()
            .map(|served| Kept {
                id: served.tunnel,
                broker: served.broker,
                name: served.name.to_string(),
                services: served.services,
                encryption: served.encryption,
            })
            .collect(),
    };
    serde_json::to_vec_pretty(&status).expect("its keys are text")
}
