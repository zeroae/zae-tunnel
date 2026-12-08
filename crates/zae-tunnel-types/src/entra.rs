//! The Entra v2 resource and its one public client (docs/reference/construct.md).
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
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
    /// The delegated permission for a canonical HTTPS broker origin (ADR 0005).
    pub fn permission(origin: &str) -> String {
        if let Some(host) = origin.strip_prefix("https://") {
            let permission = format!("broker.{host}");
            if permission.len() <= 64 {
                return permission;
            }
        }
        // API Gateway route scopes are at most 64 characters. Preserve all 256 bits.
        let hash = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(origin.as_bytes()));
        format!("broker_{hash}")
    }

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

    pub fn end_session_endpoint(&self) -> String {
        format!("{}/oauth2/v2.0/logout", self.authority())
    }

    pub fn jwks_uri(&self) -> String {
        format!("{}/discovery/v2.0/keys", self.authority())
    }

    pub fn scope(&self, origin: &str) -> String {
        format!("api://{}/{}", self.api_id, Self::permission(origin))
    }

    /// Request profile for tid and oid, and offline_access for renewal (Microsoft's
    /// access-token claims reference, linked in docs/reference/construct.md).
    pub fn request_scopes(&self, origin: &str) -> [String; 4] {
        [
            self.scope(origin),
            "openid".into(),
            "profile".into(),
            "offline_access".into(),
        ]
    }

    /// The user in a signed delegated access token. API Gateway or the native client
    /// verifies the signature and time claims before calling this.
    pub fn owner<'a>(
        &self,
        origin: &str,
        claim: impl Fn(&str) -> Option<&'a str>,
    ) -> Option<Owner> {
        if self.api_id == self.client_id
            || claim("iss")? != self.issuer()
            || claim("ver")? != "2.0"
            || claim("tid")? != self.tenant_id.to_string()
            || claim("aud")? != self.api_id.to_string()
            || claim("azp")? != self.client_id.to_string()
            || claim("idtyp") == Some("app")
        {
            return None;
        }
        // The bearer must confer no API permission beyond the origin it is sent to.
        let permission = Self::permission(origin);
        let mut api_scopes = claim("scp")?
            .split_ascii_whitespace()
            .filter(|s| !matches!(*s, "openid" | "profile" | "offline_access"));
        if api_scopes.next() != Some(permission.as_str()) || api_scopes.next().is_some() {
            return None;
        }
        let oid = claim("oid")?.parse().ok()?;
        Some(Owner::entra(self.tenant_id, oid))
    }
}
