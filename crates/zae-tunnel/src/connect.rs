//! `connect`: ports of this machine that lead to a tunnel's services, every one of them or
//! those named, all in one session, until stopped (ADR-0001-006, decision 7; ADR-0001-004; spec
//! #151, decision 26). With `--save` it saves them for the agent of the machine to open,
//! and returns (spec #151, decisions 27 and 28).

use std::{
    fmt,
    io::{self, Write},
    net::IpAddr,
    num::NonZeroU64,
    path::Path,
    pin::pin,
    str::FromStr,
    sync::Arc,
};

use zae_tunnel_agent::Tunnels;
use zae_tunnel_client::{Encryption, ListenOptions, Listener};

use crate::{
    advice, agent, client,
    name::{self, Machine},
    saved::{self, Saved},
    stopped,
};

/// A service that a person names to connect to, as `SERVICE` or `SERVICE:PORT`.
#[derive(Clone, Debug)]
pub struct Wanted {
    service: String,
    /// The port of its own, or none where the system picks one.
    port: Option<u16>,
}

impl FromStr for Wanted {
    type Err = String;

    fn from_str(given: &str) -> Result<Wanted, String> {
        let Some((service, port)) = given.split_once(':') else {
            let service = given.to_owned();
            return Ok(Wanted {
                service,
                port: None,
            });
        };
        match port.parse::<u16>() {
            Ok(port) if port > 0 => Ok(Wanted {
                service: service.to_owned(),
                port: Some(port),
            }),
            _ => Err(
                "a service is named SERVICE, or SERVICE:PORT with a port from 1 to 65535".into(),
            ),
        }
    }
}

/// Where the ports are, how much a session sends, and whether they are saved in place of
/// opened.
pub struct Options {
    pub address: IpAddr,
    pub rate_cap: Option<NonZeroU64>,
    pub save: bool,
}

