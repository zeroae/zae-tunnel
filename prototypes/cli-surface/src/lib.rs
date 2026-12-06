//! PROTOTYPE, to be thrown away. What every shape shares: a fake configuration with two
//! brokers, and what each action would do. Nothing is kept between two runs.

pub mod flat;

/// Shapes D and E have no ZAE_TUNNEL_BROKER.
pub static NO_BROKER_VARIABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Shape G spells the hints its own way: `service add`, `auth login`, `agent run`.
pub static SHAPE_G: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn shape_g() -> bool {
    SHAPE_G.load(std::sync::atomic::Ordering::Relaxed)
}

/// A command of shape D, as the running shape spells it.
pub fn says(flat: &str) -> String {
    let g = match flat {
        "expose" => "service add",
        "unexpose" => "service remove",
        "allow" => "service allow",
        "login" => "auth login",
        "switch" => "auth switch",
        "run" => "agent run",
        "install" => "agent install",
        other => other,
    };
    format!("zae-tunnel {}", if shape_g() { g } else { flat })
}

/// The person signed out of the default broker, and is signed in to others (ADR 0006, decision 3).
pub fn no_default() -> bool {
    std::env::var("FAKE_NO_DEFAULT").is_ok()
}

fn brokers_left() {
    eprintln!("       there is no default broker: you signed out of it. Name a broker, or choose one with `{} BROKER`:", says("switch"));
    for b in BROKERS.iter().filter(|b| b.name != DEFAULT) {
        eprintln!("         {}", host(b));
    }
}

fn variable() -> Option<String> {
    if NO_BROKER_VARIABLE.load(std::sync::atomic::Ordering::Relaxed) { None } else { std::env::var("ZAE_TUNNEL_BROKER").ok() }
}

pub struct Broker {
    pub name: &'static str,
    pub url: &'static str,
    pub person: &'static str,
    /// (tunnel, online, [(mapping, target)])
    pub tunnels: &'static [(&'static str, bool, &'static [(&'static str, &'static str)])],
}

pub const BROKERS: &[Broker] = &[
    Broker {
        name: "work",
        url: "https://tunnel.dev.zeroae.com",
        person: "me@work.example",
        tunnels: &[
            ("desk", true, &[("web", "localhost:3000"), ("db", "localhost:5432")]),
            ("laptop", false, &[("ssh", "localhost:22")]),
        ],
    },
    Broker {
        name: "home",
        url: "https://k3j2x9a1bc.execute-api.us-east-1.amazonaws.com",
        person: "me@home.example",
        tunnels: &[
            ("nas", true, &[("files", "localhost:445"), ("web", "192.168.1.10:8080")]),
            ("desk", true, &[("web", "localhost:8000")]),
        ],
    },
];
const DEFAULT: &str = "work";
/// What this box has registered: (tunnel, broker).
const ON_BOX: &[(&str, &str)] = &[("desk", "work"), ("nas", "home"), ("desk", "home")];

#[derive(clap::Args, Debug)]
pub struct Globals {
    /// The broker to use, by its name on this machine or by its URL, in place of the default
    #[arg(long, global = true, value_name = "NAME|URL")]
    pub broker: Option<String>,
    /// Print what a command finds as JSON
    #[arg(long, global = true)]
    pub json: bool,
    /// Say more of what is done
    #[arg(short, long, global = true)]
    pub verbose: bool,
}

pub const ENVIRONMENT: &str = "Environment:
  ZAE_TUNNEL_BROKER      The broker to use, by name or URL, where --broker is not given
  ZAE_TUNNEL_CONFIG_DIR  The folder that sign-ins, brokers and tunnels are kept in
  ZAE_TUNNEL_BROWSER     The program run with the address to open";

fn find(given: &str) -> &'static Broker {
    BROKERS.iter().find(|b| b.name == given || b.url == given || host(b) == given).unwrap_or_else(|| {
        eprintln!("error: no broker `{given}` on this machine. Known: work, home. Sign in to another with its URL.");
        std::process::exit(1)
    })
}

