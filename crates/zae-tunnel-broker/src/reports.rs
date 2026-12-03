//! What the agents of tunnels report.

use aws_sdk_ssm::types::{InstanceInformation, InstanceInformationStringFilter};
use aws_types::SdkConfig;
use zae_tunnel_types::{Kept, Reported, TunnelRecord, TunnelReport};

use crate::{
    Settings,
    answer::Refusal,
    aws::{failed, text},
    caller::Node,
    tunnels::is_condition,
};

/// The reports of a deployment.
#[derive(Debug)]
pub(crate) struct Reports {
    settings: Settings,
    dynamodb: aws_sdk_dynamodb::Client,
    ssm: aws_sdk_ssm::Client,
}

impl Reports {
    pub(crate) fn new(config: &SdkConfig, settings: Settings) -> Reports {
        Reports {
            settings,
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
        if !self.registered(node, &record).await? {
            return Err(Refusal::NotYourTunnel);
        }
        let public_key = serde_dynamo::to_attribute_value(report.public_key);
        let protocols = serde_dynamo::to_attribute_value(&report.protocols);
        let written = self
            .dynamodb
            .update_item()
            .table_name(&self.settings.table)
            .key("pk", text(record.key.pk))
            .key("sk", text(record.key.sk))
            .update_expression("SET kept = :node, public_key = :key, protocols = :protocols")
            // It may be another's since it was read.
            .condition_expression("id = :id AND (kept = :node OR attribute_type(kept, :time))")
            .expression_attribute_values(":id", text(record.id))
            .expression_attribute_values(":time", text("N"))
            .expression_attribute_values(":node", text(node.id()))
            .expression_attribute_values(":key", public_key.map_err(failed("a key"))?)
            .expression_attribute_values(":protocols", protocols.map_err(failed("protocols"))?)
            .send()
            .await;
        match written {
            Ok(_) => Ok(Reported {
                lowest_agent_version: self.settings.lowest_agent_version.clone(),
            }),
            Err(error) if error.as_service_error().is_some_and(is_condition) => {
                Err(Refusal::NotYourTunnel)
            }
            Err(error) => Err(failed("UpdateItem")(error)),
        }
    }

    /// Whether a node is the one that registered a tunnel. The record says so once it
    /// has a node. Before that AWS does: a registration code is of an activation that
    /// registers one machine, and AWS says which activation a node registered with. The
    /// tags of a node would show less, since a tunnel's owner and name are also those of
    /// an earlier tunnel of that name, and people of the account can change a tag.
    async fn registered(&self, node: &Node, record: &TunnelRecord) -> Result<bool, Refusal> {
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
