//! PROTOTYPE (#473). What the two edges share: the checks, in functions of `http` types, so
//! that neither edge's HTTP library is involved in deciding. No HTTP is parsed here. Each edge
//! reads a request with its library, hands the head to `Edge::check`, and acts on the verdict.
mod stream;
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::Mutex,
    time::Duration,
};

use bytes::Bytes;
use http::{HeaderMap, HeaderName, HeaderValue, header};
pub use stream::{Guarded, Tunnel};
pub use tokio_util::sync::CancellationToken;

pub const COOKIE: &str = "__Host-zae";
pub const PREFIX: &str = "/.zae-tunnel/";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Audience {
    SelfOnly,
    All,
}

pub struct Service {
    pub name: String,
    pub audience: Audience,
}

/// What the edge answers itself.
pub struct Local {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Bytes,
}

fn local(status: u16, text: &str) -> Local {
    Local { status, headers: vec![("content-type", "text/plain".into())], body: Bytes::from(format!("{text}\n")) }
}

pub struct Forward {
    pub service: String,
    pub cancel: CancellationToken,
    /// The session's number, or 0 where there is none.
    pub session: u64,
    pub peer: IpAddr,
    pub host: String,
    /// The value of `Upgrade`, where the visitor asked for one.
    pub upgrade: Option<HeaderValue>,
}

pub enum Verdict {
    Local(Local),
    /// The sign-in host's form was posted: give `Edge::sign_in` the body.
    SignIn,
    Forward(Forward),
}

pub struct Head<'a> {
    pub method: &'a str,
    pub authority: Option<&'a str>,
    pub target: &'a str,
    pub headers: &'a HeaderMap,
    pub peer: IpAddr,
}

struct Session {
    owner: String,
    cancel: CancellationToken,
}

#[derive(Default)]
struct Tables {
    next: u64,
    sessions: HashMap<u64, Session>,
    /// cookie value -> (session, public host): a cookie is good at one name alone
    keys: HashMap<String, (u64, String)>,
    /// one-time code -> cookie value
    codes: HashMap<String, (String, String)>,
}

impl std::fmt::Debug for Edge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Edge")
    }
}

pub struct Edge {
    pub hosts: HashMap<String, Service>,
    pub signin: String,
    /// What follows the host in a public address: `:8443`, or nothing.
    pub port: String,
    pub tunnel: Tunnel,
    tables: Mutex<Tables>,
    /// Guards of ours, for what a library lets through: the size of the head, a Content-Length
    /// that is not plain digits, a control character in the target. Off unless EDGE_OWN=1.
    own: bool,
}

