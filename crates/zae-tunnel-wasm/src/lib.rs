//! The core as WebAssembly, for the npm package's driver (ADR-0001-004).
//!
//! It is a plain module, with no glue generated for it: its functions take and give
//! numbers, and bytes through two buffers. The driver writes what it gives into the
//! input buffer ([`zt_buffer`]) and reads what it is given from the output buffer
//! ([`zt_output`], [`zt_output_len`]), which the next call replaces. Whatever is not
//! bytes is JSON.
//!
//! The binding gives the core its randomness: the module imports `zae.random`, which
//! fills so many bytes at an address from `crypto.getRandomValues`. It gives the real
//! time too, as a number of Unix milliseconds with each call that needs it. An app's
//! author supplies neither.
//!
//! A core is in the client's role, as the package's is, or in the agent's, as a test
//! of the package has at the other end of its sessions.
//!
//! Above a stream of a core, the module has HTTP/1.1 and WebSocket in the client's
//! role ([`http`]), for the package's `fetch` and `WebSocket` stand-ins.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
    num::NonZeroU64,
};

use bytes::Bytes;
use data_encoding::BASE64URL_NOPAD;
use serde_json::{Value, json};
use zae_tunnel_core::{
    Backoff, UnixMillis, WrongClock,
    grant::{Grant, Keys, PublicKey},
    session::{self, Frame},
    tunnel::{
        self, CallError, Event, Input, Output, PROTOCOLS, Read, Role, SecretKey, Settings,
        StreamId, Tunnel,
    },
};
use zae_tunnel_types::{ServiceName, Tunnel as Listed, TunnelName};

pub mod http;

/// What the core's `upstream/aws-client/version.txt` pins: the version of AWS's client
/// that the session layer was last checked against, and reports as its own, as the Rust
/// client's does.
const VERSION: &str = zae_tunnel_core::AWS_CLIENT_VERSION;

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "zae")]
unsafe extern "C" {
    #[link_name = "random"]
    fn fill(bytes: *mut u8, length: usize);
}

/// The binding's randomness.
#[cfg(target_arch = "wasm32")]
fn random(bytes: &mut [u8]) {
    // SAFETY: the binding writes `length` bytes at the address, and nothing else.
    unsafe { fill(bytes.as_mut_ptr(), bytes.len()) }
}

/// There is none but the binding's, which only WebAssembly has.
#[cfg(not(target_arch = "wasm32"))]
fn random(_: &mut [u8]) {
    unimplemented!("the core's randomness is the binding's, in WebAssembly")
}

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// The input buffer, with room for so many bytes, for the next call.
#[unsafe(no_mangle)]
pub extern "C" fn zt_buffer(length: usize) -> *mut u8 {
    INPUT.with_borrow_mut(|input| {
        input.clear();
        input.resize(length, 0);
        input.as_mut_ptr()
    })
}

/// Where the output buffer is.
#[unsafe(no_mangle)]
pub extern "C" fn zt_output() -> *const u8 {
    OUTPUT.with_borrow(|output| output.as_ptr())
}

/// How many bytes the output buffer holds.
#[unsafe(no_mangle)]
pub extern "C" fn zt_output_len() -> usize {
    OUTPUT.with_borrow(Vec::len)
}

/// The first bytes of the input buffer.
fn input(length: usize) -> Vec<u8> {
    INPUT.with_borrow(|input| input[..length.min(input.len())].to_vec())
}

fn output(bytes: &[u8]) {
    OUTPUT.with_borrow_mut(|output| {
        output.clear();
        output.extend_from_slice(bytes);
    });
}

fn output_json(value: &Value) {
    output(value.to_string().as_bytes());
}

/// The input buffer as text, or nothing.
fn text(length: usize) -> Option<String> {
    String::from_utf8(input(length)).ok()
}

fn json_input(length: usize) -> Option<Value> {
    serde_json::from_slice(&input(length)).ok()
}

