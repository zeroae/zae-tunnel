//! The services of a tunnel, which its device decides.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    fs::{self, File, TryLockError},
    io,
    num::NonZeroU16,
    path::PathBuf,
    sync::{Mutex, MutexGuard, PoisonError},
};

use serde::{Deserialize, Serialize};
use zae_tunnel_native::files::Draft;
use zae_tunnel_types::{Added, Host, LocalTarget, ServiceName, Services, ServicesError};

use crate::{Encryption, error::words};

/// The file of a tunnel's services, in the tunnel's own folder.
const SERVICES: &str = "services.json";

/// The file of what a tunnel requires of its sessions' encryption, beside it. A release
/// before 0.2.0 reads and writes the list and knows no other file, so it cannot drop the
/// setting as it writes the list back without the keys it does not know (#324).
const ENCRYPTION: &str = "encryption.json";

/// What whoever reads or writes either file holds meanwhile.
const LOCK: &str = "services.lock";

/// What a session's document says a port is for, where a client has connections to carry
/// to it.
const FORWARDING: &str = "LocalPortForwarding";

/// The port of a deployment's own session document, which is no port of a device.
const NO_PORT: &str = "1";

/// This machine, by the names that a target has for it.
const THIS_MACHINE: [&str; 3] = ["127.0.0.1", "localhost", "::1"];

/// The device's own list of a tunnel's services: the one that the tunnel is served by,
/// whatever the broker's copy says.
///
/// It is a file that only its user can read, and that nothing but a command on the device
/// writes.
///
/// # Plain access
///
/// It also says to which services a plain session leads, as AWS's own client opens one.
/// **Plain access skips the encryption and the grant**: AWS can read and alter what such
/// a session carries, and whoever the AWS account lets start a session to the device reaches
/// the service. It is off for a service until [`set_plain`](OwnList::set_plain) turns it
/// on, and again after the service was removed. No list of [`Services`] holds it, so
/// neither a report to the broker nor anything that the broker says or adds does.
///
/// A plain session names its service with the properties that its document, of type
/// `Port`, has for the session. Their `type` has to be `LocalPortForwarding`.
///
/// - A `portNumber` of `1` and no `host`, which is what a deployment's own session
///   document says, name the one service of the tunnel that has plain access.
/// - Any other `portNumber`, with the `host` if there is one, names the service with that
///   target, as in AWS's own documents `AWS-StartPortForwardingSession` and
///   `AWS-StartPortForwardingSessionToRemoteHost`. With no host it is a port of the device,
///   whose names `127.0.0.1`, `localhost` and `::1` are one here.
///
/// Only a service with plain access is named, and only where one alone is. Nothing that a
/// session says is connected to: that is the service's own target.
///
/// A plain session outlives a short drop of the device's network: the agent asks AWS for
/// another channel, and the app's connections go on, as far as AWS's own client lets
/// them. It loses what its app writes while its own channel is closed, and the session
/// then carries nothing more (`docs/research/2026-12-04-aws-session-behaviour.md`, fact
/// 7). It ends once its client has not been heard from for as long as a session with the
/// tunnel layer may not be, 22 minutes unless the agent's settings say otherwise, and the
/// agent tells AWS. AWS's own client says nothing while it carries nothing, so a session
/// that carries nothing for that long ends too, as one whose client died does.
///
/// # Encryption
///
/// With it, in a file of its own, the device keeps what the tunnel requires of its sessions'
/// encryption: an [`Encryption`], `any` until [`set_encryption`](OwnList::set_encryption)
/// sets it. Either file is read and written under the list's lock, and one that cannot be
/// read makes the list one that cannot be. Where the list cannot be read, the last one that
/// could says it, as it says the services; before any could, the tunnel requires the hybrid
/// key exchange, and serves nothing.
#[derive(Debug)]
pub struct OwnList {
    folder: PathBuf,
    /// The last that was read, or, before any was, no service and the hybrid key exchange.
    /// It gives no plain access after one that could not be.
    last: Mutex<Kept>,
}

/// What the files hold.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Kept {
    services: Services,
    /// Those with plain access.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    plain: BTreeSet<ServiceName>,
    /// The targets that the tunnel's owner may add a service to from elsewhere.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    allowed: BTreeSet<LocalTarget>,
    /// What it requires of its sessions' encryption, which its own file holds.
    #[serde(skip)]
    encryption: Encryption,
}

