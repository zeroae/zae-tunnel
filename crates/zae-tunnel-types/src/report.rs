use std::time::Duration;

use serde::{Deserialize, Serialize};
use zae_tunnel_grant::{Protocol, PublicKey};

use crate::{Answered, Asked, Services, TunnelId, asked::readable};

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
    /// The services that the device has, all of them.
    pub services: Services,
    /// When it was sent, in milliseconds since 1970 by the device's clock. Of two reports of
    /// a tunnel the later has more, so one that comes late does not take the place of a
    /// newer one.
    pub sent: u64,
    /// The device's answers to what the broker handed it of its owner's, each by its id.
    /// It answers each again until the broker hands it no more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answered: Vec<Answered>,
}

const AHEAD_MILLIS: u64 = 15 * 60 * 1000;

impl TunnelReport {
    /// How far a device's clock may be ahead of the broker's, which refuses a report that was
    /// sent later than that. API Gateway takes no signature of more than 5 minutes ahead.
    pub const AHEAD: Duration = Duration::from_millis(AHEAD_MILLIS);

    /// When a report is sent, at this time by the device's clock, where `last` is when the one
    /// before it was. It is later, also where the clock was set back a little. One that is
    /// so far ahead that the broker took nothing of then does not count.
    pub fn date(last: Option<u64>, now: u64) -> u64 {
        let latest = now.saturating_add(AHEAD_MILLIS);
        match last {
            Some(last) if last < latest => now.max(last + 1),
            _ => now,
        }
    }
}

/// What the broker answers a report that it has recorded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reported {
    /// The lowest version of the agent that the deployment accepts, as `0.1.0`. It is a
    /// version of zae-tunnel, and not the one in AWS's numbering that an agent tells
    /// AWS.
    pub lowest_agent_version: String,
    /// Every URL of the broker, which the device keeps in place of those it knew, so that
    /// it knows the tunnel under an address added since it registered (ADR-0001-006, decision
    /// 2). A broker's first releases named none.
    #[serde(default)]
    pub addresses: Vec<String>,
    /// What the tunnel's owner asked of its services from elsewhere that the device has
    /// not answered, the earliest first. Each is in every answer until the device answers it.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "readable"
    )]
    pub asked: Vec<Asked>,
}
