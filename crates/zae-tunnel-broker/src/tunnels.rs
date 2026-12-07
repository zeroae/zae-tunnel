//! The tunnels of the table, and their registration codes.

use std::{collections::HashSet, time::Duration};

use aws_sdk_dynamodb::{
    operation::{
        delete_item::DeleteItemError, put_item::PutItemError, update_item::UpdateItemError,
    },
    types::{AttributeValue, ReturnValue, ReturnValuesOnConditionCheckFailure},
};
use aws_sdk_ssm::{
    error::DisplayErrorContext,
    operation::{
        delete_activation::DeleteActivationError,
        deregister_managed_instance::DeregisterManagedInstanceError,
    },
    primitives::DateTime,
    types::{
        Activation, DescribeActivationsFilter, DescribeActivationsFilterKeys,
        InstanceInformationStringFilter, PingStatus, Tag,
    },
};
use aws_smithy_async::time::SharedTimeSource;
use aws_types::SdkConfig;
use serde::Serialize;
use tokio::{task::JoinSet, time::timeout};
use uuid::Uuid;
use zae_tunnel_types::{
    CountedCode, Kept, Key, Owner, RegistrationCode, Services, Tunnel, TunnelId, TunnelName,
    TunnelRecord,
};

use crate::{
    Settings,
    answer::{Cap, Refusal},
    aws::{self, OPERATION, failed, number, text},
};

/// The tag that says which deployment a thing belongs to. The broker's role may start
/// sessions only to nodes that carry it.
const DEPLOYMENT_TAG: &str = "zae-tunnel-deployment";
/// Copies of the record, for a person who reads the account.
const OWNER_TAG: &str = "zae-tunnel-owner";
const TUNNEL_TAG: &str = "zae-tunnel-tunnel";

/// How long the table keeps a record once its code ran out, for a device that used the
/// code in time and whose report comes late.
const KEPT_LONGER: Duration = Duration::from_hours(24);

/// How recently AWS must have heard from a device's agent, by its node's
/// `LastPingDateTime`, for the broker to say the device is online. AWS moves that time to
/// each of the agent's heartbeats and leaves it at the last once the agent stops, while it
/// goes on listing the node `Online` for about 15 minutes more
/// (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 11).
///
/// It is the agent's heartbeat, 5 minutes (`Settings::heartbeat` in
/// `crates/zae-tunnel-agent/src/agent.rs`, a crate this one does not depend on, so the
/// number is typed here), and a margin of 2 minutes. The margin covers what makes a running
/// agent's last ping look older than one heartbeat: the heartbeat's own call and its
/// credentials, a retry or two after one that failed (the agent's backoff starts at a
/// second), the broker's clock and AWS's not agreeing to the second, and AWS giving each
/// ping at a whole minute in the run that fact 11 records, which may put it up to a minute
/// behind. A stopped device is then said to be offline at most 7 minutes after its last
/// heartbeat, where AWS's `PingStatus` takes about 15.
pub const HEARD_WITHIN: Duration = Duration::from_secs((5 + 2) * 60);

/// The most bytes of a partition key, past which DynamoDB refuses the call.
const LONGEST_PARTITION: usize = 2048;

/// How long a registration looks for activations that ran out, and how many it deletes.
/// A backlog then goes over several, and makes none of them slow.
const SWEEP: Duration = Duration::from_secs(2);
const SWEEP_MOST: usize = 20;
/// How long each deletion of a sweep may take, so that one that hangs keeps none of the
/// others.
const SWEEP_EACH: Duration = Duration::from_millis(400);

/// The tunnels of a deployment.
#[derive(Debug)]
pub(crate) struct Tunnels {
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
    pub(crate) fn new(config: &SdkConfig, settings: Settings) -> Tunnels {
        Tunnels {
            settings,
            region: config.region().map(ToString::to_string).unwrap_or_default(),
            clock: config.time_source().unwrap_or_default(),
            dynamodb: aws_sdk_dynamodb::Client::new(config),
            ssm: aws_sdk_ssm::Client::new(config),
        }
    }

