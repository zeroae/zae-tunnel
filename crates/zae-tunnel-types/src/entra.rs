//! The Entra v2 resource and its one public client (docs/reference/construct.md).
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Owner;

/// Operator-provisioned registrations, bound to one broker origin by the client.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Entra {
    pub tenant_id: Uuid,
    pub api_id: Uuid,
    pub client_id: Uuid,
}

impl Entra {
    pub const SCOPE: &str = "broker";

    fn authority(&self) -> String {
        format!("https://login.microsoftonline.com/{}", self.tenant_id)
    }

    pub fn issuer(&self) -> String {
        format!("{}/v2.0", self.authority())
    }

    pub fn authorization_endpoint(&self) -> String {
        format!("{}/oauth2/v2.0/authorize", self.authority())
    }

    pub fn token_endpoint(&self) -> String {
        format!("{}/oauth2/v2.0/token", self.authority())
    }

    pub fn jwks_uri(&self) -> String {
        format!("{}/discovery/v2.0/keys", self.authority())
    }

    pub fn scope(&self) -> String {
        format!("api://{}/{}", self.api_id, Self::SCOPE)
    }

    /// Request profile for tid and oid, and offline_access for renewal (Microsoft's
    /// access-token claims reference, linked in docs/reference/construct.md).
    pub fn request_scopes(&self) -> [String; 4] {
        [
            self.scope(),
            "openid".into(),
            "profile".into(),
            "offline_access".into(),
        ]
    }

    /// The user in a signed delegated access token. API Gateway or the native client
    /// verifies the signature and time claims before calling this.
    pub fn owner<'a>(&self, claim: impl Fn(&str) -> Option<&'a str>) -> Option<Owner> {
        if self.api_id == self.client_id
            || claim("iss")? != self.issuer()
            || claim("ver")? != "2.0"
            || claim("tid")? != self.tenant_id.to_string()
            || claim("aud")? != self.api_id.to_string()
            || claim("azp")? != self.client_id.to_string()
            || claim("idtyp") == Some("app")
            || !claim("scp")?.split(' ').any(|s| s == Self::SCOPE)
        {
            return None;
        }
        let oid = claim("oid")?.parse().ok()?;
        Some(Owner::entra(self.tenant_id, oid))
    }
}
