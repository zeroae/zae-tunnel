use std::{
    fmt,
    time::{Duration, Instant},
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::sleep,
};
use zae_tunnel_client::{AccessToken, Client, Error, ListenOptions};

use crate::tap::Tap;

/// What a transfer through a listener came to, whose network carried nothing for a while
/// in the middle of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    /// How long nothing crossed.
    pub cut: Duration,
    /// How many sessions the broker was asked for, and to resume.
    pub sessions: usize,
    pub resumes: usize,
    /// How many bytes were sent, and whether all came back as they were sent.
    pub sent: usize,
    pub intact: bool,
    /// Whether the connection to the listener was there throughout.
    pub stayed_open: bool,
}

/// Sends `length` bytes through a listener for a service at an app that sends back what it
/// gets, and has the client's network carry nothing for `cut` once a quarter of them are
/// back.
pub async fn cut<F, T>(
    broker: &str,
    access_token: F,
    tunnel: &str,
    service: &str,
    cut: Duration,
    length: usize,
) -> Result<Cut, Error>
where
    F: Fn() -> T + Send + Sync + 'static,
    T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
{
    let tap = Tap::start(broker).await?;
    let client = Client::new(tap.url(), access_token)?;
    let listener = client.listen(tunnel, service, ListenOptions::default());
    let listener = listener.await?;
    let lost = |error: std::io::Error| Error::SessionLost(error.to_string());
    let connection = TcpStream::connect(listener.local_addr()).await;
    let mut connection = connection.map_err(lost)?;
    let (mut reader, mut writer) = connection.split();

    let payload: Vec<u8> = (0..length).map(|at| (at % 251) as u8).collect();
    let mut back = vec![0; length];
    let mut stayed_open = true;
    let send = async {
        writer.write_all(&payload).await?;
        writer.shutdown().await
    };
    let receive = async {
        let mut read = 0;
        let mut held = false;
        while read < length {
            let count = reader.read(&mut back[read..]).await?;
            if count == 0 {
                stayed_open = false;
                break;
            }
            read += count;
            if !held && read >= length / 4 {
                held = true;
                let since = Instant::now();
                tap.hold(true);
                sleep(cut.saturating_sub(since.elapsed())).await;
                tap.hold(false);
            }
        }
        Ok::<_, std::io::Error>(read)
    };
    let (sent, received) = tokio::join!(send, receive);
    let received = received.inspect_err(|_| stayed_open = false);
    let intact = sent.is_ok() && received.is_ok_and(|read| read == length) && back == payload;
    drop(listener);
    client.close().await;
    Ok(Cut {
        cut,
        sessions: tap.sessions(),
        resumes: tap.resumes(),
        sent: length,
        intact,
        stayed_open,
    })
}

impl fmt::Display for Cut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let yes = |it| if it { "yes" } else { "no" };
        writeln!(
            f,
            "seconds the network carried nothing: {}",
            self.cut.as_secs()
        )?;
        writeln!(f, "sessions started: {}", self.sessions)?;
        writeln!(f, "sessions resumed: {}", self.resumes)?;
        writeln!(f, "bytes sent: {}", self.sent)?;
        writeln!(f, "all came back as they were sent: {}", yes(self.intact))?;
        write!(f, "the connection stayed open: {}", yes(self.stayed_open))
    }
}
