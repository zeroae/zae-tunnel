//! Claim names selected by the operator for one external issuer's access tokens.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct OidcClaims {
    pub subject: String,
    pub client: String,
    pub token_kind: String,
    pub access_value: String,
}

impl OidcClaims {
    pub fn valid(&self) -> bool {
        let names = [&self.subject, &self.client, &self.token_kind];
        names.iter().all(|name| {
            !name.is_empty()
                && name.len() <= 64
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && !matches!(
                    name.as_str(),
                    "iss" | "aud" | "scope" | "exp" | "nbf" | "iat"
                )
        }) && self.subject != self.client
            && self.subject != self.token_kind
            && self.client != self.token_kind
            && !self.access_value.is_empty()
            && self.access_value.bytes().all(|b| b.is_ascii_graphic())
    }

    /// Gateway supplies strings in its verified JWT context. A canonical UUID has
    /// a single spelling and cannot also be a stringified JSON number or object.
    pub fn subject<'a>(
        &self,
        claim: impl Fn(&str) -> Option<&'a str>,
        client: &str,
    ) -> Option<&'a str> {
        if !self.valid()
            || claim(&self.client)? != client
            || claim(&self.token_kind)? != self.access_value
        {
            return None;
        }
        let id = claim(&self.subject)?;
        let uuid = id.len() == 36
            && id.bytes().enumerate().all(|(i, b)| match i {
                8 | 13 | 18 | 23 => b == b'-',
                _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
            })
            && id != "00000000-0000-0000-0000-000000000000";
        uuid.then_some(id)
    }
}
