//! The removal of a tunnel at its device.

use std::{fmt, io};

use crate::{Error, FindError, Registration, Remote, Tunnels, node::Node};

/// How a tunnel went from its device.
#[derive(Debug)]
pub enum Unregistered {
    /// Its broker removed it, or had already, and then its files went.
    ThroughBroker(Registration),
    /// AWS no longer knows its node, as after its owner removed it through its broker
    /// while its agent was stopped, so its broker cannot be told: a node that AWS does
    /// not know signs nothing. Its files went, since they can be used for nothing else.
    NodeUnknown(Registration),
}

impl Unregistered {
    /// The registration that went.
    pub fn registration(&self) -> &Registration {
        match self {
            Unregistered::ThroughBroker(it) | Unregistered::NodeUnknown(it) => it,
        }
    }
}

/// Why a tunnel is not removed.
#[derive(Debug)]
pub enum UnregisterError {
    /// No one tunnel on this machine is called so.
    Find(FindError),
    /// Its registration is no use, and what of it is none.
    Unusable(String),
    /// Its broker did not remove it, and it is kept.
    Broker(Error),
    /// Its broker removed it, and its files cannot be removed.
    Files(io::Error),
}

/// Removes a tunnel that a person calls so, by its name or its id: its broker removes it
/// and ends its sessions, and then its files go. An agent that runs it serves it no more
/// once it sees that they are gone. Where AWS no longer knows the tunnel's node, only its
/// files go.
pub async fn unregister(
    called: &str,
    tunnels: &Tunnels,
    remote: &Remote,
) -> Result<Unregistered, UnregisterError> {
    let (id, registration) = tunnels.find(called).map_err(UnregisterError::Find)?;
    let node = Node::new(remote.clone(), registration.clone(), tunnels.clone());
    let node = node.map_err(UnregisterError::Unusable)?;
    let unregistered = match node.deregister().await {
        Ok(()) => Unregistered::ThroughBroker(registration),
        // Its owner removed it through the broker already.
        Err(Error::Refused { kind, .. }) if kind == "not_your_tunnel" => {
            Unregistered::ThroughBroker(registration)
        }
        Err(_) if node.unknown() => Unregistered::NodeUnknown(registration),
        Err(error) => return Err(UnregisterError::Broker(error)),
    };
    tunnels.remove(&id).map_err(UnregisterError::Files)?;
    Ok(unregistered)
}

impl fmt::Display for UnregisterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UnregisterError::Find(error) => error.fmt(f),
            UnregisterError::Unusable(why) => {
                write!(f, "the tunnel's registration is no use: {why}")
            }
            UnregisterError::Broker(error) => write!(
                f,
                "the tunnel is kept, since its broker did not remove it: {}",
                error.by("the broker")
            ),
            UnregisterError::Files(error) => write!(
                f,
                "the broker removed the tunnel, and its files could not be removed: {error}"
            ),
        }
    }
}

impl std::error::Error for UnregisterError {}
