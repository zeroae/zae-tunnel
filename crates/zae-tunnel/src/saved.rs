//! Saved listeners: the listeners that a machine keeps, and that its agent opens whenever it
//! runs (ADR-0001-006, decision 7; spec #151, decision 27). Each is a record in `listeners.json`
//! in the configuration folder. `connect --save` and `disconnect` change it while they hold
//! `listeners.lock`, as a command changes a device's list of services, and the agent reads
//! it at each look.

use std::{
    fs::{self, File, TryLockError},
    io,
    net::{IpAddr, SocketAddr},
    num::NonZeroU64,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use zae_tunnel_native::files::{Draft, private_folder};

use crate::{name, plain};

const LISTENERS: &str = "listeners.json";
const LOCK: &str = "listeners.lock";

/// A saved listener.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    /// The tunnel's broker, by the URL that it is known by here.
    pub broker: String,
    pub tunnel: String,
    pub service: String,
    pub address: IpAddr,
    pub port: u16,
    /// The most bytes a second that its session sends to the tunnel's device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_cap: Option<NonZeroU64>,
}

/// What the file holds. A part that a later release adds is a key of its own.
#[derive(Default, Serialize, Deserialize)]
struct Kept {
    listeners: Vec<Saved>,
}

impl Saved {
    pub fn local_addr(&self) -> SocketAddr {
        SocketAddr::new(self.address, self.port)
    }

    /// Its tunnel's full name.
    pub fn full_name(&self) -> String {
        name::full(&self.broker, &self.tunnel)
    }

    /// Whether it listens where another would: at the same port of the same address, or of
    /// every address of the machine, which holds each of them.
    pub fn overlaps(&self, other: &Saved) -> bool {
        self.port == other.port
            && (self.address == other.address
                || self.address.is_unspecified()
                || other.address.is_unspecified())
    }

    /// What `agent status` says of it, after its address.
    pub fn said(&self) -> String {
        let cap = match self.rate_cap {
            Some(cap) => format!(", at most {cap} bytes a second"),
            None => String::new(),
        };
        format!(
            "{}  {} of {}{cap}",
            self.local_addr(),
            plain(&self.service),
            self.full_name()
        )
    }
}

/// The saved listeners, as they are now.
pub fn read(folder: &Path) -> Result<Vec<Saved>, String> {
    let _lock = lock(folder).ok().inspect(|lock| {
        // Without it what is read is still whole, where the system has none.
        let _ = lock.lock_shared();
    });
    read_file(folder)
}

/// The saved listeners as they are now, with no wait: `None` while they are being changed.
pub fn look(folder: &Path) -> Option<Result<Vec<Saved>, String>> {
    let _lock = match lock(folder) {
        Ok(lock) => match lock.try_lock_shared() {
            Err(TryLockError::WouldBlock) => return None,
            Ok(()) | Err(TryLockError::Error(_)) => Some(lock),
        },
        Err(_) => None,
    };
    Some(read_file(folder))
}

/// Changes the saved listeners, while no other program does. Nothing is written where
/// `change` refuses.
pub fn change<T>(
    folder: &Path,
    change: impl FnOnce(&mut Vec<Saved>) -> Result<T, String>,
) -> Result<T, String> {
    private_folder(folder).map_err(failed(folder))?;
    let mut options = File::options();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = folder.join(LOCK);
    let lock = options.open(&file).map_err(failed(&file))?;
    lock.lock().map_err(failed(&file))?;
    let changed = (|| {
        let mut kept = Kept {
            listeners: read_file(folder)?,
        };
        let changed = change(&mut kept.listeners)?;
        let text = serde_json::to_vec_pretty(&kept).expect("its keys are text");
        let file = folder.join(LISTENERS);
        let written = Draft::new(folder).and_then(|mut draft| {
            draft.write(&text)?;
            draft.keep(&file)
        });
        written.map_err(failed(&file))?;
        Ok(changed)
    })();
    let _ = lock.unlock();
    changed
}

/// The file that whoever reads holds, so that nobody changes the list meanwhile. It is
/// there once there was a change.
fn lock(folder: &Path) -> io::Result<File> {
    File::open(folder.join(LOCK))
}

fn read_file(folder: &Path) -> Result<Vec<Saved>, String> {
    let file = folder.join(LISTENERS);
    let text = match fs::read(&file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        text => text.map_err(failed(&file))?,
    };
    let kept: Result<Kept, _> = serde_json::from_slice(&text);
    let why = |error: serde_json::Error| {
        format!(
            "{}: not a list of saved listeners of this release: {}",
            shown(&file),
            plain(&error.to_string())
        )
    };
    Ok(kept.map_err(why)?.listeners)
}

fn shown(path: &Path) -> String {
    plain(&path.to_string_lossy())
}

fn failed(path: &Path) -> impl Fn(io::Error) -> String {
    let path: PathBuf = path.into();
    move |error| format!("{}: {error}", shown(&path))
}
