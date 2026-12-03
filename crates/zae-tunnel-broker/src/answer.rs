//! What the broker answers a caller.

use std::fmt;

use lambda_http::{
    Body, Response,
    http::{HeaderValue, StatusCode, header},
};
use serde::Serialize;
use serde_json::json;
use zae_tunnel_types::{NotAName, TunnelName};

/// Why a call is refused. Nothing of what AWS answered is in it.
#[derive(Debug)]
pub(crate) enum Refusal {
    SignInNeeded,
    NotFound,
    InvalidRequest,
    InvalidName(NotAName),
    NameTaken {
        name: TunnelName,
        /// The minutes left to a registration code that nobody has used.
        minutes: Option<u64>,
    },
    Unavailable,
}

impl Refusal {
    /// The status, and the name that a client acts on.
    fn code(&self) -> (StatusCode, &'static str) {
        match self {
            Refusal::SignInNeeded => (StatusCode::UNAUTHORIZED, "sign_in_needed"),
            Refusal::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            Refusal::InvalidRequest => (StatusCode::BAD_REQUEST, "invalid_request"),
            Refusal::InvalidName(_) => (StatusCode::BAD_REQUEST, "invalid_name"),
            Refusal::NameTaken { .. } => (StatusCode::CONFLICT, "name_taken"),
            Refusal::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
        }
    }

    pub(crate) fn answer(&self) -> Response<Body> {
        let (status, code) = self.code();
        json(status, &json!({"error": code, "message": self.to_string()}))
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::SignInNeeded => f.write_str("the call carries no person's access token"),
            Refusal::NotFound => f.write_str("the broker has no such call"),
            Refusal::InvalidRequest => f.write_str("the call's body is not what it takes"),
            Refusal::InvalidName(why) => why.fmt(f),
            Refusal::NameTaken {
                name,
                minutes: None,
            } => write!(f, "you already have a tunnel named \"{name}\""),
            Refusal::NameTaken {
                name,
                minutes: Some(minutes),
            } => {
                let s = if *minutes == 1 { "" } else { "s" };
                write!(
                    f,
                    "a registration code for your tunnel \"{name}\" still holds, for {minutes} \
                     more minute{s}",
                )
            }
            Refusal::Unavailable => f.write_str("the broker cannot do it now: try again"),
        }
    }
}

pub(crate) fn json(status: StatusCode, body: &impl Serialize) -> Response<Body> {
    let body = serde_json::to_string(body).expect("what the broker answers is JSON");
    let mut response = Response::new(body.into());
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
}
