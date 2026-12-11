//! The authorization server, as the broker's metadata document describes it.

use std::{net::Ipv4Addr, time::SystemTime};

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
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

/// What the metadata document says of signing in. A member not named here is
/// ignored.
#[derive(Deserialize)]
struct Document {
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

/// RFC 9728's document, as a broker serves it at [`RESOURCE`]. A member not named here
/// is ignored.
#[derive(Deserialize)]
struct Resource {
    resource: String,
    #[serde(default)]
    authorization_servers: Vec<String>,
    #[serde(default)]
    scopes_supported: Vec<String>,
    /// The one member that is ours, and each member of it is optional.
    #[serde(default)]
    zae_tunnel: Ours,
}

#[derive(Default, Deserialize)]
struct Ours {
    /// Only where the operator made a registration for our clients.
    client_id: Option<String>,
}

/// What a client of RFC 9728's document reads of the issuer's own metadata.
#[derive(Deserialize)]
struct IssuerMetadata {
    authorization_endpoint: String,
    token_endpoint: String,
    revocation_endpoint: Option<String>,
    /// Left out, the issuer is taken to have S256.
    code_challenge_methods_supported: Option<Vec<String>>,
    #[serde(default)]
    client_id_metadata_document_supported: bool,
}

/// Where a broker serves RFC 9728's document.
const RESOURCE: &str = "/.well-known/oauth-protected-resource";

/// Which document told of the server, and what goes with it.
enum Told {
    /// `/.well-known/zae-tunnel`, of a 0.1.x broker: the user pool's keys verify the
    /// access token, which carries the one scope.
    Broker { jwks_uri: Url, scope: String },
    /// RFC 9728's, whose client checks no signature, client id, `token_use` or scope.
    Resource,
}

type Client = BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>;

/// An authorization server that can be used safely.
pub(super) struct Server {
    /// The broker's URL, which a token for it names as its audience.
    broker: String,
    client_id: String,
    /// Every scope a sign-in asks for.
    scopes: Vec<String>,
    told: Told,
    issuer: String,
    authorization_endpoint: Url,
    token_endpoint: Url,
    /// Where a refresh token is revoked. A broker's first releases named none.
    revocation_endpoint: Option<Url>,
    /// Where the browser ends the user pool's session in it.
    logout_endpoint: Option<Url>,
    /// Where the browser may come back to from there, each on `127.0.0.1`.
    signed_out: Vec<Url>,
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
    /// Reads how to sign in to the broker: from RFC 9728's document where the broker
    /// serves one, and else from `/.well-known/zae-tunnel` as release 0.1.x does.
    /// `client_document` is the URL of this client's own client ID metadata document,
    /// where it has one.
    pub(super) async fn read(
        http: &Http,
        broker: &Broker,
        client_document: Option<&str>,
    ) -> Result<Server, Error> {
        let url = broker.join(RESOURCE);
        // Only a broker that gives no answer is unreachable. One that answers anything
        // but the document is a 0.1.x broker.
        let answer = http.ask(&url).await?;
        let document = (answer.status() == StatusCode::OK)
            .then(|| serde_json::from_slice::<Value>(answer.body()).ok())
            .flatten()
            .filter(|document| document.is_object() && document.get("resource").is_some());
        match document {
            Some(document) => Server::of_resource(http, broker, document, client_document).await,
            None => Server::of_broker(http, broker).await,
        }
    }