/// Flag, then environment, then the stored default.
fn resolve(g: &Globals) -> &'static Broker {
    let (broker, why) = match (&g.broker, variable()) {
        (Some(flag), _) => (find(flag), "named on the command"),
        (None, Some(env)) if !env.is_empty() => (find(&env), "from ZAE_TUNNEL_BROKER"),
        _ if no_default() => {
            eprintln!("error: no broker was named");
            brokers_left();
            std::process::exit(1)
        }
        _ => (find(DEFAULT), "the stored default"),
    };
    eprintln!("[broker: {}, {why}]", host(broker));
    broker
}

fn would(what: &str) {
    println!("would: {what}");
}

pub fn login(g: &Globals, url: Option<&str>, name: Option<&str>, default: bool) {
    match url {
        None => {
            let b = resolve(g);
            would(&format!("open the browser to sign in again to `{}` ({})", b.name, b.url));
        }
        Some(url) => {
            let host = url.trim_start_matches("https://").split('.').next().unwrap_or("broker");
            let name = name.unwrap_or(host);
            would(&format!("open the browser to sign in to {url}"));
            would(&format!("keep the sign-in, and name this broker `{name}` on this machine"));
            if default {
                would(&format!("make `{name}` the default broker"));
            } else {
                println!("       (the default stays `{DEFAULT}`; a first broker would become the default)");
            }
        }
    }
}

pub fn logout(g: &Globals, all: bool) {
    if all {
        would("sign out of every broker: work, home");
    } else {
        let b = resolve(g);
        would(&format!("revoke and remove the sign-in to `{}`; its name is kept until removed", b.name));
    }
}

