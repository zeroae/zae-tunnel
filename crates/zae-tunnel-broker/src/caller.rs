//! Who calls, as API Gateway verified it.

use lambda_http::{
    Request, RequestExt, aws_lambda_events::apigw::ApiGatewayV2httpRequestContext,
    request::RequestContext::ApiGatewayV2,
};
use zae_tunnel_types::Owner;

use crate::{SignIn, answer::Refusal};
use sha2::{Digest, Sha256};

/// The URL the broker was asked at, as API Gateway says and no header does.
pub(crate) fn address(request: &Request) -> Option<String> {
    let domain = gateway(request)?.domain_name.as_ref()?;
    Some(format!("https://{}", domain.to_ascii_lowercase()))
}

fn gateway(request: &Request) -> Option<&ApiGatewayV2httpRequestContext> {
    match request.request_context_ref() {
        Some(ApiGatewayV2(context)) => Some(context),
        _ => None,
    }
}

/// A person whose access token API Gateway has verified.
pub(crate) struct Caller {
    pub(crate) owner: Owner,
}

impl Caller {
    /// The caller, from nothing that the caller sends. API Gateway has checked whom the
    /// token is for, and not whom it was given to: it looks at that only in a token
    /// that names no audience.
    pub(crate) fn of(request: &Request, settings: &SignIn) -> Result<Caller, Refusal> {
        let context = gateway(request).ok_or(Refusal::SignInNeeded)?;
        let token = context.authorizer.as_ref().and_then(|a| a.jwt.as_ref());
        let claim = |name: &str| token.and_then(|token| token.claims.get(name));
        if let crate::Provider::Oidc(mapping) = &settings.provider {
            let claim = |name: &str| claim(name).map(String::as_str);
            // API Gateway checks expiration. Require the claim even for a provider
            // whose other JWTs can omit it.
            if claim("exp").and_then(|s| s.parse::<u64>().ok()).is_none()
                || claim("iss") != Some(settings.issuer.as_str())
                || !settings
                    .addresses
                    .iter()
                    .any(|url| Some(url.as_str()) == claim("aud"))
                || !claim("scope").is_some_and(|s| s.split(' ').any(|s| s == settings.scope))
            {
                return Err(Refusal::SignInNeeded);
            }
            let subject = mapping
                .subject(claim, &settings.client_id)
                .ok_or(Refusal::SignInNeeded)?;
            // The same subject in a new realm or in a different claim is a different owner.
            let mut hash = Sha256::new();
            for part in [&settings.issuer, &mapping.subject, subject] {
                hash.update(part.as_bytes());
                hash.update([0]);
            }
            return Ok(Caller {
                owner: Owner::oidc(&hash.finalize().into()),
            });
        }
        let ours = claim("client_id").is_some_and(|id| id == &settings.client_id)
            && claim("token_use").is_some_and(|access| access == "access");
        let id = claim("sub").filter(|_| ours);
        match id {
            Some(id) if !id.is_empty() => Ok(Caller {
                owner: Owner::user(id),
            }),
            _ => Err(Refusal::SignInNeeded),
        }
    }
}

/// The digits of a managed node's id, after `mi-`.
const NODE_DIGITS: usize = 17;

/// A managed node whose signature API Gateway has verified.
pub(crate) struct Node(String);

impl Node {
    /// The node, from nothing that the caller sends. API Gateway has checked that
    /// somebody of the account's signed the call who may make it, and an account's own
    /// people may make any. So it is a node only if it signed as the node role, in the
    /// session that AWS's service gave the node.
    pub(crate) fn of(request: &Request, identity: &str) -> Result<Node, Refusal> {
        let authorizer = gateway(request).and_then(|context| context.authorizer.as_ref());
        let signer = authorizer.and_then(|authorizer| authorizer.iam.as_ref());
        let arn = signer.and_then(|signer| signer.user_arn.as_deref());
        match arn.and_then(|arn| arn.strip_prefix(identity)) {
            Some(id) if is_node(id) => Ok(Node(id.to_owned())),
            _ => Err(Refusal::NotANode),
        }
    }

    /// Its id.
    pub(crate) fn id(&self) -> &str {
        &self.0
    }
}

/// Whether it is the id of a device that registered, and not of an EC2 instance.
fn is_node(id: &str) -> bool {
    let digit = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    id.strip_prefix("mi-")
        .is_some_and(|digits| digits.len() == NODE_DIGITS && digits.bytes().all(digit))
}
