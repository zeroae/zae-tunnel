use std::{
    fmt,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::{Instant, sleep},
};
use zae_tunnel_client::{AccessToken, Client, Error};
use zae_tunnel_test_app::content;

use crate::{named, tap::Tap};

/// How many small echoes are timed at least, one after another until the transfers are
/// done, and how far apart.
const ECHOES: usize = 20;
const APART: Duration = Duration::from_millis(100);

/// What a small echo sends.
const SMALL: &[u8] = b"a small echo\n";

/// What the short subset saw: one client, one session with the hybrid key exchange, streams
/// to three services at once.
#[derive(Clone, Debug, PartialEq)]
pub struct Subset {
    /// How many sessions the broker was asked for.
    pub sessions: usize,
    /// The session's encryption protocol, as the client prints it, and whether it has a
    /// hybrid key exchange: with nothing set on the device, a client and an agent of this
    /// release have one (ADR-0003-001, decision 10).
    pub encryption: String,
    pub hybrid: bool,
    /// The bytes of the echo before the transfers, all of which came back.
    pub echoed: usize,
    /// How many small echoes were timed while the transfers ran, and their median time.
    pub echoes: usize,
    pub echo_delay: Duration,
    pub bytes: u64,
    /// To the device and from it, each with whether its checksum matched.
    pub sent: Duration,
    pub sent_matches: bool,
    pub received: Duration,
    pub received_matches: bool,
}

impl Subset {
    /// Whether all that it checks held, a session with the hybrid key exchange among it.
    /// The times and the rates are recorded only.
    pub fn passed(&self) -> bool {
        let carried = self.echoed > 0 && self.sent_matches && self.received_matches;
        self.sessions == 1 && self.hybrid && carried
    }
}

/// Echoes a known payload through a service at the test app's `echo`, then sends so many
/// bytes of the test app's content to its `sink` while as many come from its `source`,
/// and times small echoes until both are done. All of it goes over one client, so one
/// session carries streams to the three services at once.
pub async fn subset<F, T>(
    broker: &str,
    access_token: F,
    tunnel: &str,
    [echo, sink, source]: [&str; 3],
    bytes: u64,
) -> Result<Subset, Error>
where
    F: Fn() -> T + Send + Sync + 'static,
    T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
{
    let tap = Tap::start(broker).await?;
    let client = Client::new(tap.url(), access_token)?;

    let mut echoing = client.connect(tunnel, echo).await?;
    let encryption = echoing.encryption().clone();
    let echoed = echo_payload(&mut echoing).await?;
    let mut to_sink = client.connect(tunnel, sink).await?;
    let mut from_source = client.connect(tunnel, source).await?;

    let transfers =
        async { tokio::try_join!(send(&mut to_sink, bytes), receive(&mut from_source, bytes)) };
    let ((sent, received), delays) = during(transfers, &mut echoing).await?;
    drop((echoing, to_sink, from_source));
    client.close().await;

    let (sent, sent_matches) = sent;
    let (received, received_matches) = received;
    Ok(Subset {
        sessions: tap.sessions(),
        encryption: encryption.to_string(),
        hybrid: encryption.is_hybrid(),
        echoed,
        echoes: delays.len(),
        echo_delay: median(delays),
        bytes,
        sent,
        sent_matches,
        received,
        received_matches,
    })
}

/// The SHA-256 of the test app's content, as a report has it.
fn checksum(bytes: u64) -> String {
    let mut hash = Sha256::new();
    content(bytes).for_each(|chunk| hash.update(&chunk));
    hex(hash)
}

fn hex(hash: Sha256) -> String {
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

async fn echo_payload<S>(stream: &mut S) -> Result<usize, Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let payload: Vec<u8> = content(64 * 1024).flatten().collect();
    let mut answer = vec![0; payload.len()];
    let (mut reader, mut writer) = tokio::io::split(stream);
    let send = writer.write_all(&payload);
    let receive = reader.read_exact(&mut answer);
    tokio::try_join!(send, receive).map_err(named)?;
    if answer != payload {
        return Err(Error::SessionLost("the echo sent something else".into()));
    }
    Ok(answer.len())
}

