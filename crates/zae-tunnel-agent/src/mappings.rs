//! The mappings of a tunnel, which its box decides.

use std::{
    collections::BTreeSet,
    fmt,
    fs::{self, File, TryLockError},
    io,
    path::PathBuf,
    sync::{Mutex, MutexGuard, PoisonError},
};

use serde::{Deserialize, Serialize};
use zae_tunnel_native::files::Draft;
use zae_tunnel_types::{LocalTarget, Mappings, MappingsError};

use crate::error::words;

/// The file of a tunnel's mappings, in the tunnel's own folder.
const MAPPINGS: &str = "mappings.json";

/// What whoever reads or writes that file holds meanwhile.
const LOCK: &str = "mappings.lock";

/// The box's own list of a tunnel's mappings: the one that the tunnel is served by,
/// whatever the broker's copy says.
///
/// It is a file that only its user can read, and that nothing but a command on the box
/// writes.
#[derive(Debug)]
pub struct OwnList {
    folder: PathBuf,
    /// The last that was read.
    last: Mutex<Mappings>,
}

/// What the file holds.
#[derive(Serialize, Deserialize)]
struct Kept {
    mappings: Mappings,
}

/// Why a list is not read, or not changed.
#[derive(Debug)]
pub enum OwnListError {
    /// What is there is no list of mappings, and why.
    Unreadable(String),
    /// What is asked of it cannot be done.
    Refused(MappingsError),
    Files(io::Error),
}

impl OwnList {
    pub(crate) fn new(folder: PathBuf) -> OwnList {
        OwnList {
            folder,
            last: Mutex::default(),
        }
    }

    /// The list as it stands now. It is empty where none was made.
    pub fn read(&self) -> Result<Mappings, OwnListError> {
        let _lock = match self.lock() {
            Ok(lock) => {
                // Without it what is read is still whole, where the system has none.
                let _ = lock.lock_shared();
                Some(lock)
            }
            Err(_) => None,
        };
        self.read_locked()
    }

    /// Changes the list. The file is replaced at once, whole, and no other change comes
    /// between what is read of it and what is written.
    pub fn change<T>(
        &self,
        change: impl FnOnce(&mut Mappings) -> Result<T, MappingsError>,
    ) -> Result<T, OwnListError> {
        // It makes no folder, which is the tunnel's registration's.
        let mut options = File::options();
        options.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let lock = options.open(self.folder.join(LOCK));
        let lock = lock.map_err(OwnListError::Files)?;
        lock.lock().map_err(OwnListError::Files)?;

        let changed = self.change_locked(change);
        // To close it lets go of it only once every program that was started meanwhile
        // has closed its own, too.
        let _ = lock.unlock();
        changed
    }

    fn change_locked<T>(
        &self,
        change: impl FnOnce(&mut Mappings) -> Result<T, MappingsError>,
    ) -> Result<T, OwnListError> {
        let mut mappings = self.read_locked()?;
        let changed = change(&mut mappings).map_err(OwnListError::Refused)?;
        self.write(mappings).map_err(OwnListError::Files)?;
        Ok(changed)
    }

    /// Where to connect for a mapping, by the list as it stands now. The name may be any
    /// text. This is what a driver asks for a stream that its core lets through.
    pub fn target(&self, name: &str) -> Option<LocalTarget> {
        self.served().target(name).cloned()
    }

    /// The names of the mappings that there are now, which a core takes.
    pub fn names(&self) -> BTreeSet<String> {
        self.served().names()
    }

    /// The list as it stands now, or the last good one where that cannot be read.
    fn served(&self) -> Mappings {
        match self.look() {
            Some(Ok(mappings)) => mappings,
            Some(Err(_)) | None => self.last().clone(),
        }
    }

    /// The list as it stands now, with no wait: `None` while it is being changed.
    pub(crate) fn look(&self) -> Option<Result<Mappings, OwnListError>> {
        let _lock = match self.lock() {
            Ok(lock) => match lock.try_lock_shared() {
                Err(TryLockError::WouldBlock) => return None,
                Ok(()) | Err(TryLockError::Error(_)) => Some(lock),
            },
            Err(_) => None,
        };
        Some(self.read_locked())
    }

    /// The file that whoever reads holds, so that nobody changes the list meanwhile: not
    /// every system replaces a file that somebody reads. It is there once there was a
    /// change.
    fn lock(&self) -> io::Result<File> {
        File::open(self.folder.join(LOCK))
    }

    fn read_locked(&self) -> Result<Mappings, OwnListError> {
        let file = self.folder.join(MAPPINGS);
        let unreadable =
            |why: String| OwnListError::Unreadable(format!("{}: {why}", file.display()));
        let mappings = match fs::read(&file) {
            Ok(text) => {
                let kept = serde_json::from_slice::<Kept>(&text);
                let kept = kept.map_err(|error| {
                    let why = words(&error.to_string());
                    unreadable(format!("not a list of mappings of this release: {why}"))
                })?;
                kept.mappings
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Mappings::default(),
            Err(error) => return Err(unreadable(error.to_string())),
        };
        self.last().clone_from(&mappings);
        Ok(mappings)
    }

    fn write(&self, mappings: Mappings) -> io::Result<()> {
        let mut draft = Draft::new(&self.folder)?;
        draft.write(&serde_json::to_vec(&Kept { mappings })?)?;
        draft.keep(&self.folder.join(MAPPINGS))
    }

    fn last(&self) -> MutexGuard<'_, Mappings> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Display for OwnListError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OwnListError::Unreadable(why) => f.write_str(why),
            OwnListError::Refused(error) => error.fmt(f),
            OwnListError::Files(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for OwnListError {}
