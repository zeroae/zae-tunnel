//! What a page of an origin the operator lists may call from a browser: the metadata, the
//! token endpoint and the revocation endpoint (spec #360, decision 32). Any other origin
//! is told nothing that lets its page read an answer.

use http::{HeaderValue, Method, StatusCode, header};
use lambda_http::{Body, Response};

use crate::Issuer;

/// The paths a page may call, and how.
const CALLED: [(&str, &str); 4] = [
    ("/.well-known/oauth-authorization-server", "GET"),
    ("/.well-known/openid-configuration", "GET"),
    ("/token", "POST"),
    ("/revoke", "POST"),
];

/// What a page may send beyond what a browser always lets it: MCP's SDK sends
/// `MCP-Protocol-Version` when it reads the metadata.
const HEADERS: &str = "Content-Type, MCP-Protocol-Version";

impl Issuer {
    /// How a page may call the path of `request`, and the page's origin where the
    /// operator lists it.
    pub(crate) fn page<'a>(
        &self,
        request: &'a lambda_http::Request,
    ) -> Option<(&'static str, Option<&'a HeaderValue>)> {
        let path = request.uri().path();
        let (_, method) = CALLED.iter().find(|(called, _)| *called == path)?;
        let origin = request.headers().get(header::ORIGIN);
        let listed = |origin: &&HeaderValue| {
            let mut listed = self.page_origins.iter();
            listed.any(|listed| listed.as_bytes() == origin.as_bytes())
        };
        Some((method, origin.filter(listed)))
    }

    /// The answer to a page's preflight.
    pub(crate) fn preflight(origin: &HeaderValue, method: &'static str) -> Response<Body> {
        let mut answer = Response::new(Body::Empty);
        *answer.status_mut() = StatusCode::NO_CONTENT;
        let headers = answer.headers_mut();
        let method = HeaderValue::from_static(method);
        headers.insert(header::ACCESS_CONTROL_ALLOW_METHODS, method);
        let allowed = HeaderValue::from_static(HEADERS);
        headers.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, allowed);
        let max_age = HeaderValue::from_static("600");
        headers.insert(header::ACCESS_CONTROL_MAX_AGE, max_age);
        Issuer::for_page(Some(origin), &mut answer);
        answer
    }

    /// Lets the page of `origin` read `answer`, where it is listed. The answer varies by
    /// origin either way, so that a cache keeps no answer for one page to give another.
    pub(crate) fn for_page(origin: Option<&HeaderValue>, answer: &mut Response<Body>) {
        let headers = answer.headers_mut();
        if let Some(origin) = origin {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
        }
        headers.append(header::VARY, HeaderValue::from_static("Origin"));
    }

    /// Whether `request` is a page's preflight.
    pub(crate) fn is_preflight(request: &lambda_http::Request) -> bool {
        request.method() == Method::OPTIONS
            && request
                .headers()
                .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD)
    }
}
