use std::fmt;

use crate::Response;

/// Why a request or a WebSocket failed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    /// The caller asked for something HTTP cannot carry.
    Invalid(&'static str),
    /// The peer sent something HTTP does not allow.
    Malformed(&'static str),
    /// The peer sent more than is held at once.
    TooLarge(&'static str),
    /// The peer answered a WebSocket's request with a response of its own.
    NotUpgraded(Box<Response>),
    /// The stream ended early.
    Ended,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(what) => write!(formatter, "not valid: {what}"),
            Error::Malformed(what) => write!(formatter, "the peer sent {what}"),
            Error::TooLarge(what) => write!(formatter, "the peer sent {what} that is too large"),
            Error::NotUpgraded(response) => {
                write!(
                    formatter,
                    "the peer opened no WebSocket and answered {}",
                    response.status
                )
            }
            Error::Ended => write!(formatter, "the stream ended early"),
        }
    }
}

impl std::error::Error for Error {}