    /// Checks RFC 9728's document, reads the metadata of the one issuer it names and
    /// works out this client's client id (`crates/zae-tunnel-issuer/PROTOTYPE.md`, "What
    /// a client of ours does", steps 2 to 5).
    async fn of_resource(
        http: &Http,
        broker: &Broker,
        document: Value,
        client_document: Option<&str>,
    ) -> Result<Server, Error> {
        let url = broker.join(RESOURCE);
        let wrong = |why: String| Error::BrokerUnreachable(format!("{url}: {why}"));
        let Resource {
            resource,
            authorization_servers,
            scopes_supported: scopes,
            zae_tunnel: Ours { client_id },
        } = serde_json::from_value(document)
            .map_err(|error| wrong(words(&error.to_string(), None)))?;
        if resource != broker.as_str() {
            return Err(wrong(format!(
                "resource is not {}, the address it was asked at",
                broker.as_str()
            )));
        }
        let [issuer] = &authorization_servers[..] else {
            return Err(wrong(format!(
                "authorization_servers holds {} issuers, and not one",
                authorization_servers.len()
            )));
        };
        let one_word = |text: &str| !text.is_empty() && !text.contains(char::is_whitespace);
        if !scopes.iter().all(|scope| one_word(scope)) {
            return Err(wrong(
                "scopes_supported has one that is not one word".into(),
            ));
        }
        if client_id.as_ref().is_some_and(|id| !one_word(id)) {
            return Err(wrong("zae_tunnel.client_id is not one word".into()));
        }
        let https = |url: &Url| {
            url.scheme() == "https" || (broker.is_this_machine() && is_this_machine(url))
        };
        let at = match Url::parse(issuer) {
            Ok(at) if https(&at) && at.query().is_none() && at.fragment().is_none() => at,
            _ => {
                return Err(wrong(
                    "authorization_servers has one that is not an https URL".into(),
                ));
            }
        };

        // In MCP's order, the first that answers and names the issuer as its own.
        let origin = at.origin().ascii_serialization();
        let path = at.path().trim_end_matches('/');
        let mut places = vec![format!(
            "{origin}/.well-known/oauth-authorization-server{path}"
        )];
        if !path.is_empty() {
            places.push(format!("{origin}/.well-known/openid-configuration{path}"));
        }
        places.push(format!("{origin}{path}/.well-known/openid-configuration"));
        let mut found = None;
        let mut passed_over = Vec::new();
        for place in places {
            let metadata = match http.get(&place).await {
                Ok(metadata) => serde_json::from_slice::<Value>(&metadata).ok(),
                Err(Unreachable(why)) => {
                    passed_over.push(why);
                    continue;
                }
            };
            match metadata {
                Some(metadata) if metadata["issuer"] == json!(issuer) => {
                    found = Some((place, metadata));
                    break;
                }
                _ => passed_over.push(format!("{place} names another issuer, or none")),
            }
        }
        let Some((place, metadata)) = found else {
            return Err(Error::BrokerUnreachable(format!(
                "{issuer}, the issuer that {url} names, has no metadata of its own: {}",
                passed_over.join("; ")
            )));
        };
        let wrong = |why: String| Error::BrokerUnreachable(format!("{place}: {why}"));
        let metadata: IssuerMetadata = serde_json::from_value(metadata)
            .map_err(|error| wrong(words(&error.to_string(), None)))?;
        let address = |name: &str, text: &str| match Url::parse(text) {
            Ok(url) if https(&url) => Ok(url),
            _ => Err(wrong(format!("{name} is not an https URL"))),
        };
        let authorization_endpoint =
            address("authorization_endpoint", &metadata.authorization_endpoint)?;
        let token_endpoint = address("token_endpoint", &metadata.token_endpoint)?;
        let revocation_endpoint = metadata.revocation_endpoint;
        let revocation_endpoint = revocation_endpoint
            .map(|endpoint| address("revocation_endpoint", &endpoint))
            .transpose()?;
        let methods = metadata.code_challenge_methods_supported;
        if methods.is_some_and(|methods| !methods.iter().any(|method| method == "S256")) {
            return Err(wrong("code_challenge_methods_supported has no S256".into()));
        }

        // The operator's registration, or else this client's own document where the
        // issuer takes one. A client never registers itself.
        let documents = metadata.client_id_metadata_document_supported;
        let own = client_document.filter(|_| documents);
        let Some(client_id) = client_id.or(own.map(str::to_owned)) else {
            let lacks = match documents {
                true => "this client has no client ID metadata document to name itself with",
                false => "the issuer takes no client ID metadata document",
            };
            return Err(Error::BrokerUnreachable(format!(
                "{} names no client id to sign in with, and {lacks}. Either the broker's \
                 operator registers a client id at {issuer} and publishes it as \
                 zae_tunnel.client_id in {url}, or {issuer} takes client ID metadata documents \
                 (client_id_metadata_document_supported) and this client names its own in {}",
                broker.as_str(),
                super::CLIENT_DOCUMENT,
            )));
        };
        Ok(Server {
            broker: broker.as_str().to_owned(),
            client_id,
            scopes,
            told: Told::Resource,
            issuer: issuer.clone(),
            authorization_endpoint,
            token_endpoint,
            revocation_endpoint,
            // RFC 9728's document has no place for where a browser comes back to from a
            // sign-out, so a sign-out opens none.
            logout_endpoint: None,
            signed_out: Vec::new(),
            // The one that was asked. No other is read from this document.
            addresses: vec![broker.as_str().to_owned()],
        })
    }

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
    async fn of_broker(http: &Http, broker: &Broker) -> Result<Server, Error> {
        let url = broker.join("/.well-known/zae-tunnel");
        let wrong = |why: String| Error::BrokerUnreachable(format!("{url}: {why}"));
        let document = http.get(&url).await?;
        let Document {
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
        if jwks_uri.origin() != issuer.origin() || !jwks_uri.path().starts_with(&pool) {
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
            broker: broker.as_str().to_owned(),
            client_id,
            scopes: vec![scope.clone()],
            told: Told::Broker { jwks_uri, scope },
            authorization_endpoint,
            token_endpoint,
            revocation_endpoint,
            logout_endpoint,
            signed_out,
            addresses,
            issuer: metadata.issuer,
        })
    }

