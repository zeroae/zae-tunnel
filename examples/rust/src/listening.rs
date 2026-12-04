use std::fmt;

use zae_tunnel_client::{AccessToken, Client, Error, ListenOptions, Listener};

use crate::relay::Relay;

/// Listeners that lead to mappings of one tunnel, and what they had the broker do.
pub struct Listening {
    relay: Relay,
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
    /// Listens for each mapping. What ends a connection is told to `report`.
    pub async fn start<F, T>(
        broker: &str,
        access_token: F,
        tunnel: &str,
        mappings: &[String],
        report: fn(Error),
    ) -> Result<Listening, Error>
    where
        F: Fn() -> T + Send + Sync + 'static,
        T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
    {
        let relay = Relay::start(broker).await?;
        let client = Client::new(relay.url(), access_token)?;
        let mut listeners = Vec::new();
        for mapping in mappings {
            let options = ListenOptions::default().on_error(report);
            let listener = client.listen(tunnel, mapping, options).await?;
            listeners.push((mapping.clone(), listener));
        }
        Ok(Listening {
            relay,
            client,
            tunnel: tunnel.to_owned(),
            listeners,
        })
    }

    /// Each mapping's listener.
    pub fn listeners(&self) -> &[(String, Listener)] {
        &self.listeners
    }

    /// Opens a stream to each of the mappings, as a program does that needs no port.
    pub async fn connect(&self) -> Result<(), Error> {
        let mut streams = Vec::new();
        for (mapping, _) in &self.listeners {
            streams.push(self.client.connect(&self.tunnel, mapping).await?);
        }
        Ok(())
    }

    /// What the broker was asked for until now.
    pub fn count(&self) -> Count {
        Count {
            sessions: self.relay.sessions(),
            further_grants: self.relay.further_grants(),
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
