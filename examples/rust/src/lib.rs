//! What the example does: it connects to an app on a device that sends back what it gets,
//! and shows what crossed the network meanwhile. Or it [listens](Listening) for several
//! services, and shows what that has the broker do. Or it [holds](hold) one stream for
//! longer than a grant lives. Or it runs the [short subset](subset) that every merge to
//! `main` runs against the test deployment, or one of the checks of the full list that
//! proves the protocol's limits: [many streams](streams), a [quiet](quiet) one, a client
//! [asleep](asleep), a session [lost](lost), a grant that [expired], a service
//! [unknown] to the device, and a [stranger].
//!
//! So that it can, its client calls a [tap](Tap) on this machine, which calls the
//! broker and opens the session's stream address in the client's place, and keeps a copy
//! of all that the client's WebSocket carries. A program of your own needs none of that:
//! it gives [`Client::new`] the broker's URL, and [`Client::connect`] or
//! [`Client::listen`] is all there is.

mod asleep;
mod cut;
mod holding;
mod limits;
mod listening;
mod stranger;
mod subset;
mod tap;
mod transfer;

use std::{fmt, io, path::Path};

pub use asleep::{Asleep, asleep};
pub use cut::{Cut, cut};
pub use holding::{Held, hold};
pub use limits::{
    Ended, Quiet, Streams, Unknown, Woken, expired, held, lost, quiet, streams, unknown,
};
pub use listening::{Count, Listening};
pub use stranger::{Met, Started, stranger};
pub use subset::{Subset, subset};
use tap::Tap;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, split};
pub use transfer::{Transferred, transfer};
use zae_tunnel_client::{AccessToken, COMMAND_LINE_CLIENT_DOCUMENT, Client, Error, SignIn};

/// How many lines the known payload has.
const LINES: usize = 2000;

/// What the example saw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    /// How many sessions the broker was asked for before `connect` was called.
    pub before: usize,
    /// And after the stream was done.
    pub after: usize,
    /// How many bytes were sent, all of which came back.
    pub echoed: usize,
    /// How many bytes the client's WebSocket carried, both ways.
    pub crossed: usize,
    /// Whether the session's token, which is in the clear there, was among them.
    pub token_crossed: bool,
    /// Whether a line of the payload was.
    pub payload_crossed: bool,
}

/// Connects to a service at an app that sends back what it gets.
pub async fn show<F, T>(
    broker: &str,
    access_token: F,
    tunnel: &str,
    service: &str,
) -> Result<Shown, Error>
where
    F: Fn() -> T + Send + Sync + 'static,
    T: Future<Output = Result<AccessToken, Error>> + Send + 'static,
{
    let tap = Tap::start(broker).await?;
    let client = Client::new(tap.url(), access_token)?;
    let before = tap.sessions();

    let stream = client.connect(tunnel, service).await?;

    let lines = (0..LINES).map(|line| format!("line {line} of the known payload\n"));
    let payload: String = lines.collect();
    let mut answer = vec![0; payload.len()];
    let (mut reader, mut writer) = split(stream);
    let send = async {
        writer.write_all(payload.as_bytes()).await?;
        writer.shutdown().await
    };
    let echoed = async {
        let receive = reader.read_exact(&mut answer);
        tokio::try_join!(send, receive).map_err(named)?;
        if answer != payload.as_bytes() {
            return Err(Error::SessionLost("the app sent something else".into()));
        }
        // Both ways are done, and nothing more crosses. The app's end comes after the last
        // of what it sent back, and closing the client ends the session with only what its
        // streams hold by then (`Client::close`, in
        // `crates/zae-tunnel-client/src/kept.rs`), so the end is read first.
        let mut rest = Vec::new();
        reader.read_to_end(&mut rest).await.map_err(named)?;
        Ok(())
    };
    let echoed = echoed.await;
    client.close().await;
    echoed?;

    let crossed = tap.crossed();
    Ok(Shown {
        before,
        after: tap.sessions(),
        echoed: answer.len(),
        crossed: crossed.iter().map(Vec::len).sum(),
        token_crossed: has(&crossed, tap.token().as_bytes()),
        payload_crossed: payload.lines().any(|line| has(&crossed, line.as_bytes())),
    })
}

/// Sends a line to an app that sends back what it gets, and reads it back.
async fn echo_line<S>(stream: &mut S, line: &str) -> Result<(), Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut answer = vec![0; line.len()];
    stream.write_all(line.as_bytes()).await.map_err(named)?;
    stream.read_exact(&mut answer).await.map_err(named)?;
    match answer == line.as_bytes() {
        true => Ok(()),
        false => Err(Error::SessionLost("the app sent something else".into())),
    }
}

/// The sign-in that the command line keeps in `folder`, its configuration folder. Where
/// the broker names no client id, the command line signed in as its own client document,
/// and an issuer renews a sign-in for the client it was made for alone: so the example
/// names that document too (spec #360, decision 56).
pub fn kept_sign_in(broker: &str, folder: &Path) -> Result<SignIn, Error> {
    let sign_ins = folder.join("sign-in");
    SignIn::with_client_document(broker, sign_ins, COMMAND_LINE_CLIENT_DOCUMENT)
}

/// The error of the client's inside a stream's, where there is one.
fn named(error: io::Error) -> Error {
    match Error::of(&error) {
        Some(named) => named.clone(),
        None => Error::SessionLost(error.to_string()),
    }
}

fn has(crossed: &[Vec<u8>], part: &[u8]) -> bool {
    let has = |message: &Vec<u8>| message.windows(part.len()).any(|window| window == part);
    !part.is_empty() && crossed.iter().any(has)
}

impl fmt::Display for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let is_in = |it| if it { "yes" } else { "no" };
        writeln!(f, "sessions started before connect: {}", self.before)?;
        writeln!(f, "sessions started after it: {}", self.after)?;
        writeln!(f, "bytes sent, and received back: {}", self.echoed)?;
        writeln!(
            f,
            "bytes that crossed the client's socket: {}",
            self.crossed
        )?;
        let token = is_in(self.token_crossed);
        writeln!(f, "the session's token is among them: {token}")?;
        let payload = is_in(self.payload_crossed);
        write!(f, "the payload is among them: {payload}")
    }
}