fn random_hex() -> String {
    let mut bytes = [0u8; 16];
    zae_tunnel_native::driver::random(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The host of a `Host` value or an authority: lower case, no port.
fn bare(host: &str) -> String {
    let host = host.to_ascii_lowercase();
    match host.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => h.to_owned(),
        _ => host,
    }
}

impl Edge {
    pub fn new(hosts: HashMap<String, Service>, signin: String, port: String, tunnel: Tunnel) -> Edge {
        Edge { hosts, signin, port, tunnel, tables: Mutex::default(), own: std::env::var("EDGE_OWN").is_ok_and(|v| v == "1") }
    }

    /// A session, as the sign-in makes one, and a cookie of it for a public name.
    pub fn mint(&self, owner: &str, host: &str) -> (u64, String) {
        let mut t = self.tables.lock().unwrap();
        t.next += 1;
        let id = t.next;
        t.sessions.insert(id, Session { owner: owner.into(), cancel: CancellationToken::new() });
        let key = random_hex();
        t.keys.insert(key.clone(), (id, host.into()));
        (id, key)
    }

    /// Ends a session: its cookies are good no more, and what it has open ends.
    pub fn end(&self, id: u64) -> bool {
        let mut t = self.tables.lock().unwrap();
        let t = &mut *t;
        t.keys.retain(|_, (s, _)| *s != id);
        let keys = &t.keys;
        t.codes.retain(|_, (k, _)| keys.contains_key(k));
        match t.sessions.remove(&id) {
            Some(s) => {
                s.cancel.cancel();
                true
            }
            None => false,
        }
    }

    /// Whether the guards of ours are on (`EDGE_OWN=1`).
    pub fn own(&self) -> bool {
        self.own
    }

    pub fn sessions(&self) -> Vec<(u64, String)> {
        self.tables.lock().unwrap().sessions.iter().map(|(i, s)| (*i, s.owner.clone())).collect()
    }

    fn signin_url(&self, to: &str, path: &str) -> String {
        let q: String = form_urlencoded::Serializer::new(String::new()).append_pair("to", to).append_pair("path", path).finish();
        format!("https://{}{}/?{q}", self.signin, self.port)
    }

    pub fn check(&self, head: &Head) -> Verdict {
        let h = head.headers;
        if self.own {
            if head.target.len() + h.iter().map(|(n, v)| n.as_str().len() + v.len() + 4).sum::<usize>() > 16 * 1024 {
                return Verdict::Local(local(431, "the head is too large"));
            }
            if h.get_all(header::CONTENT_LENGTH).iter().any(|v| v.is_empty() || !v.as_bytes().iter().all(u8::is_ascii_digit)) || h.get_all(header::CONTENT_LENGTH).iter().count() > 1 {
                return Verdict::Local(local(400, "bad Content-Length"));
            }
            if head.target.bytes().any(|b| b < 0x21 || b == 0x7f) {
                return Verdict::Local(local(400, "bad target"));
            }
        }
        if head.method == "CONNECT" {
            return Verdict::Local(local(405, "no tunnels through the edge"));
        }
        // exactly one Host, and an absolute-form target must agree with it
        let mut hosts = h.get_all(header::HOST).iter();
        let (Some(host), None) = (hosts.next(), hosts.next()) else { return Verdict::Local(local(400, "one Host, please")) };
        let Ok(host) = host.to_str() else { return Verdict::Local(local(400, "bad Host")) };
        let name = bare(host);
        if head.authority.is_some_and(|a| bare(a) != name) {
            return Verdict::Local(local(400, "the target and Host disagree"));
        }
        if name == self.signin {
            return self.signin_page(head);
        }
        let Some(service) = self.hosts.get(&name) else { return Verdict::Local(local(404, "no such public name")) };
        if head.target.starts_with(PREFIX) {
            return Verdict::Local(self.under_prefix(&name, head));
        }
        let cookie = match self.cookie(h) {
            Cookie::Doubled => return Verdict::Local(local(401, "two edge cookies")),
            c => c,
        };
        let (session_id, cancel) = match service.audience {
            Audience::All => (0, CancellationToken::new()),
            Audience::SelfOnly => {
                if let Some(refusal) = cross_site(&name, h) {
                    return Verdict::Local(local(403, refusal));
                }
                let session = match cookie {
                    Cookie::One(key) => {
                        let t = self.tables.lock().unwrap();
                        t.keys.get(&key).filter(|(_, at)| *at == name).and_then(|(s, _)| t.sessions.get(s).map(|x| (*s, x.cancel.clone())))
                    }
                    _ => None,
                };
                match session {
                    Some(c) => c,
                    None if page_load(head) => {
                        let to = self.signin_url(&name, head.target);
                        return Verdict::Local(Local { status: 303, headers: vec![("location", to)], body: Bytes::new() });
                    }
                    None => return Verdict::Local(local(401, "sign in")),
                }
            }
        };
        Verdict::Forward(Forward {
            service: service.name.clone(),
            cancel,
            session: session_id,
            peer: head.peer,
            host: host.to_owned(),
            upgrade: h.get(header::UPGRADE).cloned(),
        })
    }

    fn cookie(&self, h: &HeaderMap) -> Cookie {
        let mut found = None;
        for value in h.get_all(header::COOKIE) {
            for pair in value.to_str().unwrap_or("").split(';') {
                if let Some((n, v)) = pair.trim().split_once('=') {
                    if n == COOKIE {
                        if found.is_some() {
                            return Cookie::Doubled;
                        }
                        found = Some(v.to_owned());
                    }
                }
            }
        }
        found.map_or(Cookie::None, Cookie::One)
    }

    /// `/.zae-tunnel/callback?code=…&path=…` at a public name: the cookie is set here.
    fn under_prefix(&self, name: &str, head: &Head) -> Local {
        let Some(rest) = head.target.strip_prefix(&format!("{PREFIX}callback?")) else { return local(404, "nothing here") };
        let q: HashMap<_, _> = form_urlencoded::parse(rest.as_bytes()).into_owned().collect();
        let (Some(code), Some(path)) = (q.get("code"), q.get("path")) else { return local(400, "no code") };
        if !path.starts_with('/') || path.starts_with("//") || path.contains('\\') {
            return local(400, "bad path");
        }
        let key = self.tables.lock().unwrap().codes.remove(code).filter(|(_, at)| at == name).map(|(k, _)| k);
        let Some(key) = key else { return local(400, "bad code") };
        Local {
            status: 303,
            headers: vec![
                ("location", path.clone()),
                ("set-cookie", format!("{COOKIE}={key}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=86400")),
            ],
            body: Bytes::new(),
        }
    }

    fn signin_page(&self, head: &Head) -> Verdict {
        match (head.method, head.target.split('?').next().unwrap_or("")) {
            ("GET", "/") => {
                let q = head.target.split_once('?').map_or("", |(_, q)| q);
                let q: HashMap<_, _> = form_urlencoded::parse(q.as_bytes()).into_owned().collect();
                let (to, path) = (q.get("to").cloned().unwrap_or_default(), q.get("path").cloned().unwrap_or("/".into()));
                if !self.hosts.get(&to).is_some_and(|s| s.audience == Audience::SelfOnly) {
                    return Verdict::Local(local(400, "to where?"));
                }
                let esc = |s: &str| s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
                let page = format!(
                    "<!doctype html><title>sign in</title><form method=post action=/signin>\
                     <p>Sign in to {to}</p><input name=owner value=alice>\
                     <input type=hidden name=to value=\"{}\"><input type=hidden name=path value=\"{}\">\
                     <button>Sign in</button></form>\n",
                    esc(&to), esc(&path)
                );
                Verdict::Local(Local { status: 200, headers: vec![("content-type", "text/html".into())], body: page.into() })
            }
            ("POST", "/signin") => Verdict::SignIn,
            _ => Verdict::Local(local(404, "nothing here")),
        }
    }

    /// The form's body: makes the session and sends the browser back to the name with a code.
    pub fn sign_in(&self, body: &[u8]) -> Local {
        let f: HashMap<_, _> = form_urlencoded::parse(body).into_owned().collect();
        let (Some(owner), Some(to), Some(path)) = (f.get("owner"), f.get("to"), f.get("path")) else { return local(400, "incomplete") };
        if !self.hosts.get(to).is_some_and(|s| s.audience == Audience::SelfOnly) {
            return local(400, "to where?");
        }
        let (_, key) = self.mint(owner, to);
        let code = random_hex();
        self.tables.lock().unwrap().codes.insert(code.clone(), (key, to.clone()));
        let q = form_urlencoded::Serializer::new(String::new()).append_pair("code", &code).append_pair("path", path).finish();
        Local { status: 303, headers: vec![("location", format!("https://{to}{}{PREFIX}callback?{q}", self.port))], body: Bytes::new() }
    }
}

enum Cookie {
    None,
    One(String),
    Doubled,
}

/// A page load: the browser is going to the page, and a sign-in can lead back to it.
fn page_load(head: &Head) -> bool {
    let h = head.headers;
    if !matches!(head.method, "GET" | "HEAD") || h.contains_key(header::UPGRADE) {
        return false;
    }
    match h.get("sec-fetch-mode").and_then(|v| v.to_str().ok()) {
        Some(m) => m == "navigate" && h.get("sec-fetch-dest").and_then(|v| v.to_str().ok()).is_none_or(|d| d == "document"),
        None => h.get(header::ACCEPT).and_then(|v| v.to_str().ok()).is_some_and(|a| a.contains("text/html")),
    }
}

/// Whether a request to `name` comes from a page at another host. Following a link passes.
fn cross_site(name: &str, h: &HeaderMap) -> Option<&'static str> {
    let get = |n: &str| h.get(n).and_then(|v| v.to_str().ok());
    let navigating = get("sec-fetch-mode") == Some("navigate") && get("sec-fetch-dest") == Some("document");
    match get("sec-fetch-site") {
        Some("same-origin" | "none") => {}
        Some(_) if navigating => {}
        Some(_) => return Some("from another host's page"),
        None => {}
    }
    if let Some(origin) = h.get(header::ORIGIN) {
        let origin = origin.to_str().unwrap_or("");
        let host = origin.split_once("://").map_or("", |(_, h)| h);
        if origin == "null" || bare(host) != name {
            if !(navigating && get("sec-fetch-site").is_some_and(|s| s != "same-origin")) {
                return Some("from another host's page (Origin)");
            }
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq)]
pub enum Framing {
    /// The library frames the body again (hyper): drop what the visitor said of it.
    Drop,
    /// The library has already settled the framing in these headers (Pingora): keep them.
    Keep,
}

const HOP: [&str; 9] = [
    "connection", "keep-alive", "proxy-connection", "proxy-authenticate", "proxy-authorization", "te", "trailer",
    "upgrade", "expect",
];
const FORWARDED: [&str; 3] = ["x-forwarded-for", "x-forwarded-host", "x-forwarded-proto"];

fn named_by_connection(h: &HeaderMap) -> Vec<HeaderName> {
    h.get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|t| HeaderName::from_bytes(t.trim().as_bytes()).ok())
        .collect()
}

