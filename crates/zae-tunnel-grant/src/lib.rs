//! A grant: the broker's signed permission for one client to reach one mapping of
//! a tunnel, within one session (ADR 0002).
//!
//! It is a JWT (RFC 7519) that the broker signs with ES256, the algorithm of its
//! key, and that the agent's core checks. What both of them name is defined here.

mod key;
mod keys;

use data_encoding::BASE64URL_NOPAD;
use serde::{Deserialize, Serialize};

pub use key::PublicKey;
pub use keys::{Fault, Keys};

/// What a grant says.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Grant {
    /// The tunnel it is for.
    #[serde(rename = "aud")]
    pub tunnel: String,
    /// The one mapping it is for.
    pub mapping: String,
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

/// What encrypts a session.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Protocol {
    #[serde(rename = "Noise_IK_25519_ChaChaPoly_SHA256")]
    NoiseIk,
    /// One that this version does not know.
    #[serde(untagged)]
    Unknown(String),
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
