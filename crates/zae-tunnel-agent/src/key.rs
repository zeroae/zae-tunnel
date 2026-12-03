//! A managed node's key, which proves to AWS which node it is.

use std::fmt;

use base64::{Engine, prelude::BASE64_STANDARD};
use ring::{
    rand::SystemRandom,
    rsa::KeyPair,
    signature::{KeyPair as _, RSA_PSS_SHA256},
};
use rsa::{
    PrivateKey, PublicKey,
    pkcs1::{DecodeRsaPublicKey, EncodeRsaPrivateKey},
    pkcs8::EncodePublicKey,
    rand_core::UnwrapErr,
};

/// The bits of the key that AWS's agent makes.
const BITS: usize = 2048;

/// An RSA key. It is a secret, and is not in what `Debug` prints.
pub struct NodeKey {
    /// The private key, in PKCS #1's DER.
    private: Vec<u8>,
    pair: KeyPair,
}

/// Why a text is not a key. It holds nothing of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAKey;

impl NodeKey {
    /// Makes one, which takes a processor some time.
    pub fn generate() -> NodeKey {
        let mut random = UnwrapErr(getrandom::SysRng);
        let key = PrivateKey::new(&mut random, BITS).expect("the size is one that RSA has");
        let private = key.to_pkcs1_der().expect("a new key has a DER form");
        NodeKey::from_der(private.as_bytes().to_vec()).expect("a new key is a key")
    }

    /// The key that [`private`](NodeKey::private) gave.
    pub fn parse(text: &str) -> Result<NodeKey, NotAKey> {
        let private = BASE64_STANDARD.decode(text).map_err(|_| NotAKey)?;
        NodeKey::from_der(private)
    }

    fn from_der(private: Vec<u8>) -> Result<NodeKey, NotAKey> {
        let pair = KeyPair::from_der(&private).map_err(|_| NotAKey)?;
        Ok(NodeKey { private, pair })
    }

    /// The private key, in base64.
    pub fn private(&self) -> String {
        BASE64_STANDARD.encode(&self.private)
    }

    /// The public key as AWS takes it: its PKIX DER, in base64.
    pub fn public(&self) -> String {
        let public = PublicKey::from_pkcs1_der(self.pair.public_key().as_ref());
        let public = public.ok().and_then(|key| key.to_public_key_der().ok());
        BASE64_STANDARD.encode(public.expect("the public half of a key is one"))
    }

    /// An RSA-PSS signature with SHA-256 and a salt of 32 bytes.
    pub(crate) fn sign(&self, bytes: &[u8]) -> Vec<u8> {
        let mut signature = vec![0; self.pair.public().modulus_len()];
        self.pair
            .sign(&RSA_PSS_SHA256, &SystemRandom::new(), bytes, &mut signature)
            .expect("the signature is as long as the modulus, and the system has randomness");
        signature
    }
}

impl fmt::Debug for NodeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NodeKey(..)")
    }
}

impl fmt::Display for NotAKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a node's key")
    }
}

impl std::error::Error for NotAKey {}
