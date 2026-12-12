//! An OpenID Connect issuer that zae-tunnel does not ship, as an operator may already run
//! one: the fixture of spec #360's provider independence (#380). It meets the access-token
//! contract (spec #360, decisions 4, 9 and 17) and nothing of ours besides: it serves
//! OpenID Connect's discovery document at its issuer's own path, and RFC 8414's nowhere;
//! it takes one client, registered beforehand, and no client ID metadata document; it
//! signs the person in at once, as a browser already signed in there; and it names that
//! person by an opaque subject, which says nothing of GitHub or of anybody.
//!
//! Its access tokens are `at+jwt`, signed RS256 by a key of its own, for the one resource
//! asked for, which must be the broker's address. It gives a refresh token at each sign-in
//! and a new one at each renewal. It offers no revocation and no sign-out page.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    Router,
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::{Url, form_urlencoded};

/// The issuer's path at its origin, as an issuer that serves several tenants has one.
pub const PATH: &str = "/realms/acme";

/// The person, as this issuer names them: opaque, and nothing of GitHub's.
pub const SUBJECT: &str = "5f0c3a9e-8d41-4b7a-a2e6-91c4d07b3f58";

/// The client that the operator registered here beforehand for zae-tunnel's clients, and
/// gave the construct as `BrokerIssuer.at(issuer, { clientId })`
/// (`examples/cdk/independent-issuer.ts`).
pub const CLIENT_ID: &str = "zae-tunnel";

/// How long an access token lasts, in seconds.
const ACCESS_TOKEN_LIFE: u64 = 300;

/// The key it signs with, and the modulus of its public half, as
/// `openssl rsa -noout -modulus` prints it, in base64url.
const KEY: &[u8] = include_bytes!("signing-key.der");
const MODULUS: &str = "19zPmMdvFyZHOWBc2ttsLq60OY3n1w2d4GDRb-EBt8o31myWPbpxT8HE2SaTNh_tgsKICS2wvPjax5wKXQwRPPgbRhp5HrByJE4V3GID7qtjxFGM8ebHkvk54zVV_u9HaBFyIJ-oRXgqDRYaIv8Of5HF22HB17nvSyzrGaFuP_vYnIPkmsRIX2hYUw6qAOTVR_AxdlE_TJR_3FfFavP_vjCWa2CCDX1ihzFAIFsJr8wc1ItnyMylOTqUdIZ-o4jY891kKQC0kOOyz0StoxnVOcK5Mfsf_WKPml718Zqv0_xFDS5nWXj-Cdv_gv9qnQzncoNmQbAO5x7RXaUGzpO-Ow";
const KEY_ID: &str = "acme-1";

/// The issuer, and what it was asked.
#[derive(Clone)]
pub struct Issuer(Arc<Mutex<State>>);

pub struct State {
    /// Its URL, exactly as its tokens name it.
    pub url: String,
    /// The resources it gives tokens for: the broker's address.
    resources: Vec<String>,
    /// The pages whose origin may call it, and whose address is a redirect of the
    /// registered client's, as an operator configures a page at their issuer.
    pages: Vec<String>,
    codes: HashMap<String, HashMap<String, String>>,
    /// What the sign-in of each refresh token that holds asked for.
    refresh: HashMap<String, HashMap<String, String>>,
    made: u64,
    /// Every request to the authorization endpoint, and to the token endpoint, in order.
    pub authorizations: Vec<HashMap<String, String>>,
    pub tokens: Vec<HashMap<String, String>>,
    /// Every request it refused.
    pub refused: Vec<String>,
    /// Every path it does not serve that was asked for, as a client asks at the places of
    /// RFC 8414's metadata before OpenID Connect's (spec #360, decision 49).
    pub missed: Vec<String>,
}

