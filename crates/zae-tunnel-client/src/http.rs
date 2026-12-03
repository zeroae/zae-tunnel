//! One HTTPS request at a time, to the broker or to the authorization server.

use std::{fmt, sync::Arc, time::Duration};

use http::{Request, Response};
use reqwest::redirect;
use rustls::ClientConfig;
use rustls_platform_verifier::BuilderVerifierExt;

use crate::Error;

/// More than any answer we ask for.
const LARGEST_ANSWER: usize = 1 << 20;

pub(crate) struct Http(reqwest::Client);

/// Why there is no answer. It says nothing of what was sent.
#[derive(Debug)]
pub(crate) struct Unreachable(String);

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
    pub(crate) fn new() -> Result<Http, Error> {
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
    #[cfg(feature = "sign-in")]
    pub(crate) async fn get(&self, url: &str) -> Result<Vec<u8>, Unreachable> {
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

    /// Sends a request to a server whose answer says nothing to act on when it cannot
    /// do its part.
    #[cfg(feature = "sign-in")]
    pub(crate) async fn send(
        &self,
        request: Request<Vec<u8>>,
    ) -> Result<Response<Vec<u8>>, Unreachable> {
        let host = request.uri().authority().map(ToString::to_string);
        let answer = self.exchange(request).await?;
        let status = answer.status();
        if status.is_server_error() || status == http::StatusCode::TOO_MANY_REQUESTS {
            let host = host.unwrap_or_default();
            return Err(Unreachable(format!("{host} answered {}", status.as_u16())));
        }
        Ok(answer)
    }

    /// Sends a request, and returns the answer whatever its status.
    pub(crate) async fn exchange(
        &self,
        request: Request<Vec<u8>>,
    ) -> Result<Response<Vec<u8>>, Unreachable> {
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
        let mut body = Vec::new();
        while let Some(part) = answer.chunk().await.map_err(failed)? {
            if body.len() + part.len() > LARGEST_ANSWER {
                return Err(Unreachable(format!("{host} answered too much")));
            }
            body.extend_from_slice(&part);
        }
        let mut whole = Response::new(body);
        *whole.status_mut() = status;
        *whole.headers_mut() = std::mem::take(answer.headers_mut());
        Ok(whole)
    }
}
