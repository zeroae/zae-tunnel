//! The mappings of the tunnels that are registered on this box, which a person at the box
//! decides.

use std::{collections::BTreeSet, fmt};

use clap::{Subcommand, ValueEnum};
use zae_tunnel_agent::{FindError, OwnListError, Registration, Tunnels};
use zae_tunnel_types::{LocalTarget, Mapping, MappingName, Mappings, MappingsError, TunnelId};

use crate::plain as printable;

#[derive(Subcommand)]
pub enum Commands {
    /// Add a mapping to a tunnel of this box
    Add {
        #[command(flatten)]
        mapping: Named,
        #[arg(help = TARGET)]
        target: LocalTarget,
    },
    /// Give a mapping another target
    Change {
        #[command(flatten)]
        mapping: Named,
        #[arg(help = TARGET)]
        target: LocalTarget,
    },
    /// Remove a mapping from a tunnel
    Remove {
        #[command(flatten)]
        mapping: Named,
    },
    /// Turn plain access to a mapping on or off
    ///
    /// Plain access skips the encryption and the grant. A plain session is what AWS's own
    /// client opens, as with `aws ssm start-session`. While plain access to a mapping is
    /// on, AWS can read and alter what such a session carries to it, and whoever your AWS
    /// account lets start a session to this box reaches its target. It is off until you
    /// turn it on here, and off again for a mapping that is removed. Nothing else turns it
    /// on.
    ///
    /// A session that the deployment's own session document starts leads to the one
    /// mapping with plain access. Where several have it, a session names one by its
    /// target: `portNumber`, and `host` where that is not this box, as in AWS's documents
    /// AWS-StartPortForwardingSession and AWS-StartPortForwardingSessionToRemoteHost.
    PlainAccess {
        #[command(flatten)]
        mapping: Named,
        switch: Switch,
    },
    /// List the tunnels of this box and their mappings
    List {
        /// The tunnel's name, for that one alone
        tunnel: Option<String>,
    },
}

const TARGET: &str = "Where it leads: a port of this box, or a host and a port, as in 8080, \
                      localhost:3000, 192.168.1.10:22 or [::1]:8080";

#[derive(Clone, Copy, ValueEnum)]
pub enum Switch {
    On,
    Off,
}

#[derive(clap::Args)]
pub struct Named {
    /// The tunnel's name
    tunnel: String,
    /// The mapping's name: up to 63 lower case letters and digits, with single hyphens
    /// between them
    name: MappingName,
}

/// Runs a command, and returns what it says or the error to print. `runs` says whether the
/// agent does.
pub fn run(
    command: Commands,
    tunnels: &Tunnels,
    runs: impl FnOnce() -> bool,
) -> Result<String, String> {
    let next = || match runs() {
        true => "The agent that runs on this box takes it up within seconds.",
        false => "To serve it: zae-tunnel run",
    };
    match command {
        Commands::Add { mapping, target } => {
            let Named { tunnel, name } = mapping;
            let added = change(tunnels, &tunnel, |all| all.add(with(&name, &target)));
            added.map_err(|failed| match failed {
                Failed::Taken(why) => format!(
                    "{why}\nTo change it: zae-tunnel mapping change {tunnel} {name} {target}"
                ),
                failed => failed.to_string(),
            })?;
            let next = next();
            Ok(format!("Added {name} to {tunnel}, to {target}.\n{next}"))
        }
        Commands::Change { mapping, target } => {
            let Named { tunnel, name } = mapping;
            let changed = change(tunnels, &tunnel, |all| all.change(with(&name, &target)));
            let before = changed.map_err(|failed| match failed {
                Failed::Missing(why) => {
                    format!("{why}\nTo add it: zae-tunnel mapping add {tunnel} {name} {target}")
                }
                failed => failed.to_string(),
            })?;
            let plain = match plain(tunnels, &tunnel)?.contains(&name) {
                true => " Plain access to it is on.",
                false => "",
            };
            let next = next();
            Ok(format!(
                "Changed {name} of {tunnel} from {before} to {target}.{plain}\n{next}"
            ))
        }
        Commands::Remove { mapping } => {
            let Named { tunnel, name } = mapping;
            let removed = change(tunnels, &tunnel, |all| all.remove(&name));
            let before = removed.map_err(|failed| failed.to_string())?;
            Ok(format!(
                "Removed {name} from {tunnel}, which led to {before}."
            ))
        }
        Commands::PlainAccess { mapping, switch } => {
            let Named { tunnel, name } = mapping;
            let on = matches!(switch, Switch::On);
            let set = set_plain(tunnels, &tunnel, &name, on);
            let target = set.map_err(|failed| failed.to_string())?;
            if !on {
                return Ok(format!("Plain access to {name} of {tunnel} is off."));
            }
            let several = match plain(tunnels, &tunnel)?.len() {
                1 => String::new(),
                count => format!(
                    "{count} mappings of {tunnel} have plain access: a plain session has to \
                     name one by the port of its target.\n"
                ),
            };
            let next = next();
            Ok(format!(
                "Plain access to {name} of {tunnel} is on. It skips the encryption and the \
                 grant: AWS can read and alter what a plain session carries, and whoever your \
                 AWS account lets start a session to this box reaches {target}.\n{several}\
                 To turn it off: zae-tunnel mapping plain-access {tunnel} {name} off\n{next}"
            ))
        }
        Commands::List { tunnel: None } => list(tunnels),
        Commands::List {
            tunnel: Some(tunnel),
        } => {
            let found = tunnels.find(&tunnel);
            let (id, registration) = found.map_err(|error| Failed::from(error).to_string())?;
            let heading = match tunnel == registration.name.as_str() {
                true => tunnel,
                false => format!("{} ({id})", registration.name),
            };
            Ok(listed(tunnels, &id, heading).join("\n"))
        }
    }
}

