use std::fmt;

/// Why a call failed. All but [`Error::NoStream`], [`Error::Finished`] and
/// [`Error::TooManyStreams`] say that the connection is over.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The stream is over, or was never open.
    NoStream,
    /// This end finished the stream, so it takes no more to send.
    Finished,
    /// The connection has as many streams open as this end lets it have.
    TooManyStreams,
    /// This end went away.
    Closed,
    /// The peer went away.
    GoAway(GoAway),
    /// The peer sent something yamux does not allow.
    Violation(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoStream => write!(formatter, "the stream is not open"),
            Error::Finished => write!(formatter, "the stream was finished"),
            Error::TooManyStreams => write!(formatter, "too many streams are open"),
            Error::Closed => write!(formatter, "the connection was closed"),
            Error::GoAway(code) => write!(formatter, "the peer went away: {code:?}"),
            Error::Violation(what) => write!(formatter, "the peer sent {what}"),
        }
    }
}

impl std::error::Error for Error {}

/// The code of a go-away (the specification's "Session termination").
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GoAway {
    Normal,
    ProtocolError,
    InternalError,
    Unknown(u32),
}

impl GoAway {
    pub(super) fn read(code: u32) -> GoAway {
        match code {
            0 => GoAway::Normal,
            1 => GoAway::ProtocolError,
            2 => GoAway::InternalError,
            code => GoAway::Unknown(code),
        }
    }

    pub(super) fn code(self) -> u32 {
        match self {
            GoAway::Normal => 0,
            GoAway::ProtocolError => 1,
            GoAway::InternalError => 2,
            GoAway::Unknown(code) => code,
        }
    }
}
