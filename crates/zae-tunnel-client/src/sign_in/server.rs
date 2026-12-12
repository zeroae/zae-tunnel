//! The issuer, as the broker names it and as its own metadata describes it, and the
//! sign-in's requests to it, made through `rmcp`'s `auth` (spec #360, decisions 46 to 51;
//! `docs/research/2026-12-12-the-command-line-signs-in-through-rmcp.md`).
//!
//! The SDK's: finding the issuer's metadata in MCP's order and taking only one that names
//! the issuer, the authorization request with its PKCE challenge and its state, the check
//! of the `iss` of the answer (RFC 9207), the code's exchange, and the renewal, each with
//! the broker's address as `resource` (RFC 8707). Ours, around it: what the broker says
//! (`discovery.rs`), the client id, what the access token is for (`token.rs`), the
//! revocation (RFC 7009) and the end of the browser's sign-in, which the SDK does not
//! have, and the words of every failure.

use std::{sync::Arc, time::SystemTime};

use http::{Request, StatusCode, header};
use oauth2::{
    AccessToken as OAuthAccessToken, CsrfToken, RefreshToken, TokenResponse, basic::BasicTokenType,
};
use rmcp::transport::auth::{
    AuthError, AuthorizationManager, AuthorizationMetadataSource, CredentialStore,
    InMemoryCredentialStore, OAuthClientConfig, OAuthTokenResponse, StoredCredentials,
    VendorExtraTokenFields,
};
use serde::Deserialize;
use serde_json::{Map, Value};
use url::{Url, form_urlencoded};
use zae_tunnel_native::{RESOURCE, confirmed};

use super::{
    discovery::{self, secure},
    store::{Kept, TOKEN_ENDPOINT},
    token,
    wire::Wire,
};
use crate::{
    AccessToken, Error,
    broker::Broker,
    error::words,
    http::{Http, Unreachable},
};

/// An issuer that can be used safely, and the SDK that signs in at it.
pub(super) struct Server {
    /// The broker's URL, which a token for it names as its audience.
    broker: String,
    issuer: String,
    client_id: String,
    scopes: Vec<String>,
    token_endpoint: Url,
    /// Where a refresh token is revoked, where the issuer has an endpoint for it.
    revocation_endpoint: Option<Url>,
    /// Where the browser ends the issuer's sign-in in it.
    end_session_endpoint: Option<Url>,
    /// Where the browser may come back to from there, each on `127.0.0.1`.
    signed_out: Vec<Url>,
    /// Every URL of the broker, each an origin as a client writes it.
    addresses: Vec<String>,
    /// The lowest version of a client that the broker takes, where it names one.
    lowest_client_version: Option<String>,
    sdk: AuthorizationManager,
    /// What the SDK renews with: the refresh token is put here before each renewal.
    credentials: InMemoryCredentialStore,
    wire: Arc<Wire>,
}

/// What the token endpoint gives.
pub(super) struct Tokens {
    pub(super) access: AccessToken,
    /// A refresh token, where it is a new one.
    pub(super) refresh: Option<String>,
    /// When the access token expires.
    pub(super) expires: SystemTime,
    /// Why the broker would not take the access token, where the answer itself says.
    wrong: Option<String>,
}

/// The members of the issuer's metadata that the SDK keeps as it found them.
#[derive(Default, Deserialize)]
struct More {
    revocation_endpoint: Option<String>,
    end_session_endpoint: Option<String>,
    #[serde(default)]
    client_id_metadata_document_supported: bool,
}

