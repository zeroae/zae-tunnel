//! The keys that grants are signed with, which never leave KMS.

use aws_sdk_kms::{
    primitives::Blob,
    types::{MessageType, SigningAlgorithmSpec},
};
use aws_types::SdkConfig;
use p256::{
    ecdsa::{Signature, VerifyingKey},
    pkcs8::DecodePublicKey,
};
use sha2::{Digest, Sha256};
use tokio::sync::OnceCell;
use zae_tunnel_grant::{Grant, GrantKey, Keys, signed};

use crate::{answer::Refusal, aws::failed};

/// The keys of a deployment.
#[derive(Debug)]
pub(crate) struct GrantKeys {
    kms: aws_sdk_kms::Client,
    signs: Key,
    others: Vec<Key>,
}

/// A key in KMS, and its public half once it was asked for, which never changes.
#[derive(Debug)]
struct Key {
    kms_id: String,
    public: OnceCell<GrantKey>,
}

impl GrantKeys {
    /// The first of them signs.
    pub(crate) fn new(config: &SdkConfig, signs: String, others: Vec<String>) -> GrantKeys {
        let key = |kms_id| Key {
            kms_id,
            public: OnceCell::new(),
        };
        GrantKeys {
            kms: aws_sdk_kms::Client::new(config),
            signs: key(signs),
            others: others.into_iter().map(key).collect(),
        }
    }

    /// Asks for all that a signature needs but the signature.
    pub(crate) async fn ready(&self) -> Result<(), Refusal> {
        self.public(&self.signs).await?;
        Ok(())
    }

    /// The signed grant.
    pub(crate) async fn sign(&self, grant: &Grant) -> Result<String, Refusal> {
        let input = grant.signing_input(self.public(&self.signs).await?.id());
        let answer = self
            .kms
            .sign()
            .key_id(&self.signs.kms_id)
            .message(Blob::new(Sha256::digest(&input).to_vec()))
            .message_type(MessageType::Digest)
            .signing_algorithm(SigningAlgorithmSpec::EcdsaSha256)
            .send()
            .await
            .map_err(failed("Sign"))?;
        let der = answer.signature.map(Blob::into_inner).unwrap_or_default();
        let signature = Signature::from_der(&der).map_err(failed("a signature"))?;
        Ok(signed(&input, &signature.to_bytes().into()))
    }

    /// Every key, for whoever checks a grant. Without one of them, whoever has a grant
    /// that it signed would take it for a stranger's, so it is all of them or none.
    pub(crate) async fn set(&self) -> Result<Keys, Refusal> {
        let mut set = Vec::new();
        for key in std::iter::once(&self.signs).chain(&self.others) {
            set.push(self.public(key).await?.clone());
        }
        Ok(set.into_iter().collect())
    }

    async fn public<'a>(&self, key: &'a Key) -> Result<&'a GrantKey, Refusal> {
        let ask = || async {
            let asked = self.kms.get_public_key().key_id(&key.kms_id).send().await;
            let der = asked.map_err(failed("GetPublicKey"))?.public_key;
            let der = der.map(Blob::into_inner).unwrap_or_default();
            let public = VerifyingKey::from_public_key_der(&der);
            Ok(GrantKey::new(public.map_err(failed("a public key"))?))
        };
        key.public.get_or_try_init(ask).await
    }
}
