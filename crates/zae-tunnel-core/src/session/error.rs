use std::fmt;

/// Why a session ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    /// AWS closed the session's channel, with the words that are here.
    ChannelClosed(String),
    /// The handshake failed, for the reason that is here.
    HandshakeFailed(String),
    /// The handshake was not complete in time.
    HandshakeTimedOut,
    /// The driver said that the session is gone.
    Lost,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // AWS closes the channel of a session that ended in AWS: one that somebody
            // terminated, as the broker does each of a tunnel it removes, with no words
            // (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 10), or whose
            // agent ended it (fact 9).
            Error::ChannelClosed(output) if output.is_empty() => {
                write!(formatter, "the session was terminated in AWS")
            }
            Error::ChannelClosed(output) => {
                write!(formatter, "the session was terminated in AWS: {output}")
            }
            Error::HandshakeFailed(reason) => write!(formatter, "the handshake failed: {reason}"),
            Error::HandshakeTimedOut => write!(formatter, "the handshake took too long"),
            Error::Lost => write!(formatter, "the session is gone"),
        }
    }
}

impl std::error::Error for Error {}
