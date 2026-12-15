//! What a tunnel's owner asks of its services from elsewhere, which the broker keeps and
//! hands to the tunnel's agent, and what the device answers (ADR-0001-002, decision 10; spec
//! #151, decisions 21 and 22). The broker decides nothing of a target: the device does.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, de::IgnoredAny};

use crate::{LocalTarget, ServiceName, TunnelName};

/// A change to a tunnel's services, as its owner asks for it from elsewhere. It is
/// `{"change": "add", "name": "web", "host": "127.0.0.1", "port": 8080}` in JSON, `"set"`
/// with a target too, and `{"change": "remove", "name": "web"}`.
///
/// No change sets plain access: that is set at the tunnel's device alone. Nor does any change
/// or remove a service that was set on the device: that is the device's alone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum Change {
    /// Adds a service of a name that the tunnel has not, to a target that its device
    /// allows.
    Add {
        name: ServiceName,
        #[serde(flatten)]
        target: LocalTarget,
    },
    /// Gives a service that was added from elsewhere another target that its device allows.
    Set {
        name: ServiceName,
        #[serde(flatten)]
        target: LocalTarget,
    },
    /// Removes a service that was added from elsewhere.
    Remove { name: ServiceName },
}

impl Change {
    /// The name of the service that it changes.
    pub fn name(&self) -> &ServiceName {
        match self {
            Change::Add { name, .. } | Change::Set { name, .. } | Change::Remove { name } => name,
        }
    }
}

/// What an owner sends the broker, as `POST /services`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceRequest {
    pub tunnel: TunnelName,
    #[serde(flatten)]
    pub change: Change,
    /// Any setting of plain access, which the broker refuses: none is made from elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain_access: Option<bool>,
}

/// One change that the owner asked for, by the id the broker gave it, and the device's
/// answer once it has one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    pub id: String,
    #[serde(flatten)]
    pub change: Change,
    /// Any setting of plain access. The broker hands on none, and the device refuses a
    /// change that has one, whoever handed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain_access: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
}

impl Asked {
    /// How many a tunnel keeps, answered or not. One that is answered makes room for
    /// another; past that many unanswered, the owner is refused.
    pub const MOST: usize = 16;
}

/// What the broker answers an owner's request: the change, by the id it was given.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedOf {
    pub tunnel: TunnelName,
    #[serde(flatten)]
    pub asked: Asked,
}

/// What the device did with a change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Answer {
    /// The device made the change.
    Taken,
    /// The device refused it, for this reason, in words for a person.
    Refused { refusal: Refused, reason: String },
}

/// Why a device refused a change, as a name to act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refused {
    /// Its target is not one that the device allows to be added from elsewhere.
    NotAllowed,
    /// A service of the tunnel has its name.
    NameTaken,
    /// The tunnel has no service of its name.
    NoSuchService,
    /// The service was set on the device, which alone changes or removes it.
    SetOnDevice,
    /// It sets plain access.
    PlainAccess,
    /// The tunnel has as many services as it may.
    Full,
    /// A reason of a later release.
    #[serde(other)]
    Other,
}

/// The device's answer to one change, by its id, as an agent reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answered {
    pub id: String,
    #[serde(flatten)]
    pub answer: Answer,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Read {
    Asked(Box<Asked>),
    Other(IgnoredAny),
}

/// Reads the changes an owner asked as far as each is one: a change or an answer of a
/// later release is none to this one, and stops nobody from reading the rest, as
/// `service::copy` reads a tunnel's services.
pub(crate) fn readable<'de, D: Deserializer<'de>>(asked: D) -> Result<Vec<Asked>, D::Error> {
    let asked = Vec::<Read>::deserialize(asked)?;
    Ok(asked
        .into_iter()
        .filter_map(|read| match read {
            Read::Asked(asked) => Some(*asked),
            Read::Other(_) => None,
        })
        .collect())
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Change::Add { name, target } => write!(f, "add {name} to {target}"),
            Change::Set { name, target } => write!(f, "set {name} to {target}"),
            Change::Remove { name } => write!(f, "remove {name}"),
        }
    }
}