impl Server {
    /// Reads what the broker says of signing in, then the metadata of the one issuer it
    /// names, and works out this client's client id. `client_document` is the address of
    /// this client's own client ID metadata document, where it has one.
    pub(super) async fn read(
        http: &Http,
        broker: &Broker,
        client_document: Option<&str>,
    ) -> Result<Server, Error> {
        let says = discovery::read(http, broker).await?;
        let wire = Arc::new(Wire::new(http.clone(), broker.as_str(), &says));
        let issuer = says.issuer.clone();
        let unusable = |why: String| {
            Error::BrokerUnreachable(format!("{issuer}, the issuer {} names, {why}", says.at))
        };
        let mut sdk =
            AuthorizationManager::new_with_oauth_http_client(broker.as_str(), wire.clone())
                .await
                .map_err(|error| unusable(words(&error.to_string(), None)))?;
        // The SDK reads the document that `wire` hands it, which is the one read above.
        let pointer = format!("Bearer resource_metadata=\"{}\"", broker.join(RESOURCE));
        let found = sdk.resolve_metadata_from_challenge(Some(&pointer)).await;
        let found = found.map_err(|error| {
            let asked = wire.asked();
            let why = match unreachable(&error) {
                Some(why) => why,
                None if matches!(error, AuthError::AuthorizationServersUnavailable { .. }) => {
                    asked.join("; ")
                }
                None => words(&error.to_string(), None),
            };
            unusable(format!("has no metadata of its own that names it: {why}"))
        })?;
        // A resolution of any other kind has endpoints the SDK made up from the broker's
        // address, which are not the issuer's.
        if found.source != AuthorizationMetadataSource::ProtectedResourceMetadata {
            return Err(unusable("has no metadata of its own".into()));
        }
        let metadata = found.metadata;
        // The SDK takes one with no slash at its end for one named with it.
        if metadata.issuer.as_deref() != Some(&*issuer) {
            return Err(unusable("has metadata that names another issuer".into()));
        }
        let more = serde_json::to_value(&metadata.additional_fields)
            .and_then(serde_json::from_value::<More>);
        let wrong = |why: String| Error::BrokerUnreachable(format!("{issuer}'s metadata: {why}"));
        let more = more.map_err(|error| wrong(words(&error.to_string(), None)))?;
        let address = |name: &str, text: &str, more_than_a_path: bool| match Url::parse(text) {
            Ok(url)
                if secure(broker, &url)
                    && url.fragment().is_none()
                    && (more_than_a_path || url.query().is_none()) =>
            {
                Ok(url)
            }
            _ => Err(wrong(format!(
                "{name} is not an https URL with nothing after its path"
            ))),
        };
        // Its own parameters could ask for another broker's token beside ours.
        address(
            "authorization_endpoint",
            &metadata.authorization_endpoint,
            false,
        )?;
        let token_endpoint = address("token_endpoint", &metadata.token_endpoint, true)?;
        let revocation_endpoint = (more.revocation_endpoint.as_deref())
            .map(|it| address("revocation_endpoint", it, true))
            .transpose()?;
        let end_session_endpoint = (more.end_session_endpoint.as_deref())
            .map(|it| address("end_session_endpoint", it, false))
            .transpose()?;

        // The operator's registration, or else this client's own document where the
        // issuer takes one. A client of ours never registers itself.
        let documents = more.client_id_metadata_document_supported;
        let own = client_document.filter(|_| documents).map(str::to_owned);
        let Some(client_id) = says.client_id.clone().or(own) else {
            let lacks = match client_document {
                None => "this client names no client ID metadata document".to_owned(),
                Some(_) => format!("{issuer} takes no client ID metadata document"),
            };
            return Err(Error::SignInNeeded(format!(
                "{} names no client id to sign in with, and {lacks}: either the broker's \
                 operator registers a client at {issuer} and publishes its id as \
                 zae_tunnel.client_id in {}, or {issuer} takes client ID metadata documents \
                 (client_id_metadata_document_supported) and this client names its own",
                broker.as_str(),
                broker.join(RESOURCE),
            )));
        };

        sdk.set_metadata(metadata);
        let credentials = InMemoryCredentialStore::new();
        sdk.set_credential_store(credentials.clone());
        // The redirect is the one a sign-in listens at, and none for a renewal.
        let config = OAuthClientConfig::new(client_id.clone(), broker.as_str());
        sdk.configure_client(config)
            .map_err(|error| wrong(words(&error.to_string(), None)))?;
        wire.set_token_endpoint(token_endpoint.clone());
        Ok(Server {
            broker: broker.as_str().to_owned(),
            issuer,
            client_id,
            scopes: says.scopes,
            token_endpoint,
            revocation_endpoint,
            end_session_endpoint,
            signed_out: says.signed_out,
            addresses: says.addresses,
            lowest_client_version: says.lowest_client_version,
            sdk,
            credentials,
            wire,
        })
    }

