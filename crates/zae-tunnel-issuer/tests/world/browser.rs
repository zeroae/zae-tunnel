//! A person's browser, signed in to GitHub already, as it follows a sign-in through the
//! issuer; and what a client does with the code it comes back with.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{StatusCode, header};
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

use super::{BROKER, CLIENT, REDIRECT, Running, github::SESSION};

pub const VERIFIER: &str = "verifier-verifier-verifier-verifier-verifier";

/// The authorization request a client sends a person's browser to, for `resource`.
pub fn authorization(client: &str, resource: Option<&str>) -> String {
    authorization_back_to(client, REDIRECT, resource)
}

/// The authorization request a client sends a person's browser to, for `resource`, to be
/// sent back to `redirect`.
pub fn authorization_back_to(client: &str, redirect: &str, resource: Option<&str>) -> String {
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER));
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.extend_pairs([
        ("response_type", "code"),
        ("client_id", client),
        ("redirect_uri", redirect),
        ("scope", "tunnels"),
        ("state", "client-state"),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    if let Some(resource) = resource {
        query.append_pair("resource", resource);
    }
    format!("/authorize?{}", query.finish())
}

pub fn parameter(url: &Url, name: &str) -> Option<String> {
    let mut pairs = url.query_pairs();
    let found = pairs.find(|(key, _)| key == name);
    found.map(|(_, value)| value.into_owned())
}

/// Where a browser was left: sent to an address, or shown a page.
#[derive(Debug)]
pub enum Left {
    At(Url),
    Page(StatusCode, String),
}

impl Left {
    pub async fn of(answer: reqwest::Response) -> Left {
        let status = answer.status();
        match answer.headers().get(header::LOCATION) {
            Some(location) if status.is_redirection() => {
                Left::At(Url::parse(location.to_str().unwrap()).unwrap())
            }
            _ => Left::Page(status, answer.text().await.unwrap()),
        }
    }

    pub fn at(self) -> Url {
        match self {
            Left::At(url) => url,
            Left::Page(status, text) => panic!("a page: {status} {text}"),
        }
    }
}

/// A person's browser, signed in to GitHub already.
pub struct Browser<'a> {
    pub issuer: &'a Running,
    pub person: u64,
}

/// A sign-in that has reached GitHub: where GitHub sends the browser back, and the
/// issuer's cookie.
pub struct AtGitHub {
    pub back: Url,
    pub cookie: String,
}

impl Browser<'_> {
    /// From the client's authorization request to GitHub, and from GitHub to the address
    /// it sends the browser back to.
    pub async fn to_github(&self, request: &str) -> Result<AtGitHub, Left> {
        let answer = self.issuer.get(request).await;
        let cookie = answer.headers().get(header::SET_COOKIE);
        let cookie = cookie.map(|cookie| cookie.to_str().unwrap().to_owned());
        let github = match Left::of(answer).await {
            Left::At(github) if github.as_str().starts_with(&self.issuer.github().address) => {
                github
            }
            left => return Err(left),
        };
        let cookie = cookie.expect("a cookie for the callback");
        let cookie = cookie.split(';').next().unwrap().to_owned();
        let session = format!("{SESSION}={}", self.person);
        let http = &self.issuer.http;
        let answer = http.get(github).header(header::COOKIE, session).send();
        let back = Left::of(answer.await.unwrap()).await.at();
        Ok(AtGitHub { back, cookie })
    }

    /// Back at the issuer with `cookie`, to where it sends the browser.
    pub async fn back(&self, back: &Url, cookie: Option<&str>) -> Left {
        let mut sent = self.issuer.http.get(back.clone());
        if let Some(cookie) = cookie {
            sent = sent.header(header::COOKIE, cookie);
        }
        Left::of(sent.send().await.unwrap()).await
    }

    /// A whole sign-in, to where the issuer leaves the browser.
    pub async fn sign_in(&self, request: &str) -> Left {
        match self.to_github(request).await {
            Ok(github) => self.back(&github.back, Some(&github.cookie)).await,
            Err(left) => left,
        }
    }
}

/// The token endpoint's answer to a code.
pub async fn exchange(issuer: &Running, code: &str) -> (StatusCode, Value) {
    exchange_by(issuer, CLIENT, REDIRECT, code).await
}

/// The token endpoint's answer to a code `client` was sent back to `redirect` with.
pub async fn exchange_by(
    issuer: &Running,
    client: &str,
    redirect: &str,
    code: &str,
) -> (StatusCode, Value) {
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect),
        ("client_id", client),
        ("code_verifier", VERIFIER),
    ];
    let answer = issuer.post("/token", &form).await;
    let status = answer.status();
    (status, answer.json().await.unwrap())
}

/// The token endpoint's answer to a refresh token, from a client with no secret.
pub async fn renew(issuer: &Running, refresh_token: &str) -> (StatusCode, Value) {
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("client_id", CLIENT),
    ];
    let answer = issuer.post("/token", &form).await;
    let status = answer.status();
    (status, answer.json().await.unwrap())
}

/// A whole sign-in of `person` for `resource`, to the token endpoint's answer.
pub async fn signed_in(issuer: &Running, person: u64, resource: &str) -> Value {
    let browser = Browser { issuer, person };
    let back = browser
        .sign_in(&authorization(CLIENT, Some(resource)))
        .await;
    let back = back.at();
    println!("back at the client: {back}");
    let code = parameter(&back, "code").unwrap_or_else(|| panic!("no code: {back}"));
    assert_eq!(parameter(&back, "state").as_deref(), Some("client-state"));
    assert_eq!(parameter(&back, "iss"), Some(issuer.address.clone()));
    let (status, body) = exchange(issuer, &code).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// A token's header and claims, once a key the issuer publishes has verified it.
pub async fn verified(issuer: &Running, token: &str) -> (jsonwebtoken::Header, Value) {
    let header = jsonwebtoken::decode_header(token).unwrap();
    let keys: Value = issuer.get("/jwks").await.json().await.unwrap();
    let keys = keys["keys"].as_array().unwrap();
    let key = keys
        .iter()
        .find(|key| Some(key["kid"].as_str().unwrap()) == header.kid.as_deref());
    let key = key.expect("the token's key is published");
    let n = key["n"].as_str().unwrap();
    let key = jsonwebtoken::DecodingKey::from_rsa_components(n, key["e"].as_str().unwrap());
    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::RS256);
    validation.set_audience(&[BROKER]);
    validation.set_issuer(&[&issuer.address]);
    let verified = jsonwebtoken::decode::<Value>(token, &key.unwrap(), &validation);
    (header, verified.unwrap().claims)
}