fn with(name: &MappingName, target: &LocalTarget) -> Mapping {
    Mapping {
        name: name.clone(),
        target: target.clone(),
    }
}

/// Why a mapping is not added, changed or removed, in words for a person.
enum Failed {
    /// Its name is another's.
    Taken(String),
    /// There is none.
    Missing(String),
    Other(String),
}

/// Changes the mappings of the tunnel that a person calls this.
fn change<T>(
    tunnels: &Tunnels,
    tunnel: &str,
    change: impl FnOnce(&mut Mappings) -> Result<T, MappingsError>,
) -> Result<T, Failed> {
    let (id, _) = tunnels.find(tunnel)?;
    let changed = tunnels.mappings(&id).change(change);
    changed.map_err(|error| failed(tunnel, error))
}

/// Turns plain access to a mapping on or off, and gives the mapping's target.
fn set_plain(
    tunnels: &Tunnels,
    tunnel: &str,
    name: &MappingName,
    on: bool,
) -> Result<LocalTarget, Failed> {
    let (id, _) = tunnels.find(tunnel)?;
    let set = tunnels.mappings(&id).set_plain(name, on);
    set.map_err(|error| failed(tunnel, error))
}

/// The mappings that have plain access, of the tunnel that a person calls this.
fn plain(tunnels: &Tunnels, tunnel: &str) -> Result<BTreeSet<MappingName>, String> {
    let (id, _) = tunnels
        .find(tunnel)
        .map_err(|error| Failed::from(error).to_string())?;
    let plain = tunnels.mappings(&id).read_plain();
    plain.map_err(|error| error.to_string())
}

fn failed(tunnel: &str, error: OwnListError) -> Failed {
    match error {
        OwnListError::Refused(MappingsError::Taken(Mapping { name, target })) => Failed::Taken(
            format!("{tunnel} has a mapping {name} already, to {target}"),
        ),
        OwnListError::Refused(MappingsError::Missing(name)) => {
            Failed::Missing(format!("{tunnel} has no mapping {name}"))
        }
        OwnListError::Refused(error) => Failed::Other(error.to_string()),
        OwnListError::Unreadable(why) => Failed::Other(format!(
            "nothing is changed: {why}\nMend the file, or remove it to start with no mappings."
        )),
        OwnListError::Files(error) => Failed::Other(format!("nothing is changed: {error}")),
    }
}

/// Every tunnel of this box with its mappings, by name.
fn list(tunnels: &Tunnels) -> Result<String, String> {
    let kept = tunnels.list().map_err(|error| error.to_string())?;
    if kept.is_empty() {
        return Ok("No tunnel is registered on this box.".into());
    }
    let name = |registration: &Result<Registration, String>| {
        let name = registration.as_ref().map(|it| it.name.to_string());
        name.unwrap_or_default()
    };
    let names: Vec<_> = kept.iter().map(|(_, it)| name(it)).collect();
    let mut all: Vec<_> = kept
        .iter()
        .zip(&names)
        .map(|((id, registration), name)| {
            let lines = match registration {
                Ok(_) => {
                    let heading = match names.iter().filter(|it| *it == name).count() {
                        1 => name.clone(),
                        _ => format!("{name} ({id})"),
                    };
                    listed(tunnels, id, heading)
                }
                Err(why) => vec![printable(id.as_str()), format!("  not readable: {why}")],
            };
            (name, lines)
        })
        .collect();
    all.sort_by_key(|(name, _)| *name);
    let lines: Vec<_> = all.into_iter().flat_map(|(_, lines)| lines).collect();
    Ok(lines.join("\n"))
}

/// One tunnel with its mappings.
fn listed(tunnels: &Tunnels, id: &TunnelId, heading: String) -> Vec<String> {
    let mut all = vec![heading];
    let list = tunnels.mappings(id);
    match list.read().and_then(|all| Ok((all, list.read_plain()?))) {
        Ok((mappings, plain)) => all.extend(with_plain(&mappings, &plain)),
        Err(error) => all.push(format!("  not readable: {error}")),
    }
    all
}

impl From<FindError> for Failed {
    fn from(error: FindError) -> Failed {
        Failed::Other(match error {
            FindError::Several(_, ref ids) => {
                let ids = ids.iter().map(|(id, broker)| {
                    format!(
                        "\n  {}  registered with {}",
                        printable(id.as_str()),
                        printable(broker)
                    )
                });
                let ids: String = ids.collect();
                format!("{error}\nSay which by its id in place of its name:{ids}")
            }
            FindError::None(_) => {
                format!("{error}\nTo see those that are: zae-tunnel mapping list")
            }
            FindError::Files(_) => error.to_string(),
        })
    }
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Failed::Taken(why) | Failed::Missing(why) | Failed::Other(why)) = self;
        f.write_str(why)
    }
}

/// What is said of mappings, each on a line.
pub fn lines(mappings: &Mappings) -> Vec<String> {
    with_plain(mappings, &BTreeSet::new())
}

/// Likewise, where some have plain access.
fn with_plain(mappings: &Mappings, plain: &BTreeSet<MappingName>) -> Vec<String> {
    let line = |it: Mapping| match plain.contains(&it.name) {
        true => format!("  {it}  plain access"),
        false => format!("  {it}"),
    };
    let lines: Vec<_> = mappings.iter().map(line).collect();
    match lines.is_empty() {
        true => vec!["  no mappings".into()],
        false => lines,
    }
}