/// What the file of the encryption holds.
#[derive(Default, Serialize, Deserialize)]
struct Required {
    encryption: Encryption,
}

impl Kept {
    /// What says nothing of a service that is not there.
    fn tidy(&mut self) {
        let Kept {
            services, plain, ..
        } = self;
        plain.retain(|name| services.target(name.as_str()).is_some());
    }
}

/// What [`OwnList::disallow`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disallowed {
    /// Whether the target was allowed.
    pub was_allowed: bool,
    /// The services that were added from elsewhere and led to it, which are removed.
    pub removed: Vec<ServiceName>,
}

/// Why a list is not read, or not changed.
#[derive(Debug)]
pub enum OwnListError {
    /// What is there is no list of services, and why.
    Unreadable(String),
    /// What is there is no encryption that a tunnel requires, and why: the list is not read
    /// either. Removed, the file leaves the tunnel taking either encryption protocol.
    EncryptionUnreadable(String),
    /// What is asked of it cannot be done.
    Refused(ServicesError),
    Files(io::Error),
}

impl OwnList {
    pub(crate) fn new(folder: PathBuf) -> OwnList {
        // Before a list is read, the tunnel requires the hybrid key exchange, which it may
        // have: until then it serves nothing either way (#324).
        let unread = Kept {
            encryption: Encryption::Hybrid,
            ..Kept::default()
        };
        OwnList {
            folder,
            last: Mutex::new(unread),
        }
    }

    /// The list as it stands now. It is empty where none was made.
    pub fn read(&self) -> Result<Services, OwnListError> {
        let _lock = self.lock_shared();
        Ok(self.read_locked()?.services)
    }

    /// The services that have plain access, as the list stands now.
    pub fn read_plain(&self) -> Result<BTreeSet<ServiceName>, OwnListError> {
        let _lock = self.lock_shared();
        Ok(self.read_locked()?.plain)
    }

    /// The targets that the tunnel's owner may add a service to from elsewhere, as the list
    /// stands now. There are none until a person at the device allows one.
    pub fn read_allowed(&self) -> Result<BTreeSet<LocalTarget>, OwnListError> {
        let _lock = self.lock_shared();
        Ok(self.read_locked()?.allowed)
    }

    /// What the tunnel requires of its sessions' encryption, as the list stands now.
    pub fn read_encryption(&self) -> Result<Encryption, OwnListError> {
        let _lock = self.lock_shared();
        Ok(self.read_locked()?.encryption)
    }

    /// Sets what the tunnel requires of its sessions' encryption, and returns what it
    /// required before. Nothing but a person at the device calls it.
    pub fn set_encryption(&self, encryption: Encryption) -> Result<Encryption, OwnListError> {
        self.change_kept(|kept| Ok(std::mem::replace(&mut kept.encryption, encryption)))
    }

    /// Lets the tunnel's owner add a service to a target from elsewhere, and says whether
    /// it was not allowed before. Nothing but a person at the device calls it.
    pub fn allow(&self, target: &LocalTarget) -> Result<bool, OwnListError> {
        self.change_kept(|kept| Ok(kept.allowed.insert(target.clone())))
    }

    /// Lets the owner add a service to a target from elsewhere no more, and removes the
    /// services that were added from elsewhere and lead to it (spec #151, decision 24): the
    /// agent stops serving them at its next look. One that was set on the device stays.
    pub fn disallow(&self, target: &LocalTarget) -> Result<Disallowed, OwnListError> {
        self.change_kept(|kept| {
            let was_allowed = kept.allowed.remove(target);
            let removed: Vec<_> = kept
                .services
                .iter()
                .filter(|it| it.added == Added::Elsewhere && it.target == *target)
                .map(|it| it.name)
                .collect();
            for name in &removed {
                kept.services.remove(name)?;
            }
            Ok(Disallowed {
                was_allowed,
                removed,
            })
        })
    }

    /// Turns plain access to a service on or off, and returns the service's target.
    pub fn set_plain(&self, name: &ServiceName, on: bool) -> Result<LocalTarget, OwnListError> {
        self.change_kept(|kept| {
            let target = kept.services.target(name.as_str()).cloned();
            let target = target.ok_or_else(|| ServicesError::Missing(name.clone()))?;
            match on {
                true => kept.plain.insert(name.clone()),
                false => kept.plain.remove(name),
            };
            Ok(target)
        })
    }

