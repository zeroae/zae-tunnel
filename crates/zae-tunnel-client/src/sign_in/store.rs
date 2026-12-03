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
    file: PathBuf,
}

impl Store {
    pub(super) fn new(folder: PathBuf, broker: &Broker) -> Store {
        // A file's name on Windows has no colon and no slash.
        let name = broker.as_str().replace("://", "_").replace(':', "-");
        Store {
            file: folder.join(format!("{name}.json")),
            folder,
        }
    }

    /// What is kept, if anything is.
    pub(super) fn read(&self) -> Result<Option<Kept>, Error> {
        let unreadable =
            |why: String| Error::SignInNeeded(format!("{}: {why}", self.file.display()));
        match fs::read(&self.file) {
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

    /// Removes what is kept.
    pub(super) fn remove(&self) -> io::Result<()> {
        match fs::remove_file(&self.file) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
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
