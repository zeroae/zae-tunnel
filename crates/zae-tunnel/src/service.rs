//! `service add`, `service set` and `service remove`: the services of a tunnel, changed on
//! the device it is registered on, at once and with no sign-in (ADR 0006, decisions 4 and 6;
//! spec #151, decisions 5 and 18). Each names the tunnel `[BROKER/]TUNNEL`, as [`name`]
//! resolves it, and says that it changed this machine. Anywhere else, each says that the
//! tunnel is not registered here.

use std::{collections::BTreeSet, fmt, path::Path};

use clap::{Subcommand, ValueEnum};
use zae_tunnel_agent::{OwnListError, Tunnels};
use zae_tunnel_types::{LocalTarget, Service, ServiceName, Services, ServicesError, TunnelId};

use crate::name::{self, Machine};

#[derive(Subcommand)]
pub enum Commands {
    /// Add a service to a tunnel of this machine
    Add {
        #[command(flatten)]
        service: Named,
        #[arg(help = TARGET)]
        target: LocalTarget,
    },
    /// Change a service of a tunnel of this machine: its target, its plain access, or both
    ///
    /// Plain access skips the encryption and the grant. A plain session is what AWS's own
    /// client opens, as with `aws ssm start-session`. While plain access to a service is
    /// on, AWS can read and alter what such a session carries to it, and whoever your AWS
    /// account lets start a session to this machine reaches its target. It is off until you
    /// turn it on here, and off again for a service that is removed. Nothing else turns it
    /// on.
    ///
    /// A session that the deployment's own session document starts leads to the one
    /// service with plain access. Where several have it, a session names one by its
    /// target: `portNumber`, and `host` where that is not this machine, as in AWS's documents
    /// AWS-StartPortForwardingSession and AWS-StartPortForwardingSessionToRemoteHost.
    Set {
        #[command(flatten)]
        service: Named,
        #[arg(help = TARGET)]
        target: Option<LocalTarget>,
        /// Turn plain access to it on or off, which skips the encryption and the grant
        #[arg(long, value_name = "on|off")]
        plain_access: Option<Switch>,
    },
    /// Remove a service from a tunnel of this machine
    Remove {
        #[command(flatten)]
        service: Named,
    },
}

const TARGET: &str = "Where it leads: a port of this machine, or a host and a port, as in 8080, \
                      localhost:3000, 192.168.1.10:22 or [::1]:8080";

/// Why `set` with nothing to change is refused.
const NOTHING: &str = "nothing to change: give the service another TARGET, \
                       --plain-access on|off, or both";

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Switch {
    On,
    Off,
}

impl Switch {
    fn word(self) -> &'static str {
        match self {
            Switch::On => "on",
            Switch::Off => "off",
        }
    }
}

#[derive(clap::Args)]
pub struct Named {
    /// The tunnel, as [BROKER/]TUNNEL
    tunnel: String,
    /// The service's name: up to 63 lower case letters and digits, with single hyphens
    /// between them
    name: ServiceName,
}