    /// Changes the list. The file is replaced at once, whole, and no other change comes
    /// between what is read of it and what is written.
    pub fn change<T>(
        &self,
        change: impl FnOnce(&mut Services) -> Result<T, ServicesError>,
    ) -> Result<T, OwnListError> {
        self.change_kept(|kept| change(&mut kept.services))
    }

    /// Changes the list by the targets that the tunnel's owner may add a service to from
    /// elsewhere, and the services that have plain access, as [`change`](OwnList::change)
    /// does.
    pub(crate) fn change_allowed<T>(
        &self,
        change: impl FnOnce(
            &mut Services,
            &BTreeSet<LocalTarget>,
            &BTreeSet<ServiceName>,
        ) -> Result<T, ServicesError>,
    ) -> Result<T, OwnListError> {
        self.change_kept(|kept| change(&mut kept.services, &kept.allowed, &kept.plain))
    }

    fn change_kept<T>(
        &self,
        change: impl FnOnce(&mut Kept) -> Result<T, ServicesError>,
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
        change: impl FnOnce(&mut Kept) -> Result<T, ServicesError>,
    ) -> Result<T, OwnListError> {
        let mut kept = self.read_locked()?;
        let before = kept.encryption;
        let changed = change(&mut kept).map_err(OwnListError::Refused)?;
        kept.tidy();
        self.write(&kept, before != kept.encryption)
            .map_err(OwnListError::Files)?;
        Ok(changed)
    }

    /// Where to connect for a service, by the list as it stands now. The name may be any
    /// text. This is what a driver asks for a stream that its core lets through.
    pub fn target(&self, name: &str) -> Option<LocalTarget> {
        self.served().services.target(name).cloned()
    }

    /// The names of the services that there are now, which a core takes.
    pub fn names(&self) -> BTreeSet<String> {
        self.served().services.names()
    }

    /// The service that a plain session leads to whose document has these properties, if
    /// it leads to any: see [Plain access](OwnList#plain-access).
    pub fn plain_service(&self, properties: &BTreeMap<String, String>) -> Option<ServiceName> {
        let named = Named::read(properties)?;
        let Kept {
            services, plain, ..
        } = self.served();
        let mut all = plain.into_iter().filter(|name| {
            let target = services.target(name.as_str());
            target.is_some_and(|target| named.is(target))
        });
        let one = all.next()?;
        all.next().is_none().then_some(one)
    }

    /// Where to connect for a plain session that led to a service, by the list as it
    /// stands now. There is nowhere once the service has no plain access, or a target that
    /// is another than the session named.
    pub fn plain_target(
        &self,
        name: &ServiceName,
        properties: &BTreeMap<String, String>,
    ) -> Option<LocalTarget> {
        let named = Named::read(properties)?;
        let Kept {
            services, plain, ..
        } = self.served();
        let target = services.target(name.as_str())?;
        let leads = plain.contains(name) && named.is(target);
        leads.then(|| target.clone())
    }

    /// The list as it stands now, or the last good one where that cannot be read.
    fn served(&self) -> Kept {
        match self.look_kept() {
            Some(Ok(kept)) => kept,
            Some(Err(_)) | None => self.last().clone(),
        }
    }

    /// The list as it stands now, with what the tunnel requires of its sessions'
    /// encryption, with no wait: `None` while it is being changed.
    pub(crate) fn look(&self) -> Option<Result<(Services, Encryption), OwnListError>> {
        Some(
            self.look_kept()?
                .map(|kept| (kept.services, kept.encryption)),
        )
    }

    /// What the tunnel requires of its sessions' encryption, by the list as it stands now,
    /// or by the last one that could be read.
    pub(crate) fn encryption(&self) -> Encryption {
        self.served().encryption
    }

    fn look_kept(&self) -> Option<Result<Kept, OwnListError>> {
        let _lock = match self.lock() {
            Ok(lock) => match lock.try_lock_shared() {
                Err(TryLockError::WouldBlock) => return None,
                Ok(()) | Err(TryLockError::Error(_)) => Some(lock),
            },
            Err(_) => None,
        };
        Some(self.read_locked())
    }

    fn lock_shared(&self) -> Option<File> {
        let lock = self.lock().ok()?;
        // Without it what is read is still whole, where the system has none.
        let _ = lock.lock_shared();
        Some(lock)
    }

    /// The file that whoever reads holds, so that nobody changes the list meanwhile: not
    /// every system replaces a file that somebody reads. It is there once there was a
    /// change.
    fn lock(&self) -> io::Result<File> {
        File::open(self.folder.join(LOCK))
    }