/// Opens a port for each service named, or for every service of the tunnel, until the
/// program is to stop. With `save`, it saves a listener of each service named, and returns.
pub async fn connect(
    given: &str,
    wanted: Vec<Wanted>,
    options: Options,
    folder: &Path,
    tunnels: &Tunnels,
) -> Result<String, String> {
    if options.save {
        // Before anything is asked or written.
        savable(&wanted)?;
    }
    let machine = Machine::read(name::split(given)?.0.as_deref(), folder, tunnels).await?;
    let named = name::resolve(given, &machine)?;
    let full = named.full().to_owned();
    let client = client(&named.broker)?;
    client.set_rate_cap(options.rate_cap);
    let farewell = || Ok("Stopped.".into());
    // From here on, so before anybody is told of a port.
    let mut stop = pin!(stopped());
    let listed = tokio::select! {
        biased;
        () = &mut stop => return farewell(),
        listed = client.tunnels() => listed,
    };
    let listed = listed.map_err(|error| advice(&error, &named.broker))?;
    let tunnel = listed.into_iter().find(|it| match named.id() {
        Some(id) => it.id == *id,
        None => it.name.as_str() == named.name,
    });
    let has = tunnel
        .ok_or_else(|| named.missing(&machine))?
        .services
        .names();
    if has.is_empty() {
        return Err(format!(
            "{full} has no services\nTo add one, at its device: zae-tunnel service add {full} \
             NAME TARGET"
        ));
    }
    let every = |service: &String| Wanted {
        service: service.clone(),
        port: None,
    };
    let wanted = match wanted.is_empty() {
        true => has.iter().map(every).collect(),
        false => wanted,
    };
    // What the tunnel has not fails before anything listens.
    let mut unknown: Vec<&str> = Vec::new();
    for it in wanted.iter().filter(|it| !has.contains(&it.service)) {
        if !unknown.contains(&it.service.as_str()) {
            unknown.push(&it.service);
        }
    }
    if !unknown.is_empty() {
        let unknown: Vec<String> = unknown.iter().map(|it| crate::plain(it)).collect();
        return Err(format!(
            "{full} has no service named {}: its services are {}",
            unknown.join(" or "),
            has.iter().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if options.save {
        return save(&machine, &named, &full, &wanted, &options, folder);
    }
    let broker = named.broker.clone();
    let report = Arc::new(move |error| {
        // The connections that come do not depend on somebody who reads this.
        let _ = writeln!(io::stderr(), "{}", advice(&error, &broker));
    });
    let session_of = full.clone();
    let started = Arc::new(move |encryption: &Encryption| {
        let _ = writeln!(
            io::stderr(),
            "A session to {session_of} started, encrypted with {encryption}"
        );
    });
    let each = wanted.iter().map(|it| {
        let (report, started) = (report.clone(), started.clone());
        let options = ListenOptions::default()
            .address(options.address)
            .port(it.port.unwrap_or(0))
            .on_error(move |error| report(error))
            .on_session(move |encryption| started(encryption));
        (it.service.as_str(), options)
    });
    let each: Vec<_> = each.collect();
    let listeners = tokio::select! {
        biased;
        () = &mut stop => return farewell(),
        listeners = client.listen_all(&named.name, each) => listeners,
    };
    let listeners = listeners.map_err(|error| advice(&error, &named.broker))?;
    eprintln!("{}", Leading(&listeners, &full));
    for listener in &listeners {
        let written = writeln!(
            io::stdout(),
            "{}  {}",
            listener.local_addr(),
            listener.service()
        );
        written.map_err(|error| format!("the output cannot be written: {error}"))?;
    }
    stop.await;
    // What it connected ends with its session, which is not left live in the account.
    drop(listeners);
    client.close().await;
    farewell()
}

/// Refuses what is no saved listener: a listener whose port the system picks, which nobody
/// knows before it is open, and so `--save` with no service named too.
fn savable(wanted: &[Wanted]) -> Result<(), String> {
    if wanted.is_empty() {
        return Err(
            "--save saves the services named, each as SERVICE:PORT with a port of its \
                    own: name at least one"
                .into(),
        );
    }
    let mut none: Vec<String> = Vec::new();
    for it in wanted.iter().filter(|it| it.port.is_none()) {
        none.push(crate::plain(&it.service));
    }
    if !none.is_empty() {
        return Err(format!(
            "--save saves a listener at a port of its own, named as SERVICE:PORT, and {} \
             {} none",
            none.join(" and "),
            if none.len() == 1 { "has" } else { "have" }
        ));
    }
    let mut named: Vec<&str> = Vec::new();
    for it in wanted {
        if named.contains(&it.service.as_str()) {
            return Err(format!(
                "--save saves one listener of each service, and {} is named twice",
                crate::plain(&it.service)
            ));
        }
        named.push(&it.service);
    }
    // All of one command are at one address.
    for (at, it) in wanted.iter().enumerate() {
        if let Some(other) = wanted[..at].iter().find(|other| other.port == it.port) {
            return Err(format!(
                "--save saves one listener at each port, and {} and {} are both at {}",
                crate::plain(&other.service),
                crate::plain(&it.service),
                it.port.unwrap_or_default()
            ));
        }
    }
    Ok(())
}

/// Saves a listener of each service, in place of one of the same service that was saved
/// before, and says what it saved.
fn save(
    machine: &Machine,
    named: &name::Named,
    full: &str,
    wanted: &[Wanted],
    options: &Options,
    folder: &Path,
) -> Result<String, String> {
    let records: Vec<Saved> = wanted
        .iter()
        .map(|it| Saved {
            broker: named.broker.clone(),
            tunnel: named.name.clone(),
            service: it.service.clone(),
            address: options.address,
            port: it.port.unwrap_or_default(),
            rate_cap: options.rate_cap,
        })
        .collect();
    // The same listener is of the same service of the same tunnel, under any address of
    // its broker, as `disconnect` and `list` know it.
    let is = |it: &Saved, record: &Saved| {
        machine.same(&it.broker, &record.broker)
            && (&it.tunnel, &it.service) == (&record.tunnel, &record.service)
    };
    saved::change(folder, |all| {
        // A port that another holds would never open: the agent could not listen at it.
        let others = || {
            all.iter()
                .filter(|it| !records.iter().any(|record| is(it, record)))
        };
        for record in &records {
            if let Some(it) = others().find(|it| it.overlaps(record)) {
                return Err(format!(
                    "{} is the saved listener of {} of {}\nTo forget it first: zae-tunnel \
                     disconnect {} {}",
                    it.local_addr(),
                    crate::plain(&it.service),
                    it.full_name(),
                    it.full_name(),
                    crate::plain(&it.service)
                ));
            }
        }
        for record in &records {
            match all.iter_mut().find(|it| is(it, record)) {
                Some(before) => *before = record.clone(),
                None => all.push(record.clone()),
            }
        }
        Ok(())
    })?;
    let mut lines = vec![format!("Saved on this machine the listeners of {full}:")];
    for record in &records {
        lines.push(format!(
            "  {}  {}",
            record.local_addr(),
            crate::plain(&record.service)
        ));
    }
    if let Some(cap) = options.rate_cap {
        lines.push(format!(
            "They send at most {cap} bytes a second to its device."
        ));
    }
    match agent::runs(folder) {
        true => lines.push("The agent that runs on this machine opens them within seconds.".into()),
        false => eprintln!(
            "No agent runs on this machine, so nothing listens at them yet.\n\
             To run it: zae-tunnel agent run"
        ),
    }
    Ok(lines.join("\n"))
}

/// What a person is told of the ports.
struct Leading<'a>(&'a [Listener], &'a str);

impl fmt::Display for Leading<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Leading(listeners, full) = self;
        let local = listeners
            .iter()
            .all(|it| it.local_addr().ip().is_loopback());
        let who = match local {
            true => "Any program on this machine",
            false => "Any program on this machine, and whoever reaches it over the network,",
        };
        match listeners {
            [one] => write!(
                f,
                "This port leads to the service {} of {full}. {who} can use it. To stop: Ctrl+C",
                one.service()
            ),
            _ => write!(
                f,
                "These ports lead to the services of {full}. {who} can use them. To stop: Ctrl+C"
            ),
        }
    }
}

/// Forgets the saved listeners of the services named, or every one of the tunnel's, which
/// the agent closes at its next look. Where a service named has none, nothing is forgotten.
pub async fn disconnect(
    given: &str,
    services: Vec<String>,
    folder: &Path,
    tunnels: &Tunnels,
) -> Result<String, String> {
    let machine = Machine::read(name::split(given)?.0.as_deref(), folder, tunnels).await?;
    let named = name::resolve(given, &machine)?;
    let full = named.full().to_owned();
    let of_it = |it: &Saved| machine.same(&it.broker, &named.broker) && it.tunnel == named.name;
    let forgotten = saved::change(folder, |all| {
        let has = all
            .iter()
            .filter(|it| of_it(it))
            .map(|it| it.service.as_str());
        let has: Vec<&str> = has.collect();
        if has.is_empty() {
            return Err(format!("{full} has no saved listener on this machine"));
        }
        let mut unknown: Vec<String> = Vec::new();
        for service in services.iter().filter(|it| !has.contains(&it.as_str())) {
            unknown.push(crate::plain(service));
        }
        if !unknown.is_empty() {
            let has: Vec<String> = has.iter().map(|it| crate::plain(it)).collect();
            return Err(format!(
                "{full} has no saved listener of {} on this machine: it has one of {}",
                unknown.join(" or "),
                has.join(", ")
            ));
        }
        let forgets =
            |it: &Saved| of_it(it) && (services.is_empty() || services.contains(&it.service));
        let (forgotten, kept) = all.drain(..).partition(forgets);
        *all = kept;
        Ok::<Vec<Saved>, String>(forgotten)
    })?;
    let mut lines = vec![format!(
        "Forgot on this machine the saved listeners of {full}:"
    )];
    for it in &forgotten {
        lines.push(format!(
            "  {}  {}",
            it.local_addr(),
            crate::plain(&it.service)
        ));
    }
    if agent::runs(folder) {
        lines.push("The agent that runs on this machine closes their ports within seconds.".into());
    }
    Ok(lines.join("\n"))
}
