use std::fmt;

use zae_tunnel_client::{AccessToken, Client, Error, ListenOptions, Listener};

use crate::tap::Tap;

/// Listeners that lead to services of one tunnel, and what they had the broker do.
pub struct Listening {
    tap: Tap,
    client: Client,
    tunnel: String,
    listeners: Vec<(String, Listener)>,
}

/// What the broker was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Count {
    pub sessions: usize,
    pub further_grants: usize,
}

impl Listening {
    /// Listens for each service. What ends a connection is told to `report`.
    pub async fn start<F, T>(
        broker: &str,
        access_token: F,
        tunnel: &str,
        services: &[String],
        report: fn(Error),
    ) -> Result<Listening, Error>
    where
        F: Fn() -> T + Send + Sync + 'static,
        T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
    {
        let tap = Tap::start(broker).await?;
        let client = Client::new(tap.url(), access_token)?;
        // One call for every service, all in one session.
        let wanted = services
            .iter()
            .map(|service| (service, ListenOptions::default().on_error(report)));
        let listeners = client.listen_all(tunnel, wanted).await?;
        let listeners = listeners
            .into_iter()
            .map(|listener| (listener.service().to_owned(), listener))
            .collect();
        Ok(Listening {
            tap,
            client,
            tunnel: tunnel.to_owned(),
            listeners,
        })
    }

    /// Each service's listener.
    pub fn listeners(&self) -> &[(String, Listener)] {
        &self.listeners
    }

    /// Opens a stream to each of the services, as a program does that needs no port.
    pub async fn connect(&self) -> Result<(), Error> {
        let mut streams = Vec::new();
        for (service, _) in &self.listeners {
            streams.push(self.client.connect(&self.tunnel, service).await?);
        }
        Ok(())
    }

    /// What the broker was asked for until now.
    pub fn count(&self) -> Count {
        Count {
            sessions: self.tap.sessions(),
            further_grants: self.tap.further_grants(),
        }
    }
}

impl fmt::Display for Count {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Count {
            sessions,
            further_grants,
        } = self;
        write!(
            f,
            "sessions started: {sessions}, further grants: {further_grants}"
        )
    }
}
