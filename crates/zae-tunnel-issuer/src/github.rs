//! What the issuer asks GitHub: who signed in, and whether they are on a team. Who signed
//! in is asked with the token GitHub gives for the person's sign-in, which is used for
//! that one question and dropped; membership is asked as the App's installation (spec
//! #360, decision 21). Nothing of a person's is kept.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::{Method, Request, StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;
use url::{Url, form_urlencoded};
use zae_tunnel_native::Http;

use crate::keys::Key;

/// How long one question to GitHub may take. A sign-in asks two for the person, one for
/// the installation's token when it has none, one for the organisation and, for each
/// team of the policy, up to three (`admission.rs`); a code exchange and a renewal ask the
/// same less the person's two, and one for the person's login. The first question GitHub does not answer ends the request, so only a
/// GitHub that answers every question just inside this limit takes a policy of several
/// teams past API Gateway's 30 seconds, and API Gateway then answers `503` and nothing
/// is issued.
pub const PATIENCE: Duration = Duration::from_secs(5);

/// The GitHub App the issuer signs people in as, and asks GitHub as.
#[derive(Clone, Debug)]
pub struct App {
    /// GitHub's site, where a person signs in: `https://github.com/`.
    pub web: Url,
    /// GitHub's API: `https://api.github.com/`.
    pub api: Url,
    /// The App's id, which its own tokens name as their issuer.
    pub id: String,
    pub client_id: String,
    /// The one secret the issuer holds.
    pub client_secret: String,
    /// The App's installation in the organisation.
    pub installation: String,
    /// The KMS key that holds the App's private key, which the issuer signs with and
    /// cannot read.
    pub key: String,
}

/// Why GitHub gave no answer to a question.
#[derive(Debug)]
pub enum Failed {
    /// GitHub did not answer, or answered that it could not: asked again later, it may.
    Unreachable(String),
    /// GitHub answered, and refused what was asked.
    Refused(String),
}

/// A person, as GitHub names them: the id never changes, and the login may.
#[derive(Clone, Debug)]
pub struct Person {
    pub id: u64,
    pub login: String,
}

pub struct GitHub {
    http: Http,
    app: App,
    key: Key,
    /// The installation's token, and when it is asked for again.
    installation: Mutex<Option<(String, SystemTime)>>,
}

