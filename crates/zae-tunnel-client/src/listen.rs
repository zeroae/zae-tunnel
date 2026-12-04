//! A port of this machine that leads to a mapping.

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use ::http::Method;
use serde_json::json;
use tokio::{
    net::{TcpListener, TcpStream},
    task::{self, AbortHandle},
    time::sleep,
};
use zae_tunnel_types::Target;

use crate::{Client, Error, tunnels::target};

/// How long a listener takes no connection after the machine had none to give, as where
/// the program has as many files open as it may.
const BREATH: Duration = Duration::from_millis(100);

/// How a listener listens. By default it is at `127.0.0.1`, on a port that the system
/// picks.
pub struct ListenOptions {
    address: IpAddr,
    port: u16,
    on_error: Arc<dyn Fn(Error) + Send + Sync>,
}

impl Default for ListenOptions {
    fn default() -> ListenOptions {
        ListenOptions {
            address: Ipv4Addr::LOCALHOST.into(),
            port: 0,
            on_error: Arc::new(|_| {}),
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

    /// Calls `report` with the error that ends a connection. It is called where the
    /// connections are carried, so it does not wait for anything.
    ///
    /// What an app on the box does to a connection of its own, such as break it off, is
    /// no error: it is done to the connection here too.
    pub fn on_error(mut self, report: impl Fn(Error) + Send + Sync + 'static) -> ListenOptions {
        self.on_error = Arc::new(report);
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

/// A port of this machine that leads to a mapping, until it is dropped. What was
/// connected before goes on.
///
/// Any program on the machine can use the port: see [`Client::listen`].
#[derive(Debug)]
pub struct Listener {
    address: SocketAddr,
    accepting: AbortHandle,
}

impl Listener {
    /// Where it listens.
    pub fn local_addr(&self) -> SocketAddr {
        self.address
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

impl Client {
    /// Opens a port of this machine that leads to a mapping of a tunnel, by their names,
    /// for software that cannot open a stream itself. Each connection to the port gets a
    /// stream of its own, in the client's session to the tunnel.
    ///
    /// **Any program on the machine can use the port**, whoever runs it, and reaches the
    /// app on the box as this client's person. The port asks for no password: if the app
    /// is not for everybody on the machine, the app has to ask. A program that can open
    /// a stream itself has no need of a port, with [`Client::connect`].
    ///
    /// The broker is asked whether the person has the mapping, and what they do not have
    /// fails at once. That starts no session, which the first connection does if there is
    /// none. On an error the connection is reset, and the error is reported to
    /// [`ListenOptions::on_error`]. The listener goes on.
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
        let address = listener.local_addr().map_err(unavailable)?;
        let accepting = task::spawn(accept(listener, self.clone(), target, options.on_error));
        Ok(Listener {
            address,
            accepting: accepting.abort_handle(),
        })
    }
}

/// Opens a stream for each connection that comes in.
async fn accept(
    listener: TcpListener,
    client: Client,
    target: Target,
    on_error: Arc<dyn Fn(Error) + Send + Sync>,
) {
    loop {
        match listener.accept().await {
            Ok((connection, _)) => {
                let (client, target) = (client.clone(), target.clone());
                let on_error = on_error.clone();
                task::spawn(async move {
                    if let Err(error) = serve(connection, client, &target).await {
                        on_error(error);
                    }
                });
            }
            Err(_) => sleep(BREATH).await,
        }
    }
}

/// Carries a connection over a stream of its own, and closes it.
async fn serve(connection: TcpStream, client: Client, target: &Target) -> Result<(), Error> {
    let stream = match client.open(target).await {
        Ok(stream) => stream,
        Err(error) => {
            // An app is not to take this for an answer.
            let _ = connection.set_zero_linger();
            return Err(error);
        }
    };
    // The stream keeps its session.
    drop(client);
    match stream.carry(connection).await {
        Ok(()) => Ok(()),
        Err(error) => Error::of(&error).cloned().map_or(Ok(()), Err),
    }
}
