//! GitHub's setup ping (#423). This endpoint has no role in sign-in or admission.
//! See https://docs.github.com/en/webhooks/using-webhooks/validating-webhook-deliveries.

use crate::page;
use aws_sdk_ssm::{Client, types::ParameterType};
use http::{HeaderMap, StatusCode};
use ring::hmac;

pub(crate) const PATH: &str = "/github/webhook";

pub(crate) fn parameter(client_secret_parameter: &str) -> String {
    format!("{client_secret_parameter}-webhook")
}

pub(crate) struct Webhook {
    pub ssm: Client,
    pub parameter: String,
}

fn single<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let first = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(first)
}

fn signature(headers: &HeaderMap) -> Option<[u8; 32]> {
    let value = single(headers, "x-hub-signature-256")?.strip_prefix("sha256=")?;
    let mut tag = [0; 32];
    hex::decode_to_slice(value, &mut tag).ok()?;
    Some(tag)
}

impl Webhook {
    // GitHub can send its first ping before the browser returns with the manifest
    // code. Read only on a ping, so a missing secret never stops normal sign-in
    // and redelivery can succeed as soon as the parameter has been written.
    async fn key(&self) -> Option<hmac::Key> {
        let read = self
            .ssm
            .get_parameter()
            .name(&self.parameter)
            .with_decryption(true)
            .send()
            .await
            .ok()?;
        let parameter = read.parameter?;
        if parameter.r#type != Some(ParameterType::SecureString) {
            return None;
        }
        let secret = parameter.value.filter(|secret| !secret.is_empty())?;
        Some(hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()))
    }

    pub async fn ping(
        &self,
        request: &lambda_http::Request,
    ) -> lambda_http::Response<lambda_http::Body> {
        if single(request.headers(), "x-github-event") != Some("ping") {
            return page(StatusCode::NOT_FOUND, "Not found.");
        }
        let denied = || page(StatusCode::UNAUTHORIZED, "Invalid signature.");
        let Some(tag) = signature(request.headers()) else {
            return denied();
        };
        let Some(key) = self.key().await else {
            return page(
                StatusCode::SERVICE_UNAVAILABLE,
                "Webhook secret unavailable.",
            );
        };
        // The event name is not signed. Never perform an action on the strength of it.
        if hmac::verify(&key, request.body().as_ref(), &tag).is_err() {
            return denied();
        }
        let mut answer = lambda_http::Response::new(lambda_http::Body::Empty);
        *answer.status_mut() = StatusCode::NO_CONTENT;
        answer
    }
}