/// The time the driver passed, from `Date.now`, as a core takes it: refused where it is
/// before the earliest that a clock that is right reads, naming the clock.
fn clock(now: f64) -> Result<UnixMillis, WrongClock> {
    // A number that is not finite, or under zero, is no `u64`, and is refused.
    let millis = (now.is_finite() && now >= 0.0).then_some(now as u64);
    millis
        .and_then(UnixMillis::of_clock)
        .ok_or_else(|| WrongClock::new("Date.now", now))
}

/// The time the driver passed, as a core takes it, once [`clock`] let its session start.
/// Where the clock reads wrong since, it is [`UnixMillis::EARLIEST`], which a core takes
/// as a step backwards, as ADR-0001-004 decides: no time passes, and its date stays where it
/// was.
fn at(now: f64) -> UnixMillis {
    clock(now).unwrap_or(UnixMillis::EARLIEST)
}

/// A core, and the numbers its driver knows its streams by.
pub struct Core {
    tunnel: Tunnel<fn(&mut [u8])>,
    numbers: BTreeMap<StreamId, u32>,
    streams: HashMap<u32, StreamId>,
    next: u32,
    /// Until when the last poll said to wait, in Unix milliseconds, or -1.
    until: f64,
}

impl Core {
    fn new(role: Role) -> Box<Core> {
        Box::new(Core {
            tunnel: Tunnel::new(role, Settings::default(), random),
            numbers: BTreeMap::new(),
            streams: HashMap::new(),
            next: 0,
            until: -1.0,
        })
    }

    fn number(&mut self, stream: StreamId) -> u32 {
        if let Some(number) = self.numbers.get(&stream) {
            return *number;
        }
        let number = self.next;
        // So that it is never negative as an `i32`.
        self.next = self.next.wrapping_add(1) & 0x7fff_ffff;
        self.numbers.insert(stream, number);
        self.streams.insert(number, stream);
        number
    }

    fn stream(&self, number: u32) -> Option<StreamId> {
        self.streams.get(&number).copied()
    }

    fn event(&mut self, event: Event) -> Value {
        match event {
            Event::Open { peer_version } => json!({"type": "open", "peer_version": peer_version}),
            Event::GrantKeysNeeded => json!({"type": "grant_keys_needed"}),
            Event::Opened { stream, service } => {
                json!({"type": "opened", "stream": self.number(stream), "service": service})
            }
            Event::GrantNeeded { service } => json!({"type": "grant_needed", "service": service}),
            Event::Granted { service } => json!({"type": "granted", "service": service}),
            Event::GrantRefused { service, reason } => {
                json!({"type": "grant_refused", "service": service, "reason": reason})
            }
            Event::Readable(stream) => json!({"type": "readable", "stream": self.number(stream)}),
            Event::Writable(stream) => json!({"type": "writable", "stream": self.number(stream)}),
            Event::Reset(stream) => json!({"type": "reset", "stream": self.number(stream)}),
            Event::Refused { stream, reason } => {
                json!({"type": "refused", "stream": self.number(stream), "reason": reason})
            }
            Event::SessionLost { stream, error } => {
                let stream = self.number(stream);
                json!({"type": "session_lost", "stream": stream, "why": error.to_string()})
            }
            Event::Reconnect => json!({"type": "reconnect"}),
            Event::Ended(error) => ended(&error),
        }
    }
}

/// Why the channel ended, with the name that a client's error has for it.
fn ended(error: &tunnel::Error) -> Value {
    let (name, refusal) = match error {
        tunnel::Error::Refused(reason) => ("refused", Some(*reason)),
        // AWS takes a session for a device that has just gone, and no agent is there.
        tunnel::Error::Session(session::Error::HandshakeTimedOut) | tunnel::Error::TimedOut => {
            ("tunnel offline", None)
        }
        tunnel::Error::UnusableGrant => ("broker unreachable", None),
        tunnel::Error::Closed => ("closed", None),
        _ => ("session lost", None),
    };
    json!({"type": "ended", "name": name, "reason": refusal, "why": error.to_string()})
}

