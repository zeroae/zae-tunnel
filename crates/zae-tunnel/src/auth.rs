//! A person's sign-ins to brokers on this machine, and which broker is the default.
//!
//! The client library keeps each sign-in under the broker's URL, in the folder `sign-in`.
//! Beside it, `brokers.json` lists the brokers that a person signed in to here, in the
//! order they did, and the default one (ADR 0006, decision 3). It is gone when nobody is
//! signed in.

use std::{
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use url::Url;
use zae_tunnel_client::{AccessToken, Client, Error, LoginMethod, SignIn};
use zae_tunnel_native::files::Draft;

use crate::{BROWSER, plain, variable};

#[derive(Subcommand)]
pub enum Commands {
    /// Sign in to a broker through your browser or with existing AWS credentials
    ///
    /// The first broker you sign in to on this machine becomes the default broker, and so
    /// does one you sign in to while there is no default.
    Login {
        /// The broker's host, as in tunnel.example.com, or its URL. Without it: the default
        /// broker, again
        broker: Option<String>,
        // Compatibility with the first IAM prototype. Fresh logins discover the method.
        #[arg(long, hide = true)]
        iam: bool,
    },
    /// Sign out of a broker on this machine
    ///
    /// For Cognito, revoke the sign-in and open the browser's sign-out page. For IAM,
    /// forget the broker on this machine. AWS manages the lifetime of its credentials.
    Logout {
        /// The broker's host or URL. Without it: the default broker
        broker: Option<String>,
        /// Sign out of every broker
        #[arg(long, conflicts_with = "broker")]
        all: bool,
    },
    /// List the brokers of this machine, who is signed in to each, and the default
    ///
    /// It checks each sign-in and prints the verified principal ARN for IAM brokers.
    Whoami {
        /// Print them as one JSON document
        #[arg(long)]
        json: bool,
    },
    /// Make a broker that you are signed in to the default
    Switch {
        /// The broker's host or URL
        broker: String,
    },
}

/// The file that lists the brokers, in the configuration folder.
const BROKERS: &str = "brokers.json";

/// The brokers that somebody signed in to on this machine, and the default one, each by
/// its URL.
#[derive(Default, Serialize, Deserialize)]
pub struct Brokers {
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub signed_in: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub iam: Vec<String>,
}

/// Runs a command, and returns what it says or the error to print.
pub async fn run(command: Commands, folder: &Path) -> Result<String, String> {
    match command {
        Commands::Login { broker, iam } => login(broker, iam, folder).await,
        Commands::Logout { all: true, .. } => logout_all(folder).await,
        Commands::Logout { broker, .. } => logout(broker, folder).await,
        Commands::Whoami { json } => whoami(folder, json).await,
        Commands::Switch { broker } => {
            let url = url(&broker);
            let mut brokers = Brokers::read(folder)?;
            let shown = shown(&url).to_owned();
            if !brokers.signed_in.contains(&url) {
                return Err(format!(
                    "nobody is signed in to {shown} on this machine\nTo sign in: zae-tunnel auth \
                     login {shown}"
                ));
            }
            brokers.default = Some(url);
            brokers.write(folder)?;
            Ok(format!("{shown} is the default broker now."))
        }
    }
}

async fn login(broker: Option<String>, iam: bool, folder: &Path) -> Result<String, String> {
    let url = match broker {
        Some(broker) => url(&broker),
        None => match Brokers::read(folder)? {
            Brokers {
                default: Some(url), ..
            } => url,
            brokers if brokers.signed_in.is_empty() => {
                return Err(
                    "name the broker to sign in to, by its host or URL: zae-tunnel auth \
                            login BROKER"
                        .into(),
                );
            }
            brokers => return Err(brokers.no_default()),
        },
    };
    let existing = Brokers::read(folder)?;
    let open = |address: &str| open(TO_SIGN_IN, address);
    let method = if iam || existing.iam.contains(&url) {
        if existing.signed_in.contains(&url) && !existing.iam.contains(&url) {
            return Err("sign out of the existing Cognito sign-in before choosing IAM".into());
        }
        iam_principal(&url).await.map_err(|e| e.to_string())?;
        LoginMethod::Iam
    } else if existing.signed_in.contains(&url) {
        // Keep using the authentication method established for this saved broker.
        sign_in(&url, folder)?
            .sign_in(open)
            .await
            .map_err(|e| e.to_string())?;
        LoginMethod::Cognito
    } else {
        sign_in(&url, folder)?
            .login(open)
            .await
            .map_err(|e| e.to_string())?
    };
    let mut brokers = Brokers::read(folder)?;
    if !brokers.signed_in.contains(&url) {
        brokers.signed_in.push(url.clone());
    }
    if method == LoginMethod::Iam && !brokers.iam.contains(&url) {
        brokers.iam.push(url.clone());
    }
    let made_default = brokers.default.is_none();
    if made_default {
        brokers.default = Some(url.clone());
    }
    brokers.write(folder)?;
    let shown = shown(&url);
    Ok(match made_default {
        true => format!("Signed in to {shown}. It is the default broker."),
        false => format!("Signed in to {shown}."),
    })
}

async fn logout(broker: Option<String>, folder: &Path) -> Result<String, String> {
    let url = match broker {
        Some(broker) => url(&broker),
        None => match Brokers::read(folder)? {
            Brokers {
                default: Some(url), ..
            } => url,
            brokers if brokers.signed_in.is_empty() => {
                return Ok("You are signed in to no broker.".into());
            }
            brokers => return Err(brokers.no_default()),
        },
    };
    let signed_out = sign_out(&url, folder, &Brokers::read(folder)?).await;
    // The sign-in is gone from this machine whatever else failed.
    let mut brokers = Brokers::read(folder)?;
    brokers.signed_in.retain(|it| *it != url);
    brokers.iam.retain(|it| *it != url);
    let was_default = brokers.default.as_ref() == Some(&url);
    if was_default {
        brokers.default = None;
    }
    brokers.write(folder)?;
    let mut said = format!("Signed out of {}.", shown(&url));
    if was_default && !brokers.signed_in.is_empty() {
        said.push_str(
            " It was the default broker, and there is none now.\nTo choose one: zae-tunnel \
             auth switch BROKER",
        );
    }
    match signed_out {
        Ok(()) => Ok(said),
        Err(error) => Err(format!("{error}\n{said}")),
    }
}

async fn logout_all(folder: &Path) -> Result<String, String> {
    let brokers = Brokers::read(folder)?;
    if brokers.signed_in.is_empty() {
        return Ok("You are signed in to no broker.".into());
    }
    let mut said = Vec::new();
    let mut failed = false;
    for url in &brokers.signed_in {
        let shown = shown(url);
        match sign_out(url, folder, &brokers).await {
            Ok(()) => said.push(format!("Signed out of {shown}.")),
            Err(error) => {
                failed = true;
                said.push(format!("{shown}: {error}"));
            }
        }
    }
    // Read again, since the person took a while in the browser, and keep a sign-in made
    // meanwhile. The others are gone from this machine whatever else failed.
    let mut left = Brokers::read(folder)?;
    left.iam.retain(|url| !brokers.signed_in.contains(url));
    left.signed_in
        .retain(|url| !brokers.signed_in.contains(url));
    if left
        .default
        .as_ref()
        .is_some_and(|url| brokers.signed_in.contains(url))
    {
        left.default = None;
    }
    left.write(folder)?;
    let said = said.join("\n");
    match failed {
        false => Ok(said),
        true => Err(said),
    }
}

async fn whoami(folder: &Path, json: bool) -> Result<String, String> {
    let brokers = Brokers::read(folder)?;
    let mut checked = Vec::new();
    for url in &brokers.signed_in {
        let identity = if brokers.iam.contains(url) {
            iam_principal(url).await
        } else {
            sign_in(url, folder)?
                .access_token()
                .await
                .map(|token| person(&token))
        };
        checked.push((url, identity));
    }
    let named = |url: &String| match brokers.default.as_ref() == Some(url) {
        true => format!("{} (default)", shown(url)),
        false => shown(url).to_owned(),
    };
    let said: Vec<_> = checked
        .iter()
        .map(|(url, person)| match person {
            Ok(person) => Ok(format!("{}: signed in as {person}", named(url))),
            // With what mends it, where a sign-in does.
            Err(error) => Err(format!("{}: {}", named(url), crate::advice(error, url))),
        })
        .collect();
    let none = "You are signed in to no broker.\nTo sign in: zae-tunnel auth login BROKER";
    if json {
        // One document, whether or not each sign-in holds.
        let listed: Vec<_> = checked
            .iter()
            .map(|(url, person)| {
                serde_json::json!({
                    "broker": url,
                    "default": brokers.default.as_ref() == Some(*url),
                    "person": person.as_ref().ok(),
                    "error": person.as_ref().err().map(ToString::to_string),
                })
            })
            .collect();
        let document = serde_json::json!({"default": brokers.default, "brokers": listed});
        let document = serde_json::to_string_pretty(&document).unwrap_or_default();
        let mut failed: Vec<_> = said.into_iter().filter_map(Result::err).collect();
        if brokers.signed_in.is_empty() {
            failed.push(none.into());
        }
        if failed.is_empty() {
            return Ok(document);
        }
        crate::print(&document)?;
        return Err(failed.join("\n"));
    }
    if brokers.signed_in.is_empty() {
        return Err(none.into());
    }
    let failed = said.iter().any(Result::is_err);
    let mut lines: Vec<_> = said
        .into_iter()
        .map(|it| it.unwrap_or_else(|it| it))
        .collect();
    if brokers.default.is_none() {
        lines.push(
            "There is no default broker.\nTo choose one: zae-tunnel auth switch BROKER".into(),
        );
    }
    match failed {
        true => Err(lines.join("\n")),
        false => Ok(lines.join("\n")),
    }
}

impl Brokers {
    fn file(folder: &Path) -> PathBuf {
        folder.join(BROKERS)
    }

    pub fn read(folder: &Path) -> Result<Brokers, String> {
        let file = Brokers::file(folder);
        let unreadable = |why: String| format!("{}: {why}", file.display());
        match fs::read(&file) {
            // The parser's own words can quote the file.
            Ok(text) => serde_json::from_slice(&text)
                .map_err(|_| unreadable("not a list of brokers".into())),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Brokers::default()),
            Err(error) => Err(unreadable(error.to_string())),
        }
    }

    /// Keeps the list, or removes its file when nobody is signed in.
    fn write(&self, folder: &Path) -> Result<(), String> {
        let file = Brokers::file(folder);
        let write = || -> io::Result<()> {
            if self.signed_in.is_empty() && self.default.is_none() {
                return match fs::remove_file(&file) {
                    Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
                    _ => Ok(()),
                };
            }
            let mut draft = Draft::new(folder)?;
            draft.write(&serde_json::to_vec_pretty(self)?)?;
            draft.keep(&file)
        };
        write().map_err(|error| format!("{}: {error}", file.display()))
    }

    /// Why a command that needs the default broker fails without one, with the brokers
    /// to choose from.
    pub fn no_default(&self) -> String {
        let mut said = String::from(
            "there is no default broker, since you signed out of it: name a broker, or make \
             one the default with zae-tunnel auth switch BROKER\nYou are signed in to:",
        );
        for url in &self.signed_in {
            said.push_str(&format!("\n  {}", shown(url)));
        }
        said
    }
}

