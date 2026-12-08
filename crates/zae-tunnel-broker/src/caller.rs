//! Who calls, as API Gateway verified it.

use lambda_http::{
    Request, RequestExt, aws_lambda_events::apigw::ApiGatewayV2httpRequestContext,
    request::RequestContext::ApiGatewayV2,
};
use zae_tunnel_types::Owner;

use crate::{Provider, answer::Refusal};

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
    pub(crate) fn of(request: &Request, provider: &Provider) -> Result<Caller, Refusal> {
        let context = gateway(request).ok_or(Refusal::SignInNeeded)?;
        let token = context.authorizer.as_ref().and_then(|a| a.jwt.as_ref());
        let claim = |name: &str| token.and_then(|token| token.claims.get(name));
        let owner = match provider {
            Provider::Entra {
                registration: entra,
                ..
            } => entra.owner(&address(request).ok_or(Refusal::SignInNeeded)?, |name| {
                claim(name).map(String::as_str)
            }),
            Provider::Cognito { client_id, .. } => {
                let ours = claim("client_id") == Some(client_id)
                    && claim("token_use").is_some_and(|value| value == "access");
                claim("sub")
                    .filter(|id| ours && !id.is_empty())
                    .map(|id| Owner::user(id))
            }
        };
        Ok(Caller {
            owner: owner.ok_or(Refusal::SignInNeeded)?,
        })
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
