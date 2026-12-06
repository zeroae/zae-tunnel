//! The limits of the protocol that the full list proves against a deployment, each over
//! a client of its own, through a [tap](Tap) that counts what the client asks the broker.

use std::{fmt, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    task::JoinSet,
    time::{Instant, sleep, timeout},
};
use zae_tunnel_client::{AccessToken, Client, Error, Refusal};
use zae_tunnel_test_app::content;

use crate::{echo_line, named, tap::Tap};

/// How long a check waits for what it waits for, at most: a stream to end, a service to
/// go. A grant of the test deployment runs out in two minutes, and the run gives each
/// check a few minutes more than this (scripts/examples/full.mjs).
const LONGEST: Duration = Duration::from_secs(300);

/// What the many streams came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Streams {
    /// How many were open at once, to how many services.
    pub streams: usize,
    pub services: usize,
    /// How many bytes each sent, and how many of them came back as they were sent.
    pub bytes: usize,
    pub intact: usize,
    pub sessions: usize,
}

impl Streams {
    pub fn passed(&self) -> bool {
        self.sessions == 1 && self.intact == self.streams
    }
}

/// Opens `count` streams at once, to two services to apps that send back what they get,
/// each in turn, and has `bytes` echoed over each while all are open. One client, so one
/// session, carries them all.
pub async fn streams<F, T>(
    broker: &str,
    access_token: F,
    tunnel: &str,
    services: [&str; 2],
    count: usize,
    bytes: usize,
) -> Result<Streams, Error>
where
    F: Fn() -> T + Send + Sync + 'static,
    T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
{
    let tap = Tap::start(broker).await?;
    let client = Client::new(tap.url(), access_token)?;
    // The first starts the session, which the rest then share.
    let first = client.connect(tunnel, services[0]).await?;
    let mut opening = JoinSet::new();
    for index in 1..count {
        let (client, tunnel) = (client.clone(), tunnel.to_owned());
        let service = services[index % 2].to_owned();
        opening.spawn(async move { (index, client.connect(&tunnel, &service).await) });
    }
    let mut open = vec![(0, first)];
    while let Some(opened) = opening.join_next().await {
        let (index, stream) = opened.map_err(|error| Error::SessionLost(error.to_string()))?;
        open.push((index, stream?));
    }

    // Each sends bytes of its own: the content, each byte XORed with its index.
    let mut echoing = JoinSet::new();
    for (index, stream) in open {
        echoing.spawn(async move {
            let content = content(bytes as u64).flatten();
            let payload: Vec<u8> = content.map(|byte| byte ^ index as u8).collect();
            let mut back = vec![0; bytes];
            let (mut reader, mut writer) = tokio::io::split(stream);
            let send = writer.write_all(&payload);
            let receive = reader.read_exact(&mut back);
            let echoed = tokio::try_join!(send, receive).map_err(named);
            echoed.map(|_| back == payload)
        });
    }
    let mut intact = 0;
    while let Some(echoed) = echoing.join_next().await {
        let echoed = echoed.map_err(|error| Error::SessionLost(error.to_string()))?;
        intact += usize::from(echoed?);
    }
    client.close().await;
    Ok(Streams {
        streams: count,
        services: services.len(),
        bytes,
        intact,
        sessions: tap.sessions(),
    })
}

impl fmt::Display for Streams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "streams open at once: {}, to {} services",
            self.streams, self.services
        )?;
        writeln!(
            f,
            "streams whose {} bytes came back as they were sent: {}",
            self.bytes, self.intact
        )?;
        write!(f, "sessions started: {}", self.sessions)
    }
}

/// What came of a stream that said nothing for a while.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quiet {
    pub quiet: Duration,
    /// What the stream did afterwards: echoed, or ended with this error.
    pub after: Result<(), Error>,
    pub sessions: usize,
    pub resumes: usize,
}

impl Quiet {
    pub fn passed(&self) -> bool {
        self.after.is_ok() && self.sessions == 1
    }
}

/// Has one line echoed over a stream, then sends nothing over it for `quiet`, and then
/// has one more echoed.
pub async fn quiet<F, T>(
    broker: &str,
    access_token: F,
    tunnel: &str,
    service: &str,
    quiet: Duration,
) -> Result<Quiet, Error>
where
    F: Fn() -> T + Send + Sync + 'static,
    T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
{
    let tap = Tap::start(broker).await?;
    let client = Client::new(tap.url(), access_token)?;
    let mut stream = client.connect(tunnel, service).await?;
    echo_line(&mut stream, "before the quiet\n").await?;
    sleep(quiet).await;
    let after = echo_line(&mut stream, "after the quiet\n").await;
    drop(stream);
    client.close().await;
    Ok(Quiet {
        quiet,
        after,
        sessions: tap.sessions(),
        resumes: tap.resumes(),
    })
}

