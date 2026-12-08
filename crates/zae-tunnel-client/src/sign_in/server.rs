//! The authorization server, as the broker's metadata document describes it.

use std::{net::Ipv4Addr, time::SystemTime};

use http::{Request, StatusCode, header};
use jsonwebtoken::{
    Algorithm, DecodingKey, Validation, decode, decode_header,
    errors::{Error as JwtError, ErrorKind},
    jwk::JwkSet,
};
use oauth2::{
    AuthUrl, AuthorizationCode, ClientId, CsrfToken, EndpointNotSet, EndpointSet,
    PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, RefreshToken, RequestTokenError, Scope,
    TokenResponse, TokenUrl,
    basic::{BasicClient, BasicRequestTokenError, BasicTokenResponse, BasicTokenType},
};
use serde::Deserialize;
use serde_json::{Value, json};
use url::{Host, Url, form_urlencoded};

use super::store::Kept;
use crate::{
    AccessToken, Error,
    broker::{Broker, is_this_machine},
    error::words,
    http::{Http, Unreachable},
};
use zae_tunnel_native::{DOCUMENT, confirmed};
use zae_tunnel_types::Entra;

/// What the metadata document says of signing in. A member not named here is
/// ignored.
#[derive(Deserialize)]
struct Document {
    entra: Option<Entra>,
    client_id: String,
    scope: String,
    /// Where the browser comes back to once a sign-out has ended the user pool's
    /// session in it. A broker's first releases named none.
    #[serde(default)]
    post_logout_redirect_uris: Vec<String>,
    /// Every URL of the broker. A broker's first releases named none.
    #[serde(default)]
    addresses: Vec<String>,
    authorization_server: Metadata,
}

/// RFC 8414 metadata.
#[derive(Deserialize)]
#[serde(expecting = "authorization_server to be RFC 8414 metadata")]
struct Metadata {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    revocation_endpoint: Option<String>,
    /// The user pool's sign-out page, a member of ours. A broker's first releases
    /// named none.
    logout_endpoint: Option<String>,
    jwks_uri: String,
    response_types_supported: Vec<String>,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Vec<String>,
    #[serde(default)]
    code_challenge_methods_supported: Vec<String>,
}

type Client = BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>;

/// An authorization server that can be used safely.
pub(super) struct Server {
    entra: Option<Entra>,
    /// The exact origin given by the caller.
    broker: String,
    client_id: String,
    scope: String,
    issuer: String,
    authorization_endpoint: Url,
    token_endpoint: Url,
    /// Where a refresh token is revoked. A broker's first releases named none.
    revocation_endpoint: Option<Url>,
    /// Where the browser ends the user pool's session in it.
    logout_endpoint: Option<Url>,
    /// Where the browser may come back to from there, each on `127.0.0.1`.
    signed_out: Vec<Url>,
    jwks_uri: Url,
    /// Every URL of the broker, each an origin as a client writes it.
    addresses: Vec<String>,
}

/// What the token endpoint gives.
pub(super) struct Tokens {
    pub(super) access: AccessToken,
    pub(super) refresh: Option<String>,
    /// When the access token expires.
    pub(super) expires: SystemTime,
    /// Why the broker would not take the access token, where the answer itself says.
    wrong: Option<String>,
}

