//! Who calls, as API Gateway verified it.

use lambda_http::{
    Request, RequestExt,
    request::{RequestContext, RequestContext::ApiGatewayV2},
};
use zae_tunnel_types::Owner;

use crate::answer::Refusal;

/// A person whose access token API Gateway has verified, and where they called.
pub(crate) struct Caller {
    pub(crate) owner: Owner,
    /// The broker's URL, as the caller knows it.
    pub(crate) broker: String,
}

impl Caller {
    /// The caller, from nothing that the caller sends.
    pub(crate) fn of(request: &Request) -> Result<Caller, Refusal> {
        let context: Option<&RequestContext> = request.request_context_ref();
        let Some(ApiGatewayV2(context)) = context else {
            return Err(Refusal::SignInNeeded);
        };
        let token = context.authorizer.as_ref().and_then(|a| a.jwt.as_ref());
        let id = token.and_then(|token| token.claims.get("sub"));
        match (id, &context.domain_name) {
            (Some(id), Some(domain)) if !id.is_empty() => Ok(Caller {
                owner: Owner::user(id),
                broker: format!("https://{domain}"),
            }),
            _ => Err(Refusal::SignInNeeded),
        }
    }
}