    fn read_locked(&self) -> Result<Kept, OwnListError> {
        let read = self.read_file();
        let mut last = self.last();
        match &read {
            Ok(kept) => last.clone_from(kept),
            Err(_) => last.plain.clear(),
        }
        read
    }

    fn read_file(&self) -> Result<Kept, OwnListError> {
        let mut kept: Kept =
            self.read_one(SERVICES, "a list of services", OwnListError::Unreadable)?;
        let required: Required = self.read_one(
            ENCRYPTION,
            "an encryption that a tunnel requires",
            OwnListError::EncryptionUnreadable,
        )?;
        kept.encryption = required.encryption;
        kept.tidy();
        Ok(kept)
    }

    /// What one of the files holds, or what none holds where it is not there.
    fn read_one<T>(
        &self,
        name: &str,
        what: &str,
        error: fn(String) -> OwnListError,
    ) -> Result<T, OwnListError>
    where
        T: Default + for<'de> Deserialize<'de>,
    {
        let file = self.folder.join(name);
        let unreadable = |why: String| error(format!("{}: {why}", file.display()));
        match fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).map_err(|error| {
                let why = words(&error.to_string());
                unreadable(format!("not {what} of this release: {why}"))
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
            Err(error) => Err(unreadable(error.to_string())),
        }
    }

    /// Writes the list, and the encryption where it changed.
    fn write(&self, kept: &Kept, encryption_changed: bool) -> io::Result<()> {
        self.write_one(SERVICES, &serde_json::to_vec(kept)?)?;
        if encryption_changed {
            let required = Required {
                encryption: kept.encryption,
            };
            self.write_one(ENCRYPTION, &serde_json::to_vec(&required)?)?;
        }
        Ok(())
    }

    fn write_one(&self, name: &str, text: &[u8]) -> io::Result<()> {
        let mut draft = Draft::new(&self.folder)?;
        draft.write(text)?;
        draft.keep(&self.folder.join(name))
    }

    fn last(&self) -> MutexGuard<'_, Kept> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What a plain session's properties name.
enum Named {
    /// The one service that has plain access.
    Only,
    Target {
        /// The device itself where there is none.
        host: Option<Host>,
        port: NonZeroU16,
    },
}

impl Named {
    fn read(properties: &BTreeMap<String, String>) -> Option<Named> {
        let property = |name: &str| properties.get(name).map(String::as_str);
        if property("type") != Some(FORWARDING) {
            return None;
        }
        let host = property("host").filter(|host| !host.is_empty());
        let port = property("portNumber")?;
        if host.is_none() && port == NO_PORT {
            return Some(Named::Only);
        }
        let host: Option<Host> = host.map(str::parse).transpose().ok()?;
        let digits = port.bytes().all(|byte| byte.is_ascii_digit());
        Some(Named::Target {
            host: host.filter(|host| !is_this_machine(host)),
            port: digits.then(|| port.parse().ok())??,
        })
    }

    fn is(&self, target: &LocalTarget) -> bool {
        match self {
            Named::Only => true,
            Named::Target { host, port } => {
                let host = match host {
                    Some(host) => target.host == *host,
                    None => is_this_machine(&target.host),
                };
                host && target.port == *port
            }
        }
    }
}

fn is_this_machine(host: &Host) -> bool {
    THIS_MACHINE.contains(&host.as_str())
}

impl fmt::Display for OwnListError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OwnListError::Unreadable(why) | OwnListError::EncryptionUnreadable(why) => {
                f.write_str(why)
            }
            OwnListError::Refused(error) => error.fmt(f),
            OwnListError::Files(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for OwnListError {}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tunnel whose list cannot be read before any was is taken as requiring the
    /// hybrid key exchange, which it may have: it serves nothing either way (#324).
    #[test]
    fn a_list_that_cannot_be_read_before_any_was_requires_the_hybrid_key_exchange() {
        let folder = tempfile::tempdir().unwrap();
        let list = OwnList::new(folder.path().to_owned());
        assert_eq!(list.encryption(), Encryption::Any, "where none was made");

        let broken = r#"{"encryption":"post-quantum"}"#;
        fs::write(folder.path().join(ENCRYPTION), broken).unwrap();
        let list = OwnList::new(folder.path().to_owned());

        assert_eq!(list.encryption(), Encryption::Hybrid);
    }
}
