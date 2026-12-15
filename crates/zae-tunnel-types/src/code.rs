use std::{fmt, str::FromStr};

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};

use crate::{TunnelId, TunnelName};

/// Says what the text is, and in which format.
const PREFIX: &str = "zt1_";

/// A registration code: what a person pastes on a device to register one tunnel, and
/// all that the device needs to do it. Its text is `zt1_` and then a JSON object in
/// base64url, with no padding:
///
/// ```json
/// {
///   "broker": "https://broker.example",
///   "region": "us-east-1",
///   "tunnel": "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11",
///   "name": "home",
///   "activation_id": "9bb6b5c9-afcd-4bad-8683-51f7e536cc72",
///   "activation_code": "AAAAAAAAAAAAAAAAAAAA",
///   "addresses": ["https://broker.example", "https://abcde12345.execute-api.us-east-1.amazonaws.com"]
/// }
/// ```
///
/// The device registers with the activation, in its region. It then reports to the
/// broker which tunnel it is, and calls it by its name to the person at the device. A
/// reader ignores a member it does not know.
///
/// `addresses` are all of the broker's own URLs, so that the device knows the tunnel
/// under any of them (ADR-0001-006, decision 2). A broker's first releases named none.
///
/// It is a secret while it holds: whoever has it can register the tunnel. So it is
/// in neither `Display` nor what `Debug` prints.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrationCode {
    /// The broker's URL.
    pub broker: String,
    /// The AWS region of the activation.
    pub region: String,
    pub tunnel: TunnelId,
    pub name: TunnelName,
    pub activation_id: String,
    pub activation_code: String,
    /// Every URL of the broker, `broker` among them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addresses: Vec<String>,
}

/// Why a text is not a registration code. It holds nothing of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotACode;

impl RegistrationCode {
    /// The text to paste.
    pub fn secret(&self) -> String {
        let json = serde_json::to_vec(self).expect("strings are JSON");
        format!("{PREFIX}{}", BASE64_URL_SAFE_NO_PAD.encode(json))
    }
}

impl FromStr for RegistrationCode {
    type Err = NotACode;

    fn from_str(text: &str) -> Result<RegistrationCode, NotACode> {
        let encoded = text.trim().strip_prefix(PREFIX).ok_or(NotACode)?;
        let json = BASE64_URL_SAFE_NO_PAD.decode(encoded);
        serde_json::from_slice(&json.map_err(|_| NotACode)?).map_err(|_| NotACode)
    }
}

impl fmt::Debug for RegistrationCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegistrationCode")
            .field("broker", &self.broker)
            .field("tunnel", &self.tunnel)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl fmt::Display for NotACode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("this is not a registration code of this release of zae-tunnel")
    }
}

impl std::error::Error for NotACode {}
