use std::fmt;

use zae_tunnel_native::Unreachable;

/// Why a call to AWS's service gave nothing. It is in words for a person, and none of
/// them is a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no answer, or one that says to come back.
    Unreachable(String),
    /// The service refuses the call.
    Refused {
        /// The service's name for the reason, where it gave one.
        kind: String,
        message: String,
    },
    /// The service answers something else than it should.
    Unexpected(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unreachable(reason) => write!(f, "AWS cannot be reached: {reason}"),
            Error::Refused { kind, message } => write!(f, "AWS refuses: {kind}: {message}"),
            Error::Unexpected(reason) => write!(f, "AWS answers as it should not: {reason}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<Unreachable> for Error {
    fn from(Unreachable(reason): Unreachable) -> Error {
        Error::Unreachable(words(&reason))
    }
}

/// Another server's words, for a person to read: nothing in them controls a terminal
/// or begins another line, and they end.
pub(crate) fn words(text: &str) -> String {
    let allowed = |c: &char| matches!(c, ' '..='~');
    text.chars().filter(allowed).take(300).collect()
}
