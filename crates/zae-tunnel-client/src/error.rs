use std::{fmt, io, time::Duration};

use zae_tunnel_core::grant::Refusal;

/// The errors of every client, under the same names in every language. Each holds
/// its reason, in words for a person; none holds a token.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// Nobody is signed in, or the sign-in no longer holds.
    SignInNeeded(String),
    /// The broker, or the authorization server it names, cannot be reached or
    /// answers something else than it should, or takes no client of this version.
    BrokerUnreachable(String),
    /// The sign-out on this machine is not all of it: the refresh token may still hold,
    /// or the file is still there.
    SignOutIncomplete(String),
    /// The person already uses the name for a tunnel.
    NameTaken(String),
    /// The name is not one a tunnel can have.
    InvalidName(String),
    /// The deployment gives the person no more of something for now.
    CapReached {
        reason: String,
        /// How long to wait before asking again, as the broker said it.
        retry_after: Duration,
    },
    /// AWS starts no more sessions in the account for now, as it limits how many start
    /// each second. It is not the deployment's cap.
    Busy(String),
    /// The tunnel's agent is not running, or does not answer.
    TunnelOffline(String),
    /// The person has no such service of such a tunnel, or no such tunnel, as far as the
    /// broker knows.
    NoSuchService(String),
    /// The tunnel's agent refuses the client, or a stream of its, for this reason.
    Refused(Refusal),
    /// This machine does not give a listener the port, or the address, it is to have.
    PortUnavailable(String),
    /// The session has as many streams open as it can.
    TooManyStreams(String),
    /// The session that carried the stream is over, or was before there was one.
    SessionLost(String),
}

impl Error {
    /// The error's name.
    pub fn name(&self) -> &'static str {
        match self {
            Error::SignInNeeded(_) => "sign-in needed",
            Error::BrokerUnreachable(_) => "broker unreachable",
            Error::SignOutIncomplete(_) => "sign-out incomplete",
            Error::NameTaken(_) => "name taken",
            Error::InvalidName(_) => "invalid name",
            Error::CapReached { .. } => "cap reached",
            Error::Busy(_) => "busy",
            Error::TunnelOffline(_) => "tunnel offline",
            Error::NoSuchService(_) => "no such service",
            Error::Refused(_) => "refused",
            Error::PortUnavailable(_) => "port unavailable",
            Error::TooManyStreams(_) => "too many streams",
            Error::SessionLost(_) => "session lost",
        }
    }

    /// The error that one of a [`Stream`](crate::Stream)'s has inside.
    pub fn of(error: &io::Error) -> Option<&Error> {
        error.get_ref()?.downcast_ref()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason: &dyn fmt::Display = match self {
            Error::SignInNeeded(reason)
            | Error::BrokerUnreachable(reason)
            | Error::SignOutIncomplete(reason)
            | Error::NameTaken(reason)
            | Error::InvalidName(reason)
            | Error::CapReached { reason, .. }
            | Error::Busy(reason)
            | Error::TunnelOffline(reason)
            | Error::NoSuchService(reason)
            | Error::PortUnavailable(reason)
            | Error::TooManyStreams(reason)
            | Error::SessionLost(reason) => reason,
            Error::Refused(reason) => reason,
        };
        write!(f, "{}: {reason}", self.name())?;
        if *self == Error::Refused(Refusal::ProtocolUnsupported) {
            write!(f, ": {UNSHARED}")?;
        }
        Ok(())
    }
}

/// Which end to update, where the client and the tunnel's agent share no encryption
/// protocol. A client offers each that it has, and has the first, which every agent has
/// spoken since the first release and stops speaking only where its tunnel requires another
/// (ADR-0003-001, decisions 9 and 11). So the tunnel requires one that the client lacks.
const UNSHARED: &str = "the tunnel requires an encryption protocol that this client does not \
                        have: update this client";

impl std::error::Error for Error {}

/// The words of another server's error, for a person to read. What RFC 6749 does not
/// allow in them is left out.
pub(crate) fn words(error: &str, description: Option<&str>) -> String {
    let allowed = |text: &str| -> String {
        let allowed = |c: &char| matches!(c, ' '..='~') && !matches!(c, '"' | '\\');
        text.chars().filter(allowed).take(200).collect()
    };
    match description {
        Some(description) => format!("{}: {}", allowed(error), allowed(description)),
        None => allowed(error),
    }
}
