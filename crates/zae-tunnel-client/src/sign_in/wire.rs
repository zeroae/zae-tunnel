//! Every request that `rmcp`'s sign-in makes goes through here (spec #360, decision 48;
//! `docs/research/2026-12-12-the-command-line-signs-in-through-rmcp.md`).
//!
//! It answers the SDK's request for the broker's RFC 9728 document with the document this
//! client already read and checked, or, at a 0.1.x broker, with what that broker's own
//! document said, so that the SDK learns the broker's address as `resource` exactly as
//! the broker writes it and names the one issuer the broker named. Of the rest it sends
//! only a request for metadata at the issuer's origin and a request to the token endpoint,
//! by this client's own HTTP, which follows no redirect. Anything else, such as a probe of
//! the broker's own address, a registration (RFC 7591) or an endpoint made up from the
//! broker's address, is refused unsent.
//!
//! The SDK words its errors in its own way, so what the issuer answered last is kept
//! here, and a sign-in says it in the issuer's own words.

use std::sync::{Mutex, PoisonError};

use http::{Method, Response, StatusCode};
use rmcp::transport::auth::{OAuthHttpClient, OAuthHttpClientFuture, OAuthHttpRequest};
use serde_json::json;
use url::Url;

use super::discovery::Says;
use crate::http::{Http, Unreachable};

pub(super) struct Wire {
    http: Http,
    /// The broker's RFC 9728 document, as this client read it, and where.
    document: (Url, Vec<u8>),
    /// The issuer's origin, where its metadata may be asked for.
    issuer: String,
    /// The token endpoint, once the issuer's metadata named it.
    token_endpoint: Mutex<Option<Url>>,
    /// What the token endpoint answered last, or why it did not.
    last: Mutex<Option<Answered>>,
    /// What each place of the issuer's metadata answered, in order.
    asked: Mutex<Vec<String>>,
}

/// What the token endpoint answered, its status and body, or why it did not.
pub(super) type Answered = Result<(StatusCode, Vec<u8>), Unreachable>;

impl Wire {
    pub(super) fn new(http: Http, broker: &str, says: &Says) -> Wire {
        let document = json!({
            "resource": broker,
            "authorization_servers": [says.issuer],
            "scopes_supported": says.scopes,
        });
        let at = Url::parse(&format!("{broker}{}", zae_tunnel_native::RESOURCE));
        let issuer = Url::parse(&says.issuer).map(|url| url.origin().ascii_serialization());
        Wire {
            http,
            document: (
                at.expect("a broker's URL"),
                document.to_string().into_bytes(),
            ),
            issuer: issuer.unwrap_or_default(),
            token_endpoint: Mutex::new(None),
            last: Mutex::new(None),
            asked: Mutex::new(Vec::new()),
        }
    }

    pub(super) fn set_token_endpoint(&self, endpoint: Url) {
        *lock(&self.token_endpoint) = Some(endpoint);
    }

    /// What the token endpoint answered last, or why it did not.
    pub(super) fn last(&self) -> Option<Answered> {
        lock(&self.last).take()
    }

    /// What each place of the issuer's metadata answered.
    pub(super) fn asked(&self) -> Vec<String> {
        lock(&self.asked).clone()
    }

    async fn send(&self, request: OAuthHttpRequest) -> Result<Response<Vec<u8>>, String> {
        let request = request.request;
        let url = Url::parse(&request.uri().to_string()).map_err(|error| error.to_string())?;
        let method = request.method().clone();
        if method == Method::GET && url == self.document.0 {
            let mut answer = Response::new(self.document.1.clone());
            answer.headers_mut().insert(
                http::header::CONTENT_TYPE,
                "application/json".parse().unwrap(),
            );
            return Ok(answer);
        }
        let metadata = url.origin().ascii_serialization() == self.issuer
            && url.path().contains("/.well-known/")
            && url.query().is_none();
        if method == Method::GET && metadata {
            let answer = self.http.exchange(request).await;
            let said = match &answer {
                Ok(answer) => format!("{url} answered {}", answer.status().as_u16()),
                Err(Unreachable(why)) => why.clone(),
            };
            lock(&self.asked).push(said);
            return answer.map_err(|Unreachable(why)| why);
        }
        let token = lock(&self.token_endpoint).clone();
        if method == Method::POST && token.as_ref() == Some(&url) {
            let answer = self.http.send(request).await;
            *lock(&self.last) = Some(match &answer {
                Ok(answer) => Ok((answer.status(), answer.body().clone())),
                Err(Unreachable(why)) => Err(Unreachable(why.clone())),
            });
            return answer.map_err(|Unreachable(why)| why);
        }
        Err(format!("{method} {url} is not asked by this client"))
    }
}

impl OAuthHttpClient for Wire {
    fn execute(&self, request: OAuthHttpRequest) -> OAuthHttpClientFuture<'_> {
        Box::pin(async move {
            self.send(request)
                .await
                .map_err(|why| Box::new(Unreachable(why)) as _)
        })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
