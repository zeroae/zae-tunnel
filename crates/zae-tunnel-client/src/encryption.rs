//! How a session is encrypted, as a program reads it.

use std::fmt;

use zae_tunnel_core::grant::Protocol;

/// How a session is encrypted between the client and the tunnel's agent: its encryption
/// protocol, which the broker chose from what both ends have, the agent's preference first
/// (ADR-0003-001, decision 8). A client has no setting of its own: a program that needs a
/// hybrid key exchange reads whether a session has one, and sends nothing over one that
/// has not (decision 9).
///
/// It prints as the protocol's name, with `(hybrid)` after one that has a hybrid key
/// exchange.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encryption(Protocol);

impl Encryption {
    pub(crate) fn new(protocol: Protocol) -> Encryption {
        Encryption(protocol)
    }

    /// The encryption protocol's name, as `Noise_IK_25519_ChaChaPoly_SHA256`.
    pub fn protocol(&self) -> &str {
        self.0.name()
    }

    /// Whether the protocol has a hybrid key exchange, which keeps what the session carries
    /// unreadable to someone who records it and later breaks X25519, for as long as
    /// ML-KEM holds (ADR-0003-001, decision 2).
    pub fn is_hybrid(&self) -> bool {
        self.0.is_hybrid()
    }
}

impl fmt::Display for Encryption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.protocol())?;
        if self.is_hybrid() {
            f.write_str(" (hybrid)")?;
        }
        Ok(())
    }
}
