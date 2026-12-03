use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

/// The name of a tunnel, unique among its owner's: up to 63 lower case letters and
/// digits, with single hyphens between them.
///
/// So it is one label of a domain name, and two names never differ by case alone.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TunnelName(String);

/// Why a text is not a tunnel's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAName;

impl TunnelName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Whether a text is up to 63 lower case letters and digits, with single hyphens between
/// them.
pub(crate) fn is_name(text: &str) -> bool {
    let word = |word: &str| {
        !word.is_empty()
            && word
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    };
    text.len() <= 63 && text.split('-').all(word)
}

impl TryFrom<String> for TunnelName {
    type Error = NotAName;

    fn try_from(name: String) -> Result<TunnelName, NotAName> {
        match is_name(&name) {
            true => Ok(TunnelName(name)),
            false => Err(NotAName),
        }
    }
}

impl FromStr for TunnelName {
    type Err = NotAName;

    fn from_str(name: &str) -> Result<TunnelName, NotAName> {
        name.to_owned().try_into()
    }
}

impl From<TunnelName> for String {
    fn from(name: TunnelName) -> String {
        name.0
    }
}

impl fmt::Display for TunnelName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Display for NotAName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "a tunnel's name is up to 63 lower case letters and digits, with single hyphens \
             between them",
        )
    }
}

impl std::error::Error for NotAName {}
