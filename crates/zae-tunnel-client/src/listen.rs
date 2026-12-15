//! A port of this machine that leads to a service.

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use tokio::{
    net::{TcpListener, TcpStream},
    task::{self, JoinHandle},
    time::sleep,
};
use zae_tunnel_types::{ServiceName, Target};

use crate::{Client, Encryption, Error, tunnels::target};

/// How long a listener takes no connection after the machine had none to give, as where
/// the program has as many files open as it may.
const BREATH: Duration = Duration::from_millis(100);

/// How a listener listens. By default it is at `127.0.0.1`, on a port that the system
/// picks.
pub struct ListenOptions {
    address: IpAddr,
    port: u16,
    on_error: Arc<dyn Fn(Error) + Send + Sync>,
    on_session: Arc<dyn Fn(&Encryption) + Send + Sync>,
}

impl Default for ListenOptions {
    fn default() -> ListenOptions {
        ListenOptions {
            address: Ipv4Addr::LOCALHOST.into(),
            port: 0,
            on_error: Arc::new(|_| {}),
            on_session: Arc::new(|_| {}),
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
    /// What an app on the device does to a connection of its own, such as break it off, is
    /// no error: it is done to the connection here too.
    pub fn on_error(mut self, report: impl Fn(Error) + Send + Sync + 'static) -> ListenOptions {
        self.on_error = Arc::new(report);
        self
    }

    /// Calls `report` with a session's encryption when a connection to the listener is the
    /// first that the client has in the session: as the session starts, or as the client
    /// joins one that another client of the person's started. It is called where the
    /// connections are carried, so it does not wait for anything.
    pub fn on_session(
        mut self,
        report: impl Fn(&Encryption) + Send + Sync + 'static,
    ) -> ListenOptions {
        self.on_session = Arc::new(report);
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

/// A port of this machine that leads to a service, until it is closed or dropped. What
/// was connected before goes on.
///
/// Any program on the machine can use the port: see [`Client::listen`].
#[derive(Debug)]
pub struct Listener {
    address: SocketAddr,
    service: ServiceName,
    /// What takes its connections, until it is closed.
    accepting: Option<JoinHandle<()>>,
}

impl Listener {
    /// Where it listens.
    pub fn local_addr(&self) -> SocketAddr {
        self.address
    }

    /// The name of the service that it leads to.
    pub fn service(&self) -> &str {
        self.service.as_str()
    }

    /// Closes its port, and returns once nothing listens there. A listener that is dropped
    /// closes its port too, but a moment later, when the runtime gets to it, and until
    /// then the port still takes connections.
    pub async fn close(mut self) {
        if let Some(accepting) = self.accepting.take() {
            accepting.abort();
            // It ends once what holds the port is dropped.
            let _ = accepting.await;
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(accepting) = &self.accepting {
            accepting.abort();
        }
    }
}

impl Client {
    /// Opens a port of this machine that leads to a service of a tunnel, by their names,
    /// for software that cannot open a stream itself. Each connection to the port gets a
    /// stream of its own, in the client's session to the tunnel.
    ///
    /// **Any program on the machine can use the port**, whoever runs it, and reaches the
    /// app on the device as this client's person. The port asks for no password: if the app
    /// is not for everybody on the machine, the app has to ask. A program that can open
    /// a stream itself has no need of a port, with [`Client::connect`].
    ///
    /// The broker is asked whether the person has the service, and what they do not have
    /// fails at once. That starts no session, which the first connection does if there is
    /// none. On an error the connection is reset, and the error is reported to
    /// [`ListenOptions::on_error`]. The listener goes on.
    pub async fn listen(
        &self,
        tunnel: &str,
        service: &str,
        options: ListenOptions,
    ) -> Result<Listener, Error> {
        let mut listeners = self.listen_all(tunnel, [(service, options)]).await?;
        Ok(listeners.remove(0))
    }

    /// Opens a port of this machine for each of several services of one tunnel, by their
    /// names, each as its options say, as [`Client::listen`] does for one. They are in the
    /// client's one session to the tunnel (ADR-0001-004), which the first connection to any of
    /// them starts. A service may be named more than once, for a port of each.
    ///
    /// Nothing listens before the broker has said that the person has every service, and
    /// every port is open: where one of them fails, none is left open, and the error is
    /// that of the first that failed. The listeners are in the order of the services.
    pub async fn listen_all<S: AsRef<str>>(
        &self,
        tunnel: &str,
        services: impl IntoIterator<Item = (S, ListenOptions)>,
    ) -> Result<Vec<Listener>, Error> {
        let wanted = services.into_iter().map(|(service, options)| {
            let target = target(tunnel, service.as_ref())?;
            Ok((target, options))
        });
        let wanted: Vec<(Target, ListenOptions)> = wanted.collect::<Result<_, Error>>()?;
        for (target, _) in &wanted {
            self.check(target).await?;
        }
        let mut bound = Vec::new();
        for (target, options) in wanted {
            let address = SocketAddr::new(options.address, options.port);
            let unavailable = |error| Error::PortUnavailable(format!("{address}: {error}"));
            let listener = TcpListener::bind(address).await.map_err(unavailable)?;
            let address = listener.local_addr().map_err(unavailable)?;
            bound.push((listener, address, target, options));
        }
        // Each takes connections once all are open, so that none was used of a call that
        // failed.
        let listeners = bound
            .into_iter()
            .map(|(listener, address, target, options)| {
                let service = target.service.clone();
                let accepting = task::spawn(accept(listener, self.clone(), target, options));
                Listener {
                    address,
                    service,
                    accepting: Some(accepting),
                }
            });
        Ok(listeners.collect())
    }
}

/// Opens a stream for each connection that comes in.
async fn accept(listener: TcpListener, client: Client, target: Target, options: ListenOptions) {
    loop {
        match listener.accept().await {
            Ok((connection, _)) => {
                let (client, target) = (client.clone(), target.clone());
                let (on_error, on_session) = (options.on_error.clone(), options.on_session.clone());
                task::spawn(async move {
                    let served = serve(connection, client, &target, &*on_session).await;
                    if let Err(error) = served {
                        on_error(error);
                    }
                });
            }
            Err(_) => sleep(BREATH).await,
        }
    }
}

/// Carries a connection over a stream of its own, and closes it.
async fn serve(
    connection: TcpStream,
    client: Client,
    target: &Target,
    on_session: &(dyn Fn(&Encryption) + Send + Sync),
) -> Result<(), Error> {
    let stream = match client.open(target).await {
        Ok(stream) => stream,
        Err(error) => {
            // An app is not to take this for an answer.
            let _ = connection.set_zero_linger();
            return Err(error);
        }
    };
    if stream.is_first() {
        on_session(stream.encryption());
    }
    // The stream keeps its session.
    drop(client);
    match stream.carry(connection).await {
        Ok(()) => Ok(()),
        Err(error) => Error::of(&error).cloned().map_or(Ok(()), Err),
    }
}