fn call_error(error: CallError) -> &'static str {
    match error {
        CallError::NoChannel => "no_channel",
        CallError::NoStream => "no_stream",
        CallError::Finished => "finished",
        CallError::TooManyStreams => "too_many_streams",
        CallError::NotTheClient => "not_the_client",
        CallError::NotTheAgent => "not_the_agent",
        CallError::ServiceName => "service_name",
        CallError::UnusableGrant => "unusable_grant",
        CallError::Unsupported => "unsupported",
        CallError::TooManyGrants => "too_many_grants",
    }
}

/// Says why a call failed, and that it did.
fn failed(error: CallError) -> i32 {
    output_json(&json!({"error": call_error(error), "why": error.to_string()}));
    -1
}

/// # Safety
///
/// `core` is one that [`zt_client`] or [`zt_agent`] made and [`zt_free`] did not free,
/// as for every function that takes one.
unsafe fn core<'a>(core: *mut Core) -> &'a mut Core {
    // SAFETY: as the caller promises.
    unsafe { &mut *core }
}

/// A core in the client's role, which makes its key for the session at once. Null where
/// the time the driver passed is refused, and why in the output buffer: a client starts
/// no session with such a clock.
#[unsafe(no_mangle)]
pub extern "C" fn zt_client(now: f64) -> *mut Core {
    if zt_clock(now) == 0 {
        return std::ptr::null_mut();
    }
    let version = VERSION.into();
    Box::into_raw(Core::new(Role::Client { version }))
}

/// Whether the time the driver passed is one a core takes: 1, or 0 with why in the
/// output buffer. A client asks before it waits for its turn to start a session.
#[unsafe(no_mangle)]
pub extern "C" fn zt_clock(now: f64) -> i32 {
    match clock(now) {
        Ok(_) => 1,
        Err(wrong) => {
            output(wrong.to_string().as_bytes());
            0
        }
    }
}

/// A core in the agent's role, as JSON in the input buffer describes it: `version`,
/// `instance_id`, `session_id`, `tunnel`, `key` (its 32 bytes, base64url), `grant_keys`
/// (a JWK set), `services` (their names), `properties`, and `protocols`, the names of the
/// encryption protocols that its tunnel accepts, the one it prefers first, as its device
/// requires of them (ADR-0003-001, decision 9): every one the core speaks where there is none.
/// Null where that is not so, and
/// null, with why in the output buffer, where the time the driver passed is refused: an
/// agent serves no session with such a clock.
#[unsafe(no_mangle)]
pub extern "C" fn zt_agent(now: f64, length: usize) -> *mut Core {
    if zt_clock(now) == 0 {
        return std::ptr::null_mut();
    }
    let Some(role) = json_input(length).and_then(|it| agent(&it)) else {
        return std::ptr::null_mut();
    };
    Box::into_raw(Core::new(role))
}

fn agent(config: &Value) -> Option<Role> {
    let text = |name: &str| config.get(name)?.as_str().map(str::to_owned);
    let key = BASE64URL_NOPAD.decode(text("key")?.as_bytes()).ok()?;
    let grant_keys = Keys::read(config.get("grant_keys")?.to_string().as_bytes())?;
    let names = config.get("services")?.as_array()?.iter();
    let services: Option<BTreeSet<_>> = names.map(|it| it.as_str().map(str::to_owned)).collect();
    let properties = config.get("properties").and_then(Value::as_object);
    let properties = properties.into_iter().flatten();
    let properties =
        properties.filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())));
    Some(Role::Agent {
        version: text("version")?,
        instance_id: text("instance_id")?,
        session_id: text("session_id")?,
        properties: properties.collect(),
        tunnel: text("tunnel")?,
        key: SecretKey::new(key.try_into().ok()?),
        grant_keys,
        services: services?,
        protocols: match config.get("protocols") {
            Some(protocols) => serde_json::from_value(protocols.clone()).ok()?,
            None => PROTOCOLS.to_vec(),
        },
    })
}

/// Frees a core.
///
/// # Safety
///
/// See [`core`]; it is not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_free(core: *mut Core) {
    // SAFETY: as the caller promises.
    drop(unsafe { Box::from_raw(core) });
}

