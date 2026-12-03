//! The broker: what its Lambda answers (ADR 0002).
//!
//! API Gateway checks the caller's token before the Lambda runs, on every path
//! but the metadata document's.
//!
//! # The metadata document
//!
//! `GET /.well-known/zae-tunnel` needs no token. From it a client that knows
//! only the broker's URL reads how to sign in:
//!
//! ```json
//! {
//!   "client_id": "1example23456789",
//!   "scope": "zae-tunnel-test/broker",
//!   "authorization_server": {
//!     "issuer": "https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Example",
//!     "authorization_endpoint": "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com/oauth2/authorize",
//!     "token_endpoint": "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com/oauth2/token",
//!     "jwks_uri": "https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Example/.well-known/jwks.json",
//!     "scopes_supported": ["zae-tunnel-test/broker"],
//!     "response_types_supported": ["code"],
//!     "grant_types_supported": ["authorization_code", "refresh_token"],
//!     "token_endpoint_auth_methods_supported": ["none"],
//!     "code_challenge_methods_supported": ["S256"]
//!   }
//! }
//! ```
//!
//! - `client_id` is the public app client, for the authorization code grant with
//!   PKCE. A command line's redirect is `http://127.0.0.1:<any port>/callback`.
//! - `scope` is the scope to ask for. The broker takes only an access token that
//!   carries it.
//! - `authorization_server` is RFC 8414 metadata for the user pool.
//!
//! The path is ours, as RFC 8414 section 3 allows an application, and not
//! `/.well-known/oauth-authorization-server`: at that path section 3.3 wants
//! `issuer` to be the broker's own URL, and the issuer of every token is the
//! user pool.
//!
//! A client ignores a member it does not know, so the document can grow.

mod answer;
mod caller;
mod tunnels;

pub use tunnels::{Settings, Tunnels};

use answer::{Refusal, json};
use caller::Caller;
use lambda_http::{
    Body, Request, Response,
    http::{Method, StatusCode},
};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;
use tokio::time::timeout;

/// Where and how a person signs in to this deployment.
#[derive(Debug)]
pub struct SignIn {
    /// The user pool's issuer, as its tokens name it.
    pub issuer: String,
    /// The user pool's sign-in address, with no path.
    pub address: String,
    /// The public app client.
    pub client_id: String,
    /// The scope an access token needs to call the broker.
    pub scope: String,
}

/// The broker's handler.
#[derive(Debug)]
pub struct Broker {
    sign_in: SignIn,
    tunnels: Tunnels,
}

impl Broker {
    pub fn new(sign_in: SignIn, tunnels: Tunnels) -> Broker {
        Broker { sign_in, tunnels }
    }

    /// Answers one call. It never fails: what it cannot answer is a status.
    pub async fn handle(&self, request: Request) -> Response<Body> {
        let answer = timeout(LONGEST, self.answer(&request)).await;
        let answer = answer.unwrap_or_else(|_| {
            tracing::error!("stopped after {LONGEST:?}");
            Err(Refusal::Unavailable)
        });
        answer.unwrap_or_else(|refusal| refusal.answer())
    }

    async fn answer(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        match (request.method(), request.uri().path()) {
            (&Method::GET, "/.well-known/zae-tunnel") => Ok(self.metadata()),
            (&Method::GET, "/tunnels") => self.list(request).await,
            (&Method::POST, "/tunnels") => self.register(request).await,
            _ => Err(Refusal::NotFound),
        }
    }

    async fn list(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        let caller = Caller::of(request)?;
        let tunnels = self.tunnels.list(&caller.owner).await?;
        Ok(json(StatusCode::OK, &json!({"tunnels": tunnels})))
    }

    async fn register(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        let caller = Caller::of(request)?;
        let body = Some(request.body()).filter(|body| body.len() <= LARGEST_BODY);
        let body = body.and_then(|body| serde_json::from_slice(body).ok());
        let Registration { name } = body.ok_or(Refusal::InvalidRequest)?;
        let name = name.parse().map_err(Refusal::InvalidName)?;
        let issued = self
            .tunnels
            .register(&caller.owner, name, caller.broker)
            .await?;
        Ok(json(StatusCode::CREATED, &issued))
    }

    fn metadata(&self) -> Response<Body> {
        let SignIn {
            issuer,
            address,
            client_id,
            scope,
        } = &self.sign_in;
        let document = json!({
            "client_id": client_id,
            "scope": scope,
            "authorization_server": {
                "issuer": issuer,
                "authorization_endpoint": format!("{address}/oauth2/authorize"),
                "token_endpoint": format!("{address}/oauth2/token"),
                "jwks_uri": format!("{issuer}/.well-known/jwks.json"),
                "scopes_supported": [scope],
                "response_types_supported": ["code"],
                "grant_types_supported": ["authorization_code", "refresh_token"],
                "token_endpoint_auth_methods_supported": ["none"],
                "code_challenge_methods_supported": ["S256"],
            },
        });
        json(StatusCode::OK, &document)
    }
}

/// How long a call may take. The Lambda has longer, so that the caller is told.
const LONGEST: Duration = Duration::from_secs(14);

/// More than any call needs.
const LARGEST_BODY: usize = 4096;

/// What a person sends for a registration code.
#[derive(Deserialize)]
struct Registration {
    name: String,
}