impl fmt::Display for Quiet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.quiet.as_secs();
        match &self.after {
            Ok(()) => writeln!(f, "quiet for {seconds} s, then it echoed: yes")?,
            Err(error) => writeln!(f, "quiet for {seconds} s, then it ended: {error}")?,
        }
        writeln!(f, "sessions started: {}", self.sessions)?;
        write!(f, "sessions resumed: {}", self.resumes)
    }
}

/// What came of a stream whose session something else ended, or whose grant was not
/// renewed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ended {
    /// How long after it was ready the stream ended, and with what.
    pub after: Duration,
    pub with: Option<Error>,
    /// Whether a stream opened afterwards had a line echoed, where one was opened.
    pub next_works: Option<bool>,
    pub sessions: usize,
    /// How many asks for a further grant the tap refused.
    pub grants_withheld: usize,
}

impl Ended {
    /// Whether the session was lost, and a fresh one then started that works.
    pub fn lost(&self) -> bool {
        matches!(self.with, Some(Error::SessionLost(_)))
            && self.next_works == Some(true)
            && self.sessions == 2
    }

    /// Whether the stream ended as its grant ran out, in the one session.
    pub fn expired(&self) -> bool {
        self.with == Some(Error::Refused(Refusal::GrantExpired))
            && self.grants_withheld > 0
            && self.sessions == 1
    }
}

/// Holds a stream, and has a line echoed over it each second, until it ends. `ready` is
/// called once the first came back: something else is then to end the session, from
/// outside. Once the stream is over, a new one is opened, in a session of its own.
pub async fn lost<F, T>(
    broker: &str,
    access_token: F,
    tunnel: &str,
    service: &str,
    ready: impl FnOnce(),
) -> Result<Ended, Error>
where
    F: Fn() -> T + Send + Sync + 'static,
    T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
{
    let tap = Tap::start(broker).await?;
    let client = Client::new(tap.url(), access_token)?;
    let (after, with) = until_it_ends(&client, tunnel, service, ready).await?;
    let next = async {
        let mut stream = client.connect(tunnel, service).await?;
        echo_line(&mut stream, "the next connection\n").await
    };
    let next_works = next.await.is_ok();
    client.close().await;
    Ok(Ended {
        after,
        with,
        next_works: Some(next_works),
        sessions: tap.sessions(),
        grants_withheld: tap.grants_withheld(),
    })
}

/// Holds a stream, and has a line echoed over it each second, while the tap refuses each
/// ask for a further grant, until the stream ends.
pub async fn expired<F, T>(
    broker: &str,
    access_token: F,
    tunnel: &str,
    service: &str,
) -> Result<Ended, Error>
where
    F: Fn() -> T + Send + Sync + 'static,
    T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
{
    let tap = Tap::start(broker).await?;
    tap.withhold_grants(true);
    let client = Client::new(tap.url(), access_token)?;
    let (after, with) = until_it_ends(&client, tunnel, service, || {}).await?;
    client.close().await;
    Ok(Ended {
        after,
        with,
        next_works: None,
        sessions: tap.sessions(),
        grants_withheld: tap.grants_withheld(),
    })
}

/// Echoes a line each second over a stream until it ends, or [`LONGEST`] is over.
async fn until_it_ends(
    client: &Client,
    tunnel: &str,
    service: &str,
    ready: impl FnOnce(),
) -> Result<(Duration, Option<Error>), Error> {
    let mut stream = client.connect(tunnel, service).await?;
    echo_line(&mut stream, "the first\n").await?;
    ready();
    let began = Instant::now();
    let echoing = async {
        loop {
            sleep(Duration::from_secs(1)).await;
            if let Err(error) = echo_line(&mut stream, "and another\n").await {
                return error;
            }
        }
    };
    let with = timeout(LONGEST, echoing).await.ok();
    Ok((began.elapsed(), with))
}

impl fmt::Display for Ended {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.after.as_secs();
        match &self.with {
            Some(error) => writeln!(f, "the stream ended after {seconds} s: {error}")?,
            None => writeln!(f, "the stream was still open after {seconds} s")?,
        }
        if let Some(works) = self.next_works {
            let works = if works { "yes" } else { "no" };
            writeln!(f, "the next connection works: {works}")?;
        }
        if self.grants_withheld > 0 {
            writeln!(f, "further grants withheld: {}", self.grants_withheld)?;
        }
        write!(f, "sessions started: {}", self.sessions)
    }
}

/// What a stream to a service that the device removed came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unknown {
    /// What the last stream that was tried ended with, if one did.
    pub refused: Option<Error>,
    /// Whether the stream that was open before stayed so.
    pub first_still_echoes: bool,
    pub sessions: usize,
}

