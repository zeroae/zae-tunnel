//! PROTOTYPE (issue #352). What the issuer asks GitHub: who signed in, and whether
//! they are in a team. Membership is asked as the App's installation, and nothing of
//! a person's is kept.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::{Method, Request, StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;
use url::{Url, form_urlencoded};
use zae_tunnel_native::Http;

use crate::keys::Key;

/// GitHub did not answer, or answered what says neither yes nor no.
#[derive(Debug)]
pub struct CouldNotAsk(pub String);

/// A person, as GitHub names them: the id never changes, and the login may.
#[derive(Clone, Debug)]
pub struct Person {
    pub id: u64,
    pub login: String,
}

/// A team by GitHub's ids, which a rename does not change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Team {
    pub organization: u64,
    pub team: u64,
}

/// The App's own values. The client secret is the one secret the issuer reads.
pub struct App {
    /// GitHub's site, where a person signs in.
    pub web: Url,
    /// GitHub's API.
    pub api: Url,
    pub id: String,
    pub client_id: String,
    pub client_secret: String,
    pub installation: String,
    pub key: Key,
}

pub struct GitHub {
    http: Http,
    app: App,
    /// The installation's token and when it is asked for again.
    installation: Mutex<Option<(String, SystemTime)>>,
}

impl GitHub {
    pub fn new(app: App) -> Result<GitHub, String> {
        let http = Http::new(concat!("zae-tunnel-issuer/", env!("CARGO_PKG_VERSION")));
        Ok(GitHub {
            http: http.map_err(|error| error.to_string())?,
            app,
            installation: Mutex::new(None),
        })
    }

    /// Where a person signs in at GitHub, to come back to `callback` with `state`.
    pub fn sign_in(&self, callback: &str, state: &str) -> String {
        let mut address = self.app.web.join("login/oauth/authorize").expect("a path");
        address
            .query_pairs_mut()
            .append_pair("client_id", &self.app.client_id)
            .append_pair("redirect_uri", callback)
            .append_pair("state", state);
        address.into()
    }

