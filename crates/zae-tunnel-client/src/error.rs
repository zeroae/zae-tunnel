use std::fmt;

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
}

impl Error {
    /// The error's name.
    pub fn name(&self) -> &'static str {
        match self {
            Error::SignInNeeded(_) => "sign-in needed",
            Error::BrokerUnreachable(_) => "broker unreachable",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Error::SignInNeeded(reason) | Error::BrokerUnreachable(reason)) = self;
        write!(f, "{}: {reason}", self.name())
    }
}

impl std::error::Error for Error {}
