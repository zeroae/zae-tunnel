use std::fmt;

use zae_tunnel_native::Unreachable;

/// Why a call to AWS's service, or to a broker, gave nothing. It is in words for a person, and none of
/// them is a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no answer, or one that says to come back.
    Unreachable(String),
    /// AWS or the broker refuses the call.
    Refused {
        /// Its name for the reason, where it gave one.
        kind: String,
        message: String,
    },
    /// AWS or the broker answers something else than it should.
    Unexpected(String),
}

impl Error {
    /// Whether it is a refusal of this kind, in these words.
    pub(crate) fn says(&self, refused: &str, words: &str) -> bool {
        matches!(self, Error::Refused { kind, message } if kind == refused && message == words)
    }

    /// It in words, where `who` is what was asked.
    pub(crate) fn by(&self, who: &str) -> String {
        match self {
            Error::Unreachable(reason) => format!("{who} cannot be reached: {reason}"),
            Error::Refused { kind, message } => format!("{who} refuses: {kind}: {message}"),
            Error::Unexpected(reason) => format!("{who} answers as it should not: {reason}"),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.by("AWS"))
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