    /// Keeps, of the broker's addresses, the one it was read at and those whose own
    /// document lists that one among its addresses: at the standard path, or at the old
    /// one where the standard path gives none, by the function a device's agent uses
    /// (spec #360, decision 57). Any broker can say that any address is its own, so an
    /// address is the broker's only where the address says so too (spec #151, decision
    /// 11, as #160 narrows it). One whose document cannot be read, or does not list it, is
    /// not kept, and nothing fails.
    pub(super) async fn confirm(&mut self, http: &Http) {
        // A redirect is not followed, so the document is the address's own.
        let read = |at: Broker, path| async move { http.get(&at.join(path)).await.ok() };
        self.addresses = confirmed(&self.broker, &self.addresses, read).await;
    }

    /// The address to send the person to, and the state the answer has to carry: by the
    /// SDK, which asks for every scope of the broker's, for the broker's address, with an
    /// S256 challenge, and keeps the verifier. An issuer that lists the challenges it takes
    /// without S256 is refused here, before a browser opens, and so is this client where the
    /// broker takes none below a version above its own.
    pub(super) async fn authorize(&mut self, redirect: &Url) -> Result<(Url, String), Error> {
        // Before a browser opens (spec #360, decision 44).
        if let Some(needed) = discovery::needed(self.lowest_client_version.as_deref()) {
            return Err(needed);
        }
        let wrong =
            |why: String| Error::BrokerUnreachable(format!("{}'s metadata: {why}", self.issuer));
        let config = OAuthClientConfig::new(self.client_id.clone(), redirect.as_str());
        self.sdk
            .configure_client(config)
            .map_err(|error| wrong(words(&error.to_string(), None)))?;
        let scopes: Vec<&str> = self.scopes.iter().map(String::as_str).collect();
        let address = self.sdk.get_authorization_url(&scopes).await;
        let address = address.map_err(|error| match error {
            AuthError::PkceUnsupported => {
                wrong("code_challenge_methods_supported has no S256".into())
            }
            AuthError::InvalidScope(_) => wrong("response_types_supported has no code".into()),
            error => wrong(words(&error.to_string(), None)),
        })?;
        let address = Url::parse(&address).map_err(|error| wrong(error.to_string()))?;
        let state = address.query_pairs().find(|(name, _)| name == "state");
        let state = state
            .map(|(_, state)| state.into_owned())
            .unwrap_or_default();
        Ok((address, state))
    }

    /// Exchanges the code for tokens, by the SDK, which checks the `iss` that came with the
    /// code against the issuer's (RFC 9207): one of another issuer is refused, and so is
    /// none where the issuer's metadata says it sends one.
    pub(super) async fn exchange(
        &self,
        code: &str,
        state: &str,
        iss: Option<&str>,
    ) -> Result<Tokens, Error> {
        let answer = self
            .sdk
            .exchange_code_for_token_with_issuer(code, state, iss);
        match answer.await {
            Ok(answer) => Ok(self.tokens(&answer, None)),
            Err(
                error @ (AuthError::AuthorizationServerMismatch { .. }
                | AuthError::AuthorizationServerMissingIssuer { .. }
                | AuthError::AuthorizationFailed(_)),
            ) => Err(Error::SignInNeeded(format!(
                "the answer the browser brought is not {}'s: {}",
                self.issuer,
                words(&error.to_string(), None)
            ))),
            Err(_) => Err(self.refused(true)),
        }
    }

