//! Who calls, as API Gateway verified it.

use lambda_http::{
    Request, RequestExt, aws_lambda_events::apigw::ApiGatewayV2httpRequestContext,
    request::RequestContext::ApiGatewayV2,
};
use sha2::{Digest, Sha256};
use zae_tunnel_types::Owner;

use crate::{Issuer, Kind, OutsideIssuer, answer::Refusal};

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
pub const LONGEST_SUBJECT: usize = 255;

/// The claim that names a person, unless the deployment names another for an issuer
/// outside it (spec #360, decision 6). The construct's own pool has no setting for it.
const SUBJECT_CLAIM: &str = "sub";

/// A person whose access token API Gateway has verified.
pub(crate) struct Caller {
    pub(crate) owner: Owner,
    /// Who the owner is, where their name does not say: at an issuer outside the
    /// deployment.
    pub(crate) named: Option<Named>,
}

/// A person as an issuer outside the deployment names them.
pub(crate) struct Named {
    pub(crate) issuer: String,
    pub(crate) claim: String,
    pub(crate) subject: String,
}

impl Caller {
    /// The caller, from nothing that the caller sends. API Gateway has checked the
    /// token's issuer, that it is for one of the broker's addresses and that it carries
    /// the scope of one. Whom it was given to, and what for, is asked nowhere (spec #360,
    /// decision 5): an issuer's access token need name neither.
    ///
    /// API Gateway hands on each claim as a string, whatever the token holds, and an
    /// event with a claim that is not one is no request at all, so a subject here is a
    /// string. One that is empty or longer than 255 bytes names nobody.
    pub(crate) fn of(request: &Request, issuer: &Issuer) -> Result<Caller, Refusal> {
        let context = gateway(request).ok_or(Refusal::SignInNeeded)?;
        let claim = match &issuer.0 {
            Kind::OwnPool(_) => SUBJECT_CLAIM,
            Kind::Outside(outside) => outside.subject_claim.as_deref().unwrap_or(SUBJECT_CLAIM),
        };
        let token = context.authorizer.as_ref().and_then(|a| a.jwt.as_ref());
        let subject = token.and_then(|token| token.claims.get(claim));
        let subject = subject.filter(|id| !id.is_empty() && id.len() <= LONGEST_SUBJECT);
        let subject = subject.ok_or(Refusal::SignInNeeded)?;
        Ok(match &issuer.0 {
            // As release 0.1.0 named it, so that its records stay the same person's.
            Kind::OwnPool(_) => Caller {
                owner: Owner::user(subject),
                named: None,
            },
            Kind::Outside(outside) => Caller {
                owner: Owner::user(&digest(outside, claim, subject)),
                named: Some(Named {
                    issuer: outside.issuer.clone(),
                    claim: claim.to_owned(),
                    subject: subject.clone(),
                }),
            },
        })
    }
}

/// What names a subject of an issuer outside the deployment as an owner: `sha256.` and
/// the lowercase hexadecimal SHA-256 of the issuer, the claim's name and the subject,
/// each after its length in bytes as 8 bytes, high byte first, so that no two of them
/// run into each other (spec #360, decision 6).
fn digest(outside: &OutsideIssuer, claim: &str, subject: &str) -> String {
    let mut digest = Sha256::new();
    for part in [outside.issuer.as_str(), claim, subject] {
        let length = u64::try_from(part.len()).expect("no part is that long");
        digest.update(length.to_be_bytes());
        digest.update(part.as_bytes());
    }
    let hex: String = digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("sha256.{hex}")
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