pub fn status(g: &Globals) {
    if g.json {
        println!(r#"[{{"broker":"work","url":"https://tunnel.dev.zeroae.com","default":true,"signed_in":true,"person":"me@work.example"}},{{"broker":"home","url":"https://k3j2x9a1bc.execute-api.us-east-1.amazonaws.com","default":false,"signed_in":true,"person":"me@home.example"}}]"#);
        return;
    }
    println!("  NAME  URL                                                     SIGNED IN AS");
    for b in BROKERS {
        let mark = if b.name == DEFAULT { "*" } else { " " };
        println!("{mark} {:<5} {:<55} {}", b.name, b.url, b.person);
    }
    println!("\n* the default, used where no --broker or ZAE_TUNNEL_BROKER names another");
}

pub fn whoami(g: &Globals) {
    let b = resolve(g);
    if g.json {
        println!(r#"{{"broker":"{}","url":"{}","person":"{}"}}"#, b.name, b.url, b.person);
    } else {
        println!("{} at {} ({})", b.person, b.name, b.url);
    }
}

pub fn use_broker(name: &str) {
    let b = find(name);
    if no_default() {
        would(&format!("make {} the default broker; there was none", host(b)));
    } else {
        would(&format!("make {} the default broker, in place of {}", host(b), host(find(DEFAULT))));
    }
}

pub fn rename_broker(old: &str, new: &str) {
    let b = find(old);
    would(&format!("call `{}` ({}) `{new}` from now on; its sign-in is kept", b.name, b.url));
}

pub fn forget_broker(name: &str) {
    let b = find(name);
    would(&format!("sign out of `{}` and forget its name and URL", b.name));
}

pub fn tunnels(g: &Globals, all: bool) {
    let chosen: Vec<&Broker> = if all { BROKERS.iter().collect() } else { vec![resolve(g)] };
    if g.json {
        println!("(JSON: one object per tunnel, with broker, name, online and its mappings)");
        return;
    }
    println!("{:<8} {:<8} {:<8} {:<8} TARGET", "BROKER", "TUNNEL", "STATE", "MAPPING");
    for b in chosen {
        for (tunnel, online, mappings) in b.tunnels {
            for (mapping, target) in *mappings {
                let state = if *online { "online" } else { "offline" };
                println!("{:<8} {:<8} {:<8} {:<8} {}", b.name, tunnel, state, mapping, target);
            }
        }
    }
}

pub fn new_tunnel(g: &Globals, name: &str) {
    let b = resolve(g);
    would(&format!("ask {} for a tunnel named `{name}` and print its one-use registration code", host(b)));
    println!("       then, on the box:  zae-tunnel create   (and paste the code)");
}

pub fn delete_tunnel(g: &Globals, name: &str) {
    let b = resolve(g);
    println!("Removing tunnel `{}/{name}`.", host(b));
    would("end its sessions, tell its box to serve it no more, and free its name");
}

/// Each: (tunnel, mapping, local port or address:port).
pub fn connect(g: &Globals, address: &str, mappings: &[(String, Option<String>, Option<String>)], save: bool) {
    let b = resolve(g);
    let mut tunnels: Vec<&str> = Vec::new();
    for (tunnel, mapping, local) in mappings {
        let known = b.tunnels.iter().find(|t| t.0 == tunnel).unwrap_or_else(|| {
            eprintln!("error: no such tunnel `{tunnel}` at broker `{}`", b.name);
            std::process::exit(1)
        });
        if !tunnels.contains(&known.0) {
            tunnels.push(known.0);
        }
        let named: Vec<&str> = match mapping {
            Some(m) => vec![m.as_str()],
            None => known.2.iter().map(|m| m.0).collect(),
        };
        for m in named {
            let at = match local {
                Some(l) if l.contains(':') => l.clone(),
                Some(port) => format!("{address}:{port}"),
                None => format!("{address}:<a port the system picks>"),
            };
            println!("{at}  ->  {m} of {tunnel}");
        }
    }
    if save {
        would("save those as listeners, and return. The agent of this machine opens them whenever it runs,");
        println!("       opens a session at a listener's first connection, and ends one that carried nothing for a while");
        println!("warning: no agent is running on this machine. Install it, or run it");
        return;
    }
    would(&format!(
        "listen on those until stopped, with {} session(s): one for each of {}",
        tunnels.len(),
        tunnels.join(", ")
    ));
}

pub fn register() {
    would("ask for a registration code (not shown as pasted); the code says which broker it is of");
    would("register the tunnel on this box. No sign-in and no --broker here.");
}

pub fn run() {
    would("run every tunnel registered on this box, of every broker, until stopped:");
    box_list(None);
}

pub fn unregister(tunnel: &str) {
    match box_find(tunnel) {
        Some((t, b)) => would(&format!("remove `{t}` through its broker `{b}`, then its keys from this box")),
        None => std::process::exit(1),
    }
}

fn box_find(given: &str) -> Option<(&'static str, &'static str)> {
    let (name, broker) = match given.split_once('@') {
        Some((n, b)) => (n, Some(b)),
        None => (given, None),
    };
    let found: Vec<_> =
        ON_BOX.iter().filter(|(t, b)| *t == name && broker.is_none_or(|x| x == *b)).collect();
    match found.as_slice() {
        [one] => Some(**one),
        [] => {
            eprintln!("error: no tunnel `{given}` is registered on this box");
            None
        }
        many => {
            let names: Vec<String> = many.iter().map(|(t, b)| format!("{t}@{b}")).collect();
            eprintln!("error: this box has {} tunnels named `{name}`. Say which: {}", many.len(), names.join(" or "));
            None
        }
    }
}

pub fn box_list(tunnel: Option<&str>) {
    println!("{:<12} {:<8} {:<20} PLAIN ACCESS", "TUNNEL", "MAPPING", "TARGET");
    for (t, b) in ON_BOX {
        if tunnel.is_some_and(|x| x != *t && x != format!("{t}@{b}")) {
            continue;
        }
        let broker = BROKERS.iter().find(|x| x.name == *b).unwrap();
        let clash = ON_BOX.iter().filter(|(n, _)| n == t).count() > 1;
        let shown = if clash { format!("{t}@{b}") } else { t.to_string() };
        for (m, target) in broker.tunnels.iter().find(|x| x.0 == *t).unwrap().2 {
            println!("{:<12} {:<8} {:<20} off", shown, m, target);
        }
    }
    println!("\n(`@broker` is shown, and needed, only where two tunnels of this box share a name)");
}

pub fn mapping_add(tunnel: &str, name: &str, target: &str, plain: Option<bool>) {
    if let Some((t, b)) = box_find(tunnel) {
        would(&format!("add mapping `{name}` -> {target} to `{t}` (of `{b}`) on this box"));
        plain_access(plain);
    }
}

pub fn mapping_set(tunnel: &str, name: &str, target: Option<&str>, plain: Option<bool>) {
    if let Some((t, b)) = box_find(tunnel) {
        if let Some(target) = target {
            would(&format!("lead mapping `{name}` of `{t}` (of `{b}`) to {target}"));
        }
        plain_access(plain);
    }
}

fn plain_access(plain: Option<bool>) {
    match plain {
        Some(true) => would("turn plain access ON for it: AWS can then read what a plain session carries"),
        Some(false) => would("turn plain access off for it"),
        None => {}
    }
}

pub fn mapping_remove(tunnel: &str, name: &str) {
    if let Some((t, b)) = box_find(tunnel) {
        would(&format!("remove mapping `{name}` from `{t}` (of `{b}`)"));
    }
}

pub fn service(install: bool) {
    would(if install {
        "start the agent now, and whenever you log in to this box"
    } else {
        "stop the agent that `install` started, and remove all that it set"
    });
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum Switch {
    On,
    Off,
}
pub fn on(s: Option<Switch>) -> Option<bool> {
    s.map(|s| matches!(s, Switch::On))
}

// ---- Shape D's fully qualified names: [BROKER/]TUNNEL. A broker is its host, or the
// ---- name it was given at login.

pub fn host(b: &Broker) -> &'static str {
    b.url.trim_start_matches("https://")
}

/// How shape D shows a broker: the name given at login, where one was, or else its host.
pub fn shown(b: &Broker) -> &'static str {
    host(b)
}

/// Splits [BROKER/]TUNNEL.
pub fn qualified(given: &str) -> (Option<String>, String) {
    match given.rsplit_once('/') {
        Some((b, t)) => (Some(b.to_string()), t.to_string()),
        None => (None, given.to_string()),
    }
}

pub fn whoami_fq(g: &Globals) {
    let b = resolve(g);
    println!("{} at {}", b.person, shown(b));
}

pub fn status_fq() {
    println!("  {:<51} SIGNED IN AS", "BROKER");
    for b in BROKERS {
        if no_default() && b.name == DEFAULT {
            continue;
        }
        let mark = if b.name == DEFAULT { "*" } else { " " };
        println!("{mark} {:<51} {}", host(b), b.person);
    }
    if no_default() {
        println!("\nNo default broker: `{} BROKER` chooses one, and so does the next sign-in", says("switch"));
    } else {
        println!("\n* the default: a tunnel named with no broker is one of this broker's");
    }
}

pub fn tunnels_fq(only: Option<&str>) {
    let only = only.map(find);
    println!("  {:<30} {:<8} {:<5} SERVICES", "TUNNEL", "STATE", "HERE");
    for b in BROKERS {
        if only.is_some_and(|o| o.name != b.name) {
            continue;
        }
        for (tunnel, online, services) in b.tunnels {
            let mark = if b.name == DEFAULT { "*" } else { " " };
            let state = if *online { "online" } else { "offline" };
            let names: Vec<&str> = services.iter().map(|m| m.0).collect();
            let here = if ON_BOX.iter().any(|(t, x)| t == tunnel && *x == b.name) { "yes" } else { "-" };
            println!("{mark} {:<30} {:<8} {:<5} {}", format!("{}/{tunnel}", shown(b)), state, here, names.join(", "));
        }
    }
    println!("\n* of the default broker: its tunnels can be named without it, as in `desk`");
    println!("\nKept connected by the agent of this machine:");
    kept();
}

fn box_find_fq(given: &str) -> Option<(&'static str, &'static Broker)> {
    let (broker, name) = qualified(given);
    let broker = broker.map(|b| find(&b));
    let found: Vec<_> = ON_BOX
        .iter()
        .filter(|(t, b)| *t == name && broker.is_none_or(|x| x.name == *b))
        .map(|(t, b)| (*t, find(b)))
        .collect();
    match found.as_slice() {
        [one] => Some(*one),
        [] => {
            eprintln!("error: no tunnel `{given}` is registered on this box");
            None
        }
        many => {
            let names: Vec<String> = many.iter().map(|(t, b)| format!("{}/{t}", host(b))).collect();
            eprintln!("error: this box has {} tunnels named `{name}`. Say which: {}", many.len(), names.join(" or "));
            None
        }
    }
}

pub fn box_list_fq() {
    println!("{:<52} {:<8} {:<20} PLAIN ACCESS", "TUNNEL", "SERVICE", "TARGET");
    for (t, b) in ON_BOX {
        let broker = find(b);
        for (m, target) in broker.tunnels.iter().find(|x| x.0 == *t).unwrap().2 {
            println!("{:<52} {:<8} {:<20} off", format!("{}/{t}", host(broker)), m, target);
        }
    }
    println!("\nMay be exposed from elsewhere:");
    println!("  tunnel.dev.zeroae.com/desk  localhost:8080, localhost:9000");
    println!("\n(listed with no sign-in: a box knows its tunnels' brokers by their hosts)");
}

pub fn box_act(tunnel: &str, what: &str) {
    if let Some((t, b)) = box_find_fq(tunnel) {
        would(&format!("{what} `{}/{t}` on this box", host(b)));
    }
}

pub fn box_unregister_fq(tunnel: &str) {
    if let Some((t, b)) = box_find_fq(tunnel) {
        would(&format!("remove `{}/{t}` through its broker, then its keys from this box", host(b)));
    }
}

pub fn new_service_remote(g: &Globals, tunnel: &str, name: &str, target: &str) {
    let b = resolve(g);
    would(&format!("ask the broker to expose service `{name}` -> {target} of `{}/{tunnel}`", shown(b)));
    println!("       its box takes it only if someone there allowed {target}:  {} {tunnel} {target}", says("allow"));
}

pub fn remove_service_remote(g: &Globals, tunnel: &str, name: &str) {
    let b = resolve(g);
    would(&format!("ask the broker to remove service `{name}` from `{}/{tunnel}`", shown(b)));
}

pub fn kept() {
    println!("  127.0.0.1:5432  ->  db of tunnel.dev.zeroae.com/desk                               listening, no session");
    println!("  127.0.0.1:4450  ->  files of k3j2x9a1bc.execute-api.us-east-1.amazonaws.com/nas    sign-in needed: `{}`", says("login"));
}

pub fn signed_out() -> bool {
    std::env::var("FAKE_SIGNED_OUT").is_ok()
}

/// The one rule for a name. With a broker, it is that broker's. Bare, it is the default
/// broker's, or, where nobody is signed in, the one of that name registered here.
/// `Ok(Some(full name))` where that tunnel is registered on this machine.
pub fn here(given: &str) -> Result<Option<String>, ()> {
    let (broker, name) = qualified(given);
    let local = |b: &Broker| ON_BOX.iter().any(|(t, x)| *t == name && *x == b.name);
    match broker {
        Some(b) => {
            let b = find(&b);
            Ok(local(b).then(|| format!("{}/{name}", host(b))))
        }
        None if signed_out() => {
            let found: Vec<String> =
                ON_BOX.iter().filter(|(t, _)| *t == name).map(|(t, b)| format!("{}/{t}", host(find(b)))).collect();
            match found.as_slice() {
                [one] => Ok(Some(one.clone())),
                [] => {
                    eprintln!("error: no tunnel `{name}` is registered on this machine, and nobody is signed in");
                    Err(())
                }
                many => {
                    eprintln!("error: this machine has {} tunnels named `{name}`. Say which: {}", many.len(), many.join(" or "));
                    Err(())
                }
            }
        }
        None if no_default() => {
            eprintln!("error: `{name}` names no broker");
            brokers_left();
            for (t, x) in ON_BOX.iter().filter(|(t, _)| *t == name) {
                eprintln!("       this machine has {}/{t}: name it in full", host(find(x)));
            }
            Err(())
        }
        None => {
            let b = find(variable().as_deref().unwrap_or(DEFAULT));
            if local(b) {
                return Ok(Some(format!("{}/{name}", host(b))));
            }
            if b.tunnels.iter().any(|t| t.0 == name) {
                return Ok(None);
            }
            eprintln!("error: no such tunnel `{name}` at the default broker, {}", host(b));
            for (t, x) in ON_BOX.iter().filter(|(t, _)| *t == name) {
                eprintln!("       this machine has {}/{t}: name it in full", host(find(x)));
            }
            Err(())
        }
    }
}

pub fn list_short(only: Option<&str>) {
    let only = only.map(find);
    println!("  {:<52} {:<8} {:<5} SERVICES", "TUNNEL", "STATE", "HERE");
    for b in BROKERS {
        if only.is_some_and(|o| o.name != b.name) {
            continue;
        }
        for (tunnel, online, services) in b.tunnels {
            if no_default() && b.name == DEFAULT && ON_BOX.iter().all(|(t, x)| t != tunnel || *x != b.name) {
                continue; // signed out of it: only what is registered here is still known
            }
            let mark = if b.name == DEFAULT && !no_default() { "*" } else { " " };
            let state = if *online { "online" } else { "offline" };
            let here = if ON_BOX.iter().any(|(t, x)| t == tunnel && *x == b.name) { "yes" } else { "-" };
            let names: Vec<String> = services
                .iter()
                .map(|m| match (b.name, *tunnel, m.0) {
                    ("work", "desk", "db") => "db (:5432)".to_string(),
                    ("home", "nas", "files") => "files (:4450)".to_string(),
                    _ => m.0.to_string(),
                })
                .collect();
            println!("{mark} {:<52} {:<8} {:<5} {}", format!("{}/{tunnel}", host(b)), state, here, names.join(", "));
        }
    }
    if no_default() {
        println!("\nNo default broker: name each in full     (:PORT) a saved listener of this machine");
    } else {
        println!("\n* of the default broker: named without it, as in `desk`     (:PORT) a saved listener of this machine");
    }
    println!("`zae-tunnel show TUNNEL` says more of one.");
}

pub fn show(given: &str) {
    let (broker, name) = qualified(given);
    let b = find(broker.as_deref().unwrap_or(DEFAULT));
    let Some((_, online, services)) = b.tunnels.iter().find(|t| t.0 == name) else {
        eprintln!("error: no such tunnel `{name}` at {}", host(b));
        std::process::exit(1)
    };
    let here = ON_BOX.iter().any(|(t, x)| *t == name && *x == b.name);
    println!("{}/{name}", host(b));
    println!("  {}, {}", if *online { "online" } else { "offline" }, if here { "registered on this machine" } else { "registered on another machine" });
    println!("  owner: {}\n", b.person);
    println!("  {:<8} {:<20} {:<13} LISTENS HERE AT", "SERVICE", "TARGET", "PLAIN ACCESS");
    for (m, target) in *services {
        let listens = match (b.name, name.as_str(), *m) {
            ("work", "desk", "db") => "127.0.0.1:5432, saved: listening, no session",
            ("home", "nas", "files") => if shape_g() { "127.0.0.1:4450, saved: sign-in needed (`zae-tunnel auth login`)" } else { "127.0.0.1:4450, saved: sign-in needed (`zae-tunnel login`)" },
            _ => "-",
        };
        println!("  {:<8} {:<20} {:<13} {}", m, target, if here { "off" } else { "?" }, listens);
    }
    if here {
        println!("\n  Its owner may expose from elsewhere: localhost:8080, localhost:9000   (`allow`, `disallow`)");
    } else {
        println!("\n  (plain access, and what may be exposed from elsewhere, are known at its box alone)");
    }
}

