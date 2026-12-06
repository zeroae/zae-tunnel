//! A stranger: a session that somebody started with the account's own credentials, as
//! AWS's command line does, and not through the broker. The stranger knows the tunnel and
//! its key, and speaks the tunnel layer, with a grant that the broker did not sign. The
//! device is to close the session without a word.

use std::{
    fmt,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::Value;
use tokio::time::timeout;
use zae_tunnel_client::Error;
use zae_tunnel_core::{
    grant::{self, Grant, Protocol, PublicKey},
    tunnel::{Event, Input, Role, Settings},
};
use zae_tunnel_native::{
    Http, ask_for_websocket,
    driver::{self, Happened},
};

/// How long the device has to close the session.
const WAITING: Duration = Duration::from_secs(60);

/// What the stream of a session that AWS started is, as its answer to `StartSession`
/// has it, with the names it gives them.
#[derive(Clone, Debug)]
pub struct Started {
    pub stream_url: String,
    pub token: String,
}

impl Started {
    /// From AWS's answer, as JSON.
    pub fn parse(answer: &str) -> Option<Started> {
        let answer: Value = serde_json::from_str(answer).ok()?;
        Some(Started {
            stream_url: answer["StreamUrl"].as_str()?.to_owned(),
            token: answer["TokenValue"].as_str()?.to_owned(),
        })
    }
}

/// What the device did with the stranger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Met {
    /// It closed the session, and said nothing: the connection closed, or the session
    /// ended, with no refusal.
    ClosedSilently(String),
    /// It let the stranger in.
    LetIn,
    /// It told the stranger why not.
    Told(String),
    /// It did neither in time.
    Nothing,
}

impl Met {
    pub fn passed(&self) -> bool {
        matches!(self, Met::ClosedSilently(_))
    }
}

/// Opens the session's stream, and speaks the tunnel layer in the client's role, for the
/// tunnel of this id and key, with a grant whose signature is not the broker's.
pub async fn stranger(started: &Started, tunnel: &str, tunnel_key: &str) -> Result<Met, Error> {
    let unreachable = |why: String| Error::BrokerUnreachable(why);
    let jwk = serde_json::json!({"kty": "OKP", "crv": "X25519", "x": tunnel_key});
    let tunnel_key: PublicKey = serde_json::from_value(jwk)
        .map_err(|error| unreachable(format!("not a tunnel's key: {error}")))?;
    let (link, mut driver) = driver::session(
        Role::Client {
            version: VERSION.into(),
        },
        Settings::default(),
    );
    let client_key = link.client_key().expect("a client's core has a key");
    let expires = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        + Duration::from_secs(3600);
    let claims = Grant {
        tunnel: tunnel.to_owned(),
        service: "echo".into(),
        owner: "a stranger".into(),
        client_key,
        protocol: Protocol::NoiseIk,
        expires: expires.as_secs(),
    };
    let unsigned = grant::signed(&claims.signing_input("a key of nobody's"), &[0; 64]);
    driver.handle(Input::Grant {
        grant: &unsigned,
        tunnel_key,
    });

    let http = Http::new("zae-tunnel-rust-example").map_err(|error| unreachable(error.0))?;
    let url = started.stream_url.replacen("wss://", "https://", 1);
    let mut request = http::Request::get(url)
        .body(Vec::new())
        .map_err(|error| unreachable(error.to_string()))?;
    ask_for_websocket(&mut request);
    let (answer, socket) = http
        .websocket(request)
        .await
        .map_err(|error| unreachable(error.0))?;
    let mut socket =
        socket.ok_or_else(|| unreachable(format!("the stream answered {}", answer.status())))?;
    driver.handle(Input::Connected {
        token: &started.token,
    });

    let met = async {
        loop {
            match driver.next(Some(&mut socket)).await {
                Happened::Event(Event::Open { .. }) | Happened::Opened { .. } => return Met::LetIn,
                Happened::Event(
                    Event::Refused { reason, .. } | Event::GrantRefused { reason, .. },
                ) => {
                    return Met::Told(reason.to_string());
                }
                Happened::Reconnect => return Met::ClosedSilently("the connection closed".into()),
                Happened::Ended(error) => {
                    return Met::ClosedSilently(format!("the session ended: {error}"));
                }
                Happened::Event(_) | Happened::Unused => {}
            }
        }
    };
    let met = timeout(WAITING, met).await.unwrap_or(Met::Nothing);
    drop(link);
    Ok(met)
}

/// The version the stranger reports, as our client does: that of AWS's client.
const VERSION: &str = include_str!("../../../upstream/aws-client/version.txt").trim_ascii();

impl fmt::Display for Met {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Met::ClosedSilently(how) => {
                write!(f, "the device closed the session without a word: {how}")
            }
            Met::LetIn => write!(f, "the device let the stranger in"),
            Met::Told(reason) => write!(f, "the device told the stranger why not: {reason}"),
            Met::Nothing => write!(f, "the device did nothing in {} s", WAITING.as_secs()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aws_answer_to_start_session_names_the_stream_and_its_token() {
        let answer = r#"{"SessionId": "s-1", "TokenValue": "t", "StreamUrl": "wss://x/y"}"#;

        let started = Started::parse(answer).unwrap();

        assert_eq!(
            (started.stream_url.as_str(), started.token.as_str()),
            ("wss://x/y", "t")
        );
        assert!(Started::parse(r#"{"SessionId": "s-1"}"#).is_none());
    }

    #[test]
    fn only_a_silent_close_passes() {
        assert!(Met::ClosedSilently("the connection closed".into()).passed());
        for met in [Met::LetIn, Met::Told("grant expired".into()), Met::Nothing] {
            assert!(!met.passed(), "{met}");
        }
    }
}
