//! One HTTPS request at a time, to the broker or to the authorization server.

use std::{fmt, sync::Arc, time::Duration};

use futures_util::{FutureExt, future::BoxFuture};
use oauth2::{AsyncHttpClient, HttpRequest, HttpResponse};
use reqwest::redirect;
use rustls::ClientConfig;
use rustls_platform_verifier::BuilderVerifierExt;

use crate::Error;

/// More than any answer we ask for.
const LARGEST_ANSWER: usize = 1 << 20;

pub(super) struct Http(reqwest::Client);

/// Why there is no answer. It says nothing of what was sent.
#[derive(Debug)]
pub(super) struct Unreachable(String);

impl fmt::Display for Unreachable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unreachable {}

impl From<Unreachable> for Error {
    fn from(Unreachable(reason): Unreachable) -> Error {
        Error::BrokerUnreachable(reason)
    }
}

impl Http {
    pub(super) fn new() -> Result<Http, Error> {
        let no_tls = |error: String| Error::BrokerUnreachable(format!("no TLS: {error}"));
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .and_then(|config| config.with_platform_verifier())
            .map_err(|error| no_tls(error.to_string()))?
            .with_no_client_auth();
        let client = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            // A redirect could lead a token anywhere.
            .redirect(redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .user_agent(concat!("zae-tunnel/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| no_tls(error.to_string()))?;
        Ok(Http(client))
    }

    /// Asks for a JSON document.
    pub(super) async fn get(&self, url: &str) -> Result<Vec<u8>, Unreachable> {
        let request = http::Request::get(url).body(Vec::new());
        let request = request.map_err(|error| Unreachable(format!("{url}: {error}")))?;
        let answer = self.send(request).await?;
        if answer.status() != http::StatusCode::OK {
            return Err(Unreachable(format!(
                "{url} answered {}",
                answer.status().as_u16()
            )));
        }
        Ok(answer.into_body())
    }

    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, Unreachable> {
        let host = request.uri().authority().map(ToString::to_string);
        let host = host.unwrap_or_default();
        let failed = |error: reqwest::Error| {
            // The first cause says what went wrong; the rest says in which layer.
            let mut cause: &dyn std::error::Error = &error;
            while let Some(deeper) = cause.source() {
                cause = deeper;
            }
            Unreachable(format!("{host}: {cause}"))
        };
        let request = reqwest::Request::try_from(request).map_err(failed)?;
        let mut answer = self.0.execute(request).await.map_err(failed)?;
        let status = answer.status();
        if status.is_server_error() || status == http::StatusCode::TOO_MANY_REQUESTS {
            return Err(Unreachable(format!("{host} answered {}", status.as_u16())));
        }
        let mut body = Vec::new();
        while let Some(part) = answer.chunk().await.map_err(failed)? {
            if body.len() + part.len() > LARGEST_ANSWER {
                return Err(Unreachable(format!("{host} answered too much")));
            }
            body.extend_from_slice(&part);
        }
        let mut whole = HttpResponse::new(body);
        *whole.status_mut() = status;
        *whole.headers_mut() = std::mem::take(answer.headers_mut());
        Ok(whole)
    }
}

impl<'c> AsyncHttpClient<'c> for Http {
    type Error = Unreachable;
    type Future = BoxFuture<'c, Result<HttpResponse, Unreachable>>;

    fn call(&'c self, request: HttpRequest) -> Self::Future {
        self.send(request).boxed()
    }
}
