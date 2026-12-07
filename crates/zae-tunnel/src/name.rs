//! A tunnel's name, `[BROKER/]TUNNEL`, and the one rule that says which tunnel a name is
//! (ADR 0006, decisions 2 and 3; spec #151, decision 7). Every command that takes a
//! tunnel asks this module, and no other place knows the rule.
//!
//! A broker may have several addresses, as a custom domain and AWS's own (spec #151,
//! decision 11). Any address of a broker that lists the broker back is that broker: the
//! addresses that a sign-in keeps, each one whose own metadata document lists the
//! address the person signed in through (#160), and those that a tunnel registered here
//! keeps, say which are one. A broker is then named by the host the person signed in
//! through, or else the one the device registered through.

use std::path::Path;

use zae_tunnel_agent::Tunnels;
use zae_tunnel_types::TunnelId;

use crate::auth::{self, Brokers};

/// What the rule reads of a machine: who is signed in to which brokers, the default one,
/// and the tunnels registered here.
pub struct Machine {
    pub brokers: Brokers,
    pub here: Vec<Here>,
    /// Each broker signed in to, by its URL, with its addresses as its sign-in keeps them.
    signed_in: Vec<(String, Vec<String>)>,
}

/// A tunnel registered on this machine, by what the device's record says of it.
#[derive(Clone)]
pub struct Here {
    pub id: TunnelId,
    pub name: String,
    /// Its broker's URL.
    pub broker: String,
    /// Every URL of its broker, as the device last learned them.
    pub addresses: Vec<String>,
}

impl Machine {
    /// The machine as its files say it now.
    fn kept(folder: &Path, tunnels: &Tunnels) -> Result<Machine, String> {
        let brokers = Brokers::read(folder)?;
        let kept = tunnels.list().map_err(|error| error.to_string())?;
        // One whose record cannot be read is no tunnel that a name can be.
        let here = kept.into_iter().filter_map(|(id, registration)| {
            let registration = registration.ok()?;
            Some(Here {
                addresses: urls(tunnels.addresses(&id)),
                id,
                name: registration.name.to_string(),
                broker: auth::url(&registration.broker),
            })
        });
        // A sign-in whose addresses cannot be read is one of its own URL alone.
        let signed_in = brokers.signed_in.iter().map(|url| {
            let sign_in = auth::sign_in(url, folder).ok();
            let addresses = sign_in.and_then(|it| it.addresses().ok());
            (url.clone(), urls(addresses.unwrap_or_default()))
        });
        Ok(Machine {
            signed_in: signed_in.collect(),
            brokers,
            here: here.collect(),
        })
    }

    /// The machine. Where `broker`, the URL a person gave for one, is an address that no
    /// broker known here has, it is read again once each sign-in has read its broker's
    /// metadata document anew: an address that a broker added since the sign-in is then
    /// known, where its own document lists the broker back (#160). A name under an
    /// address that stays unknown fails as it did.
    pub async fn read(
        broker: Option<&str>,
        folder: &Path,
        tunnels: &Tunnels,
    ) -> Result<Machine, String> {
        let machine = Machine::kept(folder, tunnels)?;
        let unknown = broker.is_some_and(|it| !machine.knows(it));
        if !unknown || machine.brokers.signed_in.is_empty() {
            return Ok(machine);
        }
        for url in &machine.brokers.signed_in {
            // A renewal reads the document and keeps the addresses as a sign-in does. One
            // that fails leaves what is kept, and the command says why where it asks.
            if let Ok(sign_in) = auth::sign_in(url, folder) {
                let _ = sign_in.access_token().await;
            }
        }
        Machine::kept(folder, tunnels)
    }

    /// Whether a broker known here is known by this URL, or names it as one of its own.
    fn knows(&self, url: &str) -> bool {
        let signed_in = self.signed_in.iter().map(|(url, _)| url);
        let mut known = signed_in.chain(self.here.iter().map(|it| &it.broker));
        known.any(|it| self.same(it, url))
    }