/// What the driver knows, of a kind, with what goes with it in the input buffer:
///
/// 0. A WebSocket to the session is open; its token.
/// 1. The WebSocket closed, or none could be opened.
/// 2. The session is gone.
/// 3. A message came in over the WebSocket; its bytes.
/// 4. The broker's grant, with the tunnel's key: `{"grant", "tunnel_key"}`.
/// 5. The broker's keys: a JWK set.
/// 6. The services that an agent's tunnel has now: their names.
/// 7. The rate cap from now on, in bytes a second, or null.
///
/// 0 where it was taken, and -1 where what goes with it cannot be read.
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_handle(core: *mut Core, now: f64, kind: u32, length: usize) -> i32 {
    // SAFETY: as the caller promises.
    let core = unsafe { self::core(core) };
    let now = at(now);
    let tunnel = &mut core.tunnel;
    match kind {
        0 => match text(length) {
            Some(token) => tunnel.handle(now, Input::Connected { token: &token }),
            None => return -1,
        },
        1 => tunnel.handle(now, Input::Disconnected),
        2 => tunnel.handle(now, Input::Lost),
        3 => tunnel.handle(now, Input::Message(Bytes::from(input(length)))),
        4 => {
            let given = json_input(length);
            let grant = given.as_ref().and_then(|it| it.get("grant")?.as_str());
            let key = given.as_ref().and_then(|it| it.get("tunnel_key"));
            let key = key.and_then(|it| serde_json::from_value::<PublicKey>(it.clone()).ok());
            let (Some(grant), Some(tunnel_key)) = (grant, key) else {
                return -1;
            };
            tunnel.handle(now, Input::Grant { grant, tunnel_key });
        }
        5 => match Keys::read(&input(length)) {
            Some(keys) => tunnel.handle(now, Input::GrantKeys(keys)),
            None => return -1,
        },
        6 => {
            let names = serde_json::from_slice::<BTreeSet<String>>(&input(length));
            match names {
                Ok(names) => tunnel.handle(now, Input::Services(names)),
                Err(_) => return -1,
            }
        }
        7 => {
            let cap = serde_json::from_slice::<Option<u64>>(&input(length));
            match cap {
                Ok(cap) => tunnel.handle(now, Input::RateCap(cap.and_then(NonZeroU64::new))),
                Err(_) => return -1,
            }
        }
        _ => return -1,
    }
    0
}

/// What comes out next: 0 to wait, until what [`zt_until`] says; 1 a text frame to send
/// and 2 a binary one, in the output buffer; 3 an event, as JSON in it.
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_poll(core: *mut Core, now: f64) -> i32 {
    // SAFETY: as the caller promises.
    let core = unsafe { self::core(core) };
    match core.tunnel.poll(at(now)) {
        Output::Send(Frame::Text(text)) => {
            output(text.as_bytes());
            1
        }
        Output::Send(Frame::Binary(bytes)) => {
            output(&bytes);
            2
        }
        Output::Event(event) => {
            let event = core.event(event);
            output_json(&event);
            3
        }
        Output::Wait(until) => {
            core.until = until.map_or(-1.0, |until| until.get() as f64);
            0
        }
    }
}

/// Until when the last poll said to wait, in Unix milliseconds: -1 for until there is
/// input.
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_until(core: *mut Core) -> f64 {
    // SAFETY: as the caller promises.
    unsafe { self::core(core) }.until
}

/// The key the client's core made for the session, as a JWK in the output buffer.
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_client_key(core: *mut Core) -> i32 {
    // SAFETY: as the caller promises.
    let core = unsafe { self::core(core) };
    match core.tunnel.client_key() {
        Some(key) => {
            output_json(&json!(key));
            0
        }
        None => -1,
    }
}

/// 1 where the other end has not been heard for so long that the session is taken to be
/// gone, as [`Tunnel::is_away`] says.
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_is_away(core: *mut Core, now: f64) -> i32 {
    // SAFETY: as the caller promises.
    let core = unsafe { self::core(core) };
    core.tunnel.is_away(at(now)).into()
}

