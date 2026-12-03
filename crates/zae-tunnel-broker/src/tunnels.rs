//! The tunnels of the table, and their registration codes.

use std::time::{Duration, UNIX_EPOCH};

use aws_sdk_dynamodb::{
    operation::put_item::PutItemError,
    types::{AttributeValue, ReturnValue, ReturnValuesOnConditionCheckFailure},
};
use aws_sdk_ssm::{error::DisplayErrorContext, primitives::DateTime, types::Tag};
use aws_smithy_async::time::SharedTimeSource;
use aws_smithy_types::timeout::TimeoutConfig;
use aws_types::SdkConfig;

use serde::Serialize;
use uuid::Uuid;
use zae_tunnel_types::{Owner, RegistrationCode, Tunnel, TunnelId, TunnelName, TunnelRecord};

use crate::answer::Refusal;

/// The tag that says which deployment a thing belongs to. The broker's role may start
/// sessions only to nodes that carry it.
const DEPLOYMENT_TAG: &str = "zae-tunnel-deployment";
/// Copies of the record, for a person who reads the account.
const OWNER_TAG: &str = "zae-tunnel-owner";
const TUNNEL_TAG: &str = "zae-tunnel-tunnel";

/// How long a call to AWS may take, and how long with the SDK's retries.
const ATTEMPT: Duration = Duration::from_secs(3);
const OPERATION: Duration = Duration::from_secs(5);

/// What the broker knows of its own deployment.
#[derive(Debug)]
pub struct Settings {
    /// The deployment's id.
    pub deployment: String,
    /// The name of the table.
    pub table: String,
    /// The name of the node role.
    pub node_role: String,
    /// How long a registration code holds.
    pub code_life: Duration,
}

/// The tunnels of a deployment.
#[derive(Debug)]
pub struct Tunnels {
    settings: Settings,
    region: String,
    clock: SharedTimeSource,
    dynamodb: aws_sdk_dynamodb::Client,
    ssm: aws_sdk_ssm::Client,
}

/// A registration code, as it is answered.
#[derive(Serialize)]
pub(crate) struct Issued {
    name: TunnelName,
    code: String,
    /// The seconds it holds.
    expires_in: u64,
}

impl Tunnels {
    /// The tunnels in the account and region of `config`, which also gives the time.
    pub fn new(config: &SdkConfig, settings: Settings) -> Tunnels {
        let timeouts = TimeoutConfig::builder()
            .operation_attempt_timeout(ATTEMPT)
            .operation_timeout(OPERATION);
        let config = config.to_builder().timeout_config(timeouts.build()).build();
        Tunnels {
            settings,
            region: config.region().map(ToString::to_string).unwrap_or_default(),
            clock: config.time_source().unwrap_or_default(),
            dynamodb: aws_sdk_dynamodb::Client::new(&config),
            ssm: aws_sdk_ssm::Client::new(&config),
        }
    }

    /// The owner's tunnels, by name. A name whose code ran out unused is not among
    /// them: no box has it, and it is free.
    pub(crate) async fn list(&self, owner: &Owner) -> Result<Vec<Tunnel>, Refusal> {
        let items: Result<Vec<_>, _> = self
            .dynamodb
            .query()
            .table_name(&self.settings.table)
            .key_condition_expression("pk = :owner AND begins_with(sk, :tunnels)")
            .expression_attribute_values(":owner", text(TunnelRecord::partition(owner)))
            .expression_attribute_values(":tunnels", text(TunnelRecord::PREFIX))
            // So that a code just given is listed.
            .consistent_read(true)
            .into_paginator()
            .items()
            .send()
            .collect()
            .await;
        let records = serde_dynamo::from_items(items.map_err(failed("Query"))?);
        let records: Vec<TunnelRecord> = records.map_err(failed("a record"))?;
        let now = self.now().as_secs();
        let tunnels = records.into_iter().filter_map(|record| {
            Some(Tunnel {
                code_expires_in: match record.node_id {
                    Some(_) => None,
                    None if record.code_expires <= now => return None,
                    None => Some(record.code_expires - now),
                },
                name: record.name,
                mappings: record.mappings,
            })
        });
        Ok(tunnels.collect())
    }

    /// Issues a registration code for the owner's tunnel of this name.
    pub(crate) async fn register(
        &self,
        owner: &Owner,
        name: TunnelName,
        broker: String,
    ) -> Result<Issued, Refusal> {
        let expires = self.now() + self.settings.code_life;
        let record = TunnelRecord {
            key: TunnelRecord::key(owner, &name),
            id: TunnelId::new(Uuid::new_v4()),
            name,
            code_expires: expires.as_secs(),
            activation_id: None,
            node_id: None,
            mappings: Vec::new(),
        };
        let replaced = match self.reserve(&record).await {
            Ok(replaced) => replaced,
            Err(refusal) => {
                // It may have been written all the same, and its answer lost.
                if let Refusal::Unavailable = refusal {
                    self.release(&record).await;
                }
                return Err(refusal);
            }
        };
        let replaced = replaced.and_then(|replaced| replaced.activation_id);
        let (activation, ()) = tokio::join!(self.activate(owner, &record), async {
            if let Some(activation) = replaced {
                self.deactivate(activation).await;
            }
        });
        let (activation_id, activation_code) = match activation {
            Ok(activation) => activation,
            Err(refusal) => {
                self.release(&record).await;
                return Err(refusal);
            }
        };
        if let Err(refusal) = self.complete(&record, &activation_id).await {
            tokio::join!(self.deactivate(activation_id), self.release(&record));
            return Err(refusal);
        }
        let code = RegistrationCode {
            broker,
            region: self.region.clone(),
            tunnel: record.id,
            name: record.name.clone(),
            activation_id,
            activation_code,
        };
        Ok(Issued {
            name: record.name,
            code: code.secret(),
            expires_in: record.code_expires.saturating_sub(self.now().as_secs()),
        })
    }

