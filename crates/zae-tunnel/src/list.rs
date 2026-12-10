//! `list` and `show`: a person's tunnels at every broker they are signed in to, joined
//! with those registered on this machine, and the saved listeners of this machine (spec
//! #151, decisions 4, 14 and 15).

use std::{collections::BTreeSet, path::Path};

use serde_json::{Value, json};
use zae_tunnel_agent::Tunnels;
use zae_tunnel_types::{Answer, Asked, ServiceName, Services, TunnelId};

use crate::{
    advice, auth, client, minutes,
    name::{self, Here, Machine},
    plain, print,
    saved::{self, Saved},
};

/// A tunnel as `list` and `show` say it.
struct Entry {
    /// Which registration it is.
    id: TunnelId,
    /// Its broker's URL.
    broker: String,
    name: String,
    /// What a person names it by.
    named: String,
    default: bool,
    state: State,
    /// Where it is registered here, its record.
    here: Option<Here>,
    /// Its services, or why they cannot be read.
    services: Result<Services, String>,
    /// The saved listeners of this machine that lead to it.
    listeners: Vec<Saved>,
}

/// What is known of a tunnel.
enum State {
    /// No device has registered it, and its code holds for so many seconds.
    Waiting(u64),
    /// Its broker says that a device has registered it, and whether AWS has the device
    /// online, where it said.
    Registered(Option<bool>),
    /// Its broker was not asked, or did not answer: it is known from the device's record
    /// alone.
    Unknown,
}

/// Lists the tunnels of every broker that somebody is signed in to here, or of the one
/// named, and those registered here.
pub async fn list(
    only: Option<String>,
    json: bool,
    folder: &Path,
    tunnels: &Tunnels,
) -> Result<String, String> {
    let only = only.map(|broker| auth::url(&broker));
    let machine = Machine::read(only.as_deref(), folder, tunnels).await?;
    // `agent status` says why they cannot be read.
    let saved = saved::read(folder).unwrap_or_default();
    // By any address of the broker, as it is known here.
    let only = only.map(|broker| machine.broker(&broker)).transpose()?;
    // Only where every tunnel is listed is it said that none is named without its broker.
    let no_default = only.is_none()
        && machine.brokers.default.is_none()
        && !machine.brokers.signed_in.is_empty();
    let holds = |url: &String| machine.here.iter().any(|it| machine.same(&it.broker, url));
    let asked: Vec<String> = match &only {
        // One that nobody is signed in to is asked all the same where this machine holds
        // none of its tunnels, so that the person is told to sign in.
        Some(url) if machine.is_signed_in(url) || !holds(url) => vec![url.clone()],
        Some(_) => Vec::new(),
        // A broker signed in to through several of its addresses is asked once, through the
        // default one where it is the default.
        None => {
            let mut signed_in: Vec<&String> = machine.brokers.signed_in.iter().collect();
            signed_in.sort_by_key(|url| Some(*url) != machine.brokers.default.as_ref());
            let mut asked: Vec<String> = Vec::new();
            for url in signed_in {
                if !asked.iter().any(|it| machine.same(it, url)) {
                    asked.push(url.clone());
                }
            }
            asked
        }
    };
    let mut entries = Vec::new();
    let mut failures = Vec::new();
    for url in &asked {
        let listed = match client(url)?.tunnels().await {
            Ok(listed) => listed,
            Err(error) => {
                failures.push(advice(&error, url));
                continue;
            }
        };
        let default = machine.is_default(url);
        entries.extend(listed.into_iter().map(|tunnel| {
            let name = tunnel.name.to_string();
            let here = machine.registration(url, &tunnel.id).cloned();
            Entry {
                named: match &here {
                    Some(here) => machine.named(url, here),
                    None => name::full(url, &name),
                },
                here,
                listeners: listeners(&saved, &machine, url, &name),
                id: tunnel.id,
                broker: url.clone(),
                name,
                default,
                state: State::of(tunnel.code_expires_in, tunnel.online),
                services: Ok(tunnel.services),
            }
        }));
    }
    // Those that no broker listed, from the device's own record.
    let mut known: Vec<_> = machine
        .here
        .iter()
        .filter(|here| {
            only.as_ref()
                .is_none_or(|url| machine.same(&here.broker, url))
        })
        // Once, under the host that the person signed in through.
        .filter(|here| {
            let mut listed = entries.iter().filter_map(|it| it.here.as_ref());
            !listed.any(|it| it.id == here.id)
        })
        .map(|here| Entry {
            listeners: listeners(&saved, &machine, &here.broker, &here.name),
            id: here.id.clone(),
            named: machine.named(&here.broker, here),
            broker: here.broker.clone(),
            name: here.name.clone(),
            default: machine.is_default(&here.broker),
            state: State::Unknown,
            services: tunnels.services(&here.id).read().map_err(|e| e.to_string()),
            here: Some(here.clone()),
        })
        .collect();
    known.sort_by(|a, b| (&a.broker, &a.name).cmp(&(&b.broker, &b.name)));
    entries.extend(known);
    let failed = failures.join("\n");
    let said = match json {
        true => {
            let tunnels: Vec<_> = entries.iter().map(Entry::json).collect();
            document(&json!({ "tunnels": tunnels }))
        }
        false if entries.is_empty() => {
            if !failures.is_empty() {
                return Err(failed);
            }
            match machine.brokers.signed_in.is_empty() && only.is_none() {
                true => "You are signed in to no broker, and no tunnel is registered on this \
                         machine.\nTo sign in: zae-tunnel auth login BROKER"
                    .into(),
                false => "You have no tunnels.".into(),
            }
        }
        false => said(&entries, no_default),
    };
    match failures.is_empty() {
        true => Ok(said),
        false => {
            print(&said)?;
            Err(failed)
        }
    }
}

