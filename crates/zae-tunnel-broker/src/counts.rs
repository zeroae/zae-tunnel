//! The items that sessions are counted in, for the caps ([`SessionCounts`]).

use std::collections::HashMap;

use aws_sdk_dynamodb::{
    operation::update_item::UpdateItemError,
    types::{AttributeValue, ReturnValuesOnConditionCheckFailure},
};
use zae_tunnel_types::{CountedSession, Key, SessionCounts};

use crate::{
    answer::Refusal,
    aws::{failed, number, text},
};

/// The sets of an item, by their names, as they were when a session found one full.
pub(crate) type Sets = HashMap<&'static str, Vec<String>>;

/// The items of a deployment's table.
#[derive(Debug)]
pub(crate) struct Counts {
    table: String,
    dynamodb: aws_sdk_dynamodb::Client,
}

impl Counts {
    pub(crate) fn new(table: String, dynamodb: aws_sdk_dynamodb::Client) -> Counts {
        Counts { table, dynamodb }
    }

    /// Adds a session to each of an item's sets, in one write on a condition, so that
    /// sessions at the same time cannot pass a limit. When a set has as many as its limit,
    /// it adds to none and returns them all.
    pub(crate) async fn add(
        &self,
        key: Key,
        sets: &[(&'static str, u32)],
        session: &str,
    ) -> Result<Option<Sets>, Refusal> {
        let mut added = self
            .dynamodb
            .update_item()
            .table_name(&self.table)
            .key("pk", text(key.pk))
            .key("sk", text(key.sk))
            .expression_attribute_values(":session", AttributeValue::Ss(vec![session.into()]))
            .expression_attribute_values(":one", text(session))
            .expression_attribute_values(":kept", text(SessionCounts::KEPT))
            .return_values_on_condition_check_failure(ReturnValuesOnConditionCheckFailure::AllOld);
        let mut adds = Vec::new();
        let mut conditions = Vec::new();
        for (index, (set, limit)) in sets.iter().enumerate() {
            adds.push(format!("{set} :session"));
            // The last is for a call that the SDK makes again because its answer was lost.
            conditions.push(format!(
                "(attribute_not_exists({set}) OR size({set}) < :limit{index} OR \
                 contains({set}, :one))"
            ));
            added = added
                .expression_attribute_values(format!(":limit{index}"), number((*limit).into()));
        }
        let added = added
            .update_expression(format!("ADD {} SET kept = :kept", adds.join(", ")))
            .condition_expression(conditions.join(" AND "))
            .send()
            .await;
        let Err(error) = added else {
            return Ok(None);
        };
        match error.as_service_error() {
            Some(UpdateItemError::ConditionalCheckFailedException(refused)) => {
                let item = refused.item.clone().unwrap_or_default();
                let members = |set: &str| {
                    let members = item.get(set).and_then(|set| set.as_ss().ok());
                    members.cloned().unwrap_or_default()
                };
                Ok(Some(
                    sets.iter().map(|(set, _)| (*set, members(set))).collect(),
                ))
            }
            _ => Err(failed("UpdateItem")(error)),
        }
    }

    /// Removes sessions from some of an item's sets, which may be done twice.
    pub(crate) async fn remove(
        &self,
        key: Key,
        sets: &[&str],
        sessions: Vec<String>,
    ) -> Result<(), Refusal> {
        let deletes: Vec<_> = sets.iter().map(|set| format!("{set} :sessions")).collect();
        let removed = self
            .dynamodb
            .update_item()
            .table_name(&self.table)
            .key("pk", text(key.pk))
            .key("sk", text(key.sk))
            .update_expression(format!("DELETE {}", deletes.join(", ")))
            // So that it makes no item, which nothing would remove.
            .condition_expression("attribute_exists(pk)")
            .expression_attribute_values(":sessions", AttributeValue::Ss(sessions))
            .send()
            .await;
        match removed {
            Err(error) if !error.as_service_error().is_some_and(is_condition) => {
                Err(failed("UpdateItem")(error))
            }
            _ => Ok(()),
        }
    }
}

/// For how long a start counts.
const DAY: u64 = 24 * 60 * 60;

/// What there is of room among starts.
pub(crate) enum Room {
    /// There is room.
    Left,
    /// There is once these, which count no more, are removed.
    Made(Vec<String>),
    /// There is in so many seconds.
    After(u64),
}

/// The room among these starts for another, with this limit, at this time. A start counts
/// for a day from when it was asked for: no window starts anew, so none has twice as many
/// on its two sides.
pub(crate) fn room(starts: &[String], limit: u32, now: u64) -> Room {
    if starts.len() < limit as usize {
        return Room::Left;
    }
    let started = |start: &String| CountedSession::read(start).map_or(0, |s| s.started);
    let (mut counted, out): (Vec<_>, Vec<_>) = starts
        .iter()
        .cloned()
        .partition(|start| started(start) + DAY > now);
    if !out.is_empty() {
        return Room::Made(out);
    }
    counted.sort_by_key(started);
    // There are more than the limit once it was lowered.
    let first = &counted[counted.len() - limit as usize];
    Room::After((started(first) + DAY).saturating_sub(now).max(1))
}

fn is_condition(error: &UpdateItemError) -> bool {
    error.is_conditional_check_failed_exception()
}