impl GitHub {
    pub fn new(app: App, key: Key) -> Result<GitHub, String> {
        let http = Http::new(concat!("zae-tunnel-issuer/", env!("CARGO_PKG_VERSION")));
        Ok(GitHub {
            http: http.map_err(|error| format!("GitHub: {error}"))?,
            app,
            key,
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

    /// Sends one question. An answer that says GitHub could not answer it is no answer.
    async fn send(&self, request: Request<Vec<u8>>) -> Result<(StatusCode, Value), Failed> {
        let path = request.uri().path().to_owned();
        let answer = tokio::time::timeout(PATIENCE, self.http.exchange(request)).await;
        let Ok(answer) = answer else {
            let seconds = PATIENCE.as_secs();
            return Err(Failed::Unreachable(format!(
                "{path} did not answer in {seconds} s"
            )));
        };
        let answer = answer.map_err(|error| Failed::Unreachable(error.to_string()))?;
        let status = answer.status();
        // GitHub answers a rate limit with 403 or 429, and says which by its headers: no
        // requests left, or a time to wait (docs.github.com, "Rate limits for the REST
        // API"). It answers later.
        let headers = answer.headers();
        let none_left = headers
            .get("x-ratelimit-remaining")
            .is_some_and(|left| left == "0");
        let limited = status == StatusCode::FORBIDDEN
            && (none_left || headers.contains_key(header::RETRY_AFTER));
        if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS || limited {
            let status = status.as_u16();
            return Err(Failed::Unreachable(format!("{path} answered {status}")));
        }
        // An answer with no JSON reads as null.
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

    /// Who signed in, from the code GitHub sent them back with.
    pub async fn person(&self, code: &str, callback: &str) -> Result<Person, Failed> {
        let url = self.app.web.join("login/oauth/access_token");
        let url = url.expect("a path");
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
            let status = status.as_u16();
            return Err(Failed::Refused(format!(
                "the code exchange answered {status} {error}"
            )));
        };
        let (status, user) = self.send(self.api(Method::GET, "user", token)).await?;
        match (user["id"].as_u64(), user["login"].as_str()) {
            (Some(id), Some(login)) if status == StatusCode::OK => Ok(Person {
                id,
                login: login.to_owned(),
            }),
            _ => {
                let status = status.as_u16();
                Err(Failed::Refused(format!("/user answered {status}")))
            }
        }
    }

    /// The installation's token, asked for again well before it expires, or at once when
    /// it is the token GitHub has `ended`.
    async fn token(&self, ended: Option<&str>) -> Result<String, Failed> {
        let mut held = self.installation.lock().await;
        let now = SystemTime::now();
        if let Some((token, renew)) = &*held
            && now < *renew
            && ended != Some(token.as_str())
        {
            return Ok(token.clone());
        }
        let seconds = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        // A minute back, for a clock that is ahead of GitHub's, and nine forward: GitHub
        // takes ten minutes at most.
        let claims = json!({"iss": self.app.id, "iat": seconds - 60, "exp": seconds + 540});
        let proof = self.key.jwt(&claims).await;
        let proof =
            proof.map_err(|error| Failed::Unreachable(format!("the App's key: {error}")))?;
        let path = format!("app/installations/{}/access_tokens", self.app.installation);
        let (status, answer) = self.send(self.api(Method::POST, &path, &proof)).await?;
        let token = answer["token"].as_str();
        let Some(token) = token.filter(|_| status == StatusCode::CREATED) else {
            let message = answer["message"].as_str().unwrap_or_default();
            let status = status.as_u16();
            return Err(Failed::Refused(format!(
                "the installation's token: {status} {message}"
            )));
        };
        // GitHub's last an hour.
        *held = Some((token.to_owned(), now + Duration::from_mins(50)));
        Ok(token.to_owned())
    }

    /// GitHub's answer to the installation at `path`. GitHub can end an installation's
    /// token before its hour is up (an App suspended and restored, its permissions
    /// changed): a `401` is asked once more with a new token.
    async fn installation_get(&self, path: &str) -> Result<(StatusCode, Value), Failed> {
        let token = self.token(None).await?;
        let answer = self.send(self.api(Method::GET, path, &token)).await?;
        if answer.0 != StatusCode::UNAUTHORIZED {
            return Ok(answer);
        }
        let token = self.token(Some(&token)).await?;
        self.send(self.api(Method::GET, path, &token)).await
    }

    /// A person's login now, by their id, as the installation asks: a login may change and
    /// the id never does. `None` where GitHub has no such account.
    pub async fn login(&self, id: u64) -> Result<Option<String>, Failed> {
        let path = format!("user/{id}");
        let (status, answer) = self.installation_get(&path).await?;
        match (status, answer["login"].as_str()) {
            (StatusCode::OK, Some(login)) => Ok(Some(login.to_owned())),
            (StatusCode::NOT_FOUND, _) => Ok(None),
            _ => {
                let message = answer["message"].as_str().unwrap_or_default();
                let status = status.as_u16();
                Err(Failed::Refused(format!(
                    "a user by id answered {status} {message}"
                )))
            }
        }
    }

    /// What the installation reads at `path`: `None` where GitHub has nothing there.
    async fn read(&self, path: &str) -> Result<Option<Value>, Failed> {
        let (status, answer) = self.installation_get(path).await?;
        match status {
            StatusCode::OK => Ok(Some(answer)),
            StatusCode::NOT_FOUND => Ok(None),
            _ => {
                let message = answer["message"].as_str().unwrap_or_default();
                let status = status.as_u16();
                Err(Failed::Refused(format!(
                    "{path} answered {status} {message}"
                )))
            }
        }
    }

    /// The id of the organisation that has the login `organization` now.
    pub async fn organization(&self, organization: &str) -> Result<Option<u64>, Failed> {
        let found = self.read(&format!("orgs/{organization}")).await?;
        Ok(found.and_then(|found| found["id"].as_u64()))
    }

    /// The team that has the name `team` in `organization` now: its organisation's id and
    /// its own.
    pub async fn team(&self, organization: &str, team: &str) -> Result<Option<TeamIds>, Failed> {
        let found = self
            .read(&format!("orgs/{organization}/teams/{team}"))
            .await?;
        Ok(found.and_then(|found| {
            Some(TeamIds {
                organization: found["organization"]["id"].as_u64()?,
                team: found["id"].as_u64()?,
            })
        }))
    }

    /// Whether the team is still there.
    pub async fn exists(&self, team: TeamIds) -> Result<bool, Failed> {
        let path = format!("organizations/{}/team/{}", team.organization, team.team);
        Ok(self.read(&path).await?.is_some())
    }

    /// Whether a person is an active member of the team, as the installation asks.
    pub async fn member(&self, team: TeamIds, login: &str) -> Result<bool, Failed> {
        let path = format!(
            "organizations/{}/team/{}/memberships/{login}",
            team.organization, team.team
        );
        let membership = self.read(&path).await?;
        Ok(membership.is_some_and(|membership| membership["state"] == "active"))
    }

    /// Whether a person is an active member of the organisation, by its id.
    pub async fn in_organization(&self, organization: u64, login: &str) -> Result<bool, Failed> {
        let path = format!("organizations/{organization}/memberships/{login}");
        let membership = self.read(&path).await?;
        Ok(membership.is_some_and(|membership| membership["state"] == "active"))
    }
}

/// A team, by GitHub's ids, which never change: a name may.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamIds {
    pub organization: u64,
    pub team: u64,
}
