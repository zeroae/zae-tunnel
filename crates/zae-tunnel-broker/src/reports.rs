//! What the agents of tunnels report.

use std::time::Duration;

use aws_sdk_dynamodb::{
    operation::update_item::UpdateItemError, types::ReturnValuesOnConditionCheckFailure,
};
use aws_sdk_ssm::types::{InstanceInformation, InstanceInformationStringFilter};
use aws_smithy_async::time::SharedTimeSource;
use aws_types::SdkConfig;
use zae_tunnel_types::{Kept, Reported, TunnelRecord, TunnelReport};

use crate::{
    Settings,
    answer::Refusal,
    aws::{self, failed, number, text},
    caller::Node,
};

/// The reports of a deployment.
#[derive(Debug)]
pub(crate) struct Reports {
    settings: Settings,
    clock: SharedTimeSource,
    dynamodb: aws_sdk_dynamodb::Client,
    ssm: aws_sdk_ssm::Client,
}

impl Reports {
    pub(crate) fn new(config: &SdkConfig, settings: Settings) -> Reports {
        Reports {
            settings,
            clock: config.time_source().unwrap_or_default(),
            dynamodb: aws_sdk_dynamodb::Client::new(config),
            ssm: aws_sdk_ssm::Client::new(config),
        }
    }

    /// Records what a node reports of the tunnel that has this record, if the tunnel is
    /// the node's.
    pub(crate) async fn take(
        &self,
        node: &Node,
        record: TunnelRecord,
        report: TunnelReport,
    ) -> Result<Reported, Refusal> {
        if record.removed || !self.registered(node, &record).await? {
            return Err(Refusal::NotYourTunnel);
        }
        let ahead = Duration::from_millis(report.sent).saturating_sub(aws::now(&self.clock));
        if ahead > TunnelReport::AHEAD {
            let why = "`sent` is ahead of the broker's clock: set the clock of the tunnel's device"
                .into();
            return Err(Refusal::InvalidRequest(why));
        }
        let id = record.id;
        let public_key = serde_dynamo::to_attribute_value(report.public_key);
        let protocols = serde_dynamo::to_attribute_value(&report.protocols);
        let services = serde_dynamo::to_attribute_value(&report.services);
        let written = self
            .dynamodb
            .update_item()
            .table_name(&self.settings.table)
            .key("pk", text(record.key.pk))
            .key("sk", text(record.key.sk))
            .update_expression(
                "SET kept = :node, public_key = :key, protocols = :protocols, \
                 services = :services, reported = :sent",
            )
            // It may be another's since it was read, and a newer report may be there. One
            // as new is this one, of a call that the SDK makes again because its answer
            // was lost.
            .condition_expression(
                "id = :id AND (kept = :node OR attribute_type(kept, :time)) \
                 AND (attribute_not_exists(reported) OR reported <= :sent) \
                 AND attribute_not_exists(removed)",
            )
            .expression_attribute_values(":id", text(&id))
            .expression_attribute_values(":time", text("N"))
            .expression_attribute_values(":node", text(node.id()))
            .expression_attribute_values(":key", public_key.map_err(failed("a key"))?)
            .expression_attribute_values(":protocols", protocols.map_err(failed("protocols"))?)
            .expression_attribute_values(":services", services.map_err(failed("services"))?)
            .expression_attribute_values(":sent", number(report.sent))
            .return_values_on_condition_check_failure(ReturnValuesOnConditionCheckFailure::AllOld)
            .send()
            .await;
        let error = match written {
            Ok(_) => {
                return Ok(Reported {
                    lowest_agent_version: self.settings.lowest_agent_version.clone(),
                    // The broker's own, which the handler knows.
                    addresses: Vec::new(),
                    // What the owner asked, which the handler hands on.
                    asked: Vec::new(),
                });
            }
            Err(error) => error,
        };
        match error.as_service_error() {
            Some(UpdateItemError::ConditionalCheckFailedException(refused)) => {
                let there = refused.item.clone().unwrap_or_default();
                let there = serde_dynamo::from_item::<_, TunnelRecord>(there);
                let outdated = there.is_ok_and(|there| {
                    there.id == id
                        && there.node_id().is_none_or(|other| other == node.id())
                        && !there.removed
                });
                Err(match outdated {
                    true => Refusal::ReportOutdated,
                    false => Refusal::NotYourTunnel,
                })
            }
            _ => Err(failed("UpdateItem")(error)),
        }
    }

    /// Whether a node is the one that registered a tunnel. The record says so once it
    /// has a node. Before that AWS does: a registration code is of an activation that
    /// registers one machine, and AWS says which activation a node registered with. The
    /// tags of a node would show less, since a tunnel's owner and name are also those of
    /// an earlier tunnel of that name, and people of the account can change a tag.
    pub(crate) async fn registered(
        &self,
        node: &Node,
        record: &TunnelRecord,
    ) -> Result<bool, Refusal> {
        if let Kept::For(other) = &record.kept {
            return Ok(other == node.id());
        }
        let activation = self.listed(node).await?.activation_id;
        Ok(activation.is_some() && activation == record.activation_id)
    }

    /// What AWS says of a node.
    async fn listed(&self, node: &Node) -> Result<InstanceInformation, Refusal> {
        let itself = InstanceInformationStringFilter::builder()
            .key("InstanceIds")
            .values(node.id())
            .build()
            .map_err(failed("a filter"))?;
        let listed = self
            .ssm
            .describe_instance_information()
            .filters(itself)
            .send()
            .await
            .map_err(failed("DescribeInstanceInformation"))?;
        let listed = listed.instance_information_list.unwrap_or_default();
        let mut listed = listed.into_iter();
        let listed = listed.find(|listed| listed.instance_id() == Some(node.id()));
        listed.ok_or(Refusal::NodeUnknown)
    }
}