impl Unknown {
    pub fn passed(&self) -> bool {
        self.refused == Some(Error::Refused(Refusal::ServiceUnknown)) && self.sessions == 1
    }
}

/// Holds a stream to a service, and calls `ready`: the device is then to remove the service.
/// It opens another stream to it each second, in the same session, whose grant for it the
/// agent still holds, until one is refused.
pub async fn unknown<F, T>(
    broker: &str,
    access_token: F,
    tunnel: &str,
    service: &str,
    ready: impl FnOnce(),
) -> Result<Unknown, Error>
where
    F: Fn() -> T + Send + Sync + 'static,
    T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
{
    let tap = Tap::start(broker).await?;
    let client = Client::new(tap.url(), access_token)?;
    let mut first = client.connect(tunnel, service).await?;
    echo_line(&mut first, "the first\n").await?;
    ready();
    let trying = async {
        loop {
            sleep(Duration::from_secs(1)).await;
            let tried = async {
                let mut stream = client.connect(tunnel, service).await?;
                echo_line(&mut stream, "another\n").await
            };
            if let Err(error) = tried.await {
                return error;
            }
        }
    };
    let refused = timeout(LONGEST, trying).await.ok();
    let first_still_echoes = echo_line(&mut first, "the first again\n").await.is_ok();
    drop(first);
    client.close().await;
    Ok(Unknown {
        refused,
        first_still_echoes,
        sessions: tap.sessions(),
    })
}

impl fmt::Display for Unknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.refused {
            Some(error) => writeln!(f, "a stream opened after the device removed it: {error}")?,
            None => writeln!(f, "streams opened after the device removed it: all echoed")?,
        }
        let open = if self.first_still_echoes { "yes" } else { "no" };
        writeln!(f, "the stream that was open before still echoes: {open}")?;
        write!(f, "sessions started: {}", self.sessions)
    }
}

/// Holds a stream, has a line echoed over it, and calls `ready`. Once `wake` is done, it
/// has one more echoed, and says how many sessions it started and resumed.
pub async fn held<F, T>(
    broker: &str,
    access_token: F,
    tunnel: &str,
    service: &str,
    ready: impl FnOnce(),
    wake: impl Future<Output = ()>,
) -> Result<Woken, Error>
where
    F: Fn() -> T + Send + Sync + 'static,
    T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
{
    let tap = Tap::start(broker).await?;
    let client = Client::new(tap.url(), access_token)?;
    let mut stream = client.connect(tunnel, service).await?;
    echo_line(&mut stream, "before\n").await?;
    ready();
    wake.await;
    let after = echo_line(&mut stream, "after\n").await;
    drop(stream);
    client.close().await;
    Ok(Woken {
        after,
        sessions: tap.sessions(),
        resumes: tap.resumes(),
    })
}

/// What a stream that was held came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Woken {
    pub after: Result<(), Error>,
    pub sessions: usize,
    pub resumes: usize,
}

impl Woken {
    pub fn passed(&self) -> bool {
        self.after.is_ok() && self.sessions == 1
    }
}

impl fmt::Display for Woken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.after {
            Ok(()) => writeln!(f, "afterwards, the same stream echoed: yes")?,
            Err(error) => writeln!(f, "afterwards, the stream had ended: {error}")?,
        }
        writeln!(f, "sessions started: {}", self.sessions)?;
        write!(f, "sessions resumed: {}", self.resumes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended(with: Option<Error>, next_works: Option<bool>, sessions: usize) -> Ended {
        let grants_withheld = usize::from(next_works.is_none());
        let after = Duration::from_secs(1);
        Ended {
            after,
            with,
            next_works,
            sessions,
            grants_withheld,
        }
    }

    #[test]
    fn a_lost_session_ends_its_stream_so_and_a_fresh_one_works() {
        let lost = || Some(Error::SessionLost("gone".into()));

        assert!(ended(lost(), Some(true), 2).lost());
        assert!(!ended(lost(), Some(false), 2).lost());
        assert!(!ended(lost(), Some(true), 1).lost());
        assert!(!ended(None, Some(true), 2).lost());
        let refused = Some(Error::Refused(Refusal::GrantExpired));
        assert!(!ended(refused, Some(true), 2).lost());
    }

    #[test]
    fn an_expired_grant_ends_its_stream_with_the_agents_reason() {
        let expired = || Some(Error::Refused(Refusal::GrantExpired));

        assert!(ended(expired(), None, 1).expired());
        assert!(!ended(expired(), None, 2).expired());
        let renewed = Ended {
            grants_withheld: 0,
            ..ended(expired(), None, 1)
        };
        assert!(!renewed.expired());
        assert!(!ended(Some(Error::SessionLost("gone".into())), None, 1).expired());
        assert!(!ended(None, None, 1).expired());
    }
}
