//! Who an owner at an issuer outside the deployment is, in the clear.

use std::{collections::HashSet, sync::Mutex};

use aws_sdk_dynamodb::operation::put_item::PutItemError;
use aws_types::SdkConfig;
use zae_tunnel_types::{Owner, TunnelRecord};

use crate::{
    answer::Refusal,
    aws::{failed, text},
    caller::Caller,
};

/// The sort key of the item that says who an owner is.
const KEY: &str = "owner";

/// What `kept` holds in it: no time, so that DynamoDB keeps it for good.
const KEPT: &str = "owner";

/// The items that say who an owner at an issuer outside the deployment is.
#[derive(Debug)]
pub(crate) struct Owners {
    table: String,
    dynamodb: aws_sdk_dynamodb::Client,
    /// The owners that this process knows the table holds, so that it writes each once.
    kept: Mutex<HashSet<Owner>>,
}

impl Owners {
    pub(crate) fn new(config: &SdkConfig, table: String) -> Owners {
        Owners {
            table,
            dynamodb: aws_sdk_dynamodb::Client::new(config),
            kept: Mutex::new(HashSet::new()),
        }
    }

    /// Makes sure that the table holds who the caller is, where their name is a digest
    /// that does not say: the issuer, the claim's name and the subject, written once and
    /// never changed (spec #360, decision 7). Until it does, the caller is served nothing.
    pub(crate) async fn seen(&self, caller: &Caller) -> Result<(), Refusal> {
        let Some(named) = &caller.named else {
            return Ok(());
        };
        if self.known(&caller.owner) {
            return Ok(());
        }
        let written = self
            .dynamodb
            .put_item()
            .table_name(&self.table)
            .item("pk", text(TunnelRecord::partition(&caller.owner)))
            .item("sk", text(KEY))
            .item("issuer", text(&named.issuer))
            .item("claim", text(&named.claim))
            .item("subject", text(&named.subject))
            .item("kept", text(KEPT))
            .condition_expression("attribute_not_exists(pk)")
            .send()
            .await;
        match written {
            Ok(_) => {}
            // Written before, by this process or another, and the same: the name is a
            // digest of it.
            Err(error)
                if error
                    .as_service_error()
                    .is_some_and(PutItemError::is_conditional_check_failed_exception) => {}
            Err(error) => return Err(failed("PutItem")(error)),
        }
        self.kept
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(caller.owner.clone());
        Ok(())
    }

    fn known(&self, owner: &Owner) -> bool {
        self.kept
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(owner)
    }
}