/// The URL of the broker that a person names by its host, as in `tunnel.example.com`, or
/// by its URL. A host is `https://` and the host as it is given (ADR 0006, decision 2), and
/// a URL is the same broker as its host.
pub fn url(given: &str) -> String {
    let url = match given.contains("://") {
        true => given.to_owned(),
        false => format!("https://{given}"),
    };
    match Url::parse(&url) {
        // An origin and nothing else, written as every form of it is.
        Ok(parsed) if format!("{}/", parsed.origin().ascii_serialization()) == parsed.as_str() => {
            parsed.origin().ascii_serialization()
        }
        // The sign-in says what is wrong with it.
        _ => url,
    }
}

/// How the broker at a URL is named to a person: by its host, or by its URL where that
/// is not `https://`.
pub fn shown(url: &str) -> &str {
    url.strip_prefix("https://").unwrap_or(url)
}

/// The sign-in to a broker, kept in the folder `sign-in` of the configuration folder.
pub fn sign_in(url: &str, folder: &Path) -> Result<SignIn, String> {
    SignIn::new(url, sign_ins(folder)).map_err(|error| error.to_string())
}

/// The folder that the sign-ins of the machine are kept in.
pub fn sign_ins(folder: &Path) -> PathBuf {
    folder.join("sign-in")
}