/// 1 where the other end has all that this one was given to send.
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_is_delivered(core: *mut Core) -> i32 {
    // SAFETY: as the caller promises.
    i32::from(unsafe { self::core(core) }.tunnel.is_delivered())
}

/// 1 where the agent holds a grant for the service named in the input buffer.
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_holds_grant(core: *mut Core, now: f64, length: usize) -> i32 {
    // SAFETY: as the caller promises.
    let core = unsafe { self::core(core) };
    let service = text(length).unwrap_or_default();
    i32::from(core.tunnel.holds_grant(at(now), &service))
}

/// Sends the agent the further grant in the input buffer. -1 where the core did not
/// take it, and why as JSON in the output buffer.
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_further_grant(core: *mut Core, now: f64, length: usize) -> i32 {
    // SAFETY: as the caller promises.
    let core = unsafe { self::core(core) };
    let grant = text(length).unwrap_or_default();
    match core.tunnel.further_grant(at(now), &grant) {
        Ok(()) => 0,
        Err(error) => failed(error),
    }
}

/// Opens a stream to the service named in the input buffer, and gives its number. -1
/// where it was not, and why as JSON in the output buffer.
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_open(core: *mut Core, now: f64, length: usize) -> i32 {
    // SAFETY: as the caller promises.
    let core = unsafe { self::core(core) };
    let service = text(length).unwrap_or_default();
    match core.tunnel.open(at(now), &service) {
        Ok(stream) => core.number(stream) as i32,
        Err(error) => failed(error),
    }
}

/// Writes what fits of the input buffer to a stream, and says how much that was. -1
/// where it failed, as for [`zt_open`].
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_write(core: *mut Core, now: f64, stream: u32, length: usize) -> i32 {
    // SAFETY: as the caller promises.
    let core = unsafe { self::core(core) };
    let Some(id) = core.stream(stream) else {
        return failed(CallError::NoStream);
    };
    let bytes = input(length);
    match core.tunnel.write(at(now), id, &bytes) {
        Ok(taken) => i32::try_from(taken).unwrap_or(i32::MAX),
        Err(error) => failed(error),
    }
}

/// Reads up to so many bytes of a stream into the output buffer, and says how many: -2
/// for none until more comes in, -3 for none and no more to come, and -1 where it
/// failed, as for [`zt_open`].
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_read(core: *mut Core, now: f64, stream: u32, most: usize) -> i32 {
    // SAFETY: as the caller promises.
    let core = unsafe { self::core(core) };
    let Some(id) = core.stream(stream) else {
        return failed(CallError::NoStream);
    };
    let mut buffer = vec![0; most.max(1)];
    match core.tunnel.read(at(now), id, &mut buffer) {
        Ok(Read::Bytes(count)) => {
            output(&buffer[..count]);
            i32::try_from(count).unwrap_or(i32::MAX)
        }
        Ok(Read::Waiting) => -2,
        Ok(Read::Ended) => -3,
        Err(error) => failed(error),
    }
}

/// Ends what this end sends on a stream. -1 where it failed, as for [`zt_open`].
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_finish(core: *mut Core, now: f64, stream: u32) -> i32 {
    // SAFETY: as the caller promises.
    let core = unsafe { self::core(core) };
    let Some(id) = core.stream(stream) else {
        return failed(CallError::NoStream);
    };
    match core.tunnel.finish(at(now), id) {
        Ok(()) => 0,
        Err(error) => failed(error),
    }
}

/// Ends a stream at once at both ends.
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_reset(core: *mut Core, now: f64, stream: u32) {
    // SAFETY: as the caller promises.
    let core = unsafe { self::core(core) };
    if let Some(id) = core.stream(stream) {
        core.tunnel.reset(at(now), id);
    }
}

/// Forgets the number of a stream that the driver is done with.
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_forget(core: *mut Core, stream: u32) {
    // SAFETY: as the caller promises.
    let core = unsafe { self::core(core) };
    if let Some(id) = core.streams.remove(&stream) {
        core.numbers.remove(&id);
    }
}