/// Runs a command, and returns what it says or the error to print. `runs` says whether the
/// agent does.
pub async fn run(
    command: Commands,
    folder: &Path,
    tunnels: &Tunnels,
    runs: impl Fn() -> bool,
) -> Result<String, String> {
    let next = || match runs() {
        true => "The agent that runs on this machine takes it up within seconds.",
        false => "To serve it: zae-tunnel agent run",
    };
    match command {
        Commands::Add { service, target } => {
            let Named { tunnel, name } = service;
            let (full, id) = here(&tunnel, folder, tunnels).await?;
            let added = change(tunnels, &id, &full, |all| all.add(with(&name, &target)));
            added.map_err(|failed| match failed {
                Failed::Taken(why) => {
                    format!("{why}\nTo change it: zae-tunnel service set {full} {name} {target}")
                }
                failed => failed.to_string(),
            })?;
            Ok(format!(
                "Added {name} to {full} on this machine, to {target}.\n{}",
                next()
            ))
        }
        // Refused before anything is read.
        Commands::Set {
            target: None,
            plain_access: None,
            ..
        } => Err(NOTHING.into()),
        Commands::Set {
            service,
            target,
            plain_access,
        } => {
            let Named { tunnel, name } = service;
            let (full, id) = here(&tunnel, folder, tunnels).await?;
            let missing = |failed| match failed {
                Failed::Missing(why) => {
                    let target = target.as_ref().map_or("TARGET".into(), ToString::to_string);
                    format!("{why}\nTo add it: zae-tunnel service add {full} {name} {target}")
                }
                failed => failed.to_string(),
            };
            let changed = match &target {
                Some(target) => {
                    let set = change(tunnels, &id, &full, |all| all.change(with(&name, target)));
                    Some((set.map_err(missing)?, target))
                }
                None => None,
            };
            // After the target, so that what it says of plain access is of the one it has now.
            let switched = match plain_access {
                Some(switch) => {
                    let set = tunnels.services(&id).set_plain(&name, switch == Switch::On);
                    let target = set.map_err(|error| missing(failed(&full, error)))?;
                    Some((switch, target))
                }
                None => None,
            };
            let mut said = match (changed, &switched) {
                (Some((before, target)), None) => {
                    let plain = match plain(tunnels, &id)?.contains(&name) {
                        true => " Plain access to it is on.",
                        false => "",
                    };
                    format!(
                        "Changed {name} of {full} on this machine from {before} to {target}.{plain}"
                    )
                }
                (Some((before, target)), Some((switch, _))) => format!(
                    "Changed {name} of {full} on this machine from {before} to {target}, and \
                     turned {} plain access to it.",
                    switch.word()
                ),
                (None, Some((switch, _))) => format!(
                    "Turned {} plain access to {name} of {full} on this machine.",
                    switch.word()
                ),
                (None, None) => return Err(NOTHING.into()),
            };
            if let Some((Switch::On, target)) = &switched {
                let several = match plain(tunnels, &id)?.len() {
                    1 => String::new(),
                    count => format!(
                        "{count} services of {full} have plain access: a plain session has to \
                         name one by the port of its target.\n"
                    ),
                };
                said.push_str(&format!(
                    " It skips the encryption and the grant: AWS can read and alter what a plain \
                     session carries, and whoever your AWS account lets start a session to this \
                     machine reaches {target}.\n{several}\
                     To turn it off: zae-tunnel service set {full} {name} --plain-access off"
                ));
            }
            Ok(format!("{said}\n{}", next()))
        }
        Commands::Remove { service } => {
            let Named { tunnel, name } = service;
            let (full, id) = here(&tunnel, folder, tunnels).await?;
            let removed = change(tunnels, &id, &full, |all| all.remove(&name));
            let before = removed.map_err(|failed| failed.to_string())?;
            let next = match runs() {
                true => "The agent that runs on this machine stops serving it within seconds.",
                false => "No agent runs on this machine.",
            };
            Ok(format!(
                "Removed {name} from {full} on this machine, which led to {before}.\n{next}"
            ))
        }
    }
}

fn with(name: &ServiceName, target: &LocalTarget) -> Service {
    Service {
        name: name.clone(),
        target: target.clone(),
    }
}

/// The full name and the id of the tunnel registered here that a person names
/// `[BROKER/]TUNNEL`, by the one rule of [`name`].
async fn here(given: &str, folder: &Path, tunnels: &Tunnels) -> Result<(String, TunnelId), String> {
    let machine = Machine::read(name::split(given)?.0.as_deref(), folder, tunnels).await?;
    let named = name::resolve(given, &machine)?;
    let full = name::full(&named.broker, &named.name);
    match named.here {
        Some(here) => Ok((full, here.id)),
        None => Err(format!(
            "{full} is not registered on this machine: its services are added, set and \
             removed on the device it is registered on"
        )),
    }
}

/// Why a service is not added, changed or removed, in words for a person.
enum Failed {
    /// Its name is another's.
    Taken(String),
    /// There is none.
    Missing(String),
    Other(String),
}

/// Changes the services of a tunnel registered here, whose full name is `full`.
fn change<T>(
    tunnels: &Tunnels,
    id: &TunnelId,
    full: &str,
    change: impl FnOnce(&mut Services) -> Result<T, ServicesError>,
) -> Result<T, Failed> {
    let changed = tunnels.services(id).change(change);
    changed.map_err(|error| failed(full, error))
}

/// The services that have plain access, of a tunnel registered here.
fn plain(tunnels: &Tunnels, id: &TunnelId) -> Result<BTreeSet<ServiceName>, String> {
    let plain = tunnels.services(id).read_plain();
    plain.map_err(|error| error.to_string())
}

fn failed(full: &str, error: OwnListError) -> Failed {
    match error {
        OwnListError::Refused(ServicesError::Taken(Service { name, target })) => {
            Failed::Taken(format!("{full} has a service {name} already, to {target}"))
        }
        OwnListError::Refused(ServicesError::Missing(name)) => {
            Failed::Missing(format!("{full} has no service {name}"))
        }
        OwnListError::Refused(error) => Failed::Other(error.to_string()),
        OwnListError::Unreadable(why) => Failed::Other(format!(
            "nothing is changed: {why}\nMend the file, or remove it to start with no services."
        )),
        OwnListError::Files(error) => Failed::Other(format!("nothing is changed: {error}")),
    }
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Failed::Taken(why) | Failed::Missing(why) | Failed::Other(why)) = self;
        f.write_str(why)
    }
}

/// What is said of services, each on a line.
pub fn lines(services: &Services) -> Vec<String> {
    let lines: Vec<_> = services.iter().map(|it| format!("  {it}")).collect();
    match lines.is_empty() {
        true => vec!["  no services".into()],
        false => lines,
    }
}
