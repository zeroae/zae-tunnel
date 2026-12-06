//! The services of the tunnels that are registered on this machine, which a person at this
//! machine decides.

use std::{collections::BTreeSet, fmt};

use clap::{Subcommand, ValueEnum};
use zae_tunnel_agent::{FindError, OwnListError, Registration, Tunnels};
use zae_tunnel_types::{LocalTarget, Service, ServiceName, Services, ServicesError, TunnelId};

use crate::plain as printable;

#[derive(Subcommand)]
pub enum Commands {
    /// Add a service to a tunnel of this machine
    Add {
        #[command(flatten)]
        service: Named,
        #[arg(help = TARGET)]
        target: LocalTarget,
    },
    /// Give a service another target
    Change {
        #[command(flatten)]
        service: Named,
        #[arg(help = TARGET)]
        target: LocalTarget,
    },
    /// Remove a service from a tunnel
    Remove {
        #[command(flatten)]
        service: Named,
    },
    /// Turn plain access to a service on or off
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
    PlainAccess {
        #[command(flatten)]
        service: Named,
        switch: Switch,
    },
    /// List the tunnels of this machine and their services
    List {
        /// The tunnel's name, for that one alone
        tunnel: Option<String>,
    },
}

const TARGET: &str = "Where it leads: a port of this machine, or a host and a port, as in 8080, \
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
    /// The service's name: up to 63 lower case letters and digits, with single hyphens
    /// between them
    name: ServiceName,
}

/// Runs a command, and returns what it says or the error to print. `runs` says whether the
/// agent does.
pub fn run(
    command: Commands,
    tunnels: &Tunnels,
    runs: impl FnOnce() -> bool,
) -> Result<String, String> {
    let next = || match runs() {
        true => "The agent that runs on this machine takes it up within seconds.",
        false => "To serve it: zae-tunnel agent run",
    };
    match command {
        Commands::Add { service, target } => {
            let Named { tunnel, name } = service;
            let added = change(tunnels, &tunnel, |all| all.add(with(&name, &target)));
            added.map_err(|failed| match failed {
                Failed::Taken(why) => format!(
                    "{why}\nTo change it: zae-tunnel service change {tunnel} {name} {target}"
                ),
                failed => failed.to_string(),
            })?;
            let next = next();
            Ok(format!("Added {name} to {tunnel}, to {target}.\n{next}"))
        }
        Commands::Change { service, target } => {
            let Named { tunnel, name } = service;
            let changed = change(tunnels, &tunnel, |all| all.change(with(&name, &target)));
            let before = changed.map_err(|failed| match failed {
                Failed::Missing(why) => {
                    format!("{why}\nTo add it: zae-tunnel service add {tunnel} {name} {target}")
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
        Commands::Remove { service } => {
            let Named { tunnel, name } = service;
            let removed = change(tunnels, &tunnel, |all| all.remove(&name));
            let before = removed.map_err(|failed| failed.to_string())?;
            Ok(format!(
                "Removed {name} from {tunnel}, which led to {before}."
            ))
        }
        Commands::PlainAccess { service, switch } => {
            let Named { tunnel, name } = service;
            let on = matches!(switch, Switch::On);
            let set = set_plain(tunnels, &tunnel, &name, on);
            let target = set.map_err(|failed| failed.to_string())?;
            if !on {
                return Ok(format!("Plain access to {name} of {tunnel} is off."));
            }
            let several = match plain(tunnels, &tunnel)?.len() {
                1 => String::new(),
                count => format!(
                    "{count} services of {tunnel} have plain access: a plain session has to \
                     name one by the port of its target.\n"
                ),
            };
            let next = next();
            Ok(format!(
                "Plain access to {name} of {tunnel} is on. It skips the encryption and the \
                 grant: AWS can read and alter what a plain session carries, and whoever your \
                 AWS account lets start a session to this machine reaches {target}.\n{several}\
                 To turn it off: zae-tunnel service plain-access {tunnel} {name} off\n{next}"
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

fn with(name: &ServiceName, target: &LocalTarget) -> Service {
    Service {
        name: name.clone(),
        target: target.clone(),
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

/// Changes the services of the tunnel that a person calls this.
fn change<T>(
    tunnels: &Tunnels,
    tunnel: &str,
    change: impl FnOnce(&mut Services) -> Result<T, ServicesError>,
) -> Result<T, Failed> {
    let (id, _) = tunnels.find(tunnel)?;
    let changed = tunnels.services(&id).change(change);
    changed.map_err(|error| failed(tunnel, error))
}

/// Turns plain access to a service on or off, and gives the service's target.
fn set_plain(
    tunnels: &Tunnels,
    tunnel: &str,
    name: &ServiceName,
    on: bool,
) -> Result<LocalTarget, Failed> {
    let (id, _) = tunnels.find(tunnel)?;
    let set = tunnels.services(&id).set_plain(name, on);
    set.map_err(|error| failed(tunnel, error))
}

/// The services that have plain access, of the tunnel that a person calls this.
fn plain(tunnels: &Tunnels, tunnel: &str) -> Result<BTreeSet<ServiceName>, String> {
    let (id, _) = tunnels
        .find(tunnel)
        .map_err(|error| Failed::from(error).to_string())?;
    let plain = tunnels.services(&id).read_plain();
    plain.map_err(|error| error.to_string())
}

fn failed(tunnel: &str, error: OwnListError) -> Failed {
    match error {
        OwnListError::Refused(ServicesError::Taken(Service { name, target })) => Failed::Taken(
            format!("{tunnel} has a service {name} already, to {target}"),
        ),
        OwnListError::Refused(ServicesError::Missing(name)) => {
            Failed::Missing(format!("{tunnel} has no service {name}"))
        }
        OwnListError::Refused(error) => Failed::Other(error.to_string()),
        OwnListError::Unreadable(why) => Failed::Other(format!(
            "nothing is changed: {why}\nMend the file, or remove it to start with no services."
        )),
        OwnListError::Files(error) => Failed::Other(format!("nothing is changed: {error}")),
    }
}

/// Every tunnel of this machine with its services, by name.
fn list(tunnels: &Tunnels) -> Result<String, String> {
    let kept = tunnels.list().map_err(|error| error.to_string())?;
    if kept.is_empty() {
        return Ok("No tunnel is registered on this machine.".into());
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

/// One tunnel with its services.
fn listed(tunnels: &Tunnels, id: &TunnelId, heading: String) -> Vec<String> {
    let mut all = vec![heading];
    let list = tunnels.services(id);
    match list.read().and_then(|all| Ok((all, list.read_plain()?))) {
        Ok((services, plain)) => all.extend(with_plain(&services, &plain)),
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
                format!("{error}\nTo see those that are: zae-tunnel service list")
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

/// What is said of services, each on a line.
pub fn lines(services: &Services) -> Vec<String> {
    with_plain(services, &BTreeSet::new())
}

/// Likewise, where some have plain access.
fn with_plain(services: &Services, plain: &BTreeSet<ServiceName>) -> Vec<String> {
    let line = |it: Service| match plain.contains(&it.name) {
        true => format!("  {it}  plain access"),
        false => format!("  {it}"),
    };
    let lines: Vec<_> = services.iter().map(line).collect();
    match lines.is_empty() {
        true => vec!["  no services".into()],
        false => lines,
    }
}
