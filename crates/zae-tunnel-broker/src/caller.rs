//! Who calls, as API Gateway verified it.

use lambda_http::{
    Request, RequestExt, aws_lambda_events::apigw::ApiGatewayV2httpRequestContext,
    request::RequestContext::ApiGatewayV2,
};
use zae_tunnel_types::Owner;

use crate::{Authentication, answer::Refusal};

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

/// An owner authenticated by this deployment's configured authorizer.
pub(crate) struct Caller {
    pub(crate) owner: Owner,
    pub(crate) iam_arn: Option<String>,
}

impl Caller {
    pub(crate) fn of(
        request: &Request,
        mode: &Authentication,
        node_identity: &str,
    ) -> Result<Caller, Refusal> {
        let context = gateway(request).ok_or(Refusal::SignInNeeded)?;
        match mode {
            Authentication::Iam { .. } => Self::iam(context, node_identity),
            Authentication::Cognito { client_id, .. } => Self::cognito(context, client_id),
        }
    }

    fn iam(context: &ApiGatewayV2httpRequestContext, node_identity: &str) -> Result<Self, Refusal> {
        let iam = context
            .authorizer
            .as_ref()
            .and_then(|a| a.iam.as_ref())
            .ok_or(Refusal::IamNeeded)?;
        let account = iam
            .account_id
            .as_deref()
            .filter(|id| {
                Some(*id) == context.account_id.as_deref()
                    && id.len() == 12
                    && id.bytes().all(|b| b.is_ascii_digit())
            })
            .ok_or(Refusal::IamNeeded)?;
        let arn = iam.user_arn.as_deref().ok_or(Refusal::IamNeeded)?;
        let id = iam.user_id.as_deref().ok_or(Refusal::IamNeeded)?;
        let fields: Vec<_> = arn.splitn(6, ':').collect();
        let accepted = match fields.as_slice() {
            ["arn", _, "iam", "", a, user] if *a == account => {
                user.starts_with("user/") && id.starts_with("AIDA") && !id.contains(':')
            }
            ["arn", _, "sts", "", a, role] if *a == account && !arn.starts_with(node_identity) => {
                role.strip_prefix("assumed-role/")
                    .and_then(|r| r.split_once('/'))
                    .zip(id.split_once(':'))
                    .is_some_and(|((role, session), (role_id, name))| {
                        !role.is_empty()
                            && !session.is_empty()
                            && session == name
                            && role_id.starts_with("AROA")
                    })
            }
            _ => false,
        };
        accepted
            .then(|| Caller {
                owner: Owner::iam(account, id),
                iam_arn: Some(arn.to_owned()),
            })
            .ok_or(Refusal::IamNeeded)
    }

    // API Gateway checked the token's audience. The client ID and token use are
    // checked here as well (ADR 0005).
    fn cognito(context: &ApiGatewayV2httpRequestContext, client_id: &str) -> Result<Self, Refusal> {
        let token = context.authorizer.as_ref().and_then(|a| a.jwt.as_ref());
        let claim = |name| token.and_then(|token| token.claims.get(name));
        let ours = claim("client_id").is_some_and(|id| id == client_id)
            && claim("token_use").is_some_and(|access| access == "access");
        let id = claim("sub").filter(|_| ours);
        match id {
            Some(id) if !id.is_empty() => Ok(Caller {
                owner: Owner::user(id),
                iam_arn: None,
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
