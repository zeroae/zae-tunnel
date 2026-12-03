use std::{fmt, time::Duration};

/// The errors of every client, under the same names in every language. Each holds
/// its reason, in words for a person; none holds a token.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// Nobody is signed in, or the sign-in no longer holds.
    SignInNeeded(String),
    /// The broker, or the authorization server it names, cannot be reached or
    /// answers something else than it should.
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
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Error::SignInNeeded(reason)
        | Error::BrokerUnreachable(reason)
        | Error::SignOutIncomplete(reason)
        | Error::NameTaken(reason)
        | Error::InvalidName(reason)
        | Error::CapReached { reason, .. }) = self;
        write!(f, "{}: {reason}", self.name())
    }
}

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
