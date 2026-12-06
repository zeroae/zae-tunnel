use std::{fmt, num::NonZeroU64, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::Instant,
};
use zae_tunnel_client::{AccessToken, Client, Error};

use crate::named;

/// What the test app's source and sink are sent and send at most at once.
const CHUNK: u64 = 64 * 1024;

/// How long a transfer took each way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transferred {
    pub bytes: u64,
    /// To the device, and from it.
    pub sent: Duration,
    pub received: Duration,
}

/// Sends so many bytes to a service at the test app's `sink`, and then has as many sent
/// from one to its `source`, each under the client's rate cap if there is one. The device
/// sends under its own. Neither time has the start of the session in it.
pub async fn transfer<F, T>(
    broker: &str,
    access_token: F,
    tunnel: &str,
    sink: &str,
    source: &str,
    bytes: u64,
    rate_cap: Option<NonZeroU64>,
) -> Result<Transferred, Error>
where
    F: Fn() -> T + Send + Sync + 'static,
    T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
{
    let client = Client::new(broker, access_token)?;
    client.set_rate_cap(rate_cap);
    let else_sent = || Error::SessionLost("the app sent something else".into());

    let mut stream = client.connect(tunnel, sink).await?;
    let began = Instant::now();
    stream
        .write_all(format!("{bytes}\n").as_bytes())
        .await
        .map_err(named)?;
    let mut sent = 0;
    while sent < bytes {
        let chunk = CHUNK.min(bytes - sent);
        let chunk = vec![7; chunk as usize];
        stream.write_all(&chunk).await.map_err(named)?;
        sent += chunk.len() as u64;
    }
    let mut report = String::new();
    stream.read_to_string(&mut report).await.map_err(named)?;
    let sent = began.elapsed();
    if !report.starts_with(&format!("{bytes} ")) {
        return Err(else_sent());
    }

    let mut stream = client.connect(tunnel, source).await?;
    let began = Instant::now();
    stream
        .write_all(format!("{bytes}\n").as_bytes())
        .await
        .map_err(named)?;
    stream.shutdown().await.map_err(named)?;
    let mut buffer = vec![0; CHUNK as usize];
    let mut received = 0;
    loop {
        let count = stream.read(&mut buffer).await.map_err(named)?;
        if count == 0 {
            break;
        }
        for (at, byte) in buffer[..count].iter().enumerate() {
            let at = received + at as u64;
            if at >= bytes || *byte != (at / 8).to_le_bytes()[(at % 8) as usize] {
                return Err(else_sent());
            }
        }
        received += count as u64;
    }
    if received != bytes {
        return Err(else_sent());
    }
    let received = began.elapsed();
    drop(stream);
    client.close().await;
    Ok(Transferred {
        bytes,
        sent,
        received,
    })
}

impl fmt::Display for Transferred {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Transferred {
            bytes,
            sent,
            received,
        } = self;
        let rate = |took: &Duration| (*bytes as f64 / took.as_secs_f64()).round();
        let took = |took: &Duration| took.as_secs_f64();
        writeln!(
            f,
            "sent {bytes} bytes in {:.2} s: {} bytes a second",
            took(sent),
            rate(sent),
        )?;
        write!(
            f,
            "received {bytes} bytes in {:.2} s: {} bytes a second",
            took(received),
            rate(received),
        )
    }
}
