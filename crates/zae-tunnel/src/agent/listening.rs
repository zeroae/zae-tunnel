//! The agent's second end: the saved listeners of the machine, which it opens with the
//! sign-ins of the machine, beside the tunnels registered here (ADR 0006, decision 8; spec
//! #151, decisions 30 and 31). At each look it reads them again, opens the ports of those
//! that are new, closes those that were forgotten, and tries again those that it could not
//! open. A saved listener holds no session while nobody uses it: its session starts at its
//! first connection and ends once it has carried no stream for the idle limit, while its
//! port stays open (spec #151, decision 32).

use std::{fmt, num::NonZeroU64, path::Path, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use zae_tunnel_client::{Client, ListenOptions, Listener};

use crate::saved::{self, Saved};

/// How long a saved listener's session is kept after its last stream: the idle limit that
/// spec #51's decision 53 gives the browser client, which spec #151's decision 32 gives a
/// saved listener.
pub const IDLE_LIMIT: Duration = Duration::from_secs(30 * 60);

/// A saved listener, and whether its port is open, as the agent says it in the status file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listened {
    #[serde(flatten)]
    pub saved: Saved,
    pub state: State,
}

/// Whether a saved listener's port is open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Listening,
    /// Its port is closed, and why. The agent tries again at its next look.
    NotListening(String),
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            State::Listening => f.write_str("listening"),
            State::NotListening(why) => write!(f, "not listening: {why}"),
        }
    }
}

/// What is told of a saved listener, on a line.
pub type Report = Arc<dyn Fn(&str) + Send + Sync>;

/// The saved listeners that the agent serves.
pub struct Listening<'a> {
    folder: &'a Path,
    report: Report,
    /// How long a session is kept after its last stream.
    idle_limit: Duration,
    /// What it serves after each look.
    listened: watch::Sender<Vec<Listened>>,
    open: Vec<(Saved, Listener)>,
    /// A client for each broker and rate cap of those that are open.
    clients: Vec<((String, Option<NonZeroU64>), Client)>,
    /// What was last said of each, so that each thing is said once.
    said: Vec<(Saved, State)>,
    /// What was said of a file that cannot be read.
    unreadable: Option<String>,
}

impl<'a> Listening<'a> {
    pub fn new(
        folder: &'a Path,
        listened: watch::Sender<Vec<Listened>>,
        idle_limit: Duration,
        report: Report,
    ) -> Listening<'a> {
        Listening {
            folder,
            report,
            idle_limit,
            listened,
            open: Vec::new(),
            clients: Vec::new(),
            said: Vec::new(),
            unreadable: None,
        }
    }

    /// Looks, and again at each `look`, until it is dropped.
    pub async fn run(&mut self, look: Duration) {
        loop {
            self.look().await;
            tokio::time::sleep(look).await;
        }
    }

    /// Takes up the saved listeners as they are now. While they cannot be read, those that
    /// are open stay so.
    async fn look(&mut self) {
        let saved = match saved::look(self.folder) {
            // They are being changed: at the next look.
            None => return,
            Some(Err(why)) => {
                if self.unreadable.as_ref() != Some(&why) {
                    (self.report)(&format!(
                        "this machine: its saved listeners cannot be read, and those that \
                         listen go on: {why}"
                    ));
                    self.unreadable = Some(why);
                }
                return;
            }
            Some(Ok(saved)) => saved,
        };
        if self.unreadable.take().is_some() {
            (self.report)("this machine: its saved listeners can be read again");
        }
        // What was forgotten, or saved again with another port or cap, is closed.
        let (kept, gone): (Vec<_>, Vec<_>) =
            (self.open.drain(..)).partition(|(it, _)| saved.contains(it));
        self.open = kept;
        for (it, listener) in gone {
            drop(listener);
            (self.report)(&format!("{}: closed", label(&it)));
        }
        self.said.retain(|(it, _)| saved.contains(it));
        let mut listened = Vec::new();
        for it in &saved {
            let state = match self.open.iter().any(|(open, _)| open == it) {
                true => State::Listening,
                false => match self.open_one(it).await {
                    Ok(listener) => {
                        self.open.push((it.clone(), listener));
                        State::Listening
                    }
                    Err(why) => State::NotListening(why),
                },
            };
            self.say(it, &state);
            listened.push(Listened {
                saved: it.clone(),
                state,
            });
        }
        // A client that no port uses holds no session.
        let open = &self.open;
        self.clients
            .retain(|(key, _)| open.iter().any(|(it, _)| key == &client_key(it)));
        self.listened.send_if_modified(|before| {
            let changed = *before != listened;
            *before = listened;
            changed
        });
    }

    /// Opens a saved listener's port, which the broker is asked first whether the person
    /// has its service.
    async fn open_one(&mut self, it: &Saved) -> Result<Listener, String> {
        let key = client_key(it);
        let client = match self.clients.iter().find(|(each, _)| *each == key) {
            Some((_, client)) => client.clone(),
            None => {
                let client = crate::client(&it.broker)?.idle_limit(self.idle_limit);
                client.set_rate_cap(it.rate_cap);
                self.clients.push((key, client.clone()));
                client
            }
        };
        let (report, label) = (self.report.clone(), label(it));
        let options = ListenOptions::default()
            .address(it.address)
            .port(it.port)
            // The connections that come do not depend on somebody who reads this.
            .on_error(move |error| report(&format!("{label}: {error}")));
        let listened = client.listen(&it.tunnel, &it.service, options).await;
        listened.map_err(|error| error.to_string())
    }

    /// Says what became of a saved listener, where that is another than was last said.
    fn say(&mut self, it: &Saved, state: &State) {
        let last = self.said.iter_mut().find(|(each, _)| each == it);
        match last {
            Some((_, last)) if last == state => return,
            Some((_, last)) => *last = state.clone(),
            None => self.said.push((it.clone(), state.clone())),
        }
        let said = match state {
            State::Listening => format!("listening at {}", it.local_addr()),
            State::NotListening(_) => state.to_string(),
        };
        (self.report)(&format!("{}: {said}", label(it)));
    }

    /// Closes every port, and ends the sessions that they used.
    pub async fn close(self) {
        drop(self.open);
        for (_, client) in self.clients {
            client.close().await;
        }
    }
}

fn client_key(it: &Saved) -> (String, Option<NonZeroU64>) {
    (it.broker.clone(), it.rate_cap)
}

/// How a line names a saved listener: by its tunnel's full name and its service.
fn label(it: &Saved) -> String {
    format!("{} {}", it.full_name(), crate::plain(&it.service))
}
