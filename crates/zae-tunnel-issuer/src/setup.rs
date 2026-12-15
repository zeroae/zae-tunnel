//! The registration of a new GitHub App from a manifest, at an issuer that has none yet
//! (GitHub's "Registering a GitHub App from a manifest"; #418, ADR-0000-001). The construct
//! gives the issuer this for the first deploy alone, with the grants it needs for it, and
//! the next deploy, which gives the issuer its App, takes both away. Without it, or with an
//! App, the issuer's setup paths are not found.
//!
//! The operator starts it: their wizard writes a one-time link into the issuer's table,
//! which only someone who may write there can do, and opens it in their browser. The link
//! works once and ties the flow to that browser by a cookie. The browser sends the
//! manifest to GitHub, the operator approves the App there, and GitHub sends the browser
//! back with a code, which the issuer exchanges once. The OAuth and webhook secrets go
//! into separate parameters and the private key into KMS. No credential is logged
//! or shown. The wizard reads the registration status from the table.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aes_kw::{KeyInit, KwpAes256};
use aws_sdk_kms::{
    Client as Kms,
    primitives::Blob,
    types::{AlgorithmSpec, ExpirationModelType, KeyState, WrappingKeySpec},
};
use aws_sdk_ssm::{Client as Ssm, types::ParameterType};
use aws_types::SdkConfig;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use http::{HeaderValue, Method, Request, StatusCode, header};
use lambda_http::{Body, Response};
use rsa::{
    Oaep, PrivateKey, PublicKey,
    pkcs1::DecodeRsaPrivateKey,
    pkcs1v15::{Signature, VerifyingKey},
    pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey},
    signature::Verifier,
    traits::PublicKeyParts,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::{Url, form_urlencoded};
use zae_tunnel_native::Http;

use crate::{Issuer, keys::Key, sign_in, webhook};

/// The page of a registration: a link opens here, and the browser stays here.
pub const PAGE: &str = "/setup/github";
/// Where GitHub sends the browser back to, which is not where it sends a person who signs
/// in ([`sign_in::CALLBACK`]).
pub const CALLBACK: &str = "/setup/github/callback";

/// The record of a one-time link, which the operator's wizard writes, found by the link's
/// token. Its value is `{"again": <bool>}`.
pub const LINK: &str = "setup-link";
/// The one record of what became of the registration, which the wizard reads.
pub const RESULT: &str = "setup-result";
/// The key of [`RESULT`].
pub const APP: &str = "app";
/// The browser a link opened, by its cookie.
const BROWSER: &str = "setup-browser";
/// A registration form's `state`, which GitHub sends back.
const STATE: &str = "setup-state";

const COOKIE: &str = "zae_tunnel_setup";

/// How long a browser has from its link, which is as long as GitHub gives the whole of
/// the manifest flow (ADR-0000-001, decision 2).
const PATIENCE: Duration = Duration::from_hours(1);
/// How long what became of a registration is kept, which is what stops another being
/// offered unasked: as long as the deployment may be.
pub const REMEMBERED: Duration = Duration::from_hours(3650 * 24);
/// How long the writes of the App's credentials may take, more than the Lambda's own
/// limit (packages/zae-tunnel-cdk/src/issuer.ts): past it, whatever was writing has
/// stopped.
pub const WRITING: Duration = Duration::from_secs(30);
/// How long GitHub has to answer.
const ANSWER: Duration = Duration::from_secs(10);

/// What the construct gives an issuer that registers its App.
#[derive(Clone, Debug)]
pub struct Setup {
    /// GitHub's site: `https://github.com/`.
    pub web: Url,
    /// GitHub's API: `https://api.github.com/`.
    pub api: Url,
    /// The organisation the App is registered under.
    pub organization: String,
    /// The ARN of the empty KMS key the App's private key goes into.
    pub key: String,
    /// The name of the parameter the App's client secret goes into.
    pub parameter: String,
}

