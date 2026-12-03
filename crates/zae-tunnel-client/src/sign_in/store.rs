//! The file a sign-in is kept in.

use std::{
    fs::{self, DirBuilder},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::{Error, broker::Broker};

/// A sign-in as it is kept: the refresh token, and where it came from.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Kept {
    pub(super) issuer: String,
    pub(super) token_endpoint: String,
    pub(super) client_id: String,
    pub(super) refresh_token: String,
}

/// The one file of one broker.
pub(super) struct Store {
    folder: PathBuf,
    name: String,
    file: PathBuf,
}

/// A sign-in that was taken away.
pub(super) struct Taken {
    /// What was kept, if anything was.
    pub(super) kept: Result<Option<Kept>, Error>,
    /// Whether the file is gone.
    pub(super) removed: io::Result<()>,
}

impl Store {
    pub(super) fn new(folder: PathBuf, broker: &Broker) -> Store {
        // A file's name on Windows has no colon and no slash.
        let name = broker.as_str().replace("://", "_").replace(':', "-");
        let name = format!("{name}.json");
        Store {
            file: folder.join(&name),
            name,
            folder,
        }
    }

    /// What is kept, if anything is.
    pub(super) fn read(&self) -> Result<Option<Kept>, Error> {
        self.read_at(&self.file)
    }

    /// What is kept in a file that had the sign-in's name, if it is there.
    fn read_at(&self, file: &Path) -> Result<Option<Kept>, Error> {
        let unreadable =
            |why: String| Error::SignInNeeded(format!("{}: {why}", self.file.display()));
        match fs::read(file) {
            Ok(text) => match serde_json::from_slice(&text) {
                Ok(kept) => Ok(Some(kept)),
                // The parser's own words can quote the file.
                Err(_) => Err(unreadable("not a sign-in".into())),
            },
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(unreadable(error.to_string())),
        }
    }

    /// Keeps a sign-in in place of the one it came from, and says whether that one
    /// was still there.
    pub(super) fn replace(&self, old: &Kept, new: &Kept) -> Result<bool, Error> {
        if self.read()?.as_ref() != Some(old) {
            return Ok(false);
        }
        if new != old {
            self.write(new)?;
        }
        Ok(true)
    }

    /// Takes away what is kept, and says what it was.
    ///
    /// The file takes a name of its own before it is read, so that what is read is what
    /// is removed, whatever another process keeps in the meantime. A process that stops
    /// in between leaves it under that name, its user's alone as it was, and
    /// [`abandoned`](Store::abandoned) finds it.
    pub(super) fn take(&self) -> Taken {
        let moved = tempfile::Builder::new()
            .prefix(&self.prefix())
            .rand_bytes(16)
            .make_in(&self.folder, |taken| fs::rename(&self.file, taken));
        match moved {
            Ok(moved) => {
                // Removed when dropped too, as on a panic.
                let taken = moved.into_temp_path();
                let kept = self.read_at(&taken).and_then(|kept| {
                    let gone = || Error::SignInNeeded("another program has taken it".into());
                    kept.map(Some).ok_or_else(gone)
                });
                Taken {
                    kept,
                    removed: remove(&taken),
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Taken {
                kept: Ok(None),
                removed: Ok(()),
            },
            Err(error) => Taken {
                kept: self.read(),
                removed: Err(error),
            },
        }
    }

    /// Takes away each sign-in that a process took and stopped before it removed it.
    pub(super) fn abandoned(&self) -> Vec<Taken> {
        let prefix = self.prefix();
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let abandoned = entries.filter(|entry| {
            let name = entry.file_name();
            name.to_str().is_some_and(|name| name.starts_with(&prefix))
        });
        let taken = abandoned.map(|entry| Taken {
            kept: self.read_at(&entry.path()),
            removed: remove(&entry.path()),
        });
        taken.collect()
    }

    /// What the name of a file that was taken begins with.
    fn prefix(&self) -> String {
        format!("{}.out-", self.name)
    }

    /// Keeps a sign-in in place of any other.
    pub(super) fn write(&self, kept: &Kept) -> Result<(), Error> {
        let write = || -> io::Result<()> {
            private_folder(&self.folder)?;
            // A file that is its user's alone from its creation takes the old one's
            // name, so there is no time at which another can read the token and no
            // time at which half of it is there.
            let mut file = NamedTempFile::new_in(&self.folder)?;
            serde_json::to_writer(&mut file, kept)?;
            file.flush()?;
            file.as_file().sync_all()?;
            file.persist(&self.file)?;
            Ok(())
        };
        write().map_err(|error| Error::SignInNeeded(format!("{}: {error}", self.file.display())))
    }
}

fn remove(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Makes the folder, or makes the one that is there its user's alone. On Windows a
/// folder has the permissions of the one it is in, which for the local profile
/// folder are its user's alone.
fn private_folder(folder: &Path) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        builder.mode(0o700).create(folder)?;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    builder.create(folder)
}
