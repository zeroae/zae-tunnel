//! What a client reads of an access token: that it is for this broker alone, and from
//! the issuer the broker names (spec #360, decisions 4, 5 and 49, point 7), and when it
//! expires where the token endpoint's answer does not say (decision 51).
//!
//! No signature, client id, `token_use` or scope is checked here, and the expiry is no
//! check: the broker's side checks every call. This check makes a deployment that does not
//! fit together fail at the sign-in and at each renewal, and say why, and it keeps a token
//! another broker's sign-in gave from being taken for this one.

use std::time::{Duration, SystemTime};

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use serde_json::{Value, json};

use crate::AccessToken;

/// The claims of a JWT, where it is one whose claims can be read.
fn claims(token: &AccessToken) -> Option<Value> {
    let mut parts = token.secret().split('.');
    let claims = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(_), Some(claims), Some(_), None) => BASE64_URL_SAFE_NO_PAD.decode(claims).ok(),
        _ => None,
    };
    let claims = claims.and_then(|claims| serde_json::from_slice::<Value>(&claims).ok());
    claims.filter(Value::is_object)
}

/// When the access token expires, as its own `exp` says, where it says.
pub(super) fn expires(token: &AccessToken) -> Option<SystemTime> {
    let exp = claims(token)?["exp"].as_u64()?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(exp))
}

/// Why the access token is not one this broker takes, or none where it is: its `aud` is
/// the broker's address and nothing else, a string or a list of that one string, and
/// its `iss` is the issuer.
pub(super) fn wrong(token: &AccessToken, broker: &str, issuer: &str) -> Option<String> {
    // What the parser says of it can quote the token.
    let Some(claims) = claims(token) else {
        return Some("cannot be read".to_owned());
    };
    let (audience, from) = (&claims["aud"], &claims["iss"]);
    if audience.is_null() {
        Some("names no audience".to_owned())
    } else if *audience != json!(broker) && *audience != json!([broker]) {
        Some(format!("names another audience than {broker}"))
    } else if from.is_null() {
        Some("has no issuer".to_owned())
    } else if *from != json!(issuer) {
        Some("is another issuer's".to_owned())
    } else {
        None
    }
}