/// The one [`Setup`] with what asks AWS and GitHub.
pub(crate) struct Registering {
    setup: Setup,
    kms: Kms,
    ssm: Ssm,
    http: Http,
}

#[derive(Serialize, Deserialize)]
struct Opened {
    /// Whether to offer a registration though an App may exist from one before.
    again: bool,
}

#[derive(Serialize, Deserialize)]
struct Sent {
    /// The digest of the browser's cookie.
    cookie: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Status {
    /// The form is in a browser: GitHub may make the App from it.
    Opened,
    /// GitHub sent the browser back, and did not hand the App over: it may exist.
    Lost,
    /// GitHub made an App that is not as asked. Nothing was written.
    Refused,
    /// The App is made, and a credential of its did not reach AWS.
    Incomplete,
    /// Both sign-in credentials are in AWS. Ping verification is independent.
    Registered,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Registration {
    status: Status,
    key: String,
    /// The digest of the cookie of the browser the form is in, or came back to.
    #[serde(skip_serializing_if = "Option::is_none")]
    browser: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    app_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    slug: Option<String>,
    secret_stored: bool,
    #[serde(default)]
    webhook_stored: bool,
    /// The key is in KMS and is known to sign as the App.
    key_imported: bool,
    /// Set while the credentials are being written: the second by which the program that
    /// writes them has stopped.
    #[serde(skip_serializing_if = "Option::is_none")]
    writing_until: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    installation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
}

/// The App as GitHub hands it over. No `Debug`: it holds credentials.
struct Made {
    id: String,
    client_id: String,
    slug: String,
    client_secret: String,
    webhook_secret: Option<String>,
    pem: String,
}

fn random() -> String {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).expect("the system has randomness");
    URL_SAFE_NO_PAD.encode(bytes)
}

fn digest(secret: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(secret.as_bytes()))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn document(status: StatusCode, heading: &str, body: &str) -> Response<Body> {
    let page = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>zae-tunnel: the GitHub App</title>\n<h1>{}</h1>\n{body}\n",
        escape(heading)
    );
    let mut answer = Response::new(Body::Text(page));
    *answer.status_mut() = status;
    let headers = answer.headers_mut();
    let set = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'"),
    ];
    for (name, value) in set {
        headers.insert(name, HeaderValue::from_static(value));
    }
    answer
}

fn paragraph(text: &str) -> String {
    format!("<p>{}</p>\n", escape(text))
}

fn told(status: StatusCode, heading: &str, text: &str) -> Response<Body> {
    document(status, heading, &paragraph(text))
}

fn gone() -> Response<Body> {
    told(
        StatusCode::GONE,
        "This link no longer works",
        "It was used, or an hour has passed. Run the setup wizard again for a new one.",
    )
}

fn later() -> Response<Body> {
    told(
        StatusCode::SERVICE_UNAVAILABLE,
        "Try again",
        "AWS did not answer. Run the setup wizard again in a moment.",
    )
}

/// Back to the page, away from an address that holds a token or a code.
fn onward(cookie: Option<&str>) -> Response<Body> {
    let mut answer = Response::new(Body::Empty);
    *answer.status_mut() = StatusCode::SEE_OTHER;
    let headers = answer.headers_mut();
    headers.insert(header::LOCATION, HeaderValue::from_static(PAGE));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(cookie) = cookie {
        let set = format!(
            "{COOKIE}={cookie}; Path={PAGE}; Max-Age={}; Secure; HttpOnly; SameSite=Lax",
            PATIENCE.as_secs()
        );
        if let Ok(set) = HeaderValue::from_str(&set) {
            headers.insert(header::SET_COOKIE, set);
        }
    }
    answer
}

/// The one value of `name`, or `None` where there is none or more than one.
fn one<'a>(pairs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let mut found = pairs.iter().filter(|(key, _)| key == name);
    let first = found.next()?;
    found.next().is_none().then_some(first.1.as_str())
}

fn pairs(query: &str) -> Vec<(String, String)> {
    let pairs = form_urlencoded::parse(query.as_bytes());
    pairs.into_owned().collect()
}

