//! `connect`: ports of this machine that lead to a tunnel's services, every one of them or
//! those named, all in one session, until stopped (ADR 0006, decision 7; ADR 0004; spec
//! #151, decision 26).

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
use zae_tunnel_client::{ListenOptions, Listener};

use crate::{
    advice, client,
    name::{self, Machine},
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

/// Where the ports are, and how much a session sends.
pub struct Options {
    pub address: IpAddr,
    pub rate_cap: Option<NonZeroU64>,
}

/// Opens a port for each service named, or for every service of the tunnel, until the
/// program is to stop.
pub async fn connect(
    given: &str,
    wanted: Vec<Wanted>,
    options: Options,
    folder: &Path,
    tunnels: &Tunnels,
) -> Result<String, String> {
    let machine = Machine::read(name::split(given)?.0.as_deref(), folder, tunnels).await?;
    let named = name::resolve(given, &machine)?;
    let full = name::full(&named.broker, &named.name);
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
    let tunnel = listed.into_iter().find(|it| it.name.as_str() == named.name);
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
    let broker = named.broker.clone();
    let report = Arc::new(move |error| {
        // The connections that come do not depend on somebody who reads this.
        let _ = writeln!(io::stderr(), "{}", advice(&error, &broker));
    });
    let each = wanted.iter().map(|it| {
        let report = report.clone();
        let options = ListenOptions::default()
            .address(options.address)
            .port(it.port.unwrap_or(0))
            .on_error(move |error| report(error));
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
