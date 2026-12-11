//! The ports that the tests take for listeners.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    hash::{BuildHasher, RandomState},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{Mutex, PoisonError},
    time::Duration,
};

/// The lowest port that a system gives a socket asking for any port: Linux's default
/// ephemeral range starts there (`net.ipv4.ip_local_port_range`, 32768 to 60999), and
/// macOS's and Windows's at 49152.
pub const FIRST_HANDED_OUT: u16 = 32768;

/// The lowest port a test takes, above those that services of a machine are known by.
const LOWEST: u16 = 10_000;

/// A port of this machine that nothing listens at now, for a listener of a test's. It is
/// drawn at random below [`FIRST_HANDED_OUT`], so no socket that asks the system for any
/// port is given it, and held until this test program ends, in a file of the port's name
/// that this program has locked, so no other test is given it, in this program or in
/// another: a port that a test's agent closed stays closed but for that agent (#324).
pub fn free_port() -> u16 {
    // The files are held, and their locks with them, until the program ends.
    static HELD: Mutex<BTreeMap<u16, File>> = Mutex::new(BTreeMap::new());
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    let folder = std::env::temp_dir().join("zae-tunnel-test-ports");
    fs::create_dir_all(&folder).unwrap();
    loop {
        // Each `RandomState` has keys of its own, so what it makes of nothing is a draw.
        let drawn = RandomState::new().hash_one(());
        let port = LOWEST + (drawn % u64::from(FIRST_HANDED_OUT - LOWEST)) as u16;
        if held.contains_key(&port) {
            continue;
        }
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder.join(port.to_string()))
            .unwrap();
        // A port another program holds, or one in use, is drawn again.
        if file.try_lock().is_ok() && unused(port) {
            held.insert(port, file);
            return port;
        }
    }
}

/// Whether nothing listens at a port of this machine's loopback address, or keeps it. A
/// bind alone does not say: on macOS a socket that binds the loopback address beside a
/// listener of every address of the machine is let, so a connection must be refused too.
/// A connection not answered within the wait counts as refused, as Windows answers none
/// for a second or more, while a listener answers at once.
fn unused(port: u16) -> bool {
    let at = SocketAddr::from(([127, 0, 0, 1], port));
    TcpListener::bind(at).is_ok()
        && TcpStream::connect_timeout(&at, Duration::from_millis(25)).is_err()
}
