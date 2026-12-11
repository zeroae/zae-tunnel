//! The ports that the tests take for listeners.

use std::{
    collections::BTreeSet,
    hash::{BuildHasher, RandomState},
    net::TcpListener,
    sync::{Mutex, PoisonError},
};

/// The lowest port that a system gives a socket asking for any port: Linux's default
/// ephemeral range starts there (`net.ipv4.ip_local_port_range`, 32768 to 60999), and
/// macOS's and Windows's at 49152.
pub const FIRST_HANDED_OUT: u16 = 32768;

/// The lowest port a test takes, above those that services of a machine are known by.
const LOWEST: u16 = 10_000;

/// A port of this machine that nothing listens at now, for a listener of a test's. It is
/// drawn at random below [`FIRST_HANDED_OUT`], so no socket that asks the system for any
/// port is given it, and never twice in one run of a test program, so no other test is:
/// a port that a test's agent closed stays closed but for that agent (#324). A test of
/// another program that runs meanwhile draws it too only by chance.
pub fn free_port() -> u16 {
    static GIVEN: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
    let mut given = GIVEN.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        // Each `RandomState` has keys of its own, so what it makes of nothing is a draw.
        let drawn = RandomState::new().hash_one(());
        let port = LOWEST + (drawn % u64::from(FIRST_HANDED_OUT - LOWEST)) as u16;
        // One that something listens at, or that the system keeps for itself, is drawn again.
        if !given.contains(&port) && TcpListener::bind(("127.0.0.1", port)).is_ok() {
            given.insert(port);
            return port;
        }
    }
}
