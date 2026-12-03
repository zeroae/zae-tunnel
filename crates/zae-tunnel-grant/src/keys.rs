use std::fmt;

use data_encoding::BASE64URL_NOPAD;
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use serde::{
    Deserialize, Serialize, Serializer,
    de::{DeserializeOwned, IgnoredAny},
};
use sha2::{Digest, Sha256};

use crate::{ALGORITHM, Grant};

/// The keys the broker signs grants with, as it serves them: a JWK set (RFC 7517).
#[derive(Clone, Debug, Default, Serialize)]
pub struct Keys {
    keys: Vec<GrantKey>,
}

/// The public half of a key the broker signs grants with.
#[derive(Clone, Debug)]
pub struct GrantKey {
    id: String,
    key: VerifyingKey,
}

/// Why a grant is not one the broker signed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    /// It is not a grant in its published form.
    Malformed,
    /// It names a key that is not in the set.
    UnknownKey,
    /// The key it names did not sign it.
    BadSignature,
}

impl fmt::Display for Fault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Malformed => write!(formatter, "it cannot be read"),
            Fault::UnknownKey => write!(formatter, "it names a key that is not the broker's"),
            Fault::BadSignature => write!(formatter, "the key it names did not sign it"),
        }
    }
}

impl std::error::Error for Fault {}

#[derive(Deserialize)]
struct Set {
    keys: Vec<serde_json::Value>,
}

#[derive(Deserialize, Serialize)]
struct Jwk {
    kty: String,
    crv: String,
    kid: String,
    #[serde(rename = "use")]
    usage: Option<String>,
    alg: Option<String>,
    x: String,
    y: String,
}

/// What a grant says of its signature. A key it carries itself, or the address of
/// one, is passed over: only the broker's keys count.
#[derive(Deserialize)]
struct Header {
    alg: String,
    kid: String,
    /// What has to be understood (RFC 7515), and nothing here is.
    crit: Option<IgnoredAny>,
}

impl Keys {
    /// `None` for what is not a key set. A key that cannot be used is passed over,
    /// as RFC 7517 says.
    pub fn read(json: &[u8]) -> Option<Keys> {
        let set: Set = serde_json::from_slice(json).ok()?;
        Some(set.keys.into_iter().filter_map(GrantKey::read).collect())
    }

    /// The grant, if one of these keys signed it.
    pub fn check(&self, signed: &[u8]) -> Result<Grant, Fault> {
        let signed = str::from_utf8(signed).ok();
        let parts = signed.and_then(Parts::read).ok_or(Fault::Malformed)?;
        let header: Header = decode(parts.header).ok_or(Fault::Malformed)?;
        if header.alg != ALGORITHM || header.crit.is_some() {
            return Err(Fault::Malformed);
        }
        let mut named = self
            .keys
            .iter()
            .filter(|key| key.id == header.kid)
            .peekable();
        if named.peek().is_none() {
            return Err(Fault::UnknownKey);
        }
        let signature = BASE64URL_NOPAD.decode(parts.signature.as_bytes());
        let signature = signature
            .ok()
            .and_then(|it| Signature::from_slice(&it).ok());
        let signature = signature.ok_or(Fault::BadSignature)?;
        let input = parts.input.as_bytes();
        if !named.any(|key| key.key.verify(input, &signature).is_ok()) {
            return Err(Fault::BadSignature);
        }
        decode(parts.claims).ok_or(Fault::Malformed)
    }
}

impl FromIterator<GrantKey> for Keys {
    fn from_iter<I: IntoIterator<Item = GrantKey>>(keys: I) -> Keys {
        Keys {
            keys: keys.into_iter().collect(),
        }
    }
}

impl GrantKey {
    /// A key under the id that is its own: its thumbprint (RFC 7638).
    pub fn new(key: VerifyingKey) -> GrantKey {
        let [x, y] = coordinates(&key);
        let members = format!(r#"{{"crv":"P-256","kty":"EC","x":"{x}","y":"{y}"}}"#);
        let id = BASE64URL_NOPAD.encode(&Sha256::digest(members));
        GrantKey { id, key }
    }

    /// What a grant calls the key that signed it.
    pub fn id(&self) -> &str {
        &self.id
    }

    fn read(jwk: serde_json::Value) -> Option<GrantKey> {
        let jwk: Jwk = serde_json::from_value(jwk).ok()?;
        let usage = jwk.usage.is_none_or(|usage| usage == "sig");
        let algorithm = jwk.alg.is_none_or(|algorithm| algorithm == ALGORITHM);
        if jwk.kty != "EC" || jwk.crv != "P-256" || !usage || !algorithm {
            return None;
        }
        // The point, in the form that is not compressed (SEC 1).
        let mut point = vec![4];
        for part in [&jwk.x, &jwk.y] {
            let part: [u8; 32] = BASE64URL_NOPAD
                .decode(part.as_bytes())
                .ok()?
                .try_into()
                .ok()?;
            point.extend_from_slice(&part);
        }
        let key = VerifyingKey::from_sec1_bytes(&point).ok()?;
        Some(GrantKey { id: jwk.kid, key })
    }
}

impl Serialize for GrantKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let [x, y] = coordinates(&self.key);
        let jwk = Jwk {
            kty: "EC".into(),
            crv: "P-256".into(),
            kid: self.id.clone(),
            usage: Some("sig".into()),
            alg: Some(ALGORITHM.into()),
            x,
            y,
        };
        jwk.serialize(serializer)
    }
}

/// The two numbers that say where a key's point is, as a JWK has them (RFC 7518).
fn coordinates(key: &VerifyingKey) -> [String; 2] {
    let point = key.to_sec1_point(false);
    let (_, numbers) = point.as_bytes().split_at(1);
    let (x, y) = numbers.split_at(32);
    [x, y].map(|number| BASE64URL_NOPAD.encode(number))
}

impl Grant {
    /// What a signed grant says, its signature not checked: for a client, which
    /// has it from the broker and has no key set.
    pub fn read_unchecked(signed: &str) -> Option<Grant> {
        decode(Parts::read(signed)?.claims)
    }
}

/// A signed grant, in its three parts.
struct Parts<'a> {
    header: &'a str,
    claims: &'a str,
    signature: &'a str,
    /// What was signed.
    input: &'a str,
}

impl Parts<'_> {
    fn read(signed: &str) -> Option<Parts<'_>> {
        let (input, signature) = signed.rsplit_once('.')?;
        let (header, claims) = input.split_once('.')?;
        Some(Parts {
            header,
            claims,
            signature,
            input,
        })
    }
}

fn decode<T: DeserializeOwned>(part: &str) -> Option<T> {
    let json = BASE64URL_NOPAD.decode(part.as_bytes()).ok()?;
    serde_json::from_slice(&json).ok()
}
