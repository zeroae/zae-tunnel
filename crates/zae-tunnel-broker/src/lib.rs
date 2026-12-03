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
//!   "build": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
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
//! - `build` says which build of the broker answers: the SHA-256 of the Lambda's
//!   zip, in hexadecimal, as the construct deployed it.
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

use lambda_http::{
    Body, Request, Response,
    http::{HeaderValue, Method, StatusCode, header},
};
use serde_json::json;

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
    build: String,
}

impl Broker {
    /// `build` is what the metadata document says of the program itself.
    pub fn new(sign_in: SignIn, build: String) -> Broker {
        Broker { sign_in, build }
    }

    /// Answers one call. It never fails: what it cannot answer is a status.
    pub async fn handle(&self, request: Request) -> Response<Body> {
        match (request.method(), request.uri().path()) {
            (&Method::GET, "/.well-known/zae-tunnel") => self.metadata(),
            _ => status(StatusCode::NOT_FOUND),
        }
    }

    fn metadata(&self) -> Response<Body> {
        let SignIn {
            issuer,
            address,
            client_id,
            scope,
        } = &self.sign_in;
        let document = json!({
            "build": self.build,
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
        let mut response = Response::new(document.to_string().into());
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        response
    }
}

fn status(status: StatusCode) -> Response<Body> {
    let mut response = Response::new(Body::Empty);
    *response.status_mut() = status;
    response
}
