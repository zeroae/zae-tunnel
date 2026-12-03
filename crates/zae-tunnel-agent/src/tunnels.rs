//! The tunnels that a person registered on this box, in files that only they can read.

use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use zae_tunnel_native::files::{Draft, private_folder};
use zae_tunnel_types::{TunnelId, TunnelName};

/// The file of a tunnel's registration, in the tunnel's own folder.
const REGISTRATION: &str = "registration.json";

/// A tunnel as it is kept: what its code said of it, and what proves to AWS that this
/// box is its node. It is a secret, and is not in what `Debug` prints.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registration {
    pub tunnel: TunnelId,
    pub name: TunnelName,
    /// The broker's URL.
    pub broker: String,
    /// The AWS region it is registered in.
    pub region: String,
    /// The id that AWS gave the node.
    pub instance_id: String,
    /// What AWS takes for the hardware's. It is random, and stays the same.
    pub fingerprint: String,
    /// The node's key, as [`NodeKey::private`](crate::NodeKey::private) has it.
    pub private_key: String,
    /// The private half of the tunnel's encryption key, an X25519 one, in base64.
    pub encryption_key: String,
}

impl fmt::Debug for Registration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registration")
            .field("tunnel", &self.tunnel)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// The folder of them all, which has a folder for each, by its id.
#[derive(Clone, Debug)]
pub struct Tunnels {
    folder: PathBuf,
}

/// A tunnel that is there, or the file that should say so and cannot be read.
pub(crate) type Kept = (TunnelId, Result<Registration, String>);

impl Tunnels {
    /// `folder` is made, its user's alone, when there is something to keep in it.
    pub fn new(folder: impl Into<PathBuf>) -> Tunnels {
        Tunnels {
            folder: folder.into(),
        }
    }

    /// All of them, in the order of their ids.
    pub(crate) fn list(&self) -> io::Result<Vec<Kept>> {
        let entries = match fs::read_dir(&self.folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries?,
        };
        let mut kept = Vec::new();
        for entry in entries {
            let entry = entry?;
            let Some(id) = entry.file_name().to_str().map(TunnelId::new) else {
                continue;
            };
            // A tunnel that is being registered has no file yet.
            if let Some(registration) = self.read(&id).transpose() {
                kept.push((id, registration));
            }
        }
        kept.sort_by(|(a, _), (b, _)| a.as_str().cmp(b.as_str()));
        Ok(kept)
    }

    /// The registration of a tunnel, if it has one here.
    pub(crate) fn read(&self, id: &TunnelId) -> Result<Option<Registration>, String> {
        let file = self.folder.join(id.as_str()).join(REGISTRATION);
        match fs::read(&file) {
            Ok(text) => match serde_json::from_slice(&text) {
                Ok(registration) => Ok(Some(registration)),
                // The parser's own words can quote the file.
                Err(_) => Err(format!(
                    "{}: not a registration of this release of zae-tunnel; register the tunnel again",
                    file.display()
                )),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            // A file that is beside the folders, as some systems leave.
            Err(error) if error.kind() == io::ErrorKind::NotADirectory => Ok(None),
            Err(error) => Err(format!("{}: {error}", file.display())),
        }
    }

    /// The place of a tunnel that is to be registered, which shows before anything is
    /// asked of AWS that there is one.
    pub(crate) fn place(&self, id: &TunnelId) -> io::Result<Place> {
        private_folder(&self.folder)?;
        let folder = self.folder.join(id.as_str());
        let draft = Draft::new(&folder)?;
        Ok(Place { draft, folder })
    }
}

pub(crate) struct Place {
    draft: Draft,
    folder: PathBuf,
}

impl Place {
    /// Writes a registration where nobody looks for it.
    pub(crate) fn draft(&mut self, registration: &Registration) -> io::Result<()> {
        self.draft.write(&serde_json::to_vec(registration)?)
    }

    /// Keeps a registration.
    pub(crate) fn keep(mut self, registration: &Registration) -> io::Result<()> {
        self.draft(registration)?;
        self.draft.keep(&self.folder.join(REGISTRATION))
    }

    /// Leaves nothing.
    pub(crate) fn abandon(self) {
        drop(self.draft);
        remove_empty(&self.folder);
    }
}

/// Removes a folder that nothing is in. One that stays does no harm.
fn remove_empty(folder: &Path) {
    let _ = fs::remove_dir(folder);
}
