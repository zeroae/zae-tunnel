//! Who calls, as API Gateway verified it.

use lambda_http::{
    Request, RequestExt, aws_lambda_events::apigw::ApiGatewayV2httpRequestContext,
    request::RequestContext::ApiGatewayV2,
};
use zae_tunnel_types::Owner;

use crate::answer::Refusal;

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

/// A person whose access token API Gateway has verified, and where they called.
pub(crate) struct Caller {
    pub(crate) owner: Owner,
    /// The broker's URL, as the caller knows it.
    pub(crate) broker: String,
}

impl Caller {
    /// The caller, from nothing that the caller sends. API Gateway has checked whom the
    /// token is for, and not whom it was given to: it looks at that only in a token
    /// that names no audience.
    pub(crate) fn of(request: &Request, client_id: &str) -> Result<Caller, Refusal> {
        let context = gateway(request).ok_or(Refusal::SignInNeeded)?;
        let token = context.authorizer.as_ref().and_then(|a| a.jwt.as_ref());
        let claim = |name| token.and_then(|token| token.claims.get(name));
        let ours = claim("client_id").is_some_and(|id| id == client_id)
            && claim("token_use").is_some_and(|access| access == "access");
        let id = claim("sub").filter(|_| ours);
        match (id, address(request)) {
            (Some(id), Some(broker)) if !id.is_empty() => Ok(Caller {
                owner: Owner::user(id),
                broker,
            }),
            _ => Err(Refusal::SignInNeeded),
        }
    }
}
