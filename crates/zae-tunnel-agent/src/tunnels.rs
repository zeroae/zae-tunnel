//! The tunnels that a person registered on this machine, in files that only they can read.

use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use zae_tunnel_native::files::{Draft, private_folder};
use zae_tunnel_types::{TunnelId, TunnelName};

use crate::{OwnList, error::words};

/// The file of a tunnel's registration, in the tunnel's own folder.
const REGISTRATION: &str = "registration.json";

/// The file of the addresses of a tunnel's broker, in the tunnel's own folder. It is
/// apart from the registration, which the node writes as it changes its keys.
const ADDRESSES: &str = "addresses.json";

/// A tunnel as it is kept: what its code said of it, and what proves to AWS that this
/// device is its node. It is a secret, and is not in what `Debug` prints.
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
    /// A key that the agent made for the node when AWS asked for another, while it does
    /// not know whether AWS took it. It is kept before AWS is told of it, so that a
    /// process that stops at any point of the change leaves a key that AWS takes: the
    /// agent asks with this one first, and keeps whichever AWS takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_private_key: Option<String>,
    /// The private half of the tunnel's encryption key, an X25519 one, in base64.
    pub encryption_key: String,
}

impl Registration {
    /// Whether the two are of one node, whatever its keys are now.
    pub(crate) fn same_node(&self, other: &Registration) -> bool {
        let keyless = |it: &Registration| Registration {
            private_key: String::new(),
            next_private_key: None,
            ..it.clone()
        };
        keyless(self) == keyless(other)
    }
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
pub type Kept = (TunnelId, Result<Registration, String>);

/// Why there is not one tunnel that a person calls so.
#[derive(Debug)]
pub enum FindError {
    None(String),
    /// There is more than one, and these are the id and the broker of each.
    Several(String, Vec<(TunnelId, String)>),
    Files(io::Error),
}

impl fmt::Display for FindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FindError::None(called) => {
                write!(
                    f,
                    "no tunnel named {} is registered on this machine",
                    words(called)
                )
            }
            FindError::Several(called, _) => write!(
                f,
                "more than one tunnel named {} is registered on this machine",
                words(called)
            ),
            FindError::Files(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for FindError {}

impl Tunnels {
    /// `folder` is made, its user's alone, when there is something to keep in it.
    pub fn new(folder: impl Into<PathBuf>) -> Tunnels {
        Tunnels {
            folder: folder.into(),
        }
    }

    /// All of them, in the order of their ids.
    pub fn list(&self) -> io::Result<Vec<Kept>> {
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

    /// The one tunnel that a person calls this: by its name, or by its id, since two
    /// owners' tunnels on a device can share a name.
    pub fn find(&self, called: &str) -> Result<(TunnelId, Registration), FindError> {
        let kept = self.list().map_err(FindError::Files)?;
        let mut found: Vec<_> = kept
            .into_iter()
            .filter_map(|(id, registration)| Some((id, registration.ok()?)))
            .filter(|(id, it)| id.as_str() == called || it.name.as_str() == called)
            .collect();
        match found.len() {
            0 => Err(FindError::None(called.to_owned())),
            1 => Ok(found.remove(0)),
            _ => {
                let found = found.into_iter().map(|(id, it)| (id, it.broker));
                Err(FindError::Several(called.to_owned(), found.collect()))
            }
        }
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

    /// Every address of a tunnel's broker, as its registration code gave them or its broker
    /// answered the last report with: the broker is the same one under each (ADR-0001-006,
    /// decision 2). None where they cannot be read, as of a broker that named none.
    pub fn addresses(&self, id: &TunnelId) -> Vec<String> {
        let file = self.folder.join(id.as_str()).join(ADDRESSES);
        let text = fs::read(file).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    /// Keeps the addresses of a tunnel's broker in place of those before. A tunnel whose
    /// folder is gone, as after it was removed, is not written again: its folder is not
    /// made again. As with `rewrite`, a removal that runs meanwhile, between its keys and
    /// its folder, can find the file here and fail to remove the folder, and says so.
    pub(crate) fn keep_addresses(&self, id: &TunnelId, addresses: &[String]) -> io::Result<()> {
        let folder = self.folder.join(id.as_str());
        let file = folder.join(ADDRESSES);
        let mut draft = Draft::beside(&folder.join(REGISTRATION))?;
        draft.write(&serde_json::to_vec(addresses)?)?;
        draft.keep(&file)
    }

    /// The device's list of a tunnel's services.
    pub fn services(&self, id: &TunnelId) -> OwnList {
        OwnList::new(self.folder.join(id.as_str()))
    }

    /// Writes a tunnel's registration again, in place of the one that is there, as when
    /// its node's keys change. A tunnel whose registration or folder is gone, as after it
    /// was removed, is not written again: its folder is not made again, so a removal
    /// that runs meanwhile leaves nothing of it, or fails to remove the draft and says so.
    pub(crate) fn rewrite(&self, registration: &Registration) -> io::Result<()> {
        let file = self
            .folder
            .join(registration.tunnel.as_str())
            .join(REGISTRATION);
        let mut draft = Draft::beside(&file)?;
        draft.write(&serde_json::to_vec(registration)?)?;
        draft.keep(&file)
    }

    /// Removes a tunnel's files, its keys first, so that what is left of it is no
    /// tunnel.
    pub(crate) fn remove(&self, id: &TunnelId) -> io::Result<()> {
        let folder = self.folder.join(id.as_str());
        match fs::remove_file(folder.join(REGISTRATION)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        fs::remove_dir_all(folder)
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
