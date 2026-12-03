//! The keys that grants are signed with, which never leave KMS.

use aws_sdk_kms::primitives::Blob;
use aws_types::SdkConfig;
use p256::{ecdsa::VerifyingKey, pkcs8::DecodePublicKey};
use tokio::sync::OnceCell;
use zae_tunnel_grant::{GrantKey, Keys};

use crate::{answer::Refusal, aws::failed};

/// The keys of a deployment. The first signs.
#[derive(Debug)]
pub(crate) struct GrantKeys {
    kms: aws_sdk_kms::Client,
    keys: Vec<Key>,
}

/// A key in KMS, and its public half once it was asked for, which never changes.
#[derive(Debug)]
struct Key {
    kms_id: String,
    public: OnceCell<GrantKey>,
}

impl GrantKeys {
    pub(crate) fn new(config: &SdkConfig, kms_ids: Vec<String>) -> GrantKeys {
        let key = |kms_id| Key {
            kms_id,
            public: OnceCell::new(),
        };
        GrantKeys {
            kms: aws_sdk_kms::Client::new(config),
            keys: kms_ids.into_iter().map(key).collect(),
        }
    }

    /// Every key, for whoever checks a grant. Without one of them, whoever has a grant
    /// that it signed would take it for a stranger's, so it is all of them or none.
    pub(crate) async fn set(&self) -> Result<Keys, Refusal> {
        let mut set = Vec::new();
        for key in &self.keys {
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