fn cookie(headers: &str) -> Option<&str> {
    headers.split(';').find_map(|cookie| {
        let (name, value) = cookie.trim().split_once('=')?;
        (name == COOKIE).then_some(value)
    })
}

fn members_read_alone(permissions: &Value) -> bool {
    let read = |value: &Value| value.as_str() == Some("read");
    read(&permissions["members"])
        && permissions.as_object().is_some_and(|all| {
            all.iter()
                .all(|(name, access)| (name == "members" || name == "metadata") && read(access))
        })
}

fn same_login(login: &Value, organization: &str) -> bool {
    login
        .as_str()
        .is_some_and(|login| login.eq_ignore_ascii_case(organization))
}

fn seconds() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.unwrap_or_default().as_secs()
}

/// The App, where what GitHub says of it is what was asked for, and why not where not. No
/// answer of GitHub's gives an App's callback URLs, so that one is not here: it is the
/// manifest's, and GitHub's page lets the operator change nothing of it but the name.
fn made(app: &Value, organization: &str, address: &str) -> Result<Made, String> {
    let mut wrong = Vec::new();
    let owner = &app["owner"];
    if owner["type"] != "Organization" || !same_login(&owner["login"], organization) {
        wrong.push(format!(
            "it belongs to {}, not to the organisation {organization}",
            owner["login"]
        ));
    }
    if !members_read_alone(&app["permissions"]) {
        wrong.push(format!(
            "its permissions are {}, not Members read alone",
            app["permissions"]
        ));
    }
    if !app["events"].as_array().is_some_and(Vec::is_empty) {
        wrong.push("it subscribes to events".to_owned());
    }
    let homepage = app["external_url"].as_str().unwrap_or_default();
    if homepage.trim_end_matches('/') != address {
        wrong.push("its homepage is not the issuer's address".to_owned());
    }
    let text = |name: &str, allowed: fn(u8) -> bool| {
        let value = app[name].as_str().filter(|value| !value.is_empty())?;
        value.bytes().all(allowed).then(|| value.to_owned())
    };
    let id = app["id"].as_u64();
    let slug = text("slug", |b| b.is_ascii_alphanumeric() || b == b'-');
    let client_id = text("client_id", |b| {
        b.is_ascii_alphanumeric() || b"._-".contains(&b)
    });
    let client_secret = text("client_secret", |b| b.is_ascii_graphic());
    let pem = app["pem"]
        .as_str()
        .filter(|pem| pem.starts_with("-----BEGIN "));
    let (Some(id), Some(slug), Some(client_id), Some(client_secret), Some(pem)) =
        (id, slug, client_id, client_secret, pem)
    else {
        wrong.push("GitHub gave no id, slug, client id, client secret or key for it".to_owned());
        return Err(wrong.join("; "));
    };
    if !wrong.is_empty() {
        return Err(wrong.join("; "));
    }
    Ok(Made {
        id: id.to_string(),
        client_id,
        slug,
        client_secret,
        webhook_secret: app["webhook_secret"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        pem: pem.to_owned(),
    })
}

impl Registering {
    pub(crate) fn new(aws: &SdkConfig, setup: Setup) -> Result<Registering, String> {
        let http = Http::new(concat!("zae-tunnel-issuer/", env!("CARGO_PKG_VERSION")));
        Ok(Registering {
            setup,
            kms: Kms::new(aws),
            ssm: Ssm::new(aws),
            http: http.map_err(|error| format!("GitHub: {error}"))?,
        })
    }

    /// GitHub's answer. Nothing of the request is in an error, whose path can hold a code.
    async fn github(&self, request: Request<Vec<u8>>) -> Result<(StatusCode, Value), String> {
        let answer = tokio::time::timeout(ANSWER, self.http.exchange(request)).await;
        let answer = answer.map_err(|_| "GitHub did not answer in time".to_owned())?;
        let answer = answer.map_err(|_| "GitHub could not be reached".to_owned())?;
        let body = serde_json::from_slice(answer.body()).unwrap_or(Value::Null);
        Ok((answer.status(), body))
    }

    fn api(&self, method: Method, path: &str) -> http::request::Builder {
        let url = self.setup.api.join(path).expect("a path");
        Request::builder()
            .method(method)
            .uri(url.as_str())
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28")
    }

    /// The App GitHub made from the manifest, for the code it sent back, which GitHub
    /// takes once.
    async fn exchange(&self, code: &str) -> Result<Value, String> {
        let path = format!("app-manifests/{code}/conversions");
        let request = self.api(Method::POST, &path).body(Vec::new());
        let (status, app) = self.github(request.expect("a request")).await?;
        if status != StatusCode::CREATED {
            return Err(format!("GitHub answered {}", status.as_u16()));
        }
        Ok(app)
    }

    /// Check every destination before sending the operator to GitHub.
    async fn why_not_free(&self) -> Result<Option<String>, String> {
        let webhook = webhook::parameter(&self.setup.parameter);
        for name in [&self.setup.parameter, &webhook] {
            let read = self.ssm.get_parameter().name(name);
            match read.send().await {
                Ok(_) => {
                    return Ok(Some(format!(
                        "The parameter {} is there already, and a new App's secret is never written over it.",
                        name
                    )));
                }
                Err(error) => {
                    let error = error.into_service_error();
                    if !error.is_parameter_not_found() {
                        return Err(format!("{error:?}"));
                    }
                }
            }
        }
        let described = self.kms.describe_key().key_id(&self.setup.key).send().await;
        let described = described.map_err(|error| format!("{error:?}"))?;
        let state = described.key_metadata.and_then(|key| key.key_state);
        Ok((state != Some(KeyState::PendingImport))
            .then(|| "The App's KMS key holds a key already, or cannot take one.".to_owned()))
    }

    /// Puts a secret into its parameter, and never over one that is there.
    async fn store_secret(&self, name: &str, secret: &str) -> Result<(), String> {
        let put = self.ssm.put_parameter().name(name);
        let put = put.value(secret).r#type(ParameterType::SecureString);
        put.overwrite(false)
            .send()
            .await
            .map(drop)
            // The error's kind alone: nothing of the request.
            .map_err(|error| {
                let error = error.into_service_error();
                error.meta().code().unwrap_or("an error").to_owned()
            })
    }

    /// Imports the private key into the KMS key, as AWS's steps for asymmetric material
    /// say: the key, as PKCS#8 in DER, wrapped with a one-time AES key, which is wrapped
    /// with the public key KMS gives (RSA_AES_KEY_WRAP_SHA_256). Then KMS signs with it,
    /// and the key's public half verifies the signature.
    async fn import_key(&self, pem: &str) -> Result<(), String> {
        let private = PrivateKey::from_pkcs1_pem(pem)
            .or_else(|_| PrivateKey::from_pkcs8_pem(pem).map_err(|error| error.to_string()))
            .map_err(|_| "GitHub's key is not an RSA private key".to_owned())?;
        if private.n().bit_width_vartime() != 2048 {
            return Err("GitHub's key is not an RSA key of 2048 bits".to_owned());
        }
        let parameters = self.kms.get_parameters_for_import();
        let parameters = parameters
            .key_id(&self.setup.key)
            .wrapping_algorithm(AlgorithmSpec::RsaAesKeyWrapSha256)
            .wrapping_key_spec(WrappingKeySpec::Rsa4096)
            .send()
            .await
            .map_err(|error| format!("{error:?}"))?;
        let wrapping = parameters.public_key.ok_or("KMS gave no wrapping key")?;
        let token = parameters.import_token.ok_or("KMS gave no import token")?;
        let wrapping = PublicKey::from_public_key_der(wrapping.as_ref())
            .map_err(|error| format!("KMS's wrapping key: {error}"))?;

        let mut aes = [0; 32];
        getrandom::fill(&mut aes).expect("the system has randomness");
        let der = private.to_pkcs8_der().map_err(|error| error.to_string())?;
        let der = der.as_bytes();
        let mut material = vec![0; (der.len().div_ceil(8) + 1) * 8];
        KwpAes256::new(&aes.into())
            .wrap_key(der, &mut material)
            .map_err(|_| "the key could not be wrapped")?;
        let mut wrapped = wrapping
            .encrypt(
                &mut rsa::rand_core::UnwrapErr(getrandom::SysRng),
                Oaep::<Sha256>::new(),
                &aes,
            )
            .map_err(|_| "the key could not be wrapped")?;
        wrapped.extend_from_slice(&material);

        let imported = self.kms.import_key_material();
        imported
            .key_id(&self.setup.key)
            .encrypted_key_material(Blob::new(wrapped))
            .import_token(token)
            .expiration_model(ExpirationModelType::KeyMaterialDoesNotExpire)
            .send()
            .await
            .map_err(|error| format!("{error:?}"))?;

        // The proof that it took.
        let message = b"zae-tunnel: the GitHub App's key";
        let kms = Key::new(self.kms.clone(), &self.setup.key);
        let signature = kms.sign(message).await?;
        let signature = Signature::try_from(&signature[..]).map_err(|_| "no signature")?;
        VerifyingKey::<Sha256>::new(private.to_public_key())
            .verify(message, &signature)
            .map_err(|_| "KMS signs with another key than the App's".to_owned())
    }

    /// The id of the App's installation on the organisation, as GitHub says it, asked as
    /// the App: `None` where there is none yet.
    async fn installation(&self, app_id: &str) -> Result<Option<String>, String> {
        let seconds = seconds();
        let claims = json!({"iss": app_id, "iat": seconds - 60, "exp": seconds + 540});
        let key = Key::new(self.kms.clone(), &self.setup.key);
        let proof = key.jwt(&claims).await;
        let proof = proof.map_err(|_| "The App's private key is not in KMS yet.".to_owned())?;
        let path = format!("orgs/{}/installation", self.setup.organization);
        let request = self
            .api(Method::GET, &path)
            .header(header::AUTHORIZATION, format!("Bearer {proof}"))
            .body(Vec::new());
        let (status, found) = self.github(request.expect("a request")).await?;
        match status {
            StatusCode::NOT_FOUND => Ok(None),
            StatusCode::OK
                if found["app_id"].as_u64().map(|id| id.to_string()).as_deref() == Some(app_id)
                    && found["target_type"] == "Organization"
                    && same_login(&found["account"]["login"], &self.setup.organization)
                    && members_read_alone(&found["permissions"]) =>
            {
                Ok(found["id"].as_u64().map(|id| id.to_string()))
            }
            StatusCode::OK => Err(
                "The installation GitHub named is not this App's, on the organisation, with Members read alone."
                    .to_owned(),
            ),
            status => Err(format!("GitHub answered {}", status.as_u16())),
        }
    }
}

impl Issuer {
    /// The registration's page: a link opens it, and the browser of a link sees what is
    /// to do there.
    pub(crate) async fn setup_page(
        &self,
        registering: &Registering,
        query: &str,
        cookies: &str,
    ) -> Response<Body> {
        let asked = pairs(query);
        if let Some(token) = one(&asked, "link") {
            let taken = self.store.take_kept::<Opened>(LINK, token).await;
            let opened = match taken {
                Ok(Some(opened)) => opened,
                Ok(None) => return gone(),
                Err(error) => {
                    tracing::error!(%error, "a setup link could not be read");
                    return later();
                }
            };
            let cookie = random();
            let kept = self.store.keep(BROWSER, &cookie, &opened, PATIENCE).await;
            if let Err(error) = kept {
                tracing::error!(%error, "a setup link could not be opened");
                return later();
            }
            return onward(Some(&cookie));
        }
        let Some(cookie) = cookie(cookies) else {
            return gone();
        };
        let opened = self.store.kept::<Opened>(BROWSER, cookie).await;
        let registration = self.registration(registering).await;
        let (Ok(opened), Ok(registration)) = (opened, registration) else {
            return later();
        };
        let Some(opened) = opened else {
            return gone();
        };
        let Some(registration) = registration else {
            return self.form(registering, cookie, false).await;
        };
        if registration
            .writing_until
            .is_some_and(|until| until > seconds())
        {
            return told(
                StatusCode::OK,
                "The GitHub App is registered",
                "Its credentials are being stored. Reload this page in a moment.",
            );
        }
        if matches!(registration.status, Status::Incomplete | Status::Registered) {
            let installed = asked.iter().any(|(name, _)| name == "installed");
            return self.registered(registering, registration, installed).await;
        }
        let this = registration.browser == Some(digest(cookie));
        let problem = registration.problem.unwrap_or_default();
        match registration.status {
            // Shown before, and GitHub may have made its App from it: said, so that
            // another is the operator's choice.
            Status::Opened if this => self.form(registering, cookie, true).await,
            // This browser's own return: what became of it, whatever its link asked.
            Status::Lost | Status::Refused if this => told(
                StatusCode::CONFLICT,
                "The registration did not finish",
                &format!("{problem} Run the setup wizard again, which asks what to do."),
            ),
            _ if opened.again => self.form(registering, cookie, false).await,
            _ => told(
                StatusCode::CONFLICT,
                "A GitHub App may exist already",
                &format!(
                    "A registration began before, and GitHub may have made its App. {problem} Run the setup wizard, which asks before another App is registered."
                ),
            ),
        }
    }

    /// The form that sends the manifest to GitHub.
    async fn form(&self, registering: &Registering, cookie: &str, again: bool) -> Response<Body> {
        let setup = &registering.setup;
        match registering.why_not_free().await {
            Ok(None) => {}
            Ok(Some(why)) => return told(StatusCode::CONFLICT, "Setup cannot go on", &why),
            Err(error) => {
                tracing::error!(%error, "the App's places could not be read");
                return later();
            }
        }
        let state = random();
        let sent = Sent {
            cookie: digest(cookie),
        };
        let registration = Registration {
            status: Status::Opened,
            key: setup.key.clone(),
            browser: Some(digest(cookie)),
            app_id: None,
            client_id: None,
            slug: None,
            secret_stored: false,
            webhook_stored: false,
            key_imported: false,
            writing_until: None,
            installation_id: None,
            problem: None,
        };
        let kept = self.store.keep(STATE, &state, &sent, PATIENCE).await;
        let recorded = self.remember(&registration).await;
        if kept.is_err() || recorded.is_err() {
            return later();
        }
        let callback = format!("{}{}", self.address, sign_in::CALLBACK);
        let organization = &setup.organization;
        // The name's limit and the webhook's address are GitHub's (ADR-0000-001, decision 1).
        let name: String = format!("zae-tunnel-{organization}")
            .chars()
            .take(34)
            .collect();
        let manifest = json!({
            "name": name.trim_end_matches('-'),
            "url": self.address,
            "description": "Signs people in to a zae-tunnel issuer.",
            "redirect_url": format!("{}{CALLBACK}", self.address),
            "callback_urls": [callback],
            // GitHub can still send a setup ping with delivery off (#423).
            "hook_attributes": {"url": format!("{}{}", self.address, webhook::PATH), "active": false},
            "public": false,
            "default_permissions": {"members": "read"},
            "default_events": [],
        });
        let mut action = setup.web.clone();
        action
            .path_segments_mut()
            .expect("a site")
            .pop_if_empty()
            .extend(["organizations", organization, "settings", "apps", "new"]);
        action.query_pairs_mut().append_pair("state", &state);
        let warned = if again {
            paragraph(
                "If you chose Create GitHub App before, GitHub may have made the App from this page. Do not make another: close this page and run the setup wizard, which asks about it.",
            )
        } else {
            String::new()
        };
        let body = format!(
            "{warned}{}<ul>\n<li>Callback URL: {}, and no other</li>\n<li>Webhook: off</li>\n<li>Permissions: organisation Members, read-only, and no other</li>\n<li>Only {} can install it</li>\n</ul>\n<form method=\"post\" action=\"{}\">\n<input type=\"hidden\" name=\"manifest\" value=\"{}\">\n<button type=\"submit\">Continue to GitHub</button>\n</form>",
            paragraph(&format!(
                "This asks GitHub for a private App of the organisation {organization}. GitHub shows it to you first, and makes nothing until you choose Create GitHub App."
            )),
            escape(&callback),
            escape(organization),
            escape(action.as_str()),
            escape(&manifest.to_string()),
        );
        document(
            StatusCode::OK,
            "Register the GitHub App of your issuer",
            &body,
        )
    }

    /// The page once the App is made: what is left of its setup.
    async fn registered(
        &self,
        registering: &Registering,
        mut registration: Registration,
        installed: bool,
    ) -> Response<Body> {
        let (Some(app_id), Some(slug)) = (&registration.app_id, &registration.slug) else {
            return later();
        };
        let mut said = String::new();
        if installed && registration.installation_id.is_none() {
            match registering.installation(app_id).await {
                Ok(Some(id)) => {
                    registration.installation_id = Some(id);
                    // GitHub took a JWT the key signed, so the key is the App's.
                    registration.key_imported = true;
                    if registration.secret_stored {
                        registration.status = Status::Registered;
                    }
                    if self.remember(&registration).await.is_err() {
                        return later();
                    }
                }
                Ok(None) => said += &paragraph("The App is not installed yet."),
                Err(why) => said += &paragraph(&why),
            }
        }
        if !registration.secret_stored {
            said += &paragraph(
                "At registration its client secret did not reach AWS. The setup wizard asks for a new one, if it has not already.",
            );
        }
        if !registration.webhook_stored {
            said += &paragraph(
                "The webhook secret was not stored. Leave webhook delivery disabled. Sign-in does not depend on pings.",
            );
        }
        if !registration.key_imported {
            said += &paragraph(
                "At registration AWS did not confirm that it holds the App's private key. Installing the App checks it, and where the key did not get there the setup wizard asks for a new one.",
            );
        }
        if registration.installation_id.is_some() {
            said += &paragraph(
                "The App is installed. Go back to the terminal. You may close this page.",
            );
        } else {
            let install = registering
                .setup
                .web
                .join(&format!("apps/{slug}/installations/new"));
            let install = install.map(String::from).unwrap_or_default();
            said += &format!(
                "<p><a href=\"{}\" target=\"_blank\" rel=\"noreferrer\">Install the App</a>: choose {}, then Install. It asks for no repository, so give it the fewest GitHub allows.</p>\n<p><a href=\"{PAGE}?installed\">I have installed it</a></p>",
                escape(&install),
                escape(&registering.setup.organization),
            );
        }
        document(StatusCode::OK, "The GitHub App is registered", &said)
    }

    /// What became of a registration into this key: one into another key is of an issuer
    /// set up before, and counts for nothing.
    async fn registration(&self, registering: &Registering) -> Result<Option<Registration>, ()> {
        let kept = self.store.kept::<Registration>(RESULT, APP).await;
        let kept = kept.map_err(|error| {
            tracing::error!(%error, "a registration could not be read");
        })?;
        Ok(kept.filter(|registration| registration.key == registering.setup.key))
    }

    async fn remember(&self, registration: &Registration) -> Result<(), ()> {
        let kept = self.store.keep(RESULT, APP, registration, REMEMBERED).await;
        kept.map_err(|error| tracing::error!(%error, "a registration could not be recorded"))
    }

    /// GitHub's return to the browser: exchanges its code, once, and puts the App's
    /// credentials in their places.
    pub(crate) async fn setup_callback(
        &self,
        registering: &Registering,
        query: &str,
        cookies: &str,
    ) -> Response<Body> {
        let came = pairs(query);
        let (Some(state), Some(code)) = (one(&came, "state"), one(&came, "code")) else {
            let why = "GitHub sent nothing that this page takes.";
            return told(StatusCode::BAD_REQUEST, "Not a return from GitHub", why);
        };
        let sent = match self.store.take_kept::<Sent>(STATE, state).await {
            Ok(Some(sent)) => sent,
            Ok(None) => return gone(),
            Err(error) => {
                tracing::error!(%error, "a setup could not be read");
                return later();
            }
        };
        // The state is spent whatever comes of it, so that a return with no cookie or
        // another browser's cannot be tried again with the right one.
        if cookie(cookies).map(digest).as_ref() != Some(&sent.cookie) {
            tracing::warn!("a registration came back to a browser that did not begin it");
            return gone();
        }
        if code.is_empty()
            || !code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return told(
                StatusCode::BAD_REQUEST,
                "Not a return from GitHub",
                "GitHub's code is not one.",
            );
        }
        let registration = match self.registration(registering).await {
            Ok(Some(registration)) if registration.status == Status::Opened => registration,
            // Another form's return came first, whatever became of it: this one registers
            // nothing, and the page says what did.
            Ok(Some(_)) => return onward(None),
            // The form this answers was never recorded.
            Ok(None) => return gone(),
            Err(()) => return later(),
        };
        let mut registration = Registration {
            browser: Some(sent.cookie),
            ..registration
        };
        let app = match registering.exchange(code).await {
            Ok(app) => app,
            Err(why) => {
                tracing::error!(why, "GitHub did not hand over the App");
                registration.status = Status::Lost;
                registration.problem = Some(why);
                return match self.remember(&registration).await {
                    Ok(()) => onward(None),
                    Err(()) => later(),
                };
            }
        };
        let organization = &registering.setup.organization;
        let made = match made(&app, organization, &self.address) {
            Ok(made) => made,
            Err(why) => {
                tracing::warn!(why, "GitHub made an App that is not as asked");
                registration.status = Status::Refused;
                registration.problem = Some(format!(
                    "GitHub made an App that is not as asked: {why}. Delete it at GitHub."
                ));
                return match self.remember(&registration).await {
                    Ok(()) => onward(None),
                    Err(()) => later(),
                };
            }
        };
        // Kept before AWS is written to, so that the App is known whatever happens next.
        registration.status = Status::Incomplete;
        registration.app_id = Some(made.id);
        registration.client_id = Some(made.client_id);
        registration.slug = Some(made.slug);
        registration.writing_until = Some(seconds() + WRITING.as_secs());
        if self.remember(&registration).await.is_err() {
            return later();
        }
        // A missing webhook credential must not discard the two sign-in credentials
        // GitHub returns only once. The wizard enables pings only after a confirmed write.
        if let Some(secret) = made.webhook_secret {
            let parameter = webhook::parameter(&registering.setup.parameter);
            registration.webhook_stored =
                registering.store_secret(&parameter, &secret).await.is_ok();
        }
        if !registration.webhook_stored {
            tracing::warn!("the App's webhook secret was not stored");
        }
        match registering
            .store_secret(&registering.setup.parameter, &made.client_secret)
            .await
        {
            Ok(()) => {
                registration.secret_stored = true;
                // Recorded at once, so that a program that stops in the import leaves the
                // secret known to be the App's.
                if self.remember(&registration).await.is_err() {
                    return later();
                }
            }
            Err(why) => tracing::error!(why, "the App's client secret was not stored"),
        }
        match registering.import_key(&made.pem).await {
            Ok(()) => registration.key_imported = true,
            Err(why) => tracing::error!(why, "the App's private key was not imported"),
        }
        registration.writing_until = None;
        if registration.secret_stored && registration.key_imported {
            registration.status = Status::Registered;
        }
        tracing::info!(
            app = registration.app_id,
            secret = registration.secret_stored,
            key = registration.key_imported,
            "a GitHub App was registered"
        );
        match self.remember(&registration).await {
            Ok(()) => onward(None),
            Err(()) => later(),
        }
    }
}