impl Issuer {
    pub fn new(origin: &str, resources: Vec<String>) -> Issuer {
        Issuer(Arc::new(Mutex::new(State {
            url: format!("{origin}{PATH}"),
            resources,
            pages: Vec::new(),
            codes: HashMap::new(),
            refresh: HashMap::new(),
            made: 0,
            authorizations: Vec::new(),
            tokens: Vec::new(),
            refused: Vec::new(),
            missed: Vec::new(),
        })))
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Lets a page at `origin` call it, and come back to `<origin>/`.
    pub fn allow_page(&self, origin: &str) {
        self.state().pages.push(origin.to_owned());
    }

    pub fn router(&self) -> Router {
        let issuer = self.clone();
        Router::new().fallback(
            move |method: Method, uri: Uri, headers: HeaderMap, body: String| {
                let issuer = issuer.clone();
                async move { issuer.answer(&method, &uri, &headers, &body) }
            },
        )
    }

    fn answer(&self, method: &Method, uri: &Uri, headers: &HeaderMap, body: &str) -> Response {
        let mut state = self.state();
        let origin = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok());
        let allowed = origin.filter(|origin| state.pages.iter().any(|page| page == origin));
        let query = uri.query().unwrap_or_default();
        let path = uri.path().strip_prefix(PATH);
        let mut answer = match (method, path) {
            (&Method::OPTIONS, Some(_)) if allowed.is_some() => {
                let asked = headers.get(header::ACCESS_CONTROL_REQUEST_HEADERS);
                let mut answer = StatusCode::NO_CONTENT.into_response();
                let answered = answer.headers_mut();
                answered.insert(
                    header::ACCESS_CONTROL_ALLOW_METHODS,
                    HeaderValue::from_static("GET, POST"),
                );
                if let Some(asked) = asked {
                    answered.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, asked.clone());
                }
                answer
            }
            (&Method::GET, Some("/.well-known/openid-configuration")) => {
                json_answer(200, &state.metadata())
            }
            (&Method::GET, Some("/protocol/openid-connect/certs")) => json_answer(
                200,
                &json!({"keys": [{
                    "kty": "RSA", "use": "sig", "alg": "RS256", "kid": KEY_ID,
                    "n": MODULUS, "e": "AQAB",
                }]}),
            ),
            (&Method::GET, Some("/protocol/openid-connect/auth")) => state.authorize(query),
            (&Method::POST, Some("/protocol/openid-connect/token")) => state.token(body),
            _ => {
                state.missed.push(format!("{method} {}", uri.path()));
                json_answer(404, &json!({"error": "not_found"}))
            }
        };
        if let Some(origin) = allowed {
            let origin = HeaderValue::from_str(origin).unwrap();
            let headers = answer.headers_mut();
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
            headers.insert(header::VARY, HeaderValue::from_static("origin"));
        }
        answer
    }
}