    /// Writes a tunnel's first record, if its name is free, and returns the one it
    /// takes the place of: that of a code that ran out unused.
    async fn reserve(&self, record: &TunnelRecord) -> Result<Option<TunnelRecord>, Refusal> {
        let written = self
            .dynamodb
            .put_item()
            .table_name(&self.settings.table)
            .set_item(Some(
                serde_dynamo::to_item(record).map_err(failed("a record"))?,
            ))
            // The last is for a call that the SDK makes again because its answer was
            // lost.
            .condition_expression(
                "attribute_not_exists(pk) \
                 OR (attribute_not_exists(node_id) AND code_expires <= :now) \
                 OR id = :id",
            )
            .expression_attribute_values(":now", number(self.now().as_secs()))
            .expression_attribute_values(":id", text(&record.id))
            .return_values(ReturnValue::AllOld)
            .return_values_on_condition_check_failure(ReturnValuesOnConditionCheckFailure::AllOld)
            .send()
            .await;
        let error = match written {
            Ok(written) => {
                let replaced = written.attributes.unwrap_or_default();
                return Ok(serde_dynamo::from_item(replaced).ok());
            }
            Err(error) => error,
        };
        match error.as_service_error() {
            Some(PutItemError::ConditionalCheckFailedException(refused)) => {
                let holder = refused.item.clone().unwrap_or_default();
                let holder = serde_dynamo::from_item(holder).map_err(failed("a record"))?;
                Err(self.taken(holder))
            }
            _ => Err(failed("PutItem")(error)),
        }
    }

    /// Adds to a tunnel's record which activation its code is of.
    async fn complete(&self, record: &TunnelRecord, activation: &str) -> Result<(), Refusal> {
        self.dynamodb
            .update_item()
            .table_name(&self.settings.table)
            .key("pk", text(&record.key.pk))
            .key("sk", text(&record.key.sk))
            .update_expression("SET activation_id = :activation")
            .condition_expression("id = :id")
            .expression_attribute_values(":activation", text(activation))
            .expression_attribute_values(":id", text(&record.id))
            .send()
            .await
            .map_err(failed("UpdateItem"))?;
        Ok(())
    }

    /// Frees a name at once, when its code will be given to nobody. When that fails
    /// too, the name is free once the code would have run out.
    async fn release(&self, record: &TunnelRecord) {
        let deleted = self
            .dynamodb
            .delete_item()
            .table_name(&self.settings.table)
            .key("pk", text(&record.key.pk))
            .key("sk", text(&record.key.sk))
            .condition_expression("id = :id")
            .expression_attribute_values(":id", text(&record.id));
        if let Err(error) = deleted.send().await {
            tracing::warn!("DeleteItem: {}", DisplayErrorContext(error));
        }
    }

    fn taken(&self, holder: TunnelRecord) -> Refusal {
        let left = holder.code_expires.saturating_sub(self.now().as_secs());
        Refusal::NameTaken {
            name: holder.name,
            minutes: holder.node_id.is_none().then(|| left.div_ceil(60).max(1)),
        }
    }

    /// Makes the one-use activation of a tunnel, and returns its id and its code.
    async fn activate(
        &self,
        owner: &Owner,
        record: &TunnelRecord,
    ) -> Result<(String, String), Refusal> {
        let expires = DateTime::from_secs(record.code_expires.cast_signed());
        let activation = self
            .ssm
            .create_activation()
            .iam_role(&self.settings.node_role)
            .registration_limit(1)
            .expiration_date(expires)
            .tags(tag(DEPLOYMENT_TAG, &self.settings.deployment)?)
            .tags(tag(OWNER_TAG, owner)?)
            .tags(tag(TUNNEL_TAG, &record.name)?)
            .send()
            .await
            .map_err(failed("CreateActivation"))?;
        match (activation.activation_id, activation.activation_code) {
            (Some(id), Some(code)) => Ok((id, code)),
            _ => {
                tracing::error!("CreateActivation answered no code");
                Err(Refusal::Unavailable)
            }
        }
    }

    /// Deletes an activation that nobody can use, or will be given. What is left of
    /// it when that fails runs out by itself.
    async fn deactivate(&self, activation: String) {
        let deleted = self.ssm.delete_activation().activation_id(activation);
        if let Err(error) = deleted.send().await {
            tracing::warn!("DeleteActivation: {}", DisplayErrorContext(error));
        }
    }

    /// The time since 1970.
    fn now(&self) -> Duration {
        let now = self.clock.now().duration_since(UNIX_EPOCH);
        now.unwrap_or_default()
    }
}

fn text(value: impl ToString) -> AttributeValue {
    AttributeValue::S(value.to_string())
}

fn number(value: u64) -> AttributeValue {
    AttributeValue::N(value.to_string())
}

fn tag(key: &str, value: impl ToString) -> Result<Tag, Refusal> {
    let tag = Tag::builder().key(key).value(value.to_string()).build();
    tag.map_err(failed("a tag"))
}

/// Logs what failed. The caller is told only that it did.
fn failed<E: std::error::Error>(what: &'static str) -> impl FnOnce(E) -> Refusal {
    move |error| {
        tracing::error!("{what}: {}", DisplayErrorContext(error));
        Refusal::Unavailable
    }
}
