//! The ports that the tests take for listeners.

use std::{
    collections::BTreeMap,
    fs::{self, File, TryLockError},
    hash::{BuildHasher, RandomState},
    net::{SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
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
/// port is given it, and [taken](take), so no other test is given it: a port that a test's
/// agent closed stays closed but for that agent (#324).
pub fn free_port() -> u16 {
    loop {
        // Each `RandomState` has keys of its own, so what it makes of nothing is a draw.
        let drawn = RandomState::new().hash_one(());
        let port = LOWEST + (drawn % u64::from(FIRST_HANDED_OUT - LOWEST)) as u16;
        if take(port) {
            return port;
        }
    }
}

/// Takes a port for this test program when no test program of the same user holds it and
/// nothing uses it, and holds it until the program ends, by a lock on a file of the port's
/// name: so a test of this program or of another, as a runner that runs each test in a
/// process of its own has, is not given it. Says whether it took it.
pub fn take(port: u16) -> bool {
    // The files are held, and their locks with them, until the program ends.
    static HELD: Mutex<BTreeMap<u16, File>> = Mutex::new(BTreeMap::new());
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    if held.contains_key(&port) {
        return false;
    }
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder().join(port.to_string()))
        .unwrap();
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return false,
        // A folder where nothing can be locked holds no port: the tests stop, and say why.
        Err(TryLockError::Error(error)) => panic!("port {port} cannot be held: {error}"),
    }
    if !unused(port) {
        return false;
    }
    held.insert(port, file);
    true
}

/// The folder of the files that hold ports: one per user, as another user's would not let
/// this one write. Where the system's temporary folder is shared, its name has the user's
/// number; Windows gives each user a temporary folder of their own.
fn folder() -> PathBuf {
    #[cfg(unix)]
    let name = format!(
        "zae-tunnel-test-ports-{}",
        rustix::process::getuid().as_raw()
    );
    #[cfg(not(unix))]
    let name = "zae-tunnel-test-ports";
    let folder = std::env::temp_dir().join(name);
    fs::create_dir_all(&folder).unwrap();
    folder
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
