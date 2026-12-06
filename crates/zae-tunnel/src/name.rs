//! A tunnel's name, `[BROKER/]TUNNEL`, and the one rule that says which tunnel a name is
//! (ADR 0006, decisions 2 and 3; spec #151, decision 7). Every command that takes a
//! tunnel asks this module, and no other place knows the rule.

use std::path::Path;

use zae_tunnel_agent::Tunnels;
use zae_tunnel_types::TunnelId;

use crate::auth::{self, Brokers};

/// What the rule reads of a machine: who is signed in to which brokers, the default one,
/// and the tunnels registered here.
pub struct Machine {
    pub brokers: Brokers,
    pub here: Vec<Here>,
}

/// A tunnel registered on this machine, by what the device's record says of it.
#[derive(Clone)]
pub struct Here {
    pub id: TunnelId,
    pub name: String,
    /// Its broker's URL.
    pub broker: String,
}

impl Machine {
    pub fn read(folder: &Path, tunnels: &Tunnels) -> Result<Machine, String> {
        let brokers = Brokers::read(folder)?;
        let kept = tunnels.list().map_err(|error| error.to_string())?;
        // One whose record cannot be read is no tunnel that a name can be.
        let here = kept.into_iter().filter_map(|(id, registration)| {
            let registration = registration.ok()?;
            Some(Here {
                id,
                name: registration.name.to_string(),
                broker: auth::url(&registration.broker),
            })
        });
        Ok(Machine {
            brokers,
            here: here.collect(),
        })
    }

    /// The tunnel of this name and broker registered here, if there is one.
    pub fn registered(&self, broker: &str, name: &str) -> Option<&Here> {
        let mut here = self.here.iter();
        here.find(|it| it.broker == broker && it.name == name)
    }

    /// The full names of the tunnels of this name registered here, to add to an error, or
    /// nothing where there is none.
    fn of_that_name(&self, name: &str) -> String {
        let mut said = String::new();
        for here in self.here.iter().filter(|it| it.name == name) {
            if said.is_empty() {
                said.push_str("\nRegistered on this machine, by its full name:");
            }
            said.push_str(&format!("\n  {}", full(&here.broker, &here.name)));
        }
        said
    }

    pub fn is_signed_in(&self, broker: &str) -> bool {
        self.brokers.signed_in.iter().any(|it| it == broker)
    }

    pub fn is_default(&self, broker: &str) -> bool {
        self.brokers.default.as_deref() == Some(broker)
    }
}

/// A tunnel's full name, as a person reads it: a host of its broker, or its URL where that
/// is not `https://`, and its name.
pub fn full(broker: &str, name: &str) -> String {
    crate::plain(&format!("{}/{name}", auth::shown(broker)))
}

/// The tunnel that a name is.
pub struct Named {
    /// Its broker's URL.
    pub broker: String,
    pub name: String,
    /// Whether it was named with no broker.
    pub bare: bool,
    /// Its record, where it is registered here.
    pub here: Option<Here>,
}

impl Named {
    /// Why a command fails when the broker has no tunnel of this name, with the full name
    /// of any tunnel of that name registered here.
    pub fn missing(&self, machine: &Machine) -> String {
        let broker = crate::plain(auth::shown(&self.broker));
        let broker = match self.bare {
            true => format!("the default broker, {broker},"),
            false => broker,
        };
        let name = crate::plain(&self.name);
        let said = format!("{broker} has no tunnel of yours named {name}");
        said + &machine.of_that_name(&self.name)
    }
}

/// The tunnel that a person names `[BROKER/]TUNNEL` on this machine, by the one rule.
pub fn resolve(given: &str, machine: &Machine) -> Result<Named, String> {
    let (broker, name) = split(given)?;
    let named = |broker: String, bare| Named {
        here: machine.registered(&broker, &name).cloned(),
        broker,
        name: name.clone(),
        bare,
    };
    match (broker, &machine.brokers.default) {
        (Some(broker), _) => Ok(named(broker, false)),
        (None, Some(default)) => Ok(named(default.clone(), true)),
        // With nobody signed in, the next row.
        (None, None) if !machine.brokers.signed_in.is_empty() => Err(format!(
            "{} names no broker, and {}{}",
            crate::plain(&name),
            machine.brokers.no_default(),
            machine.of_that_name(&name),
        )),
        // Nobody is signed in: the one of that name registered here.
        (None, None) => {
            let mut here = machine.here.iter().filter(|it| it.name == name);
            match (here.next(), here.next()) {
                (Some(one), None) => Ok(named(one.broker.clone(), true)),
                (None, _) => Err(format!(
                    "no tunnel named {} is registered on this machine, and you are signed in \
                     to no broker\nTo sign in: zae-tunnel auth login BROKER",
                    crate::plain(&name)
                )),
                (Some(_), Some(_)) => {
                    let each = machine.here.iter().filter(|it| it.name == name);
                    let each = each.map(|it| format!("\n  {}", full(&it.broker, &it.name)));
                    Err(format!(
                        "more than one tunnel named {} is registered on this machine: name it \
                         in full, as one of:{}",
                        crate::plain(&name),
                        each.collect::<String>()
                    ))
                }
            }
        }
    }
}

/// The broker's URL, where one is given, and the tunnel's name.
pub fn split(given: &str) -> Result<(Option<String>, String), String> {
    let (scheme, rest) = match given.split_once("://") {
        Some((scheme, rest)) => (Some(scheme), rest),
        None => (None, given),
    };
    let (broker, name) = match rest.split_once('/') {
        Some((host, name)) => {
            let broker = match scheme {
                Some(scheme) => format!("{scheme}://{host}"),
                None => host.to_owned(),
            };
            (Some(auth::url(&broker)), name)
        }
        None if scheme.is_none() => (None, rest),
        None => (Some(auth::url(given)), ""),
    };
    if name.is_empty() || broker.as_deref() == Some("https://") {
        return Err(format!(
            "{} names no tunnel: name one as TUNNEL, or BROKER/TUNNEL",
            crate::plain(given)
        ));
    }
    Ok((broker, name.to_owned()))
}
