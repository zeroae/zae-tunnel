//! What the machine's person sets for the agent.

use std::{
    fs, io, mem,
    num::NonZeroU64,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use serde::Deserialize;
use tokio::sync::watch;

use crate::{Event, error::words};

/// The machine's configuration: a file that `zae-tunnel agent set` writes, as in
/// `{"rate_cap": 1000000}`, where there is one. What it says is taken up at each
/// [look](Configuration::look), in the sessions that are open too. The default has no file.
#[derive(Clone, Debug, Default)]
pub struct Configuration {
    file: Option<PathBuf>,
    shared: Arc<Shared>,
}

#[derive(Debug, Default)]
struct Shared {
    rate_cap: watch::Sender<Option<NonZeroU64>>,
    /// What was said of a file that cannot be read, so that it is said once.
    unreadable: Mutex<Option<String>>,
}

/// What the file holds. A name that is none of these is refused, since what was meant by
/// it would not be done.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    rate_cap: Option<NonZeroU64>,
}

impl Configuration {
    pub fn new(file: PathBuf) -> Configuration {
        Configuration {
            file: Some(file),
            shared: Arc::default(),
        }
    }

    /// Takes up what the file says now, and gives what there is to tell of it. While it
    /// cannot be read, what it said before holds.
    pub fn look(&self) -> Vec<Event> {
        let Some(file) = &self.file else {
            return Vec::new();
        };
        let unreadable = self.shared.unreadable.lock();
        let mut unreadable = unreadable.unwrap_or_else(PoisonError::into_inner);
        let kept = match read(file) {
            Ok(kept) => kept,
            Err(why) if unreadable.as_ref() == Some(&why) => return Vec::new(),
            Err(why) => {
                *unreadable = Some(why.clone());
                return vec![Event::ConfigurationUnreadable(why)];
            }
        };
        let mut told = Vec::new();
        if unreadable.take().is_some() {
            told.push(Event::ConfigurationRead);
        }
        let changed = self
            .shared
            .rate_cap
            .send_if_modified(|cap| mem::replace(cap, kept.rate_cap) != kept.rate_cap);
        if changed {
            told.push(Event::RateCap(kept.rate_cap));
        }
        told
    }

    /// The cap that was taken up last.
    pub(crate) fn current_rate_cap(&self) -> Option<NonZeroU64> {
        *self.shared.rate_cap.borrow()
    }

    /// The most bytes a second that each session sends to its client.
    pub(crate) fn rate_cap(&self) -> watch::Receiver<Option<NonZeroU64>> {
        self.shared.rate_cap.subscribe()
    }
}

fn read(file: &Path) -> Result<Kept, String> {
    let why = |why: &str| format!("{}: {why}", file.display());
    match fs::read(file) {
        Ok(text) => serde_json::from_slice(&text).map_err(|error| why(&words(&error.to_string()))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Kept::default()),
        Err(error) => Err(why(&error.to_string())),
    }
}