/// Ends the session, in the client's role.
///
/// # Safety
///
/// See [`core`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_close(core: *mut Core, now: f64) {
    // SAFETY: as the caller promises.
    unsafe { self::core(core) }.tunnel.close(at(now));
}

/// What a client's core can encrypt with, as JSON in the output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn zt_protocols() {
    output_json(&json!(PROTOCOLS));
}

/// How a session is encrypted, by the grant in the input buffer that the client's core
/// built its handshake for, as the Rust client reads it: `{"protocol", "hybrid"}` in the
/// output buffer, its encryption protocol's name and whether it has a hybrid key
/// exchange. -1 where the grant cannot be read.
#[unsafe(no_mangle)]
pub extern "C" fn zt_encryption(length: usize) -> i32 {
    let Some(grant) = text(length).and_then(|grant| Grant::read_unchecked(&grant)) else {
        return -1;
    };
    let protocol = grant.protocol;
    output_json(&json!({"protocol": protocol.name(), "hybrid": protocol.is_hybrid()}));
    0
}

/// Checks the names of a tunnel and a service, as JSON in the input buffer:
/// `[tunnel, service]`. -1 where one is no name, and why in the output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn zt_target(length: usize) -> i32 {
    let names = serde_json::from_slice::<(String, String)>(&input(length));
    let Ok((tunnel, service)) = names else {
        output(b"no names");
        return -1;
    };
    if let Err(error) = tunnel.parse::<TunnelName>() {
        output(format!("{tunnel:?}: {error}").as_bytes());
        return -1;
    }
    if let Err(error) = service.parse::<ServiceName>() {
        output(format!("{service:?}: {error}").as_bytes());
        return -1;
    }
    0
}

/// Reads the broker's list of tunnels in the input buffer, as the Rust client does: a
/// service that is none of this release's is passed over. The list goes in the output
/// buffer, each tunnel `{"name", "code_expires_in", "services": [{"name", "host",
/// "port"}]}`. -1 where it is no list, and why in the output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn zt_tunnels(length: usize) -> i32 {
    #[derive(serde::Deserialize)]
    struct Listing {
        tunnels: Vec<Listed>,
    }
    match serde_json::from_slice::<Listing>(&input(length)) {
        Ok(Listing { tunnels }) => {
            output_json(&json!(tunnels));
            0
        }
        Err(error) => {
            output(error.to_string().as_bytes());
            -1
        }
    }
}

/// How long to wait before another session to a tunnel is started, as the core's
/// [`Backoff`] says. One for each tunnel, which outlives its sessions.
#[unsafe(no_mangle)]
pub extern "C" fn zt_backoff() -> *mut Backoff {
    Box::into_raw(Box::default())
}

/// # Safety
///
/// `backoff` is one that [`zt_backoff`] made and that is not freed.
unsafe fn backoff<'a>(backoff: *mut Backoff) -> &'a mut Backoff {
    // SAFETY: as the caller promises.
    unsafe { &mut *backoff }
}

/// When another session may be started, in Unix milliseconds: -1 for now.
///
/// # Safety
///
/// See [`backoff`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_backoff_next(backoff: *mut Backoff, now: f64) -> f64 {
    // SAFETY: as the caller promises.
    let next = unsafe { self::backoff(backoff) }.next(at(now));
    next.map_or(-1.0, |next| next.get() as f64)
}

/// A session opened.
///
/// # Safety
///
/// See [`backoff`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_backoff_opened(backoff: *mut Backoff, now: f64) {
    // SAFETY: as the caller promises.
    unsafe { self::backoff(backoff) }.opened(at(now));
}

/// A session ended, or could not be started.
///
/// # Safety
///
/// See [`backoff`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_backoff_ended(backoff: *mut Backoff, now: f64) {
    // SAFETY: as the caller promises.
    unsafe { self::backoff(backoff) }.ended(at(now));
}

/// Frees a [`Backoff`].
///
/// # Safety
///
/// See [`backoff`]; it is not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zt_backoff_free(backoff: *mut Backoff) {
    // SAFETY: as the caller promises.
    drop(unsafe { Box::from_raw(backoff) });
}
