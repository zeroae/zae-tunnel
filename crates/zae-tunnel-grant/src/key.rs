use data_encoding::BASE64URL_NOPAD;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

/// The public half of an X25519 key, which a client and a tunnel each have. In
/// JSON it is a JWK (RFC 8037).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PublicKey(pub [u8; 32]);

#[derive(Deserialize, Serialize)]
struct Jwk {
    kty: KeyType,
    crv: Curve,
    x: String,
}

#[derive(Deserialize, Serialize)]
enum KeyType {
    #[serde(rename = "OKP")]
    Okp,
}

#[derive(Deserialize, Serialize)]
enum Curve {
    X25519,
}

impl Serialize for PublicKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let jwk = Jwk {
            kty: KeyType::Okp,
            crv: Curve::X25519,
            x: BASE64URL_NOPAD.encode(&self.0),
        };
        jwk.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PublicKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<PublicKey, D::Error> {
        let jwk = Jwk::deserialize(deserializer)?;
        let bytes = BASE64URL_NOPAD.decode(jwk.x.as_bytes());
        let bytes = bytes.ok().and_then(|bytes| bytes.try_into().ok());
        bytes
            .map(PublicKey)
            .ok_or_else(|| D::Error::custom("a key that is not 32 bytes"))
    }
}

/// A key as the `cnf` claim names it (RFC 7800).
pub(crate) mod confirmation {
    use super::{Deserialize, Deserializer, PublicKey, Serialize, Serializer};

    #[derive(Deserialize, Serialize)]
    struct Confirmation {
        jwk: PublicKey,
    }

    pub(crate) fn serialize<S: Serializer>(key: &PublicKey, to: S) -> Result<S::Ok, S::Error> {
        Confirmation { jwk: *key }.serialize(to)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<PublicKey, D::Error> {
        Ok(Confirmation::deserialize(from)?.jwk)
    }
}