/// Sends the content to the sink, and whether its report names the same checksum.
async fn send<S>(stream: &mut S, bytes: u64) -> Result<(Duration, bool), Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let began = Instant::now();
    let count = format!("{bytes}\n");
    stream.write_all(count.as_bytes()).await.map_err(named)?;
    for chunk in content(bytes) {
        stream.write_all(&chunk).await.map_err(named)?;
    }
    let mut report = String::new();
    stream.read_to_string(&mut report).await.map_err(named)?;
    let took = began.elapsed();
    Ok((took, report == format!("{bytes} {}\n", checksum(bytes))))
}

/// Has the source send its content, and whether what came has the same checksum.
async fn receive<S>(stream: &mut S, bytes: u64) -> Result<(Duration, bool), Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let began = Instant::now();
    let count = format!("{bytes}\n");
    stream.write_all(count.as_bytes()).await.map_err(named)?;
    let mut hash = Sha256::new();
    let mut received = 0;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = stream.read(&mut buffer).await.map_err(named)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
        received += read as u64;
    }
    let took = began.elapsed();
    Ok((took, received == bytes && hex(hash) == checksum(bytes)))
}

/// Does `work` and times small echoes until it is done. The first error of either ends
/// both.
async fn during<T, S>(
    work: impl Future<Output = Result<T, Error>>,
    echoing: &mut S,
) -> Result<(T, Vec<Duration>), Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let done = AtomicBool::new(false);
    let work = async {
        let worked = work.await;
        done.store(true, Ordering::Relaxed);
        worked
    };
    tokio::try_join!(work, time_echoes(echoing, &done))
}

/// Times small echoes, one at a time, at least [`ECHOES`] of them and until `done`.
async fn time_echoes<S>(stream: &mut S, done: &AtomicBool) -> Result<Vec<Duration>, Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut delays = Vec::with_capacity(ECHOES);
    let mut answer = vec![0; SMALL.len()];
    while delays.len() < ECHOES || !done.load(Ordering::Relaxed) {
        let began = Instant::now();
        stream.write_all(SMALL).await.map_err(named)?;
        stream.read_exact(&mut answer).await.map_err(named)?;
        delays.push(began.elapsed());
        if answer != SMALL {
            return Err(Error::SessionLost("the echo sent something else".into()));
        }
        sleep(APART).await;
    }
    Ok(delays)
}

fn median(mut delays: Vec<Duration>) -> Duration {
    delays.sort();
    delays.get(delays.len() / 2).copied().unwrap_or_default()
}

impl fmt::Display for Subset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let yes = |it| if it { "yes" } else { "no" };
        let rate = |took: &Duration| (self.bytes as f64 / took.as_secs_f64()).round();
        writeln!(f, "sessions started: {}", self.sessions)?;
        writeln!(f, "encrypted with: {}", self.encryption)?;
        writeln!(f, "bytes echoed: {}", self.echoed)?;
        writeln!(
            f,
            "echo delay, the median of {} during the transfers: {} ms",
            self.echoes,
            self.echo_delay.as_millis()
        )?;
        writeln!(
            f,
            "sent {} bytes in {:.2} s: {} bytes a second, checksum matches: {}",
            self.bytes,
            self.sent.as_secs_f64(),
            rate(&self.sent),
            yes(self.sent_matches),
        )?;
        write!(
            f,
            "received {} bytes in {:.2} s: {} bytes a second, checksum matches: {}",
            self.bytes,
            self.received.as_secs_f64(),
            rate(&self.received),
            yes(self.received_matches),
        )
    }
}

#[cfg(test)]
mod tests {
    use tokio::net::{TcpListener, TcpStream};

    use super::*;