impl State {
    /// OpenID Connect Discovery's document, with what it serves and nothing else.
    fn metadata(&self) -> Value {
        let url = &self.url;
        json!({
            "issuer": url,
            "authorization_endpoint": format!("{url}/protocol/openid-connect/auth"),
            "token_endpoint": format!("{url}/protocol/openid-connect/token"),
            "jwks_uri": format!("{url}/protocol/openid-connect/certs"),
            "response_types_supported": ["code"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["none"],
            "scopes_supported": ["openid", "tunnels"],
            "subject_types_supported": ["public"],
            "id_token_signing_alg_values_supported": ["RS256"],
        })
    }

    /// Whether the registered client may be sent back there: a loopback address at any
    /// port, as RFC 8252 has a native app's, or exactly a page it was configured with.
    fn redirects_to(&self, redirect: &str) -> bool {
        let Ok(url) = Url::parse(redirect) else {
            return false;
        };
        let loopback = url.scheme() == "http"
            && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
            && url.fragment().is_none();
        let page = self.pages.iter().any(|page| redirect == format!("{page}/"));
        loopback || page
    }

    fn authorize(&mut self, query: &str) -> Response {
        let asked = parameters(query);
        self.authorizations.push(asked.clone());
        let given = |name: &str| asked.get(name).map(String::as_str);
        // A client that is not the registered one, or a redirect that is not one of its,
        // is told so here, and nobody is sent anywhere.
        if given("client_id") != Some(CLIENT_ID) {
            self.refused
                .push(format!("authorization: client {:?}", given("client_id")));
            return json_answer(400, &json!({"error": "invalid_client"}));
        }
        let redirect = given("redirect_uri").unwrap_or_default().to_owned();
        if !self.redirects_to(&redirect) {
            self.refused
                .push(format!("authorization: redirect {redirect:?}"));
            return json_answer(400, &json!({"error": "invalid_request"}));
        }
        let state = given("state").unwrap_or_default().to_owned();
        let refusal = |error: &str| {
            let mut back = Url::parse(&redirect).unwrap();
            back.query_pairs_mut()
                .append_pair("error", error)
                .append_pair("state", &state);
            redirected(back.as_str())
        };
        if given("response_type") != Some("code")
            || given("code_challenge_method") != Some("S256")
            || given("code_challenge").is_none()
        {
            self.refused.push("authorization: no code with S256".into());
            return refusal("invalid_request");
        }
        if !given("resource").is_some_and(|resource| self.resources.iter().any(|r| r == resource)) {
            self.refused
                .push(format!("authorization: resource {:?}", given("resource")));
            return refusal("invalid_target");
        }
        let code = self.made("code");
        self.codes.insert(code.clone(), asked);
        let mut back = Url::parse(&redirect).unwrap();
        back.query_pairs_mut()
            .append_pair("code", &code)
            .append_pair("state", &state);
        redirected(back.as_str())
    }

    fn token(&mut self, body: &str) -> Response {
        let asked = parameters(body);
        self.tokens.push(asked.clone());
        let given = |name: &str| asked.get(name).map(String::as_str);
        let refused = |state: &mut State, error: &str, why: String| {
            state.refused.push(format!("token: {why}"));
            json_answer(400, &json!({"error": error}))
        };
        if given("client_id") != Some(CLIENT_ID) {
            return refused(
                self,
                "invalid_client",
                format!("client {:?}", given("client_id")),
            );
        }
        let signed_in = match given("grant_type") {
            Some("authorization_code") => {
                let code = given("code").unwrap_or_default();
                let Some(signed_in) = self.codes.remove(code) else {
                    return refused(self, "invalid_grant", "a code it did not give".into());
                };
                let verifier = given("code_verifier").unwrap_or_default();
                let challenge = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
                if Some(&challenge) != signed_in.get("code_challenge")
                    || given("redirect_uri") != signed_in.get("redirect_uri").map(String::as_str)
                {
                    return refused(self, "invalid_grant", "another verifier or redirect".into());
                }
                signed_in
            }
            Some("refresh_token") => {
                let token = given("refresh_token").unwrap_or_default();
                let Some(signed_in) = self.refresh.remove(token) else {
                    return refused(
                        self,
                        "invalid_grant",
                        "a refresh token that does not hold".into(),
                    );
                };
                signed_in
            }
            other => {
                return refused(self, "unsupported_grant_type", format!("grant {other:?}"));
            }
        };
        let resource = signed_in["resource"].clone();
        if given("resource").is_some_and(|asked| asked != resource) {
            return refused(self, "invalid_target", "another resource".into());
        }
        let refresh_token = self.made("refresh");
        let access_token = self.access_token(&resource);
        self.refresh.insert(refresh_token.clone(), signed_in);
        json_answer(
            200,
            &json!({
                "access_token": access_token,
                "token_type": "Bearer",
                "expires_in": ACCESS_TOKEN_LIFE,
                "refresh_token": refresh_token,
                "scope": "tunnels",
            }),
        )
    }

    fn access_token(&mut self, resource: &str) -> String {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let claims = json!({
            "iss": self.url,
            "sub": SUBJECT,
            "aud": resource,
            "client_id": CLIENT_ID,
            "scope": "tunnels",
            "iat": now,
            "exp": now + ACCESS_TOKEN_LIFE,
            "jti": self.made("token"),
        });
        let mut header = Header::new(Algorithm::RS256);
        header.typ = Some("at+jwt".into());
        header.kid = Some(KEY_ID.into());
        let key = EncodingKey::from_rsa_der(KEY);
        jsonwebtoken::encode(&header, &claims, &key).unwrap()
    }

    /// A value nobody could guess or has been given before.
    fn made(&mut self, what: &str) -> String {
        self.made += 1;
        format!("{what}-{}-{}", self.made, uuid::Uuid::new_v4())
    }
}

fn redirected(to: &str) -> Response {
    let to = HeaderValue::from_str(to).unwrap();
    (StatusCode::FOUND, [(header::LOCATION, to)]).into_response()
}

pub fn json_answer(status: u16, body: &Value) -> Response {
    let status = StatusCode::from_u16(status).unwrap();
    let kind = [(header::CONTENT_TYPE, "application/json")];
    (status, kind, body.to_string()).into_response()
}

/// A query's or a form's parameters.
pub fn parameters(text: &str) -> HashMap<String, String> {
    form_urlencoded::parse(text.as_bytes())
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect()
}
