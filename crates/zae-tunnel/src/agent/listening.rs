//! The agent's second end: the saved listeners of the machine, which it opens with the
//! sign-ins of the machine, beside the tunnels registered here (ADR 0006, decision 8; spec
//! #151, decisions 30 and 31). At each look it reads them again, opens the ports of those
//! that are new, closes those that were forgotten, and tries again those that it could not
//! open. A saved listener holds no session while nobody uses it: its session starts at its
//! first connection and ends once it has carried no stream for the idle limit, while its
//! port stays open (spec #151, decision 32). One whose broker has no working sign-in here
//! keeps its port closed and is said to need a sign-in, as is one whose connection finds
//! that and one whose broker was signed out of here, and it is tried again at the first
//! look after the machine's sign-ins change, as `auth login` changes them (decision 33).

use std::{
    fmt, fs,
    hash::{DefaultHasher, Hash, Hasher},
    num::NonZeroU64,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use zae_tunnel_client::{Client, Error, ListenOptions, Listener};

use crate::{
    auth,
    saved::{self, Saved},
};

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
    /// Its port is closed, since its broker has no working sign-in here, and why. The agent
    /// tries again once the sign-ins of the machine change.
    SignInNeeded(String),
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            State::Listening => f.write_str("listening"),
            State::NotListening(why) => write!(f, "not listening: {why}"),
            State::SignInNeeded(why) => {
                write!(f, "{}: {why}", Error::SignInNeeded(why.clone()).name())
            }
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
    /// Those that need a sign-in, each with what the sign-ins of the machine were when it
    /// was last tried, and why: each try asks the broker.
    signing_in: Vec<(Saved, u64, String)>,
    /// Those whose connection found no working sign-in since the last look.
    lapsed: Arc<Mutex<Vec<Saved>>>,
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
            signing_in: Vec::new(),
            lapsed: Arc::default(),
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
            // Before it is said to be closed, so that it is.
            listener.close().await;
            (self.report)(&format!("{}: closed", label(&it)));
        }
        // Those whose sign-in no longer holds are closed, and tried again below.
        let lapsed =
            std::mem::take(&mut *self.lapsed.lock().unwrap_or_else(PoisonError::into_inner));
        let (gone, kept): (Vec<_>, Vec<_>) =
            (self.open.drain(..)).partition(|(it, _)| lapsed.contains(it));
        self.open = kept;
        for (_, listener) in gone {
            listener.close().await;
        }
        self.said.retain(|(it, _)| saved.contains(it));
        self.signing_in.retain(|(it, _, _)| saved.contains(it));
        // Before they are tried, so that a sign-in meanwhile is tried at the next look.
        let sign_ins = sign_ins(self.folder);
        let brokers = auth::Brokers::read(self.folder).ok();
        let signed_out = self.close_signed_out(brokers.as_ref()).await;
        let mut listened = Vec::new();
        for it in &saved {
            let waits = self.signing_in.iter().find(|(each, _, _)| each == it);
            // AWS can refresh a profile without changing any zae-tunnel file.
            let iam = brokers
                .as_ref()
                .is_some_and(|b| b.iam.contains(&auth::url(&it.broker)));
            let state = if self.open.iter().any(|(open, _)| open == it) {
                State::Listening
            } else if let Some((_, _, why)) = waits.filter(|(_, at, _)| *at == sign_ins && !iam) {
                State::SignInNeeded(why.clone())
            } else if let Some(why) = signed_out(&it.broker) {
                // Not with a sign-in that is left behind, nor with its client's token.
                self.signing_in.retain(|(each, _, _)| each != it);
                self.signing_in.push((it.clone(), sign_ins, why.clone()));
                State::SignInNeeded(why)
            } else {
                self.signing_in.retain(|(each, _, _)| each != it);
                match self.open_one(it).await {
                    Ok(listener) => {
                        self.open.push((it.clone(), listener));
                        State::Listening
                    }
                    Err(State::SignInNeeded(why)) => {
                        self.signing_in.push((it.clone(), sign_ins, why.clone()));
                        State::SignInNeeded(why)
                    }
                    Err(state) => state,
                }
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

    /// Closes those whose broker was signed out of on this machine, as `auth logout` does,
    /// and keeps them closed until the sign-ins of the machine change: the access token
    /// that a session holds would otherwise keep it until the token runs out. A listener
    /// signs in with the sign-in kept under its broker's URL alone, so a sign-in under
    /// another address of the broker keeps none open. Answers, for a broker, why a
    /// listener of it is not to be opened, where it was signed out of: neither with a
    /// sign-in that a sign-out could not remove, nor with a client's token. While the list
    /// of brokers cannot be read, those that are open stay so, and any may open.
    async fn close_signed_out(
        &mut self,
        brokers: Option<&auth::Brokers>,
    ) -> impl Fn(&str) -> Option<String> + use<> {
        let signed_in = brokers.map(|it| it.signed_in.clone());
        let why = move |broker: &str| {
            let url = auth::url(broker);
            let out = signed_in.as_ref().is_some_and(|all| !all.contains(&url));
            out.then(|| format!("signed out of {} on this machine", auth::shown(&url)))
        };
        let (out, kept): (Vec<_>, Vec<_>) =
            (self.open.drain(..)).partition(|(it, _)| why(&it.broker).is_some());
        self.open = kept;
        for (_, listener) in out {
            listener.close().await;
        }
        self.clients
            .retain(|((broker, _), _)| why(broker).is_none());
        why
    }

    /// Opens a saved listener's port, which the broker is asked first whether the person
    /// has its service.
    async fn open_one(&mut self, it: &Saved) -> Result<Listener, State> {
        let key = client_key(it);
        let client = match self.clients.iter().find(|(each, _)| *each == key) {
            Some((_, client)) => client.clone(),
            None => {
                let client = crate::client(&it.broker).map_err(State::NotListening)?;
                let client = client.idle_limit(self.idle_limit);
                client.set_rate_cap(it.rate_cap);
                self.clients.push((key, client.clone()));
                client
            }
        };
        let (report, label) = (self.report.clone(), label(it));
        let (lapsed, saved) = (self.lapsed.clone(), it.clone());
        let options = ListenOptions::default()
            .address(it.address)
            .port(it.port)
            // The connections that come do not depend on somebody who reads this.
            .on_error(move |error| match error {
                // Said at the next look, with the command that signs in.
                Error::SignInNeeded(_) => {
                    let mut lapsed = lapsed.lock().unwrap_or_else(PoisonError::into_inner);
                    lapsed.push(saved.clone());
                }
                error => report(&format!("{label}: {error}")),
            });
        let listened = client.listen(&it.tunnel, &it.service, options).await;
        listened.map_err(|error| match error {
            Error::SignInNeeded(why) => State::SignInNeeded(why),
            error => State::NotListening(error.to_string()),
        })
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
            State::SignInNeeded(_) => {
                format!(
                    "{state}; to sign in: {}",
                    crate::sign_in_command(&it.broker)
                )
            }
        };
        (self.report)(&format!("{}: {said}", label(it)));
    }

    /// Closes every port, and ends the sessions that they used.
    pub async fn close(self) {
        for (_, listener) in self.open {
            listener.close().await;
        }
        for (_, client) in self.clients {
            client.close().await;
        }
    }
}

/// What the sign-ins of the machine are now, as a number that changes whenever one of
/// them does: at a sign-in, a sign-out, or a renewal that keeps another refresh token.
fn sign_ins(folder: &Path) -> u64 {
    let files = fs::read_dir(auth::sign_ins(folder)).into_iter().flatten();
    let mut files: Vec<_> = (files.flatten())
        .map(|file| (file.file_name(), fs::read(file.path()).ok()))
        .collect();
    files.sort();
    let mut hasher = DefaultHasher::new();
    files.hash(&mut hasher);
    hasher.finish()
}

fn client_key(it: &Saved) -> (String, Option<NonZeroU64>) {
    (it.broker.clone(), it.rate_cap)
}

/// How a line names a saved listener: by its tunnel's full name and its service.
fn label(it: &Saved) -> String {
    format!("{} {}", it.full_name(), crate::plain(&it.service))
}
