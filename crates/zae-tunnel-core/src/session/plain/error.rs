use std::fmt;

use crate::session;

/// Why a plain session ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    /// The session under it ended.
    Session(session::Error),
    /// The client ended it.
    Terminated,
    /// Nothing came from the other end for as long as smux waits.
    TimedOut,
    /// The other end sent something smux does not allow.
    Violation(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Session(error) => write!(formatter, "{error}"),
            Error::Terminated => write!(formatter, "the client ended the session"),
            Error::TimedOut => write!(formatter, "nothing came from the other end"),
            Error::Violation(what) => write!(formatter, "the other end sent {what}"),
        }
    }
}

impl std::error::Error for Error {}