pub fn iam_client(url: &str) -> Result<Client, Error> {
    #[cfg(feature = "iam")]
    return Client::iam(url);
    #[cfg(not(feature = "iam"))]
    Err(Error::SignInNeeded(format!(
        "this build has no IAM support for {url}"
    )))
}

async fn iam_principal(url: &str) -> Result<String, Error> {
    let client = iam_client(url)?;
    #[cfg(feature = "iam")]
    return client.iam_principal().await;
    #[cfg(not(feature = "iam"))]
    Err(Error::SignInNeeded(format!(
        "IAM unavailable for {}",
        client.broker()
    )))
}

async fn sign_out(url: &str, folder: &Path, brokers: &Brokers) -> Result<(), String> {
    if brokers.iam.iter().any(|it| it == url) {
        return Ok(());
    }
    let open = |address: &str| open(TO_SIGN_OUT, address);
    let sign_out = sign_in(url, folder)?.sign_out(open).await;
    sign_out.map_err(|error| error.to_string())
}

/// Who the access token is for: the user pool's `username`, which the sign-in checked
/// came from it.
fn person(token: &AccessToken) -> String {
    let claims = token.secret().split('.').nth(1);
    let claims = claims.and_then(|claims| BASE64_URL_SAFE_NO_PAD.decode(claims).ok());
    let claims =
        claims.and_then(|claims| serde_json::from_slice::<serde_json::Value>(&claims).ok());
    let username = claims
        .as_ref()
        .and_then(|claims| claims["username"].as_str());
    username.map_or_else(|| "somebody the token does not name".into(), plain)
}

/// What a sign-in says of the address it opens.
const TO_SIGN_IN: &str = "To sign in, open this address in a browser on this machine:";

/// What a sign-out says of the address it opens.
const TO_SIGN_OUT: &str =
    "To sign out in the browser too, open this address in the browser you signed in with:";

/// Opens the address in a browser, after saying what for. It is printed too, for when
/// none opens.
fn open(what_for: &str, address: &str) {
    eprintln!("{what_for}\n\n{address}\n");
    let failed = |error| eprintln!("The browser could not be opened: {error}");
    match variable(BROWSER) {
        Some(browser) => {
            let started = Command::new(browser)
                .arg(address)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            if let Err(error) = started {
                failed(error);
            }
        }
        None => {
            let address = address.to_owned();
            // Some browsers return only once they are closed.
            thread::spawn(move || webbrowser::open(&address).unwrap_or_else(failed));
        }
    }
}
