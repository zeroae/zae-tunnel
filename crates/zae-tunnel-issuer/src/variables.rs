//! The settings the construct gives the Lambda, read from its variables
//! (`packages/zae-tunnel-cdk/src/issuer.ts` writes them). Every one is read, and every
//! fault found, before anything is asked of AWS. A fault names its variable.

use std::{collections::HashSet, time::Duration};

use serde::{Deserialize, de::DeserializeOwned};
use url::Url;

use crate::{Admission, Clients, Lives, Registered, Settings, Team, Teams, github, setup::Setup};

/// GitHub's site, where a person signs in. No setting of the Lambda's changes it.
const GITHUB: &str = "https://github.com/";
/// GitHub's API.
const GITHUB_API: &str = "https://api.github.com/";

/// What the construct gives: the settings, and the App apart, since its client secret is
/// read from AWS.
pub struct Given {
    /// With no GitHub App: [`GivenApp::with_secret`] gives one.
    pub settings: Settings,
    /// The App, where one is given. With none the issuer serves its metadata and its keys,
    /// and signs nobody in.
    pub app: Option<GivenApp>,
}

/// The GitHub App, but for its client secret, which a parameter holds.
pub struct GivenApp {
    id: String,
    client_id: String,
    installation: String,
    key: String,
    /// The name of the `SecureString` parameter that holds the App's client secret.
    pub client_secret_parameter: String,
}

impl GivenApp {
    pub fn with_secret(self, client_secret: String) -> github::App {
        github::App {
            web: Url::parse(GITHUB).expect("GitHub's address"),
            api: Url::parse(GITHUB_API).expect("GitHub's API's address"),
            id: self.id,
            client_id: self.client_id,
            client_secret,
            installation: self.installation,
            key: self.key,
        }
    }
}

