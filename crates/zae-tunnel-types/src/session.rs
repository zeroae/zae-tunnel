use std::fmt;

use serde::{Deserialize, Serialize};
use zae_tunnel_grant::{Protocol, PublicKey};

use crate::{MappingName, TunnelName};

/// A mapping of one of the caller's tunnels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub tunnel: TunnelName,
    /// The mapping's name.
    pub mapping: MappingName,
}

/// What a client asks the broker for a session with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRequest {
    #[serde(flatten)]
    pub target: Target,
    /// The key the client made for this session.
    pub client_key: PublicKey,
    /// What the client can encrypt the session with.
    pub protocols: Vec<Protocol>,
}

/// A session the broker started, and all that the client needs to open it.
///
/// Its token opens the session's stream, so it is a secret. What opens the session is
/// in neither `Display` nor what `Debug` prints.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartedSession {
    pub session: SessionId,
    /// The address of the session's WebSocket.
    pub stream_url: String,
    pub token: String,
    /// The signed grant, which names what encrypts the session.
    pub grant: String,
    /// The tunnel's key.
    pub tunnel_key: PublicKey,
}

impl fmt::Debug for StartedSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StartedSession")
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

/// What a client asks the broker for a further grant with, within a session it has.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantRequest {
    pub session: SessionId,
    /// The name of a mapping of the session's tunnel.
    pub mapping: MappingName,
}

/// A further grant. It is in no `Debug` print, as that of a started session is not.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FurtherGrant {
    /// The signed grant.
    pub grant: String,
}

impl fmt::Debug for FurtherGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FurtherGrant").finish_non_exhaustive()
    }
}

/// What a client asks the broker to resume a session with, and to terminate one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownSession {
    pub session: SessionId,
}

/// What opens a session's stream again. It is in no `Debug` print, as that of a started
/// session is not.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumedSession {
    /// The address of the session's WebSocket, which may be another than before.
    pub stream_url: String,
    pub token: String,
}

impl fmt::Debug for ResumedSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResumedSession").finish_non_exhaustive()
    }
}

/// What the broker calls a session.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(String);

impl SessionId {
    pub fn new(id: impl Into<String>) -> SessionId {
        SessionId(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
