use std::fmt;

/// Why a session ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    /// The service closed the session's channel, with the words that are here.
    ChannelClosed(String),
    /// The handshake failed, for the reason that is here.
    HandshakeFailed(String),
    /// The handshake was not complete in time.
    HandshakeTimedOut,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::ChannelClosed(output) => write!(formatter, "the channel was closed: {output}"),
            Error::HandshakeFailed(reason) => write!(formatter, "the handshake failed: {reason}"),
            Error::HandshakeTimedOut => write!(formatter, "the handshake took too long"),
        }
    }
}

impl std::error::Error for Error {}