    /// The owner's tunnels, by name. A name whose code ran out unused is not among
    /// them: no device has it, and it is free.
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
        let records: Vec<_> = records
            .into_iter()
            .filter(|record| !record.removed)
            .collect();
        let nodes: Vec<&str> = records.iter().filter_map(TunnelRecord::node_id).collect();
        let online = self.online(&nodes).await;
        let tunnels = records.into_iter().filter_map(|record| {
            // A registered tunnel says whether its device is online, where AWS said; one
            // not registered yet is listed while its code holds.
            let (online, code_expires_in) = match record.node_id() {
                Some(node) => (online.as_ref().map(|all| all.contains(node)), None),
                None if record.code_expires <= now => return None,
                None => (None, Some(record.code_expires - now)),
            };
            Some(Tunnel {
                online,
                code_expires_in,
                id: record.id,
                name: record.name,
                services: record.services,
                asked: record.asked,
            })
        });
        Ok(tunnels.collect())
    }

    /// Those of these managed nodes that AWS has online, or `None` where it did not say,
    /// which is logged. A node AWS does not list, as one deregistered, is not online, and
    /// neither is one it lists as `ConnectionLost`, nor one it lists `Online` whose last
    /// ping is older than `HEARD_WITHIN`, as AWS lists a stopped agent's node for about 15
    /// minutes after its last heartbeat
    /// (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 11). A node listed with no
    /// last ping is online where AWS lists it `Online`.
    async fn online(&self, nodes: &[&str]) -> Option<HashSet<String>> {
        let now = self.now();
        let heard = |at: &DateTime| {
            // A time before 1970 is as long ago as any.
            let at = Duration::from_secs(u64::try_from(at.secs()).unwrap_or_default());
            now.saturating_sub(at) <= HEARD_WITHIN
        };
        let mut online = HashSet::new();
        // AWS's model of the call has a filter take at most 100 values.
        for some in nodes.chunks(100) {
            let these = InstanceInformationStringFilter::builder()
                .key("InstanceIds")
                .set_values(Some(some.iter().map(|&node| node.to_owned()).collect()))
                .build()
                .map_err(failed("a filter"))
                .ok()?;
            let listed: Result<Vec<_>, _> = self
                .ssm
                .describe_instance_information()
                .filters(these)
                .into_paginator()
                .items()
                .send()
                .collect()
                .await;
            let listed = listed.map_err(failed("DescribeInstanceInformation")).ok()?;
            let listed = listed.into_iter();
            let listed = listed.filter(|node| {
                node.ping_status() == Some(&PingStatus::Online)
                    && node.last_ping_date_time().is_none_or(heard)
            });
            online.extend(listed.filter_map(|node| node.instance_id));
        }
        Some(online)
    }

    /// The owner's tunnel of this name, if a device has registered it. Nothing but what is
    /// the owner's is read, so whatever another has changes nothing in an answer.
    pub(crate) async fn registered(
        &self,
        owner: &Owner,
        name: &TunnelName,
    ) -> Result<Option<TunnelRecord>, Refusal> {
        let record = self.read(TunnelRecord::key(owner, name)).await?;
        Ok(record.filter(|record| record.node_id().is_some() && !record.removed))
    }

    /// The owner's tunnel of this name, if it is listed or being removed: a device has
    /// registered it, or its registration code still holds.
    pub(crate) async fn owned(
        &self,
        owner: &Owner,
        name: &TunnelName,
    ) -> Result<Option<TunnelRecord>, Refusal> {
        let record = self.read(TunnelRecord::key(owner, name)).await?;
        let now = self.now().as_secs();
        Ok(record.filter(|record| {
            record.node_id().is_some() || record.removed || record.code_expires > now
        }))
    }

    /// Marks a tunnel as being removed, and says whether it is still there to remove.
    pub(crate) async fn mark_removed(&self, record: &TunnelRecord) -> Result<bool, Refusal> {
        let marked = self
            .dynamodb
            .update_item()
            .table_name(&self.settings.table)
            .key("pk", text(&record.key.pk))
            .key("sk", text(&record.key.sk))
            .update_expression("SET removed = :removed")
            .condition_expression("id = :id")
            .expression_attribute_values(":removed", AttributeValue::Bool(true))
            .expression_attribute_values(":id", text(&record.id))
            .send()
            .await;
        match marked {
            Ok(_) => Ok(true),
            Err(error) if error.as_service_error().is_some_and(is_condition) => Ok(false),
            Err(error) => Err(failed("UpdateItem")(error)),
        }
    }

    /// Deregisters the managed node of a tunnel. A tunnel whose device has not reported may
    /// still have one, which registered with its code and whose agent never ran: that
    /// is deregistered, and then its activation is deleted, so that nothing registers
    /// with it. A removal that fails midway finds the node again when it is done again,
    /// since the activation goes last.
    pub(crate) async fn deregister(&self, record: &TunnelRecord) -> Result<(), Refusal> {
        if let Some(node) = record.node_id() {
            return self.deregister_node(node).await;
        }
        let Some(activation) = record.activation_id.clone() else {
            return Ok(());
        };
        for node in self.registered_with(&activation).await? {
            self.deregister_node(&node).await?;
        }
        match delete(self.ssm.clone(), activation).await {
            true => Ok(()),
            false => Err(Refusal::Unavailable),
        }
    }

    /// The managed nodes that registered with an activation, as AWS says.
    async fn registered_with(&self, activation: &str) -> Result<Vec<String>, Refusal> {
        let with = InstanceInformationStringFilter::builder()
            .key("ActivationIds")
            .values(activation)
            .build()
            .map_err(failed("a filter"))?;
        let listed: Result<Vec<_>, _> = self
            .ssm
            .describe_instance_information()
            .filters(with)
            .into_paginator()
            .items()
            .send()
            .collect()
            .await;
        let listed = listed.map_err(failed("DescribeInstanceInformation"))?;
        let listed = listed.into_iter();
        let listed = listed.filter(|node| node.activation_id() == Some(activation));
        Ok(listed.filter_map(|node| node.instance_id).collect())
    }

    async fn deregister_node(&self, node: &str) -> Result<(), Refusal> {
        let deregistered = self
            .ssm
            .deregister_managed_instance()
            .instance_id(node)
            .send()
            .await;
        match deregistered {
            // Another call has deregistered it.
            Err(error) if !error.as_service_error().is_some_and(is_unknown) => {
                Err(failed("DeregisterManagedInstance")(error))
            }
            _ => Ok(()),
        }
    }

    /// Deletes the item of a tunnel that is removed, which frees its name.
    pub(crate) async fn forget(&self, record: &TunnelRecord) -> Result<(), Refusal> {
        let deleted = self
            .dynamodb
            .delete_item()
            .table_name(&self.settings.table)
            .key("pk", text(&record.key.pk))
            .key("sk", text(&record.key.sk))
            .condition_expression("id = :id")
            .expression_attribute_values(":id", text(&record.id))
            .send()
            .await;
        match deleted {
            Err(error) if !error.as_service_error().is_some_and(is_gone_item) => {
                Err(failed("DeleteItem")(error))
            }
            _ => Ok(()),
        }
    }

    /// The tunnel of this id, whoever's it is and whether or not a device has registered it.
    pub(crate) async fn by_id(&self, id: &TunnelId) -> Result<Option<TunnelRecord>, Refusal> {
        if !(1..=LONGEST_PARTITION).contains(&id.as_str().len()) {
            return Ok(None);
        }
        let found = self
            .dynamodb
            .query()
            .table_name(&self.settings.table)
            .index_name(TunnelRecord::INDEX)
            .key_condition_expression("id = :id AND begins_with(sk, :tunnels)")
            .expression_attribute_values(":id", text(id))
            .expression_attribute_values(":tunnels", text(TunnelRecord::PREFIX))
            .send()
            .await
            .map_err(failed("Query"))?;
        let Some(keys) = found.items.unwrap_or_default().into_iter().next() else {
            return Ok(None);
        };
        // The index holds the keys alone, and is a little behind.
        let key = serde_dynamo::from_item(keys).map_err(failed("a key"))?;
        let record = self.read(key).await?;
        Ok(record.filter(|record| record.id == *id))
    }

    /// The tunnel whose item has this key, read so that what was just written is seen.
    pub(crate) async fn read(&self, key: Key) -> Result<Option<TunnelRecord>, Refusal> {
        let read = self
            .dynamodb
            .query()
            .table_name(&self.settings.table)
            .key_condition_expression("pk = :owner AND sk = :tunnel")
            .expression_attribute_values(":owner", text(key.pk))
            .expression_attribute_values(":tunnel", text(key.sk))
            // So that a key just reported, and a tunnel just removed, is seen.
            .consistent_read(true)
            .send()
            .await
            .map_err(failed("Query"))?;
        let item = read.items.unwrap_or_default().into_iter().next();
        let record = item.map(serde_dynamo::from_item::<_, TunnelRecord>);
        record.transpose().map_err(failed("a record"))
    }

    /// Issues a registration code for the owner's tunnel of this name. `broker` is the
    /// address it was asked at, and `addresses` are all of the broker's.
    pub(crate) async fn register(
        &self,
        owner: &Owner,
        name: TunnelName,
        broker: String,
        addresses: Vec<String>,
    ) -> Result<Issued, Refusal> {
        let expires = self.now() + self.settings.code_life;
        let record = TunnelRecord {
            key: TunnelRecord::key(owner, &name),
            id: TunnelId::new(Uuid::new_v4()),
            name,
            code_expires: expires.as_secs(),
            activation_id: None,
            kept: Tunnels::kept(expires),
            services: Services::default(),
            public_key: None,
            protocols: Vec::new(),
            reported: None,
            removed: false,
            asked: Vec::new(),
            asked_version: 0,
        };
        if let Err(refusal) = self.count(owner, &record).await {
            // It may have been counted all the same, and its answer lost.
            if let Refusal::Unavailable = refusal {
                self.discount(owner, &record).await;
            }
            return Err(refusal);
        }
        let replaced = match self.reserve(&record).await {
            Ok(replaced) => replaced,
            Err(refusal) => {
                match refusal {
                    // It may have been written, as above.
                    Refusal::Unavailable => self.release(owner, &record).await,
                    _ => self.discount(owner, &record).await,
                }
                return Err(refusal);
            }
        };
        // The sweep takes its time while the rest does, and a little more at most.
        let (issued, ()) = tokio::join!(
            self.issue(owner, record, replaced, broker, addresses),
            self.sweep()
        );
        issued
    }

    /// Makes the registration code of a record whose name is reserved.
    async fn issue(
        &self,
        owner: &Owner,
        record: TunnelRecord,
        replaced: Option<TunnelRecord>,
        broker: String,
        addresses: Vec<String>,
    ) -> Result<Issued, Refusal> {
        let replaced = replaced.and_then(|replaced| replaced.activation_id);
        let (activation, ()) = tokio::join!(self.activate(owner, &record), async {
            if let Some(activation) = replaced {
                self.deactivate(activation).await;
            }
        });
        let (activation_id, activation_code) = match activation {
            Ok(activation) => activation,
            Err(refusal) => {
                self.release(owner, &record).await;
                return Err(refusal);
            }
        };
        if let Err(refusal) = self.complete(&record, &activation_id).await {
            tokio::join!(self.deactivate(activation_id), self.release(owner, &record));
            return Err(refusal);
        }
        let code = RegistrationCode {
            broker,
            region: self.region.clone(),
            tunnel: record.id,
            name: record.name.clone(),
            activation_id,
            activation_code,
            addresses,
        };
        Ok(Issued {
            name: record.name,
            code: code.secret(),
            expires_in: record.code_expires.saturating_sub(self.now().as_secs()),
        })
    }

    /// Counts the registration code of a record among its owner's, if they can get
    /// another. The table counts it in one write on a condition, so calls at the same
    /// time cannot pass the limit. A code counts from when it was asked for until it
    /// runs out. No window starts anew, so none has twice as many on its two sides.
    async fn count(&self, owner: &Owner, record: &TunnelRecord) -> Result<(), Refusal> {
        let counted = timeout(OPERATION, async {
            while let Some(codes) = self.add(owner, record).await? {
                let now = self.now().as_secs();
                let expires = |code: &String| CountedCode::read(code).map_or(0, |c| c.expires);
                let (mut held, out): (Vec<_>, Vec<_>) =
                    codes.into_iter().partition(|code| expires(code) > now);
                if out.is_empty() {
                    held.sort_by_key(expires);
                    // There are more than the limit once it was lowered.
                    let limit = self.settings.code_limit.get();
                    let first = held.get(held.len().saturating_sub(limit as usize));
                    let life = self.settings.code_life;
                    return Err(Refusal::CapReached {
                        cap: Cap::Codes { limit, life },
                        wait: first.map_or(0, expires).saturating_sub(now).max(1),
                    });
                }
                self.remove(owner, out).await?;
            }
            Ok(())
        });
        counted.await.unwrap_or_else(|_| {
            tracing::error!("the codes were not counted within {OPERATION:?}");
            Err(Refusal::Unavailable)
        })
    }

    /// Adds a record's code to those counted, or returns them when they are as many as
    /// the limit, those that ran out included.
    async fn add(
        &self,
        owner: &Owner,
        record: &TunnelRecord,
    ) -> Result<Option<Vec<String>>, Refusal> {
        let code = counted(record).to_string();
        let key = CountedCode::key(owner);
        let kept = serde_dynamo::to_attribute_value(&record.kept);
        let added = self
            .dynamodb
            .update_item()
            .table_name(&self.settings.table)
            .key("pk", text(key.pk))
            .key("sk", text(key.sk))
            .update_expression("ADD codes :codes SET kept = :kept")
            // The last is for a call that the SDK makes again because its answer was
            // lost.
            .condition_expression(
                "attribute_not_exists(codes) OR size(codes) < :limit OR contains(codes, :code)",
            )
            .expression_attribute_values(":codes", AttributeValue::Ss(vec![code.clone()]))
            .expression_attribute_values(":code", text(code))
            .expression_attribute_values(":kept", kept.map_err(failed("a time"))?)
            .expression_attribute_values(":limit", number(self.settings.code_limit.get().into()))
            .return_values_on_condition_check_failure(ReturnValuesOnConditionCheckFailure::AllOld)
            .send()
            .await;
        let Err(error) = added else {
            return Ok(None);
        };
        match error.as_service_error() {
            Some(UpdateItemError::ConditionalCheckFailedException(refused)) => {
                let codes = refused.item.as_ref().and_then(|item| item.get("codes"));
                let codes = codes.and_then(|codes| codes.as_ss().ok());
                Ok(Some(codes.cloned().unwrap_or_default()))
            }
            _ => Err(failed("UpdateItem")(error)),
        }
    }

    /// Counts a code no more that will be given to nobody. When that fails too, it
    /// counts until it would have run out.
    async fn discount(&self, owner: &Owner, record: &TunnelRecord) {
        let code = counted(record).to_string();
        // Why it failed is logged, and the caller has an answer already.
        let _ = self.remove(owner, vec![code]).await;
    }

    /// Removes codes from those counted, which may be done twice.
    async fn remove(&self, owner: &Owner, codes: Vec<String>) -> Result<(), Refusal> {
        let key = CountedCode::key(owner);
        let removed = self
            .dynamodb
            .update_item()
            .table_name(&self.settings.table)
            .key("pk", text(key.pk))
            .key("sk", text(key.sk))
            .update_expression("DELETE codes :codes")
            // So that it makes no item, which nothing would remove.
            .condition_expression("attribute_exists(codes)")
            .expression_attribute_values(":codes", AttributeValue::Ss(codes))
            .send()
            .await;
        match removed {
            Err(error) if !error.as_service_error().is_some_and(is_condition) => {
                Err(failed("UpdateItem")(error))
            }
            _ => Ok(()),
        }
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
                 OR (attribute_type(kept, :time) AND code_expires <= :now) \
                 OR id = :id",
            )
            .expression_attribute_values(":time", text("N"))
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

    /// Frees a name at once, when its code will be given to nobody, and counts the code
    /// no more. When that fails too, the name is free once the code would have run out.
    async fn release(&self, owner: &Owner, record: &TunnelRecord) {
        tokio::join!(self.free(record), self.discount(owner, record));
    }

    async fn free(&self, record: &TunnelRecord) {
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
        let waits = holder.node_id().is_none();
        Refusal::NameTaken {
            name: holder.name,
            minutes: waits.then(|| left.div_ceil(60).max(1)),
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

    /// Deletes an activation that nobody can use, or will be given. One that is left
    /// when that fails runs out by itself, and a later sweep deletes it.
    async fn deactivate(&self, activation: String) {
        delete(self.ssm.clone(), activation).await;
    }

    /// Deletes activations of this deployment that ran out, also those that no record
    /// names. A device that used one keeps its node. It ends soon, and what it does not
    /// come to is the next registration's. Nothing that it fails at is the caller's.
    async fn sweep(&self) {
        if timeout(SWEEP, self.delete_expired()).await.is_err() {
            tracing::warn!("the sweep of expired activations was stopped after {SWEEP:?}");
        }
    }

    async fn delete_expired(&self) {
        let of_the_role = DescribeActivationsFilter::builder()
            .filter_key(DescribeActivationsFilterKeys::IamRole)
            .filter_values(&self.settings.node_role)
            .build();
        let mut left = SWEEP_MOST;
        // Of the node role first, which are few. The role's name changes with the
        // format of names, so then of any.
        for filter in [Some(of_the_role), None] {
            let mut pages = self
                .ssm
                .describe_activations()
                .set_filters(filter.map(|filter| vec![filter]))
                .into_paginator()
                .page_size(50)
                .send();
            while let Some(page) = pages.next().await {
                let page = match page {
                    Ok(page) => page.activation_list.unwrap_or_default(),
                    Err(error) => {
                        tracing::warn!("DescribeActivations: {}", DisplayErrorContext(error));
                        return;
                    }
                };
                let expired = page.into_iter().filter(|a| self.is_expired(a));
                let mut ids = expired.filter_map(|a| a.activation_id).peekable();
                while ids.peek().is_some() {
                    left -= self.delete_each(ids.by_ref().take(left)).await;
                    if left == 0 {
                        return;
                    }
                }
            }
        }
    }

    /// Deletes these at the same time, and returns how many are gone.
    async fn delete_each(&self, activations: impl Iterator<Item = String>) -> usize {
        let mut deletions = JoinSet::new();
        for activation in activations {
            let deletion = delete(self.ssm.clone(), activation);
            deletions.spawn(timeout(SWEEP_EACH, deletion));
        }
        let gone = deletions.join_all().await;
        gone.into_iter().filter(|gone| *gone == Ok(true)).count()
    }

    /// Whether an activation is this deployment's and can register nothing any more, as
    /// AWS says, whose word it is, and as its own date does. The tag decides whose it
    /// is: a role's name may come to be another deployment's.
    fn is_expired(&self, activation: &Activation) -> bool {
        let now = self.now().as_secs().cast_signed();
        let tagged =
            |tag: &Tag| tag.key() == DEPLOYMENT_TAG && tag.value() == self.settings.deployment;
        activation.expired()
            && activation
                .expiration_date()
                .is_some_and(|date| date.secs() <= now)
            && activation.tags().iter().any(tagged)
    }

    /// What the items of a code are kept by, until a device keeps its tunnel.
    fn kept(code_expires: Duration) -> Kept {
        Kept::Until((code_expires + KEPT_LONGER).as_secs())
    }

    fn now(&self) -> Duration {
        aws::now(&self.clock)
    }
}

/// A record's registration code, as it is counted.
fn counted(record: &TunnelRecord) -> CountedCode {
    CountedCode {
        expires: record.code_expires,
        tunnel: record.id.clone(),
    }
}

/// Deletes an activation, and returns whether it is gone.
async fn delete(ssm: aws_sdk_ssm::Client, activation: String) -> bool {
    let deleted = ssm.delete_activation().activation_id(activation);
    match deleted.send().await {
        Ok(_) => true,
        // Another call has deleted it.
        Err(error) if error.as_service_error().is_some_and(is_gone) => true,
        Err(error) => {
            tracing::warn!("DeleteActivation: {}", DisplayErrorContext(error));
            false
        }
    }
}

fn is_gone(error: &DeleteActivationError) -> bool {
    error.is_invalid_activation()
}

fn is_condition(error: &UpdateItemError) -> bool {
    error.is_conditional_check_failed_exception()
}

fn is_gone_item(error: &DeleteItemError) -> bool {
    error.is_conditional_check_failed_exception()
}

fn is_unknown(error: &DeregisterManagedInstanceError) -> bool {
    error.is_invalid_instance_id()
}

fn tag(key: &str, value: impl ToString) -> Result<Tag, Refusal> {
    let tag = Tag::builder().key(key).value(value.to_string()).build();
    tag.map_err(failed("a tag"))
}