/// The headers for the app: less what is the hop's, what `Connection` names, what a visitor
/// said of forwarding and the edge's cookie; with the edge's own forwarding headers.
pub fn for_app(from: &HeaderMap, f: &Forward, framing: Framing) -> HeaderMap {
    let mut h = from.clone();
    let h = &mut h;
    let h: &mut HeaderMap = h;
    let named = named_by_connection(h);
    for n in named {
        // Host and the framing headers stay the edge's to decide, never the visitor's to name
        if n != header::HOST && n != header::CONTENT_LENGTH {
            h.remove(n);
        }
    }
    let upgrade = f.upgrade.clone().filter(|_| h.get_all(header::CONNECTION).iter().any(|v| v.as_bytes().eq_ignore_ascii_case(b"upgrade") || v.to_str().is_ok_and(|s| s.to_ascii_lowercase().contains("upgrade"))));
    for n in HOP.iter().chain(FORWARDED.iter()) {
        h.remove(*n);
    }
    if framing == Framing::Drop {
        h.remove(header::TRANSFER_ENCODING);
        h.remove(header::CONTENT_LENGTH);
    }
    // the edge's cookie never reaches the app
    let rest: Vec<String> = h
        .get_all(header::COOKIE)
        .iter()
        .flat_map(|v| v.to_str().unwrap_or("").split(';').map(|p| p.trim().to_owned()).collect::<Vec<_>>())
        .filter(|p| !p.is_empty() && p.split_once('=').is_none_or(|(n, _)| n != COOKIE))
        .collect();
    h.remove(header::COOKIE);
    if !rest.is_empty() {
        h.insert(header::COOKIE, rest.join("; ").parse().unwrap());
    }
    h.insert("x-forwarded-for", f.peer.to_string().parse().unwrap());
    h.insert("x-forwarded-proto", HeaderValue::from_static("https"));
    h.insert("x-forwarded-host", HeaderValue::from_str(&f.host).unwrap_or(HeaderValue::from_static("?")));
    if let Some(u) = upgrade {
        h.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
        h.insert(header::UPGRADE, u);
    }
    h.clone()
}