impl Server {
    /// Reads the broker's metadata document and checks that the server it describes
    /// can be used safely:
    ///
    /// - The issuer is as RFC 8414 wants one, and every address is `https`. Only a
    ///   broker on this machine may name addresses of this machine without it.
    /// - The endpoints are of one origin, as a user pool's are. Otherwise a broker
    ///   could send a person to another server's sign-in and have the code, with its
    ///   verifier, or the refresh token brought to itself.
    /// - The authorization endpoint has no parameters of its own. One could ask for
    ///   the token of another broker beside ours. Nor has the sign-out page.
    /// - Where the browser comes back to from a sign-out is on `127.0.0.1`, which is
    ///   where the program listens.
    /// - It takes the code grant of a public client with the S256 challenge.
    /// - Each address of the broker is an origin and nothing else, `https` as above.
    pub(super) async fn read(http: &Http, broker: &Broker) -> Result<Server, Error> {
        let url = broker.join("/.well-known/zae-tunnel");
        let wrong = |why: String| Error::BrokerUnreachable(format!("{url}: {why}"));
        let document = http.get(&url).await?;
        let Document {
            entra,
            client_id,
            scope,
            post_logout_redirect_uris,
            addresses,
            authorization_server: metadata,
        } = serde_json::from_slice(&document)
            .map_err(|error| wrong(words(&error.to_string(), None)))?;

        for (name, value) in [("client_id", &client_id), ("scope", &scope)] {
            if value.is_empty() || value.contains(char::is_whitespace) {
                return Err(wrong(format!("{name} is not one word")));
            }
        }
        let address = |name: &str, text: &str| match Url::parse(text) {
            Ok(url)
                if url.scheme() == "https"
                    || (broker.is_this_machine() && is_this_machine(&url)) =>
            {
                Ok(url)
            }
            _ => Err(wrong(format!("{name} is not an https URL"))),
        };
        let issuer = address("issuer", &metadata.issuer)?;
        let authorization_endpoint =
            address("authorization_endpoint", &metadata.authorization_endpoint)?;
        for (name, url) in [
            ("issuer", &issuer),
            ("authorization_endpoint", &authorization_endpoint),
        ] {
            if url.query().is_some() || url.fragment().is_some() {
                return Err(wrong(format!("{name} has more than a path")));
            }
        }
        let token_endpoint = address("token_endpoint", &metadata.token_endpoint)?;
        if authorization_endpoint.origin() != token_endpoint.origin() {
            return Err(wrong(
                "authorization_endpoint and token_endpoint are not of one server".into(),
            ));
        }
        let revocation_endpoint = metadata.revocation_endpoint;
        let revocation_endpoint = revocation_endpoint
            .map(|endpoint| address("revocation_endpoint", &endpoint))
            .transpose()?;
        if revocation_endpoint
            .as_ref()
            .is_some_and(|endpoint| endpoint.origin() != token_endpoint.origin())
        {
            return Err(wrong(
                "revocation_endpoint and token_endpoint are not of one server".into(),
            ));
        }
        let logout_endpoint = metadata.logout_endpoint;
        let logout_endpoint = logout_endpoint
            .map(|endpoint| address("logout_endpoint", &endpoint))
            .transpose()?;
        if let Some(endpoint) = &logout_endpoint {
            if endpoint.origin() != token_endpoint.origin() {
                return Err(wrong(
                    "logout_endpoint and token_endpoint are not of one server".into(),
                ));
            }
            if endpoint.query().is_some() || endpoint.fragment().is_some() {
                return Err(wrong("logout_endpoint has more than a path".into()));
            }
        }
        let signed_out = post_logout_redirect_uris
            .iter()
            .map(|address| match Url::parse(address) {
                Ok(url)
                    if url.scheme() == "http"
                        && url.host() == Some(Host::Ipv4(Ipv4Addr::LOCALHOST))
                        && url.port().is_some()
                        && url.username().is_empty()
                        && url.password().is_none()
                        && url.query().is_none()
                        && url.fragment().is_none() =>
                {
                    Ok(url)
                }
                _ => Err(wrong(
                    "post_logout_redirect_uris has one that is not http://127.0.0.1 with a port"
                        .into(),
                )),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let addresses = addresses
            .iter()
            .map(|text| {
                address("addresses", text)?;
                origin(text)
                    .ok_or_else(|| wrong("addresses has one that is more than an origin".into()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let jwks_uri = address("jwks_uri", &metadata.jwks_uri)?;
        // Below the issuer's own path: at Cognito every pool has the same origin.
        let pool = format!("{}/", issuer.path().trim_end_matches('/'));
        if let Some(registration) = &entra {
            if !broker.as_str().starts_with("https://")
                || registration.client_id == registration.api_id
                || client_id != registration.client_id.to_string()
                || scope != registration.scope(broker.as_str())
                || metadata.issuer != registration.issuer()
                || authorization_endpoint.as_str() != registration.authorization_endpoint()
                || token_endpoint.as_str() != registration.token_endpoint()
                || jwks_uri.as_str() != registration.jwks_uri()
                || revocation_endpoint.is_some()
                || logout_endpoint.is_some()
            {
                return Err(wrong(
                    "the endpoints or scope do not match this broker origin and Entra tenant"
                        .into(),
                ));
            }
        } else if jwks_uri.origin() != issuer.origin() || !jwks_uri.path().starts_with(&pool) {
            return Err(wrong("jwks_uri is not the issuer's".into()));
        }
        for (name, supported, needed) in [
            (
                "response_types_supported",
                &metadata.response_types_supported,
                "code",
            ),
            (
                "token_endpoint_auth_methods_supported",
                &metadata.token_endpoint_auth_methods_supported,
                "none",
            ),
            (
                "code_challenge_methods_supported",
                &metadata.code_challenge_methods_supported,
                "S256",
            ),
        ] {
            if !supported.iter().any(|supported| supported == needed) {
                return Err(wrong(format!("{name} has no {needed}")));
            }
        }
        Ok(Server {
            entra,
            broker: broker.as_str().to_owned(),
            client_id,
            scope,
            authorization_endpoint,
            token_endpoint,
            revocation_endpoint,
            logout_endpoint,
            signed_out,
            jwks_uri,
            addresses,
            issuer: metadata.issuer,
        })
    }

    /// Keeps, of the broker's addresses, the one it was read at and those whose own
    /// metadata document lists that one among its addresses. Any broker can say that any
    /// address is its own, so an address is the broker's only where the address says so
    /// too (spec #151, decision 11, as #160 narrows it). One whose document cannot be
    /// read, or does not list it, is not kept, and nothing fails.
    pub(super) async fn confirm(&mut self, http: &Http) {
        // A redirect is not followed, so the document is the address's own.
        let read = |at: Broker| async move { http.get(&at.join(DOCUMENT)).await.ok() };
        self.addresses = confirmed(&self.broker, &self.addresses, read).await;
    }

    pub(super) fn uses_entra(&self) -> bool {
        self.entra.is_some()
    }

    fn client(&self) -> Client {
        BasicClient::new(ClientId::new(self.client_id.clone()))
            .set_auth_uri(AuthUrl::from_url(self.authorization_endpoint.clone()))
            .set_token_uri(TokenUrl::from_url(self.token_endpoint.clone()))
    }

    /// The address to send the person to, the state the answer has to carry, and the
    /// verifier its code is exchanged with.
    pub(super) fn authorize(&self, redirect: &Url) -> (Url, CsrfToken, PkceCodeVerifier) {
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let client = self
            .client()
            .set_redirect_uri(RedirectUrl::from_url(redirect.clone()));
        let request = client
            .authorize_url(CsrfToken::new_random)
            .set_pkce_challenge(challenge);
        let request = if let Some(entra) = &self.entra {
            request.add_scopes(entra.request_scopes(&self.broker).map(Scope::new))
        } else {
            request
                .add_scope(Scope::new(self.scope.clone()))
                .add_extra_param("resource", &self.broker)
        };
        let (address, state) = request.url();
        (address, state, verifier)
    }

    /// Exchanges the code for tokens.
    pub(super) async fn exchange(
        &self,
        http: &Http,
        code: String,
        redirect: &Url,
        verifier: PkceCodeVerifier,
    ) -> Result<Tokens, Error> {
        let client = self
            .client()
            .set_redirect_uri(RedirectUrl::from_url(redirect.clone()));
        let request = client
            .exchange_code(AuthorizationCode::new(code))
            .set_pkce_verifier(verifier);
        let request = if let Some(entra) = &self.entra {
            request.add_extra_param("scope", entra.request_scopes(&self.broker).join(" "))
        } else {
            request
        };
        self.tokens(request.request_async(http)).await
    }

    /// Gets a new access token, and it may be a new refresh token.
    pub(super) async fn refresh(&self, http: &Http, token: String) -> Result<Tokens, Error> {
        let client = self.client();
        let token = RefreshToken::new(token);
        let request = client.exchange_refresh_token(&token);
        let request = if let Some(entra) = &self.entra {
            request.add_scopes(entra.request_scopes(&self.broker).map(Scope::new))
        } else {
            request
        }
        .request_async(http);
        self.tokens(request).await
    }

    /// Revokes a refresh token of this server's (RFC 7009).
    pub(super) async fn revoke(&self, http: &Http, token: &str) -> Result<(), Error> {
        if self.uses_entra() {
            return Ok(()); // Entra sign-out is local (docs/reference/construct.md).
        }
        let Some(endpoint) = &self.revocation_endpoint else {
            return Err(Error::BrokerUnreachable(format!(
                "{} names no revocation_endpoint",
                self.broker
            )));
        };
        let wrong = |why| Error::BrokerUnreachable(format!("{endpoint}: {why}"));
        let body = form_urlencoded::Serializer::new(String::new())
            .append_pair("token", token)
            .append_pair("client_id", &self.client_id)
            .finish();
        let request = Request::post(endpoint.as_str())
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body.into_bytes());
        let request = request.map_err(|error| wrong(error.to_string()))?;
        let answer = http.send(request).await?;
        if answer.status() == StatusCode::OK {
            return Ok(());
        }
        let refusal: Refusal = serde_json::from_slice(answer.body()).unwrap_or_default();
        let status = answer.status().as_u16();
        Err(wrong(format!(
            "answered {status} {}",
            words(&refusal.error, None)
        )))
    }

    /// Where the browser may come back to from the sign-out page.
    pub(super) fn signed_out(&self) -> &[Url] {
        &self.signed_out
    }

    /// The address that ends the user pool's session in the browser, and sends it back
    /// to `back`. Its parameters are Cognito's own, which take only `back` as it is
    /// registered (`docs/research/2026-12-05-ending-a-cognito-browser-session.md`,
    /// section 3 and "Measured on the test deployment").
    pub(super) fn logout(&self, back: &Url) -> Result<Url, Error> {
        let Some(endpoint) = &self.logout_endpoint else {
            return Err(Error::BrokerUnreachable(format!(
                "{} names no logout_endpoint",
                self.broker
            )));
        };
        let mut address = endpoint.clone();
        address
            .query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("logout_uri", back.as_str());
        Ok(address)
    }

    /// A refresh token of this server's as it is kept, with the broker's addresses as
    /// this server's document says them.
    pub(super) fn kept(&self, refresh_token: String) -> Kept {
        Kept {
            issuer: self.issuer.clone(),
            entra: self.entra.clone(),
            token_endpoint: self.token_endpoint.to_string(),
            client_id: self.client_id.clone(),
            refresh_token,
            addresses: self.addresses.clone(),
        }
    }

    /// Whether what is kept came from this server, whatever the broker's addresses were
    /// then.
    pub(super) fn gave(&self, kept: &Kept) -> bool {
        Kept {
            addresses: Vec::new(),
            ..self.kept(kept.refresh_token.clone())
        } == Kept {
            addresses: Vec::new(),
            ..kept.clone()
        }
    }

    async fn tokens(
        &self,
        request: impl Future<Output = Result<BasicTokenResponse, BasicRequestTokenError<Unreachable>>>,
    ) -> Result<Tokens, Error> {
        let asked = SystemTime::now();
        let answer = request.await.map_err(|error| match error {
            RequestTokenError::ServerResponse(answer) => Error::SignInNeeded(words(
                answer.error().as_ref(),
                answer.error_description().map(String::as_str),
            )),
            RequestTokenError::Request(unreachable) => unreachable.into(),
            // What these hold can be a token.
            RequestTokenError::Parse(..) | RequestTokenError::Other(_) => {
                Error::BrokerUnreachable(format!("{}: not an OAuth answer", self.token_endpoint))
            }
        })?;
        // Left out, it is the scope asked for (RFC 6749, section 5.1).
        let scopes = answer.scopes();
        let lacks = scopes.is_some_and(|scopes| {
            !scopes.iter().any(|scope| {
                scope.as_str() == self.scope
                    || (self.uses_entra() && scope.as_str() == Entra::permission(&self.broker))
            })
        });
        let wrong = if !matches!(answer.token_type(), BasicTokenType::Bearer) {
            Some("is not of the type Bearer".to_owned())
        } else if lacks {
            Some(format!("lacks the scope {}", self.scope))
        } else {
            None
        };
        Ok(Tokens {
            wrong,
            access: AccessToken::new(answer.access_token().secret()),
            refresh: answer.refresh_token().map(|token| token.secret().clone()),
            // Left out or absurd, the token is renewed at each call.
            expires: asked
                .checked_add(answer.expires_in().unwrap_or_default())
                .unwrap_or(asked),
        })
    }

    /// Verifies the authority's signature and the provider-specific claims for this broker.
    pub(super) async fn check(&self, http: &Http, tokens: &Tokens) -> Result<(), Error> {
        let refused = |why| Error::SignInNeeded(format!("the access token {why}"));
        if let Some(why) = &tokens.wrong {
            return Err(refused(why.clone()));
        }
        let keys = http.get(self.jwks_uri.as_str()).await?;
        let keys: JwkSet = serde_json::from_slice(&keys).map_err(|_| {
            Error::BrokerUnreachable(format!("{}: not a set of keys", self.jwks_uri))
        })?;
        if let Some(entra) = &self.entra {
            let claims = self
                .claims::<Value>(&keys, &tokens.access)
                .map_err(refused)?;
            return match entra.owner(&self.broker, |name| claims.get(name)?.as_str()) {
                Some(_) => Ok(()),
                None => Err(refused("is not a delegated token for the configured Entra tenant, API, scope and client".into())),
            };
        }
        self.claims::<Claims>(&keys, &tokens.access)
            .and_then(|claims| {
                if claims.token_use != "access" {
                    Err("is not an access token".to_owned())
                } else if claims.client_id != self.client_id {
                    Err("is another client's".to_owned())
                } else if !claims.scope.split(' ').any(|scope| scope == self.scope) {
                    Err(format!("lacks the scope {}", self.scope))
                } else if claims.aud.is_null() {
                    Err("names no audience".to_owned())
                } else if claims.aud != json!(self.broker) && claims.aud != json!([self.broker]) {
                    Err(format!("names another audience than {}", self.broker))
                } else {
                    Ok(())
                }
            })
            .map_err(refused)
    }

    /// The claims of a token that one of the keys signed.
    fn claims<T: serde::de::DeserializeOwned>(
        &self,
        keys: &JwkSet,
        token: &AccessToken,
    ) -> Result<T, String> {
        let why = |error: JwtError| match error.kind() {
            ErrorKind::InvalidIssuer => "is another issuer's".to_owned(),
            ErrorKind::ExpiredSignature => "is expired".to_owned(),
            ErrorKind::MissingRequiredClaim(claim) if claim == "exp" => "has no expiry".to_owned(),
            ErrorKind::MissingRequiredClaim(claim) if claim == "iss" => "has no issuer".to_owned(),
            ErrorKind::InvalidSignature => "has a signature of no key of the issuer's".to_owned(),
            // A message of these can quote the token.
            _ => "cannot be read".to_owned(),
        };
        let header = decode_header(token.secret()).map_err(why)?;
        let key = header.kid.and_then(|kid| keys.find(&kid));
        let key = key.ok_or("has a signature of no key of the issuer's")?;
        let key = DecodingKey::from_jwk(key).map_err(why)?;
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_required_spec_claims(&["exp", "iss"]);
        validation.set_issuer(&[&self.issuer]);
        // One audience of several would do; the check wants no other.
        validation.validate_aud = false;
        validation.validate_nbf = self.uses_entra();
        let token = decode::<T>(token.secret(), &key, &validation).map_err(why)?;
        Ok(token.claims)
    }
}

/// The origin that a text is, as a broker's URL is written, where it is an origin and
/// nothing else.
fn origin(text: &str) -> Option<String> {
    let url = Url::parse(text).ok()?;
    let origin = url.origin().ascii_serialization();
    (format!("{origin}/") == url.as_str()).then_some(origin)
}

/// What the revocation endpoint answers a request it refuses.
#[derive(Default, Deserialize)]
struct Refusal {
    #[serde(default)]
    error: String,
}

/// The claims of a user pool's access token that the check reads.
#[derive(Deserialize)]
struct Claims {
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    token_use: String,
    /// One audience, or a list of them (RFC 7519, section 4.1.3).
    #[serde(default)]
    aud: Value,
}

#[cfg(test)]
#[path = "../../tests/entra/token.rs"]
mod entra_token;