    /// Whether two URLs are of one broker: the same, or both addresses of a broker that
    /// somebody signed in to here or that a tunnel registered here is of.
    ///
    /// A broker says what its addresses are, and any broker can say any address. So one
    /// that it says is not its own where the broker known here by that address lists its
    /// own and leaves it out: otherwise a deployment that a person once signed in to could
    /// take a name meant for another, and its tunnels be the default broker's or one
    /// registered here.
    pub fn same(&self, one: &str, other: &str) -> bool {
        let signed_in = self.signed_in.iter().map(|(url, all)| (url, all));
        let here = self.here.iter().map(|it| (&it.broker, &it.addresses));
        let known: Vec<_> = signed_in.chain(here).collect();
        // One known here that lists no addresses, as of a broker's first releases, is its
        // own URL alone, and no other broker takes that.
        let denied = |url: &String, it: &str| {
            let mut by = known.iter().filter(|(by, _)| *by == it);
            by.any(|(by, all)| match all.is_empty() {
                true => *by != url,
                false => !all.contains(url),
            })
        };
        let is_of = |(url, all): (&String, &Vec<String>), it: &str| {
            url == it || (all.iter().any(|address| address == it) && !denied(url, it))
        };
        one == other || (known.iter()).any(|broker| is_of(*broker, one) && is_of(*broker, other))
    }

    /// The URL that a broker named by any of its addresses is known by here: the one that
    /// the person signed in through, or else the one that a tunnel registered here was
    /// registered through. An address that more than one broker names is none of theirs,
    /// and fails with the URL each is known by.
    pub fn broker(&self, given: &str) -> Result<String, String> {
        let signed_in = self.signed_in.iter().map(|(url, _)| url);
        let here = self.here.iter().map(|it| &it.broker);
        let mut each: Vec<&String> = Vec::new();
        for known in [signed_in.collect::<Vec<_>>(), here.collect()] {
            if known.iter().any(|url| *url == given) {
                return Ok(given.to_owned());
            }
            for url in known.into_iter().filter(|url| self.same(url, given)) {
                if !each.iter().any(|it| self.same(it, url)) {
                    each.push(url);
                }
            }
            // The person signed in through it, whatever a tunnel registered here says.
            if each.len() == 1 {
                return Ok(each[0].clone());
            }
        }
        each.sort();
        match &each[..] {
            [] => Ok(given.to_owned()),
            [one] => Ok((*one).clone()),
            several => Err(format!(
                "{} is an address of more than one broker: name the tunnel by one of theirs{}",
                crate::plain(auth::shown(given)),
                several
                    .iter()
                    .map(|url| format!("\n  {}", crate::plain(auth::shown(url))))
                    .collect::<String>()
            )),
        }
    }

    /// Every tunnel of this name and broker registered here: more than one where a
    /// registration that was removed is still on this machine.
    pub fn registrations(&self, broker: &str, name: &str) -> Vec<&Here> {
        let here = self.here.iter();
        here.filter(|it| self.same(&it.broker, broker) && it.name == name)
            .collect()
    }

    /// The tunnel of this id and broker registered here, if there is one.
    pub fn registration(&self, broker: &str, id: &TunnelId) -> Option<&Here> {
        let mut here = self.here.iter();
        here.find(|it| self.same(&it.broker, broker) && it.id == *id)
    }

    /// The tunnel of this name and broker registered here, if there is one.
    pub fn registered(&self, broker: &str, name: &str) -> Option<&Here> {
        let mut here = self.here.iter();
        here.find(|it| self.same(&it.broker, broker) && it.name == name)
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
        let default = self.brokers.default.as_deref();
        default.is_some_and(|default| self.same(default, broker))
    }
}

/// Each URL as a person's would be written.
fn urls(addresses: Vec<String>) -> Vec<String> {
    addresses.iter().map(|it| auth::url(it)).collect()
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
        (Some(broker), _) => Ok(named(machine.broker(&broker)?, false)),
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