    async fn send(&self, request: Request<Vec<u8>>) -> Result<(StatusCode, Value), CouldNotAsk> {
        let path = request.uri().path().to_owned();
        let answer = self.http.exchange(request).await;
        let answer = answer.map_err(|error| CouldNotAsk(error.to_string()))?;
        let status = answer.status();
        if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
            return Err(CouldNotAsk(format!("{path} answered {}", status.as_u16())));
        }
        // An answer with no JSON, as a 204 is, reads as null.
        let body = serde_json::from_slice(answer.body()).unwrap_or(Value::Null);
        Ok((status, body))
    }

    fn api(&self, method: Method, path: &str, token: &str) -> Request<Vec<u8>> {
        let url = self.app.api.join(path).expect("a path");
        Request::builder()
            .method(method)
            .uri(url.as_str())
            .header(header::ACCEPT, "application/vnd.github+json")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header("x-github-api-version", "2022-11-28")
            .body(Vec::new())
            .expect("a request")
    }

    /// Who signed in, from the code GitHub sent them back with. The token GitHub gives
    /// for it is used for this one question and dropped.
    pub async fn person(&self, code: &str, callback: &str) -> Result<Person, CouldNotAsk> {
        let url = self
            .app
            .web
            .join("login/oauth/access_token")
            .expect("a path");
        let body = form_urlencoded::Serializer::new(String::new())
            .append_pair("client_id", &self.app.client_id)
            .append_pair("client_secret", &self.app.client_secret)
            .append_pair("code", code)
            .append_pair("redirect_uri", callback)
            .finish();
        let request = Request::post(url.as_str())
            .header(header::ACCEPT, "application/json")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body.into_bytes())
            .expect("a request");
        let (status, answer) = self.send(request).await?;
        let Some(token) = answer["access_token"].as_str() else {
            // GitHub answers 200 with `error` for a code it does not take.
            let error = answer["error"].as_str().unwrap_or("no access_token");
            return Err(CouldNotAsk(format!(
                "the code exchange answered {} {error}",
                status.as_u16()
            )));
        };
        let (status, user) = self.send(self.api(Method::GET, "user", token)).await?;
        match (user["id"].as_u64(), user["login"].as_str()) {
            (Some(id), Some(login)) if status == StatusCode::OK => Ok(Person {
                id,
                login: login.to_owned(),
            }),
            _ => Err(CouldNotAsk(format!("/user answered {}", status.as_u16()))),
        }
    }

    /// The installation's token, asked for again a minute before it expires.
    async fn token(&self) -> Result<String, CouldNotAsk> {
        let mut held = self.installation.lock().await;
        let now = SystemTime::now();
        if let Some((token, renew)) = &*held
            && now < *renew
        {
            return Ok(token.clone());
        }
        let seconds = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        // A minute back, for a clock that is ahead of GitHub's, and nine forward.
        let claims = json!({"iss": self.app.id, "iat": seconds - 60, "exp": seconds + 540});
        let proof = self.app.key.jwt(&claims).await;
        let proof = proof.map_err(|error| CouldNotAsk(format!("the App's key: {error}")))?;
        let path = format!("app/installations/{}/access_tokens", self.app.installation);
        let (status, answer) = self.send(self.api(Method::POST, &path, &proof)).await?;
        let Some(token) = answer["token"]
            .as_str()
            .filter(|_| status == StatusCode::CREATED)
        else {
            let message = answer["message"].as_str().unwrap_or_default();
            return Err(CouldNotAsk(format!(
                "the installation's token: {} {message}",
                status.as_u16()
            )));
        };
        // GitHub's last an hour. Asked for again well before that.
        *held = Some((token.to_owned(), now + Duration::from_mins(50)));
        Ok(token.to_owned())
    }

    /// One question as the installation. `None` is GitHub's "not found".
    async fn ask(&self, path: &str) -> Result<Option<Value>, CouldNotAsk> {
        let token = self.token().await?;
        let (status, answer) = self.send(self.api(Method::GET, path, &token)).await?;
        match status {
            StatusCode::OK | StatusCode::NO_CONTENT => Ok(Some(answer)),
            StatusCode::NOT_FOUND => Ok(None),
            _ => {
                let message = answer["message"].as_str().unwrap_or_default();
                Err(CouldNotAsk(format!(
                    "{path} answered {} {message}",
                    status.as_u16()
                )))
            }
        }
    }

    /// The login a person has now, or `None` when the account is gone.
    pub async fn login(&self, id: u64) -> Result<Option<String>, CouldNotAsk> {
        let user = self.ask(&format!("user/{id}")).await?;
        Ok(user.and_then(|user| user["login"].as_str().map(str::to_owned)))
    }

    /// A team's ids, from the names an operator wrote. `None` when there is none.
    pub async fn team(&self, organization: &str, slug: &str) -> Result<Option<Team>, CouldNotAsk> {
        let team = self
            .ask(&format!("orgs/{organization}/teams/{slug}"))
            .await?;
        Ok(team.and_then(|team| {
            Some(Team {
                organization: team["organization"]["id"].as_u64()?,
                team: team["id"].as_u64()?,
            })
        }))
    }

    /// Whether the team is still there.
    pub async fn exists(&self, team: &Team) -> Result<bool, CouldNotAsk> {
        let path = format!("organizations/{}/team/{}", team.organization, team.team);
        Ok(self.ask(&path).await?.is_some())
    }

    /// Whether a person is an active member of the team, a child team's members
    /// included as GitHub counts them.
    pub async fn member(&self, team: &Team, login: &str) -> Result<bool, CouldNotAsk> {
        let path = format!(
            "organizations/{}/team/{}/memberships/{login}",
            team.organization, team.team
        );
        let membership = self.ask(&path).await?;
        Ok(membership.is_some_and(|membership| membership["state"] == "active"))
    }
}