    /// Keeps, of the broker's addresses, the one it was read at and those whose own
    /// metadata document lists that one among its addresses. Any broker can say that any
    /// address is its own, so an address is the broker's only where the address says so
    /// too (spec #151, decision 11, as #160 narrows it). One whose document cannot be
    /// read, or does not list it, is not kept, and nothing fails.
    ///
    /// Under RFC 9728's document the broker's addresses are the one that was asked, and
    /// nothing is read.
    pub(super) async fn confirm(&mut self, http: &Http) {
        if matches!(self.told, Told::Resource) {
            return;
        }
        // A redirect is not followed, so the document is the address's own.
        let read = |at: Broker| async move { http.get(&at.join(DOCUMENT)).await.ok() };
        self.addresses = confirmed(&self.broker, &self.addresses, read).await;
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
        let scopes = self.scopes.iter().cloned().map(Scope::new);
        let (address, state) = self
            .client()
            .set_redirect_uri(RedirectUrl::from_url(redirect.clone()))
            .authorize_url(CsrfToken::new_random)
            .add_scopes(scopes)
            // RFC 8707: what the token is for.
            .add_extra_param("resource", &self.broker)
            .set_pkce_challenge(challenge)
            .url();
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
            .set_pkce_verifier(verifier)
            .request_async(http);
        self.tokens(request).await
    }

    /// Gets a new access token, and it may be a new refresh token.
    pub(super) async fn refresh(&self, http: &Http, token: String) -> Result<Tokens, Error> {
        let client = self.client();
        let token = RefreshToken::new(token);
        let request = client.exchange_refresh_token(&token).request_async(http);
        self.tokens(request).await
    }

