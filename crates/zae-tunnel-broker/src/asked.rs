//! What a tunnel's owner asks of its services from elsewhere, which the broker keeps on the
//! tunnel's record and hands to the tunnel's agent, and the device's answers (ADR-0001-002,
//! decision 10; spec #151, decisions 21 and 22).
//!
//! The broker takes a request from the tunnel's owner, signed in, alone, and decides
//! nothing of its target: it does not know what the device allows. It refuses any setting
//! of plain access, which is made at the device alone, and the device refuses it too.

use aws_sdk_dynamodb::operation::update_item::UpdateItemError;
use aws_types::SdkConfig;
use tokio::time::timeout;
use uuid::Uuid;
use zae_tunnel_types::{Answered, Asked, AskedOf, Change, Owner, TunnelName, TunnelRecord};

use crate::{
    Settings,
    answer::{Cap, Offline, Refusal},
    aws::{OPERATION, failed, number, text},
    tunnels::Tunnels,
};

/// How long an owner past the cap is asked to wait: about as long as a device that is
/// online takes to answer.
const WAIT: u64 = 60;

/// What the owners of a deployment's tunnels asked of them.
#[derive(Debug)]
pub(crate) struct AskedOfTunnels {
    settings: Settings,
    dynamodb: aws_sdk_dynamodb::Client,
}

impl AskedOfTunnels {
    pub(crate) fn new(config: &SdkConfig, settings: Settings) -> AskedOfTunnels {
        AskedOfTunnels {
            settings,
            dynamodb: aws_sdk_dynamodb::Client::new(config),
        }
    }

    /// Keeps a change that the owner asks of their tunnel of this name, which a device
    /// has registered, for its agent to be handed. A tunnel keeps [`Asked::MOST`]: one
    /// that is answered makes room, the earliest first, and past that many unanswered the
    /// owner is refused.
    pub(crate) async fn ask(
        &self,
        tunnels: &Tunnels,
        owner: &Owner,
        name: TunnelName,
        change: Change,
    ) -> Result<AskedOf, Refusal> {
        let asked = Asked {
            id: Uuid::new_v4().to_string(),
            change,
            plain_access: None,
            answer: None,
        };
        let kept = timeout(OPERATION, async {
            loop {
                let record = tunnels.owned(owner, &name).await?;
                let record = record.ok_or_else(|| Refusal::NoSuchTunnel(name.clone()))?;
                if record.removed {
                    return Err(Refusal::NoSuchTunnel(name.clone()));
                }
                if record.node_id().is_none() {
                    let offline = Offline::NeverReported;
                    return Err(Refusal::TunnelOffline(name.clone(), offline));
                }
                let mut all = record.asked.clone();
                if all.len() >= Asked::MOST {
                    let answered = all.iter().position(|it| it.answer.is_some());
                    let Some(answered) = answered else {
                        let tunnel = name.clone();
                        return Err(Refusal::CapReached {
                            cap: Cap::Asked { tunnel },
                            wait: WAIT,
                        });
                    };
                    all.remove(answered);
                }
                all.push(asked.clone());
                if self.write(&record, &all).await? {
                    return Ok(());
                }
            }
        });
        kept.await.unwrap_or_else(|_| {
            tracing::error!("a request was not kept within {OPERATION:?}");
            Err(Refusal::Unavailable)
        })?;
        Ok(AskedOf {
            tunnel: name,
            asked,
        })
    }

    /// Records the device's answers to what its tunnel's owner asked, and returns what is
    /// left for it to answer, the earliest first. An answer to what was not asked, or was
    /// answered already, changes nothing.
    pub(crate) async fn answer(
        &self,
        tunnels: &Tunnels,
        record: TunnelRecord,
        answered: Vec<Answered>,
    ) -> Result<Vec<Asked>, Refusal> {
        let left = timeout(OPERATION, async {
            let mut record = record;
            loop {
                let mut all = record.asked.clone();
                let mut changed = false;
                for Answered { id, answer } in &answered {
                    let asked = all.iter_mut().find(|it| it.id == *id);
                    if let Some(asked) = asked.filter(|it| it.answer.is_none()) {
                        asked.answer = Some(answer.clone());
                        changed = true;
                    }
                }
                if !changed || self.write(&record, &all).await? {
                    return Ok(unanswered(all));
                }
                let read = tunnels.read(record.key.clone()).await?;
                match read {
                    Some(read) if read.id == record.id && !read.removed => record = read,
                    // It is gone, and so is what was asked of it.
                    _ => return Ok(Vec::new()),
                }
            }
        });
        left.await.unwrap_or_else(|_| {
            tracing::error!("the answers were not recorded within {OPERATION:?}");
            Err(Refusal::Unavailable)
        })
    }

    /// Writes what is asked of a tunnel, if nobody has since it was read, and says whether
    /// it did.
    async fn write(&self, record: &TunnelRecord, all: &[Asked]) -> Result<bool, Refusal> {
        let asked = serde_dynamo::to_attribute_value(all).map_err(failed("a request"))?;
        let unchanged = match record.asked_version {
            0 => "attribute_not_exists(asked_version)",
            _ => "asked_version = :version",
        };
        let mut update = self
            .dynamodb
            .update_item()
            .table_name(&self.settings.table)
            .key("pk", text(&record.key.pk))
            .key("sk", text(&record.key.sk))
            .update_expression("SET asked = :asked, asked_version = :next")
            .condition_expression(format!(
                "id = :id AND attribute_not_exists(removed) AND {unchanged}"
            ))
            .expression_attribute_values(":id", text(&record.id))
            .expression_attribute_values(":asked", asked)
            .expression_attribute_values(":next", number(record.asked_version + 1));
        if record.asked_version != 0 {
            update = update.expression_attribute_values(":version", number(record.asked_version));
        }
        match update.send().await {
            Ok(_) => Ok(true),
            Err(error) if error.as_service_error().is_some_and(is_condition) => Ok(false),
            Err(error) => Err(failed("UpdateItem")(error)),
        }
    }
}

/// What the device has not answered.
pub(crate) fn unanswered(all: Vec<Asked>) -> Vec<Asked> {
    all.into_iter().filter(|it| it.answer.is_none()).collect()
}

fn is_condition(error: &UpdateItemError) -> bool {
    error.is_conditional_check_failed_exception()
}
