//! `service add`, `service set` and `service remove`: the services of a tunnel, changed on
//! the device it is registered on, at once and with no sign-in (ADR 0006, decisions 4 and 6;
//! spec #151, decisions 5 and 18). Each names the tunnel `[BROKER/]TUNNEL`, as [`name`]
//! resolves it, and says that it changed this machine.
//!
//! Anywhere else, `service add`, `service set` and `service remove` ask the tunnel's broker
//! as the person signed in, and the device decides: it takes a target that someone at it
//! allowed with `service allow`, and refuses any other, and it changes or removes a service
//! that was added from elsewhere and no other (ADR 0002, decision 10; spec #151, decisions
//! 19 to 23). The command waits a short time for the device's answer, and says that it took
//! it, that it refused it and why, or that it takes it up when it is next online. Plain
//! access is refused before the broker is asked. `service disallow` removes the services
//! from elsewhere that lead to the target, which the agent stops serving at its next look
//! (decision 24).

use std::{collections::BTreeSet, env, fmt, path::Path, time::Duration};

use clap::{Subcommand, ValueEnum};
use zae_tunnel_agent::{Disallowed, OwnListError, Tunnels};
use zae_tunnel_client::{Error, Outcome, Refused};
use zae_tunnel_types::{LocalTarget, Service, ServiceName, Services, ServicesError, TunnelId};

use crate::{
    advice, auth, client,
    name::{self, Machine},
};

#[derive(Subcommand)]
pub enum Commands {
    /// Add a service to a tunnel: at once on the machine it is registered on, or through its
    /// broker from elsewhere
    ///
    /// From elsewhere, the tunnel's device decides: it adds a service only to a target that
    /// someone at it allowed with `zae-tunnel service allow`, and of a name that the tunnel
    /// has not. Plain access is turned on with `zae-tunnel service set`, at the device alone.
    Add {
        #[command(flatten)]
        service: Named,
        #[arg(help = TARGET)]
        target: LocalTarget,
        /// Refused, with the reason: plain access is set with `service set`, at the device
        #[arg(long, value_name = "on|off", hide = true)]
        plain_access: Option<Switch>,
    },
    /// Change a service of a tunnel: at once on the machine it is registered on, or through
    /// its broker from elsewhere
    ///
    /// On this machine it changes the service's target, its plain access, or both. From
    /// elsewhere, the tunnel's device decides: it changes only a service that was added from
    /// elsewhere, to a target that someone at it allowed with `zae-tunnel service allow`, and
    /// plain access is set at the device alone.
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
    /// Remove a service from a tunnel: at once on the machine it is registered on, or through
    /// its broker from elsewhere
    ///
    /// From elsewhere, the tunnel's device decides: it removes only a service that was added
    /// from elsewhere. What was set on the device is removed there alone.
    Remove {
        #[command(flatten)]
        service: Named,
    },
    /// Let the owner of a tunnel of this machine add a service to a target from elsewhere
    ///
    /// The owner, signed in on another machine, may then add a service of this target to
    /// the tunnel through its broker. Nothing else can be added from elsewhere: there is no
    /// target to add to until one is allowed here.
    Allow {
        /// The tunnel, as [BROKER/]TUNNEL
        tunnel: String,
        #[arg(help = TARGET)]
        target: LocalTarget,
    },
    /// Let the owner of a tunnel of this machine add no service to a target from elsewhere
    ///
    /// The services that were added from elsewhere and lead to it are removed, and the agent
    /// stops serving them at its next look. One that was set on this machine stays.
    Disallow {
        /// The tunnel, as [BROKER/]TUNNEL
        tunnel: String,
        #[arg(help = TARGET)]
        target: LocalTarget,
    },
}

const TARGET: &str = "Where it leads: a port of this machine, or a host and a port, as in 8080, \
                      localhost:3000, 192.168.1.10:22 or [::1]:8080";

/// How long a command from elsewhere waits for the device's answer: as long as a running
/// agent goes without asking its broker (`ask` of `zae_tunnel_agent::Settings`), and
/// [`TWO_CALLS`] more for the report that hands it the change and the one that answers.
fn patience_default() -> Duration {
    zae_tunnel_agent::Settings::default().ask + TWO_CALLS
}

/// What two of an agent's calls to its broker may take, a cold start of its Lambda or a
/// retry among them.
const TWO_CALLS: Duration = Duration::from_secs(10);

/// What a test sets in place of it, in seconds.
const PATIENCE_VARIABLE: &str = "ZAE_TUNNEL_PATIENCE";

