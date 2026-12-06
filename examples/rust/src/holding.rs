use std::{fmt, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::{Instant, interval},
};
use zae_tunnel_client::{AccessToken, Client, Error};

use crate::{Count, named, tap::Tap};

/// What came of a stream that was held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    /// How many times bytes were sent, and came back.
    pub echoes: usize,
    /// What the broker was asked for meanwhile.
    pub count: Count,
}

/// Holds one stream to a service at an app that sends back what it gets, and has bytes
/// echoed over it once a second.
pub async fn hold<F, T>(
    broker: &str,
    access_token: F,
    tunnel: &str,
    service: &str,
    time: Duration,
) -> Result<Held, Error>
where
    F: Fn() -> T + Send + Sync + 'static,
    T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
{
    let tap = Tap::start(broker).await?;
    let client = Client::new(tap.url(), access_token)?;
    let mut stream = client.connect(tunnel, service).await?;

    let began = Instant::now();
    let mut seconds = interval(Duration::from_secs(1));
    let mut echoes = 0;
    while began.elapsed() < time {
        seconds.tick().await;
        let sent = format!("echo {echoes:>8}\n");
        let mut answer = vec![0; sent.len()];
        stream.write_all(sent.as_bytes()).await.map_err(named)?;
        stream.read_exact(&mut answer).await.map_err(named)?;
        if answer != sent.as_bytes() {
            return Err(Error::SessionLost("the app sent something else".into()));
        }
        echoes += 1;
    }
    drop(stream);
    client.close().await;
    let count = Count {
        sessions: tap.sessions(),
        further_grants: tap.further_grants(),
    };
    Ok(Held { echoes, count })
}

impl fmt::Display for Held {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Held { echoes, count } = self;
        write!(f, "echoes: {echoes}, {count}")
    }
}