/// A broker's policy, as the construct writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    addresses: Vec<String>,
    organization: String,
    teams: Option<Vec<NamedTeam>>,
    whole_organization: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedTeam {
    name: String,
    id: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListedClients {
    documents: Vec<String>,
    registered: Vec<RegisteredClient>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegisteredClient {
    client_id: String,
    redirect_uris: Vec<String>,
}

/// The App's five variables: all of them, or none.
const APP: [&str; 5] = [
    "ZAE_TUNNEL_ISSUER_APP_ID",
    "ZAE_TUNNEL_ISSUER_APP_CLIENT_ID",
    "ZAE_TUNNEL_ISSUER_APP_INSTALLATION",
    "ZAE_TUNNEL_ISSUER_APP_KEY",
    "ZAE_TUNNEL_ISSUER_APP_SECRET_PARAMETER",
];

/// The variables of the App's registration, which the construct gives an issuer for the
/// deploy before its App: all of them, or none.
const SETUP: [&str; 3] = [
    "ZAE_TUNNEL_ISSUER_SETUP_ORGANIZATION",
    "ZAE_TUNNEL_ISSUER_SETUP_KEY",
    "ZAE_TUNNEL_ISSUER_SETUP_SECRET_PARAMETER",
];

/// Reads the settings from `variable`, which gives a variable's value by its name.
pub fn read(variable: impl Fn(&str) -> Option<String>) -> Result<Given, String> {
    let setting = |name: &str| variable(name).ok_or_else(|| format!("{name}: not given"));
    let token_keys: Vec<String> = setting("ZAE_TUNNEL_ISSUER_TOKEN_KEYS")?
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    if token_keys.is_empty() {
        return Err("ZAE_TUNNEL_ISSUER_TOKEN_KEYS: no key".into());
    }
    let address = setting("ZAE_TUNNEL_ISSUER")?;
    let table = setting("ZAE_TUNNEL_ISSUER_TABLE")?;
    let admissions = admissions(&setting("ZAE_TUNNEL_ISSUER_ADMISSIONS")?)
        .map_err(|error| format!("ZAE_TUNNEL_ISSUER_ADMISSIONS: {error}"))?;
    let clients: ListedClients = json("ZAE_TUNNEL_ISSUER_CLIENTS", setting)?;
    let page_origins: Vec<String> = json("ZAE_TUNNEL_ISSUER_PAGE_ORIGINS", setting)?;
    let lives = Lives {
        sign_in: minutes("ZAE_TUNNEL_ISSUER_SIGN_IN_MINUTES", setting)?,
        access_token: minutes("ZAE_TUNNEL_ISSUER_ACCESS_TOKEN_MINUTES", setting)?,
    };
    let app = APP.map(&variable);
    let app = match app.iter().position(Option::is_none) {
        // None at all: no App yet.
        Some(_) if app.iter().all(Option::is_none) => None,
        Some(missing) => {
            return Err(format!(
                "{}: not given, and the App's other settings are",
                APP[missing]
            ));
        }
        None => {
            let [id, client_id, installation, key, client_secret_parameter] =
                app.map(|value| value.expect("given"));
            Some(GivenApp {
                id,
                client_id,
                installation,
                key,
                client_secret_parameter,
            })
        }
    };
    let setup = SETUP.map(&variable);
    let setup = match setup.iter().position(Option::is_none) {
        Some(_) if setup.iter().all(Option::is_none) => None,
        Some(missing) => {
            return Err(format!(
                "{}: not given, and the registration's other settings are",
                SETUP[missing]
            ));
        }
        // With an App there is nothing to register.
        None if app.is_some() => None,
        None => {
            let [organization, key, parameter] = setup.map(|value| value.expect("given"));
            Some(Setup {
                web: Url::parse(GITHUB).expect("GitHub's address"),
                api: Url::parse(GITHUB_API).expect("GitHub's API's address"),
                organization,
                key,
                parameter,
            })
        }
    };
    Ok(Given {
        settings: Settings {
            address,
            table,
            token_keys,
            github: None,
            clients: Clients {
                registered: clients
                    .registered
                    .into_iter()
                    .map(|client| Registered {
                        client_id: client.client_id,
                        redirect_uris: client.redirect_uris,
                    })
                    .collect(),
                documents: clients.documents,
            },
            documents_from: None,
            admissions,
            lives,
            setup,
            webhook_secret_parameter: variable("ZAE_TUNNEL_ISSUER_WEBHOOK_PARAMETER"),
            page_origins,
        },
        app,
    })
}

fn json<T: DeserializeOwned>(
    name: &str,
    setting: impl Fn(&str) -> Result<String, String>,
) -> Result<T, String> {
    serde_json::from_str(&setting(name)?).map_err(|error| format!("{name}: {error}"))
}

fn minutes(
    name: &str,
    setting: impl Fn(&str) -> Result<String, String>,
) -> Result<Duration, String> {
    match setting(name)?.parse::<u64>() {
        Ok(minutes) if minutes > 0 => Ok(Duration::from_mins(minutes)),
        _ => Err(format!("{name}: not a whole number of minutes above 0")),
    }
}

fn admissions(text: &str) -> Result<Vec<Admission>, String> {
    let policies: Vec<Policy> = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let mut seen = HashSet::new();
    let mut admissions = Vec::new();
    for policy in policies {
        for address in &policy.addresses {
            if !seen.insert(address.clone()) {
                return Err(format!("{address} is in two policies"));
            }
        }
        let teams = match (policy.teams, policy.whole_organization) {
            (Some(_), Some(true)) => {
                return Err(format!(
                    "the policy of {} names teams and the whole organisation",
                    policy.addresses.join(" ")
                ));
            }
            (None, Some(true)) => Teams::WholeOrganization,
            // No team admits nobody: leaving the teams out is never read as everyone.
            (teams, _) => Teams::Of(
                teams
                    .unwrap_or_default()
                    .into_iter()
                    .map(|team| Team {
                        name: team.name,
                        id: team.id,
                    })
                    .collect(),
            ),
        };
        admissions.push(Admission {
            addresses: policy.addresses,
            organization: policy.organization,
            teams,
        });
    }
    Ok(admissions)
}