/// Why the list of what may be added from elsewhere is changed nowhere else.
const ALLOWED_ON_ITS_DEVICE: &str = "the targets that its owner may add a service to from \
                                     elsewhere are allowed at its device alone";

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
        Commands::Add {
            service,
            target,
            plain_access,
        } => {
            let Named { tunnel, name } = service;
            let (machine, named, full) = resolved(&tunnel, folder, tunnels).await?;
            let Some(here) = &named.here else {
                if let Some(switch) = plain_access {
                    return Err(plain_elsewhere(
                        &full,
                        &name,
                        switch,
                        "At the device, once it has the service",
                    ));
                }
                let asked = Asking::Add(&target);
                return elsewhere(&machine, &named, &full, &name, asked).await;
            };
            if let Some(switch) = plain_access {
                let word = switch.word();
                return Err(format!(
                    "service add sets no plain access, and nothing is changed: add the service, \
                     then zae-tunnel service set {full} {name} --plain-access {word}"
                ));
            }
            let added = change(tunnels, &here.id, &full, |all| {
                all.add(with(&name, &target))
            });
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
            let (machine, named, full) = resolved(&tunnel, folder, tunnels).await?;
            let id = match (&named.here, &target, plain_access) {
                (Some(here), _, _) => here.id.clone(),
                (None, _, Some(switch)) => {
                    return Err(plain_elsewhere(&full, &name, switch, "At the device"));
                }
                (None, Some(target), None) => {
                    let asked = Asking::Set(target);
                    return elsewhere(&machine, &named, &full, &name, asked).await;
                }
                (None, None, None) => return Err(NOTHING.into()),
            };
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
            let (machine, named, full) = resolved(&tunnel, folder, tunnels).await?;
            let Some(here) = &named.here else {
                return elsewhere(&machine, &named, &full, &name, Asking::Remove).await;
            };
            let removed = change(tunnels, &here.id, &full, |all| all.remove(&name));
            let before = removed.map_err(|failed| failed.to_string())?;
            let next = match runs() {
                true => "The agent that runs on this machine stops serving it within seconds.",
                false => "No agent runs on this machine.",
            };
            Ok(format!(
                "Removed {name} from {full} on this machine, which led to {before}.\n{next}"
            ))
        }
        Commands::Allow { tunnel, target } => {
            let (full, id) = here(&tunnel, folder, tunnels, ALLOWED_ON_ITS_DEVICE).await?;
            let allowed = tunnels.services(&id).allow(&target);
            match allowed.map_err(|error| failed(&full, error).to_string())? {
                true => Ok(format!(
                    "Allowed {target} for {full} on this machine: its owner may add a service \
                     to it from elsewhere."
                )),
                false => Ok(format!("{target} is allowed for {full} already.")),
            }
        }
        Commands::Disallow { tunnel, target } => {
            let (full, id) = here(&tunnel, folder, tunnels, ALLOWED_ON_ITS_DEVICE).await?;
            let disallowed = tunnels.services(&id).disallow(&target);
            let Disallowed {
                was_allowed,
                removed,
            } = disallowed.map_err(|error| failed(&full, error).to_string())?;
            let mut said = match was_allowed {
                true => format!(
                    "Disallowed {target} for {full} on this machine: its owner may add no \
                     service to it from elsewhere."
                ),
                false if removed.is_empty() => {
                    return Err(format!(
                        "{target} is not allowed for {full}: nothing is changed"
                    ));
                }
                false => format!("{target} is not allowed for {full}."),
            };
            if !removed.is_empty() {
                let (were, them) = match removed.len() {
                    1 => ("was", "it"),
                    _ => ("were", "them"),
                };
                let next = match runs() {
                    true => format!(
                        "The agent that runs on this machine stops serving {them} within seconds."
                    ),
                    false => "No agent runs on this machine.".into(),
                };
                said.push_str(&format!(
                    "\nRemoved {}, which {were} added from elsewhere and led to it.\n{next}",
                    and(&removed)
                ));
            }
            Ok(said)
        }
    }
}

