//! What the broker answers a caller.

use std::{fmt, time::Duration};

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
    /// Whoever signed the call is no managed node of this deployment.
    NotANode,
    /// The node is of no such tunnel, whoever's it is.
    NotYourTunnel,
    /// The tunnel has reported since the report was sent.
    ReportOutdated,
    /// AWS does not list the node, which it does once the node has sent a heartbeat.
    NodeUnknown,
    NotFound,
    /// Whatever it is that the caller does not have, and whoever does.
    NoSuchMapping,
    /// The caller has no such session.
    NoSuchSession,
    /// The caller has no tunnel of this name, whoever does.
    NoSuchTunnel(TunnelName),
    /// The body is not what the call takes, for this reason.
    InvalidRequest(String),
    InvalidName(NotAName),
    NameTaken {
        name: TunnelName,
        /// The minutes left to a registration code that nobody has used.
        minutes: Option<u64>,
    },
    /// The caller was given as many registration codes as one code's life allows.
    CapReached {
        limit: u32,
        life: Duration,
        /// The seconds until another can be given.
        wait: u64,
    },
    TunnelOffline(TunnelName, Offline),
    /// The tunnel's agent and the client have none in common.
    ProtocolUnsupported(TunnelName),
    Unavailable,
}

/// Why a tunnel is offline.
#[derive(Debug)]
pub(crate) enum Offline {
    /// Its agent has not told the broker what a session needs.
    NeverReported,
    /// Its agent holds no channel to AWS.
    NotConnected,
}

impl Refusal {
    /// The status, and the name that a client acts on.
    fn code(&self) -> (StatusCode, &'static str) {
        match self {
            Refusal::SignInNeeded => (StatusCode::UNAUTHORIZED, "sign_in_needed"),
            Refusal::NotANode => (StatusCode::FORBIDDEN, "not_a_node"),
            Refusal::NotYourTunnel => (StatusCode::FORBIDDEN, "not_your_tunnel"),
            Refusal::ReportOutdated => (StatusCode::CONFLICT, "report_outdated"),
            Refusal::NodeUnknown => (StatusCode::SERVICE_UNAVAILABLE, "node_unknown"),
            Refusal::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            Refusal::NoSuchMapping => (StatusCode::NOT_FOUND, "no_such_mapping"),
            Refusal::NoSuchSession => (StatusCode::NOT_FOUND, "no_such_session"),
            Refusal::NoSuchTunnel(_) => (StatusCode::NOT_FOUND, "no_such_tunnel"),
            Refusal::InvalidRequest(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
            Refusal::InvalidName(_) => (StatusCode::BAD_REQUEST, "invalid_name"),
            Refusal::NameTaken { .. } => (StatusCode::CONFLICT, "name_taken"),
            Refusal::CapReached { .. } => (StatusCode::TOO_MANY_REQUESTS, "cap_reached"),
            Refusal::TunnelOffline(..) => (StatusCode::CONFLICT, "tunnel_offline"),
            Refusal::ProtocolUnsupported(_) => (StatusCode::CONFLICT, "protocol_unsupported"),
            Refusal::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
        }
    }

    pub(crate) fn answer(&self) -> Response<Body> {
        let (status, code) = self.code();
        let mut body = json!({"error": code, "message": self.to_string()});
        let Refusal::CapReached { wait, .. } = self else {
            return json(status, &body);
        };
        body["retry_after"] = (*wait).into();
        let mut response = json(status, &body);
        let wait = HeaderValue::from(*wait);
        response.headers_mut().insert(header::RETRY_AFTER, wait);
        response
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::SignInNeeded => f.write_str("the call carries no person's access token"),
            Refusal::NotANode => f.write_str(
                "the call is not signed by a managed node of this deployment: only the agent of \
                 a tunnel reports it",
            ),
            Refusal::NotYourTunnel => f.write_str(
                "the broker has no such tunnel that this node registered: register it again",
            ),
            Refusal::ReportOutdated => {
                f.write_str("the broker has a newer report of this tunnel, by the box's own clock")
            }
            Refusal::NodeUnknown => f.write_str("AWS does not list this node yet: try again"),
            Refusal::NotFound => f.write_str("the broker has no such call"),
            Refusal::NoSuchMapping => {
                f.write_str("you have no tunnel of this name with this mapping")
            }
            Refusal::NoSuchSession => f.write_str("you have no such session"),
            Refusal::NoSuchTunnel(name) => write!(f, "you have no tunnel named {name}"),
            Refusal::InvalidRequest(why) => {
                write!(f, "the call's body is not what it takes: {why}")
            }
            Refusal::InvalidName(why) => why.fmt(f),
            Refusal::NameTaken {
                name,
                minutes: None,
            } => write!(f, "you already have a tunnel named {name}"),
            Refusal::NameTaken {
                name,
                minutes: Some(minutes),
            } => {
                let minutes = count(*minutes, "more minute");
                write!(
                    f,
                    "a registration code for your tunnel {name} still holds, for {minutes}",
                )
            }
            Refusal::CapReached { limit, life, wait } => write!(
                f,
                "you can get {} within {}: ask again in {}",
                count((*limit).into(), "registration code"),
                count(life.as_secs().div_ceil(60), "minute"),
                count(wait.div_ceil(60), "minute"),
            ),
            Refusal::TunnelOffline(name, Offline::NotConnected) => {
                write!(f, "your tunnel {name} is offline: its agent is not running")
            }
            Refusal::TunnelOffline(name, Offline::NeverReported) => write!(
                f,
                "your tunnel {name} is offline: its agent has not reported its key yet",
            ),
            Refusal::ProtocolUnsupported(name) => write!(
                f,
                "the client and the agent of your tunnel {name} have no protocol in common: \
                 update the older one",
            ),
            Refusal::Unavailable => f.write_str("the broker cannot do it now: try again"),
        }
    }
}

/// So many of them, in words.
fn count(many: u64, what: &str) -> String {
    let s = if many == 1 { "" } else { "s" };
    format!("{many} {what}{s}")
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