    /// Gets a new access token, and it may be a new refresh token, by the SDK. Only
    /// `invalid_grant` is a sign-in needed; any other failure leaves the sign-in as it is,
    /// to be tried again (spec #360, decision 9).
    pub(super) async fn refresh(&self, _http: &Http, token: String) -> Result<Tokens, Error> {
        let mut held = OAuthTokenResponse::new(
            OAuthAccessToken::new(String::new()),
            BasicTokenType::Bearer,
            VendorExtraTokenFields::default(),
        );
        held.set_refresh_token(Some(RefreshToken::new(token.clone())));
        let held = StoredCredentials::new(self.client_id.clone(), Some(held), Vec::new(), None);
        self.credentials
            .save(held)
            .await
            .map_err(|error| Error::BrokerUnreachable(words(&error.to_string(), None)))?;
        let refused = match self.sdk.refresh_token().await {
            Ok(answer) => return Ok(self.tokens(&answer, Some(&token))),
            Err(AuthError::TokenRefreshRejected(_)) => self.refused(true),
            Err(_) => self.refused(false),
        };
        // The person reads that it is the issuer that could not be asked, and that nothing
        // was lost (spec #360, decision 55).
        Err(match refused {
            Error::BrokerUnreachable(why) => Error::BrokerUnreachable(format!(
                "the issuer {} could not renew the sign-in, which is kept: {why}",
                self.issuer
            )),
            refused => refused,
        })
    }

    /// Why a sign-in that came with no refresh token is refused, with what the issuer's
    /// operator can do: a machine keeps no access token, so nothing could renew it (spec
    /// #360, decision 9).
    pub(super) fn no_refresh_token(&self) -> Error {
        Error::SignInNeeded(format!(
            "{} gave no refresh token, and a sign-in is kept only with one: its operator can \
             give the client {} the refresh_token grant",
            self.issuer, self.client_id
        ))
    }

    /// Why the token endpoint gave no tokens, in its own words where it said any. A
    /// refusal is a sign-in needed only where `refusal` says the SDK read it as one.
    fn refused(&self, refusal: bool) -> Error {
        let endpoint = &self.token_endpoint;
        match self.wire.last() {
            Some(Ok((status, body))) if status.is_client_error() => {
                match serde_json::from_slice::<OAuthRefusal>(&body) {
                    Ok(OAuthRefusal {
                        error,
                        error_description,
                    }) if !error.is_empty() => {
                        let said = words(&error, error_description.as_deref());
                        match refusal {
                            true => Error::SignInNeeded(said),
                            false => Error::BrokerUnreachable(format!(
                                "{endpoint} answered {} {said}",
                                status.as_u16()
                            )),
                        }
                    }
                    _ => Error::BrokerUnreachable(format!("{endpoint}: not an OAuth answer")),
                }
            }
            Some(Err(Unreachable(why))) => Error::BrokerUnreachable(why),
            // What these hold can be a token.
            _ => Error::BrokerUnreachable(format!("{endpoint}: not an OAuth answer")),
        }
    }

    /// Revokes a refresh token of this issuer's (RFC 7009), and says whether it did: an
    /// issuer whose metadata lists no revocation endpoint is taken as it is.
    pub(super) async fn revoke(&self, http: &Http, token: &str) -> Result<bool, Error> {
        let Some(endpoint) = &self.revocation_endpoint else {
            return Ok(false);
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
            return Ok(true);
        }
        let refusal: OAuthRefusal = serde_json::from_slice(answer.body()).unwrap_or_default();
        let status = answer.status().as_u16();
        Err(wrong(format!(
            "answered {status} {}",
            words(&refusal.error, None)
        )))
    }

    pub(super) fn issuer(&self) -> &str {
        &self.issuer
    }

    /// Where the browser may come back to from the issuer's sign-out page.
    pub(super) fn signed_out(&self) -> &[Url] {
        &self.signed_out
    }

