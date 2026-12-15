//! What a tunnel leads to on its device.

use std::{
    borrow::Borrow,
    collections::{BTreeMap, BTreeSet},
    fmt, mem,
    net::{Ipv4Addr, Ipv6Addr},
    num::NonZeroU16,
    str::FromStr,
};

use serde::{Deserialize, Deserializer, Serialize, de::IgnoredAny};

use crate::name::is_name;

/// A text that keeps some rules, which only `TryFrom` makes.
macro_rules! text {
    ($text:ident, $not:ident) => {
        impl $text {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl FromStr for $text {
            type Err = $not;

            fn from_str(text: &str) -> Result<$text, $not> {
                text.to_owned().try_into()
            }
        }

        impl From<$text> for String {
            fn from(text: $text) -> String {
                text.0
            }
        }

        impl fmt::Display for $text {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl std::error::Error for $not {}
    };
}

/// The name of a service, unique in its tunnel. It is as a tunnel's name is: up to 63
/// lower case letters and digits, with single hyphens between them.
///
/// So it is one word of a command line, and a grant that names it needs no escapes.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ServiceName(String);

/// Why a text is not a service's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAServiceName;

text!(ServiceName, NotAServiceName);

impl TryFrom<String> for ServiceName {
    type Error = NotAServiceName;

    fn try_from(name: String) -> Result<ServiceName, NotAServiceName> {
        match is_name(&name) {
            true => Ok(ServiceName(name)),
            false => Err(NotAServiceName),
        }
    }
}

impl fmt::Display for NotAServiceName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "a service's name is up to 63 lower case letters and digits, with single hyphens \
             between them",
        )
    }
}

/// What a device connects to: the name of a host, or an address with no brackets. It is
/// never a URL.
///
/// A name is up to 253 letters, digits, hyphens and underscores, in labels of up to 63
/// with dots between them. One whose last label is a number is none, since systems read
/// it as an address: `127.1` is 127.0.0.1. Each is held in one form, so that two that
/// are the same are equal.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Host(String);

/// Why a text is not a host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAHost;

text!(Host, NotAHost);

impl Host {
    fn is_v6(&self) -> bool {
        self.0.contains(':')
    }
}

impl TryFrom<String> for Host {
    type Error = NotAHost;

    fn try_from(host: String) -> Result<Host, NotAHost> {
        if let Ok(address) = host.parse::<Ipv4Addr>() {
            return Ok(Host(address.to_string()));
        }
        if let Ok(address) = host.parse::<Ipv6Addr>() {
            return Ok(Host(address.to_string()));
        }
        let allowed = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-';
        let label = |label: &str| {
            (1..=63).contains(&label.len())
                && label.bytes().all(allowed)
                && !label.starts_with('-')
                && !label.ends_with('-')
        };
        let host = host.to_ascii_lowercase();
        let last = host.rsplit('.').next().unwrap_or_default();
        let number = last.bytes().all(|byte| byte.is_ascii_digit())
            || last
                .strip_prefix("0x")
                .is_some_and(|last| last.bytes().all(|byte| byte.is_ascii_hexdigit()));
        match host.len() <= 253 && host.split('.').all(label) && !number {
            true => Ok(Host(host)),
            false => Err(NotAHost),
        }
    }
}

impl fmt::Display for NotAHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "a host is the name of one, or an IPv4 or IPv6 address, and no URL: a name is \
             letters, digits, hyphens and underscores, with dots between its labels",
        )
    }
}

/// Where a device connects for a service. Its text is a host and a port, with the brackets
/// of an IPv6 address, as in `[::1]:8080`. Of a port alone the host is `127.0.0.1`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LocalTarget {
    pub host: Host,
    pub port: NonZeroU16,
}

/// Why a text is not a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotATarget;

/// So that a text finds a service in a list of them.
impl Borrow<str> for ServiceName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl FromStr for LocalTarget {
    type Err = NotATarget;

    fn from_str(text: &str) -> Result<LocalTarget, NotATarget> {
        let (host, port) = text.rsplit_once(':').unwrap_or(("127.0.0.1", text));
        let in_brackets = host.strip_prefix('[').and_then(|it| it.strip_suffix(']'));
        let host: Host = in_brackets
            .unwrap_or(host)
            .parse()
            .map_err(|_| NotATarget)?;
        // The brackets are an IPv6 address's, and keep it apart from the port.
        if in_brackets.is_some() != host.is_v6() || !port.bytes().all(|it| it.is_ascii_digit()) {
            return Err(NotATarget);
        }
        let port = port.parse().map_err(|_| NotATarget)?;
        Ok(LocalTarget { host, port })
    }
}

impl fmt::Display for LocalTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.host.is_v6() {
            true => write!(f, "[{}]:{}", self.host, self.port),
            false => write!(f, "{}:{}", self.host, self.port),
        }
    }
}

impl fmt::Display for NotATarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "a target is a port, or a host and a port, as in 8080, localhost:3000, \
             192.168.1.10:22 or [::1]:8080",
        )
    }
}

impl std::error::Error for NotATarget {}