    /// An app on loopback that reads a line and so many bytes more, and answers with
    /// `answer`.
    async fn answering(more: usize, answer: Vec<u8>) -> TcpStream {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut line = Vec::new();
            while !line.ends_with(b"\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).await.unwrap();
                line.push(byte[0]);
            }
            stream.read_exact(&mut vec![0; more]).await.unwrap();
            stream.write_all(&answer).await.unwrap();
        });
        TcpStream::connect(address).await.unwrap()
    }

    #[tokio::test]
    async fn the_test_apps_report_and_content_match() {
        let app = zae_tunnel_test_app::TestApp::start(Default::default())
            .await
            .unwrap();
        let mut sink = TcpStream::connect(app.sink).await.unwrap();
        let mut source = TcpStream::connect(app.source).await.unwrap();

        let (_, sent) = send(&mut sink, 1_000_003).await.unwrap();
        let (_, received) = receive(&mut source, 1_000_003).await.unwrap();

        assert!(sent, "the sink's report does not match");
        assert!(received, "the source's content does not match");
    }

    #[tokio::test]
    async fn another_report_or_other_content_does_not_match() {
        let report = format!("1000 {}\n", "0".repeat(64)).into_bytes();
        let (_, sent) = send(&mut answering(1000, report).await, 1000)
            .await
            .unwrap();
        let other: Vec<u8> = content(1000).flatten().map(|byte| !byte).collect();
        let (_, received) = receive(&mut answering(0, other).await, 1000).await.unwrap();
        let short: Vec<u8> = content(999).flatten().collect();
        let (_, cut_off) = receive(&mut answering(0, short).await, 1000).await.unwrap();

        assert!(!sent && !received && !cut_off);
    }

    #[tokio::test]
    async fn small_echoes_go_on_until_the_transfers_are_done() {
        let app = zae_tunnel_test_app::TestApp::start(Default::default())
            .await
            .unwrap();
        let mut echo = TcpStream::connect(app.echo).await.unwrap();
        let done = AtomicBool::new(false);
        let transfers = async {
            sleep(APART * (ECHOES as u32 + 10)).await;
            done.store(true, Ordering::Relaxed);
        };

        let ((), delays) = tokio::join!(transfers, time_echoes(&mut echo, &done));

        assert!(delays.unwrap().len() > ECHOES);
    }

    #[tokio::test]
    async fn a_transfer_that_fails_ends_the_echoes_at_once() {
        // An app that takes a connection and never answers.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut silent = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let failed = async { Err::<(), _>(Error::SessionLost("the sink is gone".into())) };

        let ended = tokio::time::timeout(Duration::from_secs(5), during(failed, &mut silent));

        let ended = ended.await.expect("it waited for the echoes");
        assert_eq!(
            ended.unwrap_err(),
            Error::SessionLost("the sink is gone".into())
        );
        drop(listener);
    }

    #[test]
    fn a_subset_over_a_session_without_the_hybrid_key_exchange_did_not_pass() {
        let passed = Subset {
            sessions: 1,
            encryption: "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256 (hybrid)".into(),
            hybrid: true,
            echoed: 65_536,
            echoes: 20,
            echo_delay: Duration::from_millis(3),
            bytes: 1000,
            sent: Duration::from_millis(5),
            sent_matches: true,
            received: Duration::from_millis(5),
            received_matches: true,
        };
        let first = Subset {
            encryption: "Noise_IK_25519_ChaChaPoly_SHA256".into(),
            hybrid: false,
            ..passed.clone()
        };

        assert!(passed.passed());
        assert!(!first.passed(), "{first}");
        let printed = first.to_string();
        let line = "encrypted with: Noise_IK_25519_ChaChaPoly_SHA256\n";
        assert!(printed.contains(line), "{printed}");
    }

    #[test]
    fn the_median_is_the_middle_one() {
        let ms = Duration::from_millis;
        assert_eq!(median(vec![ms(9), ms(1), ms(5)]), ms(5));
        assert_eq!(median(vec![]), Duration::ZERO);
    }
}