    /// Revokes a refresh token of this server's (RFC 7009). An issuer that RFC 9728's
    /// document names revokes only where its metadata has an endpoint for it, and one
    /// without is no failure.
    pub(super) async fn revoke(&self, http: &Http, token: &str) -> Result<(), Error> {
        let Some(endpoint) = &self.revocation_endpoint else {
            if matches!(self.told, Told::Resource) {
                return Ok(());
            }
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

    /// Whether a sign-out ends at this machine and opens no browser: under RFC 9728's
    /// document, which lists nowhere for one to come back to.
    pub(super) fn opens_no_browser(&self) -> bool {
        matches!(self.told, Told::Resource)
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
            token_endpoint: self.token_endpoint.to_string(),
            client_id: self.client_id.clone(),
            refresh_token,
            addresses: self.addresses.clone(),
        }
    }

    /// Whether what is kept came from this server, whatever the broker's addresses were
    /// then. Under RFC 9728's document that is the issuer and the client id as it is
    /// worked out now: the token endpoint is the issuer's own to say each time.
    pub(super) fn gave(&self, kept: &Kept) -> bool {
        let same = kept.issuer == self.issuer && kept.client_id == self.client_id;
        match self.told {
            Told::Broker { .. } => same && kept.token_endpoint == self.token_endpoint.as_str(),
            Told::Resource => same,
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
        // Under RFC 9728's document a client checks no scope.
        let lacks = match &self.told {
            Told::Broker { scope, .. } => Some(scope).filter(|scope| {
                scopes.is_some_and(|scopes| !scopes.iter().any(|given| ***given == ***scope))
            }),
            Told::Resource => None,
        };
        let wrong = if !matches!(answer.token_type(), BasicTokenType::Bearer) {
            Some("is not of the type Bearer".to_owned())
        } else {
            lacks.map(|scope| format!("lacks the scope {scope}"))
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

    /// Checks that the broker takes the access token: the user pool signed it, as an
    /// access token for our client and for this broker alone, that carries our scope.
    ///
    /// Under RFC 9728's document the check reads the token and verifies nothing: it is
    /// for this broker alone, and the issuer is the one the broker names. The broker's
    /// side checks the signature and the scope.
    pub(super) async fn check(&self, http: &Http, tokens: &Tokens) -> Result<(), Error> {
        let refused = |why| Error::SignInNeeded(format!("the access token {why}"));
        if let Some(why) = &tokens.wrong {
            return Err(refused(why.clone()));
        }
        let (jwks_uri, scope) = match &self.told {
            Told::Broker { jwks_uri, scope } => (jwks_uri, scope),
            Told::Resource => return self.read_unverified(&tokens.access).map_err(refused),
        };
        let keys = http.get(jwks_uri.as_str()).await?;
        let keys: JwkSet = serde_json::from_slice(&keys)
            .map_err(|_| Error::BrokerUnreachable(format!("{jwks_uri}: not a set of keys")))?;
        self.claims(&keys, &tokens.access)
            .and_then(|claims| {
                if claims.token_use != "access" {
                    Err("is not an access token".to_owned())
                } else if claims.client_id != self.client_id {
                    Err("is another client's".to_owned())
                } else if !claims.scope.split(' ').any(|held| held == scope) {
                    Err(format!("lacks the scope {scope}"))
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

    /// What a client reads of an access token whose signature it does not check: that it
    /// is for this broker and nothing else, and from the issuer the broker names.
    fn read_unverified(&self, token: &AccessToken) -> Result<(), String> {
        let mut parts = token.secret().split('.');
        let claims = match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some(_), Some(claims), Some(_), None) => BASE64_URL_SAFE_NO_PAD.decode(claims).ok(),
            _ => None,
        };
        let claims = claims.and_then(|claims| serde_json::from_slice::<Value>(&claims).ok());
        // What the parser says of it can quote the token.
        let claims = claims.ok_or("cannot be read")?;
        let (audience, issuer) = (&claims["aud"], &claims["iss"]);
        if audience.is_null() {
            Err("names no audience".to_owned())
        } else if *audience != json!(self.broker) && *audience != json!([self.broker]) {
            Err(format!("names another audience than {}", self.broker))
        } else if issuer.is_null() {
            Err("has no issuer".to_owned())
        } else if *issuer != json!(self.issuer) {
            Err("is another issuer's".to_owned())
        } else {
            Ok(())
        }
    }

    /// The claims of a token that one of the keys signed.
    fn claims(&self, keys: &JwkSet, token: &AccessToken) -> Result<Claims, String> {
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
        let token = decode::<Claims>(token.secret(), &key, &validation).map_err(why)?;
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
