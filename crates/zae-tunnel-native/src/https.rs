//! One HTTPS request at a time.

use std::{fmt, sync::Arc, time::Duration};

use http::{Request, Response};
use reqwest::redirect;
use rustls::ClientConfig;
use rustls_platform_verifier::BuilderVerifierExt;

/// More than any answer we ask for.
const LARGEST_ANSWER: usize = 1 << 20;

/// How long a request may take, from the first byte to the last of its answer.
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct Http(reqwest::Client);

/// Why there is no answer. It says nothing of what was sent.
#[derive(Debug)]
pub struct Unreachable(pub String);

impl fmt::Display for Unreachable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unreachable {}

impl Http {
    /// A client that calls itself by this name.
    pub fn new(user_agent: &str) -> Result<Http, Unreachable> {
        let no_tls = |error: String| Unreachable(format!("no TLS: {error}"));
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
            .connect_timeout(TIMEOUT)
            .user_agent(user_agent)
            .build()
            .map_err(|error| no_tls(error.to_string()))?;
        Ok(Http(client))
    }

    /// Sends a request, and returns the answer whatever its status.
    pub async fn exchange(
        &self,
        request: Request<Vec<u8>>,
    ) -> Result<Response<Vec<u8>>, Unreachable> {
        let host = host(&request);
        let failed = |error| failed(&host, &error);
        let mut request = reqwest::Request::try_from(request).map_err(failed)?;
        *request.timeout_mut() = Some(TIMEOUT);
        let mut answer = self.0.execute(request).await.map_err(failed)?;
        let mut whole = Response::new(());
        *whole.status_mut() = answer.status();
        *whole.headers_mut() = std::mem::take(answer.headers_mut());
        let body = body(answer, &host).await?;
        Ok(whole.map(|()| body))
    }

    /// Sends a request whose answer may be another protocol on the same connection.
    /// Nothing limits how long its answer takes.
    pub async fn upgrade(
        &self,
        request: Request<Vec<u8>>,
    ) -> Result<reqwest::Response, Unreachable> {
        let host = host(&request);
        let failed = |error| failed(&host, &error);
        let request = reqwest::Request::try_from(request).map_err(failed)?;
        self.0.execute(request).await.map_err(failed)
    }
}

/// The whole of an answer's body.
async fn body(mut answer: reqwest::Response, host: &str) -> Result<Vec<u8>, Unreachable> {
    let mut body = Vec::new();
    while let Some(part) = answer.chunk().await.map_err(|error| failed(host, &error))? {
        if body.len() + part.len() > LARGEST_ANSWER {
            return Err(Unreachable(format!("{host} answered too much")));
        }
        body.extend_from_slice(&part);
    }
    Ok(body)
}

fn host(request: &Request<Vec<u8>>) -> String {
    let host = request.uri().authority().map(ToString::to_string);
    host.unwrap_or_default()
}

fn failed(host: &str, error: &reqwest::Error) -> Unreachable {
    // The first cause says what went wrong; the rest says in which layer.
    let mut cause: &dyn std::error::Error = error;
    while let Some(deeper) = cause.source() {
        cause = deeper;
    }
    Unreachable(format!("{host}: {cause}"))
}
