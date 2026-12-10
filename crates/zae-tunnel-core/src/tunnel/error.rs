use std::fmt;

use crate::{
    grant::{Fault, Refusal},
    session, yamux,
};

/// Why a channel ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    /// The session under it ended.
    Session(session::Error),
    /// The channel was not open in time.
    TimedOut,
    /// The key that a further grant names did not come in time.
    KeysTimedOut,
    /// The client's grant cannot be read, or is for a protocol that it does not
    /// support.
    UnusableGrant,
    /// The agent's core refused a client that the broker vouched for, and said why.
    Refused(Refusal),
    /// The agent's core closed without a word. The reason is for the device's own log.
    Stranger(Stranger),
    /// The other end sent what this channel cannot read.
    Unreadable,
    /// The handshake asked for more random bytes than this end's core drew for it: the
    /// core's own mistake, and never the other end's.
    TooFewRandomBytes,
    /// The other end sent something the tunnel layer does not allow.
    Violation(&'static str),
    /// The agent's tunnel accepts the session's encryption protocol no more, as after its
    /// device required the hybrid key exchange.
    NotAccepted,
    /// One of the ends ended it, as [`Tunnel::close`](super::Tunnel::close) does.
    Closed,
    /// The streams of the channel are over.
    Streams(yamux::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Session(error) => write!(formatter, "{error}"),
            Error::TimedOut => write!(formatter, "the channel took too long to open"),
            Error::KeysTimedOut => write!(formatter, "the key of a grant did not come in time"),
            Error::UnusableGrant => write!(formatter, "a grant that cannot be used"),
            Error::Refused(reason) => write!(formatter, "refused: {reason}"),
            Error::Stranger(why) => write!(formatter, "not a client the broker vouched for: {why}"),
            Error::Unreadable => write!(formatter, "a message that cannot be read"),
            Error::TooFewRandomBytes => {
                write!(
                    formatter,
                    "the handshake asked for more random bytes than were drawn"
                )
            }
            Error::Violation(what) => write!(formatter, "the other end sent {what}"),
            Error::NotAccepted => write!(
                formatter,
                "its tunnel accepts the session's encryption protocol no more"
            ),
            Error::Closed => write!(formatter, "the session was ended"),
            Error::Streams(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for Error {}

/// Why a client is a stranger to an agent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stranger {
    /// Its first message is not one that was encrypted for the tunnel.
    FirstMessage,
    /// It did not wait for the answer to its first message.
    TooSoon,
    /// Its grant is not the broker's.
    Grant(Fault),
    /// Its grant names the key of another client.
    AnotherKey,
    /// Its grant is for another tunnel.
    AnotherTunnel,
    /// Its grant names an encryption protocol other than the one its handshake is in: a
    /// client of ours builds its handshake for the one its grant names.
    AnotherProtocol,
    /// It sent what does not show that it holds the key its grant names.
    Unconfirmed,
}

impl fmt::Display for Stranger {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stranger::FirstMessage => write!(formatter, "a first message not for this tunnel"),
            Stranger::TooSoon => write!(formatter, "it did not wait for an answer"),
            Stranger::Unconfirmed => write!(formatter, "it does not hold the grant's key"),
            Stranger::Grant(fault) => {
                write!(formatter, "a grant that is not the broker's: {fault}")
            }
            Stranger::AnotherKey => write!(formatter, "a grant for another key"),
            Stranger::AnotherTunnel => write!(formatter, "a grant for another tunnel"),
            Stranger::AnotherProtocol => {
                write!(formatter, "a grant for another encryption protocol")
            }
        }
    }
}

/// Why a call failed, which changed nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CallError {
    /// The channel is not open, or has ended.
    NoChannel,
    /// The stream is over, or was never open.
    NoStream,
    /// This end finished the stream, so it takes no more to send.
    Finished,
    /// This end has as many streams open as it may.
    TooManyStreams,
    /// Only the client's core does this.
    NotTheClient,
    /// Only the agent's core does this.
    NotTheAgent,
    /// A service's name is 255 bytes at most.
    ServiceName,
    /// The grant cannot be read or sent, or is for a protocol that the client does
    /// not support.
    UnusableGrant,
    /// The agent said that it takes no further grants.
    Unsupported,
    /// Too many further grants wait to go out, or to be answered, or the session
    /// holds grants for as many services as it may.
    TooManyGrants,
}

impl From<yamux::Error> for CallError {
    fn from(error: yamux::Error) -> CallError {
        match error {
            yamux::Error::NoStream => CallError::NoStream,
            yamux::Error::Finished => CallError::Finished,
            yamux::Error::TooManyStreams => CallError::TooManyStreams,
            yamux::Error::Closed | yamux::Error::GoAway(_) | yamux::Error::Violation(_) => {
                CallError::NoChannel
            }
        }
    }
}

impl fmt::Display for CallError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let why = match self {
            CallError::NoChannel => "the channel is not open",
            CallError::NoStream => "the stream is not open",
            CallError::Finished => "the stream was finished",
            CallError::TooManyStreams => "too many streams are open",
            CallError::NotTheClient => "only a client does this",
            CallError::NotTheAgent => "only an agent does this",
            CallError::ServiceName => "the name of a service is too long",
            CallError::UnusableGrant => "a grant that cannot be used",
            CallError::Unsupported => "the agent takes no further grants",
            CallError::TooManyGrants => "too many further grants",
        };
        formatter.write_str(why)
    }
}

impl std::error::Error for CallError {}