/// The app's response headers for the visitor: less the hop's own; and an app's `Set-Cookie`
/// loses the edge's name, and its `Domain`.
pub fn for_visitor(from: &HeaderMap, framing: Framing, upgraded: bool) -> HeaderMap {
    let mut h = from.clone();
    let h = &mut h;
    let named = named_by_connection(h);
    for n in named {
        h.remove(n);
    }
    let up = h.get(header::UPGRADE).cloned();
    for n in ["connection", "keep-alive", "proxy-connection", "te", "trailer", "upgrade"] {
        h.remove(n);
    }
    if framing == Framing::Drop {
        h.remove(header::TRANSFER_ENCODING);
        h.remove(header::CONTENT_LENGTH);
    }
    let cookies: Vec<HeaderValue> = h.get_all(header::SET_COOKIE).iter().cloned().collect();
    h.remove(header::SET_COOKIE);
    for c in cookies {
        let Ok(s) = c.to_str() else { continue };
        if s.split_once('=').is_some_and(|(n, _)| n.trim().trim_start_matches("__Host-") == COOKIE.trim_start_matches("__Host-")) {
            continue;
        }
        let parts: Vec<&str> = s.split(';').filter(|a| !a.trim().to_ascii_lowercase().starts_with("domain=")).collect();
        h.append(header::SET_COOKIE, parts.join(";").parse().unwrap());
    }
    if upgraded {
        h.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
        if let Some(u) = up {
            h.insert(header::UPGRADE, u);
        }
    }
    h.clone()
}

/// The edge's own timeouts, from the environment so that a test can make them short.
pub fn millis(name: &str, default: u64) -> Duration {
    Duration::from_millis(std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default))
}

/// The edge's arguments: `<broker> <token> <port> <host>=<service>:<self|all>... --signin <host>
/// --public-port <n>`; and a line protocol on standard input for the control calls.
pub fn parse_args() -> (String, String, u16, HashMap<String, Service>, String, String) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut hosts, mut signin, mut port) = (HashMap::new(), String::new(), String::new());
    let mut it = args[3..].iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--signin" => signin = it.next().unwrap().clone(),
            "--public-port" => port = format!(":{}", it.next().unwrap()),
            pair => {
                let (host, rest) = pair.split_once('=').unwrap();
                let (name, who) = rest.split_once(':').unwrap();
                let audience = if who == "all" { Audience::All } else { Audience::SelfOnly };
                hosts.insert(host.to_owned(), Service { name: name.to_owned(), audience });
            }
        }
    }
    (args[0].clone(), args[1].clone(), args[2].parse().unwrap(), hosts, signin, port)
}

/// Standard input: `mint <owner> <host>`, `end <id>`, `sessions`, `rss`. One line of answer each.
pub fn control(edge: std::sync::Arc<Edge>) {
    use std::io::BufRead;
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let line = line.unwrap();
            let w: Vec<&str> = line.split_whitespace().collect();
            let answer = match w.as_slice() {
                ["mint", owner, host] => {
                    let (id, key) = edge.mint(owner, host);
                    format!("{id} {key}")
                }
                ["end", id] => edge.end(id.parse().unwrap()).to_string(),
                ["sessions"] => format!("{:?}", edge.sessions()),
                _ => "?".into(),
            };
            println!("{answer}");
        }
    });
}