/// What `list` says of its tunnels.
fn said(entries: &[Entry], no_default: bool) -> String {
    let mut lines = Vec::new();
    for entry in entries {
        let mark = if entry.default { '*' } else { ' ' };
        lines.push(format!("{mark} {}  {}", entry.full_name(), entry.said()));
        let services = entry.service_lines(None);
        lines.extend(services.into_iter().map(|line| format!("  {line}")));
    }
    if let Some(first) = entries.iter().find(|entry| entry.default) {
        lines.push(format!(
            "\n* the default broker's: named without it, as in {}",
            plain(&first.name)
        ));
    } else if no_default {
        lines.push("\nThere is no default broker: name each tunnel in full.".into());
    }
    lines.join("\n")
}

/// Shows one tunnel in full.
pub async fn show(
    given: &str,
    json: bool,
    folder: &Path,
    tunnels: &Tunnels,
) -> Result<String, String> {
    let machine = Machine::read(name::split(given)?.0.as_deref(), folder, tunnels).await?;
    let named = name::resolve(given, &machine)?;
    let url = &named.broker;
    let mut failed = None;
    // A broker that nobody is signed in to is not asked of a tunnel registered here.
    // What its owner asked from elsewhere, with what the device answered, where the broker
    // was read.
    let unknown = |here: &Here| (here.id.clone(), State::Unknown, Services::default(), None);
    let (id, state, listed, changes) = match &named.here {
        Some(here) if !machine.is_signed_in(url) => unknown(here),
        _ => match client(url)?.tunnels().await {
            Ok(listed) => {
                // The record's own tunnel, where one is registered here, and not another
                // of its name.
                let tunnel = listed.into_iter().find(|it| match &named.here {
                    Some(here) => it.id == here.id,
                    None => it.name.as_str() == named.name,
                });
                match (tunnel, &named.here) {
                    (Some(tunnel), _) => (
                        tunnel.id,
                        State::of(tunnel.code_expires_in, tunnel.online),
                        tunnel.services,
                        Some(tunnel.asked),
                    ),
                    // Another owner's, on this device, or one its broker no longer lists:
                    // as `list` says it.
                    (None, Some(here)) => unknown(here),
                    (None, None) => return Err(named.missing(&machine)),
                }
            }
            // One registered here is shown from the device's record, as `list` shows it.
            Err(error) => match &named.here {
                Some(here) => {
                    failed = Some(advice(&error, url));
                    unknown(here)
                }
                None => return Err(advice(&error, url)),
            },
        },
    };
    // On the tunnel's device, its own list, which says plain access too, what its owner
    // may add from elsewhere, and what it requires of its sessions' encryption.
    let (services, plain, allowed, encryption) = match &named.here {
        Some(here) => {
            let list = tunnels.services(&here.id);
            let read = list.read().and_then(|all| {
                let plain = list.read_plain()?;
                Ok((all, plain, list.read_allowed()?, list.read_encryption()?))
            });
            match read {
                Ok((services, plain, allowed, encryption)) => {
                    (Ok(services), Some(plain), Some(allowed), Some(encryption))
                }
                Err(error) => (Err(error.to_string()), None, None, None),
            }
        }
        None => (Ok(listed), None, None, None),
    };
    let saved = saved::read(folder).unwrap_or_default();
    let entry = Entry {
        id,
        named: named.full().to_owned(),
        listeners: listeners(&saved, &machine, url, &named.name),
        default: machine.is_default(url),
        state,
        services,
        here: named.here.clone(),
        broker: named.broker.clone(),
        name: named.name.clone(),
    };
    let said = match json {
        true => {
            let mut shown = entry.json();
            if let Some(Value::Array(services)) = shown.get_mut("services") {
                for service in services {
                    let name = service["name"].as_str().unwrap_or_default();
                    let on = plain.as_ref().map(|plain| plain.contains(name));
                    service["plain_access"] = json!(on);
                }
            }
            let allowed = allowed.as_ref().map(|allowed| {
                let allowed = allowed.iter().map(ToString::to_string);
                allowed.collect::<Vec<_>>()
            });
            shown["allowed"] = json!(allowed);
            shown["encryption"] = json!(encryption);
            let changes = changes.as_ref().map(|changes| {
                let changes = changes.iter().map(change_json);
                changes.collect::<Vec<_>>()
            });
            shown["changes"] = json!(changes);
            document(&shown)
        }
        false => {
            let mut lines = vec![format!("{}  {}", entry.full_name(), entry.said())];
            lines.extend(entry.service_lines(plain.as_ref()));
            if let Some(encryption) = encryption {
                lines.push(format!("Encryption: {encryption}"));
            }
            match (&allowed, &entry.here) {
                (Some(allowed), _) => {
                    let allowed: Vec<_> = allowed.iter().map(ToString::to_string).collect();
                    let allowed = match allowed.is_empty() {
                        true => "none".into(),
                        false => allowed.join(", "),
                    };
                    lines.push(format!(
                        "Targets its owner may add a service to from elsewhere: {allowed}"
                    ));
                }
                (None, Some(_)) => {}
                (None, None) => lines.push(
                    "Plain access to its services, the encryption it requires, and the targets \
                     its owner may add a service to from elsewhere, are known at its device \
                     alone."
                        .into(),
                ),
            }
            if let Some(changes) = changes.as_ref().filter(|changes| !changes.is_empty()) {
                lines.push("Changes its owner asked from elsewhere, the earliest first:".into());
                lines.extend(changes.iter().map(change_line));
            }
            lines.join("\n")
        }
    };
    match failed {
        None => Ok(said),
        Some(failed) => {
            print(&said)?;
            Err(failed)
        }
    }
}

