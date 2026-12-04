//! A port of this machine that leads to a mapping.

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, SocketAddr},
};

use ::http::Method;
use serde_json::json;
use tokio::net::TcpListener;
use zae_tunnel_types::Target;

use crate::{Client, Error, connect::target};

/// How a listener listens. By default it is at `127.0.0.1`, on a port that the system
/// picks.
pub struct ListenOptions {
    address: IpAddr,
    port: u16,
}

impl Default for ListenOptions {
    fn default() -> ListenOptions {
        ListenOptions {
            address: Ipv4Addr::LOCALHOST.into(),
            port: 0,
        }
    }
}

impl ListenOptions {
    /// Listens on this port.
    pub fn port(mut self, port: u16) -> ListenOptions {
        self.port = port;
        self
    }

    /// Listens at this address of the machine's in place of `127.0.0.1`. At any but a
    /// loopback address, whoever reaches the machine over the network can use the
    /// listener.
    pub fn address(mut self, address: IpAddr) -> ListenOptions {
        self.address = address;
        self
    }
}

impl fmt::Debug for ListenOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListenOptions")
            .field("address", &self.address)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

/// A port of this machine that leads to a mapping, until it is dropped.
#[derive(Debug)]
pub struct Listener {
    address: SocketAddr,
    _listener: TcpListener,
}

impl Listener {
    /// Where it listens.
    pub fn local_addr(&self) -> SocketAddr {
        self.address
    }
}

impl Client {
    /// Opens a port of this machine that leads to a mapping of a tunnel, by their names.
    ///
    /// The broker is asked whether the person has the mapping, and what they do not have
    /// fails at once. That starts no session.
    pub async fn listen(
        &self,
        tunnel: &str,
        mapping: &str,
        options: ListenOptions,
    ) -> Result<Listener, Error> {
        let target = target(tunnel, mapping)?;
        let _: Target = self
            .call(Method::POST, "/check", Some(json!(target)))
            .await?;
        let address = SocketAddr::new(options.address, options.port);
        let unavailable = |error| Error::PortUnavailable(format!("{address}: {error}"));
        let listener = TcpListener::bind(address).await.map_err(unavailable)?;
        Ok(Listener {
            address: listener.local_addr().map_err(unavailable)?,
            _listener: listener,
        })
    }
}
