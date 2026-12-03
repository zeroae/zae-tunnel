use serde::{Deserialize, Serialize};
use zae_tunnel_grant::{Protocol, PublicKey};

use crate::TunnelId;

/// What a tunnel's agent reports of it to the broker, signed with the AWS identity of
/// the tunnel's managed node.
///
/// The id says which tunnel it is, and proves nothing: the broker takes a report only
/// from the node that registered the tunnel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelReport {
    pub tunnel: TunnelId,
    /// The public half of the tunnel's encryption key.
    pub public_key: PublicKey,
    /// What the agent can encrypt a session with, the best first.
    pub protocols: Vec<Protocol>,
}

/// What the broker answers a report that it has recorded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reported {
    /// The lowest version of the agent that the deployment accepts, as `0.1.0`. It is a
    /// version of zae-tunnel, and not the one in AWS's numbering that an agent tells
    /// AWS.
    pub lowest_agent_version: String,
}
