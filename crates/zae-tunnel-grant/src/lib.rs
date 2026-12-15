//! A grant: the broker's signed permission for one client to reach one service of
//! a tunnel, within one session (ADR-0001-002).
//!
//! It is a JWT (RFC 7519) that the broker signs with ES256, the algorithm of its
//! key, and that the agent's core checks. What both of them name is defined here.

mod key;
mod keys;

use std::fmt;

use data_encoding::BASE64URL_NOPAD;
use serde::{Deserialize, Serialize};

pub use key::PublicKey;
pub use keys::{Fault, GrantKey, Keys};

/// What a grant says.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Grant {
    /// The tunnel it is for.
    #[serde(rename = "aud")]
    pub tunnel: String,
    /// The one service it is for.
    pub service: String,
    /// The owner of the tunnel.
    #[serde(rename = "sub")]
    pub owner: String,
    /// The key the client made for the session.
    #[serde(rename = "cnf", with = "key::confirmation")]
    pub client_key: PublicKey,
    /// What encrypts the session.
    pub protocol: Protocol,
    /// The Unix time, in seconds, from which it is no longer valid.
    #[serde(rename = "exp")]
    pub expires: u64,
}

/// What encrypts a session: its encryption protocol (ADR-0003-001), by the name that is hashed
/// into its handshake.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Protocol {
    #[serde(rename = "Noise_IK_25519_ChaChaPoly_SHA256")]
    NoiseIk,
    /// The same, with Noise's extension for hybrid forward secrecy and ML-KEM-768: a
    /// hybrid key exchange.
    #[serde(rename = "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256")]
    NoiseIkHfs,
    /// One that this version does not know.
    #[serde(untagged)]
    Unknown(String),
}

impl Protocol {
    /// Its name, as a grant names it.
    pub fn name(&self) -> &str {
        match self {
            Protocol::NoiseIk => "Noise_IK_25519_ChaChaPoly_SHA256",
            Protocol::NoiseIkHfs => "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256",
            Protocol::Unknown(name) => name,
        }
    }

    /// Whether its key exchange is a hybrid key exchange, as far as this version knows.
    pub fn is_hybrid(&self) -> bool {
        matches!(self, Protocol::NoiseIkHfs)
    }
}

/// Why an agent refuses a client that the broker vouched for (ADR-0001-004, decision 8).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    GrantExpired,
    ServiceUnknown,
    ServiceNotAllowed,
    ProtocolUnsupported,
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self {
            Refusal::GrantExpired => "grant expired",
            Refusal::ServiceUnknown => "service unknown",
            Refusal::ServiceNotAllowed => "service not allowed",
            Refusal::ProtocolUnsupported => "protocol unsupported",
        };
        formatter.write_str(reason)
    }
}

const ALGORITHM: &str = "ES256";

#[derive(Serialize)]
struct Header<'a> {
    alg: &'a str,
    kid: &'a str,
}

impl Grant {
    /// What is to be signed, with the key that has this id.
    pub fn signing_input(&self, key_id: &str) -> String {
        let header = Header {
            alg: ALGORITHM,
            kid: key_id,
        };
        format!("{}.{}", encode(&header), encode(self))
    }
}

/// The grant, from what was signed and its signature: the two numbers of an ECDSA
/// signature, each 32 bytes, as RFC 7518 has them.
pub fn signed(signing_input: &str, signature: &[u8; 64]) -> String {
    format!("{signing_input}.{}", BASE64URL_NOPAD.encode(signature))
}

fn encode(value: &impl Serialize) -> String {
    let json = serde_json::to_vec(value).expect("every value here has a JSON form");
    BASE64URL_NOPAD.encode(&json)
}
