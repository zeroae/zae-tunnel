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

/// The longest subject that names a person, in bytes (spec #360, decision 6).
const LONGEST_SUBJECT: usize = 255;

/// A person whose access token API Gateway has verified.
pub(crate) struct Caller {
    pub(crate) owner: Owner,
}

impl Caller {
    /// The caller, from nothing that the caller sends. API Gateway has checked the
    /// token's issuer, that it is for one of the broker's addresses and that it carries
    /// the scope of one. Whom it was given to, and what for, is asked nowhere (spec #360,
    /// decision 5): an issuer's access token need name neither. The owner is the one its
    /// subject names, as release 0.1.0 named it.
    pub(crate) fn of(request: &Request) -> Result<Caller, Refusal> {
        let context = gateway(request).ok_or(Refusal::SignInNeeded)?;
        let token = context.authorizer.as_ref().and_then(|a| a.jwt.as_ref());
        let subject = token.and_then(|token| token.claims.get("sub"));
        match subject {
            Some(id) if !id.is_empty() && id.len() <= LONGEST_SUBJECT => Ok(Caller {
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
