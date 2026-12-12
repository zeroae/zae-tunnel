//! The key that signs the issuer's tokens, in KMS: the Lambda signs with it and reads its
//! public half, and never holds its private half.

use aws_sdk_kms::{
    Client as Kms,
    primitives::Blob,
    types::{KeyUsageType, MessageType, SigningAlgorithmSpec},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use oauth_as::jwt::{Jwk, JwsAlg, JwsSignature, JwsSigner, SignerError};
use rsa::{PublicKey, pkcs8::DecodePublicKey, traits::PublicKeyParts};
use sha2::{Digest, Sha256};

/// An RSA key in KMS that signs RS256.
#[derive(Clone)]
pub struct Key {
    kms: Kms,
    id: String,
}

impl Key {
    pub fn new(kms: Kms, id: impl Into<String>) -> Key {
        Key { kms, id: id.into() }
    }

    /// The RS256 signature of `message`. KMS is sent its digest, so the message's
    /// length does not matter.
    pub async fn sign(&self, message: &[u8]) -> Result<Vec<u8>, String> {
        let signed = self.kms.sign().key_id(&self.id);
        let signed = signed.message(Blob::new(Sha256::digest(message).to_vec()));
        let signed = signed.message_type(MessageType::Digest);
        let signed = signed.signing_algorithm(SigningAlgorithmSpec::RsassaPkcs1V15Sha256);
        // The SDK's error names the key and the operation, and nothing of the message.
        let signed = signed.send().await.map_err(|error| format!("{error:?}"))?;
        let signature = signed.signature.ok_or("KMS gave no signature")?;
        Ok(signature.into_inner())
    }

    /// A JWT of `claims`, signed RS256: how the issuer proves it is the GitHub App.
    pub async fn jwt(&self, claims: &serde_json::Value) -> Result<String, String> {
        let part = |json: &serde_json::Value| URL_SAFE_NO_PAD.encode(json.to_string());
        let header = serde_json::json!({"alg": "RS256", "typ": "JWT"});
        let input = format!("{}.{}", part(&header), part(claims));
        let signature = self.sign(input.as_bytes()).await?;
        Ok(format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature)))
    }

    /// The key itself, by its ARN, whatever name it was given, and its public half, as a
    /// JWK whose `kid` is the key's id. An alias can be pointed at another key, and a
    /// `kid` must name one key for good.
    async fn public(&self) -> Result<(Key, Jwk), String> {
        let public = self.kms.get_public_key().key_id(&self.id).send().await;
        let public = public.map_err(|error| format!("{}: {error:?}", self.id))?;
        let rs256 = SigningAlgorithmSpec::RsassaPkcs1V15Sha256;
        if public.key_usage != Some(KeyUsageType::SignVerify)
            || !public.signing_algorithms().contains(&rs256)
        {
            return Err(format!("{}: KMS does not let it sign RS256", self.id));
        }
        let der = public.public_key.ok_or("KMS gave no public key")?;
        let key = PublicKey::from_public_key_der(der.as_ref());
        let key = key.map_err(|error| format!("{}: not an RSA key: {error}", self.id))?;
        let arn = public.key_id.ok_or("KMS gave no key id")?;
        let part = |number: Vec<u8>| URL_SAFE_NO_PAD.encode(number);
        let jwk = Jwk::Rsa {
            n: part(key.n().to_be_bytes_trimmed_vartime().into_vec()),
            e: part(key.e().to_be_bytes_trimmed_vartime().into_vec()),
            // The last piece of the key's ARN, which is its id.
            kid: Some(arn.rsplit('/').next().unwrap_or(&arn).to_owned()),
        };
        Ok((Key::new(self.kms.clone(), arn), jwk))
    }
}

/// The key that signs the issuer's tokens, with its public half read once.
#[derive(Clone)]
pub struct TokenKey {
    key: Key,
    jwk: Jwk,
}

impl TokenKey {
    /// The key `key` names now: it signs with that key alone, as the `kid` it publishes
    /// says.
    pub async fn read(key: Key) -> Result<TokenKey, String> {
        let (key, jwk) = key.public().await?;
        Ok(TokenKey { key, jwk })
    }
}

impl JwsSigner for TokenKey {
    fn alg(&self) -> JwsAlg {
        JwsAlg::Rs256
    }

    async fn sign(&self, signing_input: &[u8]) -> Result<JwsSignature, SignerError> {
        let signed = self.key.sign(signing_input).await;
        let signed = signed.map_err(|error| {
            tracing::error!(error, "the token key did not sign");
            SignerError::new("the token key did not sign")
        })?;
        Ok(JwsSignature::Rs256(signed.into_boxed_slice()))
    }

    fn public_jwk(&self) -> Jwk {
        self.jwk.clone()
    }
}