/// One named local target that a tunnel leads to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    pub name: ServiceName,
    #[serde(flatten)]
    pub target: LocalTarget,
    /// Where it was added. It is `"added": "elsewhere"` in JSON for one added from
    /// elsewhere, and nothing for one added on the device, as every service of an earlier
    /// release was.
    #[serde(default, skip_serializing_if = "Added::on_the_device")]
    pub added: Added,
}

impl Service {
    /// One that a person at the device adds.
    pub fn new(name: ServiceName, target: LocalTarget) -> Service {
        Service {
            name,
            target,
            added: Added::Device,
        }
    }
}

/// Where a service was added: on the tunnel's device, or from elsewhere, by its owner
/// through its broker (ADR-0001-002, decision 10; ADR-0001-006, decision 6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Added {
    #[default]
    Device,
    Elsewhere,
}

impl Added {
    fn on_the_device(&self) -> bool {
        *self == Added::Device
    }
}

/// The services of a tunnel, by name: each name once, and no more than
/// [`MOST`](Services::MOST). As JSON it is an array of them, and what is no such array
/// is refused.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Service>", into = "Vec<Service>")]
pub struct Services(BTreeMap<ServiceName, (LocalTarget, Added)>);

/// Why a list is not the services of a tunnel, or why one is not changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServicesError {
    /// The name is another service's, which is this one.
    Taken(Service),
    /// There is none of this name.
    Missing(ServiceName),
    /// There would be more than a tunnel has.
    Full,
}

impl Services {
    /// The most that a tunnel has, so that what reports and records them is bounded.
    pub const MOST: usize = 64;

    /// Adds one whose name is new.
    pub fn add(&mut self, service: Service) -> Result<(), ServicesError> {
        if let Some((target, added)) = self.0.get(&service.name) {
            return Err(ServicesError::Taken(Service {
                name: service.name,
                target: target.clone(),
                added: *added,
            }));
        }
        if self.0.len() >= Services::MOST {
            return Err(ServicesError::Full);
        }
        self.0.insert(service.name, (service.target, service.added));
        Ok(())
    }

    /// Gives one that is there another target, and where it was added, and returns the
    /// target it had.
    pub fn change(&mut self, service: Service) -> Result<LocalTarget, ServicesError> {
        match self.0.get_mut(&service.name) {
            Some((target, added)) => {
                *added = service.added;
                Ok(mem::replace(target, service.target))
            }
            None => Err(ServicesError::Missing(service.name)),
        }
    }

    /// Removes one, and returns the target it had.
    pub fn remove(&mut self, name: &ServiceName) -> Result<LocalTarget, ServicesError> {
        let removed = self.0.remove(name).map(|(target, _)| target);
        removed.ok_or_else(|| ServicesError::Missing(name.clone()))
    }

    /// The target of the service of this name, which need be no name of one.
    pub fn target(&self, name: &str) -> Option<&LocalTarget> {
        self.0.get(name).map(|(target, _)| target)
    }

    /// Where the service of this name was added.
    pub fn added(&self, name: &str) -> Option<Added> {
        self.0.get(name).map(|(_, added)| *added)
    }

    /// The service of this name.
    pub fn get(&self, name: &str) -> Option<Service> {
        let (name, (target, added)) = self.0.get_key_value(name)?;
        Some(Service {
            name: name.clone(),
            target: target.clone(),
            added: *added,
        })
    }

    /// Their names.
    pub fn names(&self) -> BTreeSet<String> {
        self.0.keys().map(ServiceName::to_string).collect()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = Service> + '_ {
        self.0.iter().map(|(name, (target, added))| Service {
            name: name.clone(),
            target: target.clone(),
            added: *added,
        })
    }
}

impl TryFrom<Vec<Service>> for Services {
    type Error = ServicesError;

    fn try_from(all: Vec<Service>) -> Result<Services, ServicesError> {
        let mut services = Services::default();
        for service in all {
            services.add(service)?;
        }
        Ok(services)
    }
}

impl From<Services> for Vec<Service> {
    fn from(services: Services) -> Vec<Service> {
        services.iter().collect()
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Copied {
    Service(Service),
    Other(IgnoredAny),
}

/// Reads a copy of a tunnel's services as far as it is one: what is no service of this
/// release is none, and stops nobody from reading the rest.
pub(crate) fn copy<'de, D: Deserializer<'de>>(copy: D) -> Result<Services, D::Error> {
    let copy = Vec::<Copied>::deserialize(copy)?;
    let mut services = Services::default();
    for copied in copy {
        if let Copied::Service(service) = copied {
            // Nor is the second of a name, or one past the most.
            let _ = services.add(service);
        }
    }
    Ok(services)
}

impl fmt::Display for Service {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}  {}", self.name, self.target)?;
        match self.added {
            Added::Device => Ok(()),
            Added::Elsewhere => f.write_str("  added from elsewhere"),
        }
    }
}

impl fmt::Display for ServicesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ServicesError::Taken(Service { name, target, .. }) => {
                write!(f, "there is a service {name} already, to {target}")
            }
            ServicesError::Missing(name) => write!(f, "there is no service {name}"),
            ServicesError::Full => write!(f, "a tunnel has at most {} services", Services::MOST),
        }
    }
}

impl std::error::Error for ServicesError {}