/// A change that the owner asked from elsewhere, on a line, with what the device answered.
fn change_line(asked: &Asked) -> String {
    let answer = match &asked.answer {
        Some(Answer::Taken) => "taken".into(),
        // The device's words, which nothing here checked.
        Some(Answer::Refused { reason, .. }) => format!("refused: {}", plain(reason)),
        None => "not answered yet: its device takes it up when it is next online".into(),
    };
    format!("  {}  {answer}", asked.change)
}

/// What `show --json` prints of a change that the owner asked from elsewhere: the change,
/// and the device's answer as its `outcome`, `"not_answered"` until it has one.
fn change_json(asked: &Asked) -> Value {
    let mut shown = json!(asked.change);
    let answer = match &asked.answer {
        Some(answer) => json!(answer),
        None => json!({"outcome": "not_answered"}),
    };
    if let (Some(shown), Value::Object(answer)) = (shown.as_object_mut(), answer) {
        shown.extend(answer);
    }
    shown
}

/// One JSON document, as it is printed.
fn document(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

impl State {
    fn of(code_expires_in: Option<u64>, online: Option<bool>) -> State {
        match code_expires_in {
            Some(seconds) => State::Waiting(seconds),
            None => State::Registered(online),
        }
    }

    /// Whether its device is online: none is where no device has registered it, and it is
    /// not known where its broker did not say.
    fn online(&self) -> Option<bool> {
        match self {
            State::Waiting(_) => Some(false),
            State::Registered(online) => *online,
            State::Unknown => None,
        }
    }
}

impl Entry {
    fn full_name(&self) -> &str {
        &self.named
    }

    /// Its full name as a script takes it back: as [`Entry::full_name`], with the start of
    /// its id where it needs it, but not made plain for a terminal. `@` is in no name, so
    /// what follows it is the start of the id.
    fn full_name_unplain(&self) -> String {
        let full = format!("{}/{}", auth::shown(&self.broker), self.name);
        let tail = self.named.rsplit_once('/').map(|(_, tail)| tail);
        match tail.and_then(|tail| tail.split_once('@')) {
            Some((_, start)) => format!("{full}@{start}"),
            None => full,
        }
    }

    /// What is known of where it is registered.
    fn said(&self) -> String {
        match (&self.state, self.here.is_some()) {
            (State::Waiting(seconds), _) => format!(
                "not registered yet: its code holds for {} more",
                minutes(*seconds)
            ),
            (State::Registered(online), here) => {
                let at = match here {
                    true => "this machine",
                    false => "another machine",
                };
                let online = match online {
                    Some(true) => ", online",
                    Some(false) => ", offline",
                    None => ", and its broker did not say whether it is online",
                };
                format!("registered on {at}{online}")
            }
            (State::Unknown, _) => "registered on this machine, its state unknown".into(),
        }
    }

    /// Its services, each on a line, with its plain access where that is known, and the
    /// address of its saved listener where there is one.
    fn service_lines(&self, plain: Option<&BTreeSet<ServiceName>>) -> Vec<String> {
        let services = match &self.services {
            Ok(services) => services,
            Err(why) => return vec![format!("  not readable: {why}")],
        };
        let lines: Vec<_> = services
            .iter()
            .map(|service| {
                let mut line = format!("  {service}");
                if let Some(plain) = plain {
                    let on = match plain.contains(&service.name) {
                        true => "on",
                        false => "off",
                    };
                    line.push_str(&format!("  plain access {on}"));
                }
                if let Some(saved) = self.listener(service.name.as_str()) {
                    line.push_str(&format!("  saved listener at {}", saved.local_addr()));
                }
                line
            })
            .collect();
        match lines.is_empty() {
            true => vec!["  no services".into()],
            false => lines,
        }
    }

    /// What `--json` prints of it.
    fn json(&self) -> Value {
        let state = match self.state {
            State::Waiting(_) => "not registered yet",
            State::Registered(_) => "registered",
            State::Unknown => "unknown",
        };
        let mut entry = json!({
            "id": self.id,
            "full_name": self.full_name_unplain(),
            "broker": self.broker,
            "name": self.name,
            "default": self.default,
            "state": state,
            "online": self.state.online(),
            "registered_here": self.here.is_some(),
            "services": self.services.as_ref().ok(),
        });
        if let State::Waiting(seconds) = self.state {
            entry["code_expires_in"] = json!(seconds);
        }
        if let Err(why) = &self.services {
            entry["services_unreadable"] = json!(why);
        }
        if let Some(Value::Array(services)) = entry.get_mut("services") {
            for service in services {
                let name = service["name"].as_str().unwrap_or_default();
                let at = self.listener(name).map(|it| it.local_addr().to_string());
                service["saved_listener"] = json!(at);
            }
        }
        entry
    }

    /// The saved listener of a service of its, if there is one.
    fn listener(&self, service: &str) -> Option<&Saved> {
        self.listeners.iter().find(|it| it.service == service)
    }
}

/// The saved listeners of a tunnel, by any address of its broker.
fn listeners(saved: &[Saved], machine: &Machine, broker: &str, name: &str) -> Vec<Saved> {
    let of_it = |it: &&Saved| machine.same(&it.broker, broker) && it.tunnel == name;
    saved.iter().filter(of_it).cloned().collect()
}