    /// The address that ends the issuer's sign-in in the browser, and sends it back to
    /// `back`: one request to its `end_session_endpoint` with `client_id`, `state`, and
    /// `back` as both `post_logout_redirect_uri`, OpenID's name, and `logout_uri`,
    /// Cognito's (spec #360, decision 10;
    /// `docs/research/2026-12-05-ending-a-cognito-browser-session.md`).
    pub(super) fn logout(&self, back: &Url) -> Result<Url, Error> {
        let Some(endpoint) = &self.end_session_endpoint else {
            return Err(Error::BrokerUnreachable(format!(
                "{} names no end_session_endpoint",
                self.issuer
            )));
        };
        let mut address = endpoint.clone();
        address
            .query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("state", CsrfToken::new_random().secret())
            .append_pair("post_logout_redirect_uri", back.as_str())
            .append_pair("logout_uri", back.as_str());
        Ok(address)
    }

    /// A refresh token of this issuer's as a new sign-in keeps it, with the broker's
    /// addresses as the broker's document says them, and the token endpoint for a reader of
    /// release 0.1.x, which no client of this release reads (spec #360, decision 51).
    pub(super) fn kept(&self, refresh_token: String) -> Kept {
        self.renewed(Map::new(), refresh_token)
    }

    /// The same, as a renewal keeps it in place of a sign-in, with what that one holds
    /// that this client does not read.
    pub(super) fn renewed(&self, mut unread: Map<String, Value>, refresh_token: String) -> Kept {
        let endpoint = self.token_endpoint.to_string();
        unread.insert(TOKEN_ENDPOINT.to_owned(), Value::String(endpoint));
        Kept {
            issuer: self.issuer.clone(),
            client_id: self.client_id.clone(),
            refresh_token,
            addresses: self.addresses.clone(),
            unread,
        }
    }

    /// Whether what is kept came from this issuer, as this client: its client id worked
    /// out again (spec #360, decision 51).
    pub(super) fn gave(&self, kept: &Kept) -> bool {
        kept.issuer == self.issuer && kept.client_id == self.client_id
    }

    fn tokens(&self, answer: &OAuthTokenResponse, sent: Option<&str>) -> Tokens {
        let asked = SystemTime::now();
        let wrong = (!matches!(answer.token_type(), BasicTokenType::Bearer))
            .then(|| "is not of the type Bearer".to_owned());
        // The SDK puts back the refresh token it sent where the answer has none.
        let refresh = answer.refresh_token().map(|token| token.secret().clone());
        let access = AccessToken::new(answer.access_token().secret());
        // The answer's `expires_in`, or else the token's own `exp` (spec #360, decision 51).
        // Neither there, or absurd, the token is renewed at each call.
        let expires = match answer.expires_in() {
            Some(life) => asked.checked_add(life),
            None => token::expires(&access),
        };
        Tokens {
            wrong,
            access,
            refresh: refresh.filter(|token| Some(token.as_str()) != sent),
            expires: expires.unwrap_or(asked),
        }
    }

    /// Checks that the access token is for this broker alone and of the issuer the broker
    /// names (`token.rs`). Nothing else of it is checked: the broker's side does.
    pub(super) fn check(&self, tokens: &Tokens) -> Result<(), Error> {
        let why = (tokens.wrong.clone())
            .or_else(|| token::wrong(&tokens.access, &self.broker, &self.issuer));
        match why {
            Some(why) => Err(Error::SignInNeeded(format!("the access token {why}"))),
            None => Ok(()),
        }
    }
}

/// The words of a failed request that came from our own HTTP, where the SDK's error
/// holds them.
fn unreachable(error: &AuthError) -> Option<String> {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(error);
    while let Some(deeper) = cause {
        if let Some(Unreachable(why)) = deeper.downcast_ref::<Unreachable>() {
            return Some(why.clone());
        }
        cause = deeper.source();
    }
    None
}

/// What the token and revocation endpoints answer a request they refuse.
#[derive(Default, Deserialize)]
struct OAuthRefusal {
    #[serde(default)]
    error: String,
    error_description: Option<String>,
}