/// What is asked of a tunnel's broker from elsewhere.
#[derive(Clone, Copy)]
enum Asking<'a> {
    Add(&'a LocalTarget),
    Set(&'a LocalTarget),
    Remove,
}

/// Why plain access is not set from elsewhere, and what sets it at the device.
fn plain_elsewhere(full: &str, name: &ServiceName, switch: Switch, there: &str) -> String {
    let word = switch.word();
    format!(
        "{full} is not registered on this machine: plain access is set at the device it is \
         registered on alone, and nothing was asked of its broker\n\
         {there}: zae-tunnel service set {full} {name} --plain-access {word}"
    )
}

/// Asks the broker of a tunnel that is registered on another machine for a change of its
/// services, as the person signed in, and says what its device did.
async fn elsewhere(
    machine: &Machine,
    named: &name::Named,
    full: &str,
    name: &ServiceName,
    asking: Asking<'_>,
) -> Result<String, String> {
    let broker = auth::shown(&named.broker);
    let patience = env::var(PATIENCE_VARIABLE).ok();
    let patience = patience.and_then(|seconds| seconds.parse().ok());
    let patience = patience.map_or_else(patience_default, Duration::from_secs);
    let client = client(&named.broker)?;
    let (tunnel, service) = (&named.name, name.as_str());
    let (outcome, asked) = match asking {
        Asking::Add(target) => (
            client.add_service(tunnel, service, target, patience).await,
            format!("Asked {broker} to add {name} to {full}, to {target}"),
        ),
        Asking::Set(target) => (
            client.set_service(tunnel, service, target, patience).await,
            format!("Asked {broker} to change {name} of {full} to {target}"),
        ),
        Asking::Remove => (
            client.remove_service(tunnel, service, patience).await,
            format!("Asked {broker} to remove {name} from {full}"),
        ),
    };
    let outcome = outcome.map_err(|error| match error {
        Error::NoSuchService(_) => named.missing(machine),
        _ => advice(&error, &named.broker),
    })?;
    match outcome {
        Outcome::Taken => Ok(format!("{asked}, and its device took it.")),
        Outcome::Refused { refusal, reason } => {
            let reason = crate::plain(&reason);
            let mut said = format!("{asked}, and its device refused it: {reason}");
            let next = match (refusal, asking) {
                (Refused::NotAllowed, Asking::Add(target) | Asking::Set(target)) => Some(format!(
                    "To allow it, at the device: zae-tunnel service allow {full} {target}"
                )),
                (Refused::SetOnDevice, Asking::Set(target)) => Some(format!(
                    "At the device: zae-tunnel service set {full} {name} {target}"
                )),
                (Refused::SetOnDevice, Asking::Remove) => Some(format!(
                    "At the device: zae-tunnel service remove {full} {name}"
                )),
                (Refused::NoSuchService, Asking::Set(target)) => Some(format!(
                    "To add it: zae-tunnel service add {full} {name} {target}"
                )),
                _ => None,
            };
            if let Some(next) = next {
                said.push_str(&format!("\n{next}"));
            }
            Err(said)
        }
        Outcome::Waiting => Ok(format!(
            "{asked}. Its device has not answered: it takes it up when it is next online, and \
             zae-tunnel show {full} says what it answered."
        )),
    }
}

fn with(name: &ServiceName, target: &LocalTarget) -> Service {
    Service::new(name.clone(), target.clone())
}

/// What this machine holds, the tunnel that a person names `[BROKER/]TUNNEL` by the one rule
/// of [`name`], and its full name.
async fn resolved(
    given: &str,
    folder: &Path,
    tunnels: &Tunnels,
) -> Result<(Machine, name::Named, String), String> {
    let machine = Machine::read(name::split(given)?.0.as_deref(), folder, tunnels).await?;
    let named = name::resolve(given, &machine)?;
    let full = name::full(&named.broker, &named.name);
    // Which of them a change is for, its name does not say.
    let registrations = machine.registrations(&named.broker, &named.name);
    if registrations.len() > 1 {
        let ids: String = registrations
            .iter()
            .map(|it| format!("\n  {}", crate::plain(it.id.as_str())))
            .collect();
        return Err(format!(
            "more than one tunnel named {full} is registered on this machine, by these ids:{ids}"
        ));
    }
    Ok((machine, named, full))
}

/// The full name and the id of the tunnel registered here that a person names
/// `[BROKER/]TUNNEL`, by the one rule of [`name`]. Of a tunnel registered elsewhere, `why`
/// says why that is refused.
async fn here(
    given: &str,
    folder: &Path,
    tunnels: &Tunnels,
    why: &str,
) -> Result<(String, TunnelId), String> {
    let (_, named, full) = resolved(given, folder, tunnels).await?;
    match named.here {
        Some(here) => Ok((full, here.id)),
        None => Err(format!("{full} is not registered on this machine: {why}")),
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
        OwnListError::Refused(ServicesError::Taken(Service { name, target, .. })) => {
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

/// Names, as "a", "a and b", or "a, b and c".
fn and(names: &[ServiceName]) -> String {
    match names {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => {
            let rest: Vec<_> = rest.iter().map(ToString::to_string).collect();
            format!("{} and {last}", rest.join(", "))
        }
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    /// The agent asks at most every `ask`, then answers on its next report: a command that
    /// waits only a few seconds past `ask` says an online device has not answered.
    #[test]
    fn a_command_from_elsewhere_waits_out_the_agents_ask_and_two_calls() {
        let ask = zae_tunnel_agent::Settings::default().ask;
        assert!(
            super::patience_default() >= ask + Duration::from_secs(10),
            "{:?} against an ask of {ask:?}",
            super::patience_default()
        );
    }
}
