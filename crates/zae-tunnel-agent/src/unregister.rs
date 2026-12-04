//! The removal of a tunnel at its box.

use std::{fmt, io};

use crate::{Error, FindError, Registration, Service, Tunnels, node::Node};

/// Why a tunnel is not removed.
#[derive(Debug)]
pub enum UnregisterError {
    /// No one tunnel on this box is called so.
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
/// once it sees that they are gone.
pub async fn unregister(
    called: &str,
    tunnels: &Tunnels,
    service: &Service,
) -> Result<Registration, UnregisterError> {
    let (id, registration) = tunnels.find(called).map_err(UnregisterError::Find)?;
    let node = Node::new(service.clone(), registration.clone());
    let node = node.map_err(UnregisterError::Unusable)?;
    match node.deregister().await {
        Ok(()) => {}
        // Its owner removed it through the broker already.
        Err(Error::Refused { kind, .. }) if kind == "not_your_tunnel" => {}
        Err(error) => return Err(UnregisterError::Broker(error)),
    }
    tunnels.remove(&id).map_err(UnregisterError::Files)?;
    Ok(registration)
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
