//! What stands in for API Gateway in front of the broker, as the construct sets it up
//! (`packages/zae-tunnel-cdk/src/broker.ts`): its JWT authorizer, on every path but the
//! documents', which takes a token of the one issuer, for one of the broker's addresses,
//! with the broker's scope, unexpired and signed by the issuer's key; its CORS for the
//! pages of `pageOrigins`; and the event it hands the broker, in the format 2.0, with the
//! token's claims each as a string. The emulator's own authorizer checks no signature
//! (spec #360, "The emulator's limit"); this one does.

use std::sync::{Arc, Mutex, RwLock};

use axum::{
    Router,
    body::Bytes,
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use serde_json::{Map, Value, json};
use crate::{emulator::Deployment, issuer::json_answer};

/// The headers a page may send, as the construct allows them.
const ALLOWED_HEADERS: &str = "authorization, content-type, mcp-protocol-version";

/// The broker behind API Gateway, once it is deployed, and what API Gateway checks.
#[derive(Clone)]
pub struct Front(Arc<Inner>);

struct Inner {
    /// The broker's address: `https://` and the host a client asks at.
    address: String,
    issuer: String,
    key: DecodingKey,
    deployed: RwLock<Option<Deployed>>,
    pages: Mutex<Vec<String>>,
    /// Every call that the authorizer refused, with why.
    refused: Mutex<Vec<String>>,
}

#[derive(Clone)]
struct Deployed {
    deployment: Arc<Deployment>,
    scope: String,
}

impl Front {
    pub fn new(address: &str, issuer: &str, key: DecodingKey) -> Front {
        Front(Arc::new(Inner {
            address: address.to_owned(),
            issuer: issuer.to_owned(),
            key,
            deployed: RwLock::new(None),
            pages: Mutex::default(),
            refused: Mutex::default(),
        }))
    }

    /// Puts the deployment's broker behind it, which takes a token with `scope`.
    pub fn deploy(&self, deployment: Arc<Deployment>, scope: String) {
        *self.0.deployed.write().unwrap() = Some(Deployed { deployment, scope });
    }

    /// Lets a page at `origin` call the broker, as `pageOrigins` does.
    pub fn allow_page(&self, origin: &str) {
        self.0.pages.lock().unwrap().push(origin.to_owned());
    }

    pub fn refused(&self) -> Vec<String> {
        self.0.refused.lock().unwrap().clone()
    }

    pub fn router(&self) -> Router {
        let front = self.clone();
        Router::new().fallback(
            move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
                let front = front.clone();
                async move { front.answer(method, uri, headers, body).await }
            },
        )
    }

    async fn answer(&self, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
        let origin = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok());
        let pages = self.0.pages.lock().unwrap().clone();
        let allowed = origin.filter(|origin| pages.iter().any(|page| page == origin));
        let mut answer = if method == Method::OPTIONS && allowed.is_some() {
            let mut answer = StatusCode::NO_CONTENT.into_response();
            let answered = answer.headers_mut();
            answered.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, POST, PUT, DELETE"),
            );
            answered.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static(ALLOWED_HEADERS),
            );
            answer
        } else {
            self.handed(method, &uri, &headers, &body).await
        };
        if let Some(origin) = allowed {
            let origin = HeaderValue::from_str(origin).unwrap();
            answer
                .headers_mut()
                .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        }
        answer
    }

    async fn handed(&self, method: Method, uri: &Uri, headers: &HeaderMap, body: &[u8]) -> Response {
        let Some(deployed) = self.0.deployed.read().unwrap().clone() else {
            return json_answer(503, &json!({"message": "Service Unavailable"}));
        };
        let path = uri.path();
        let open = method == Method::GET
            && matches!(
                path,
                "/.well-known/oauth-protected-resource"
                    | "/.well-known/zae-tunnel"
                    | "/.well-known/jwks.json"
            );
        let claims = if open {
            None
        } else {
            match self.authorized(headers, &deployed.scope) {
                Ok(claims) => Some(claims),
                Err(why) => {
                    let mut refused = self.0.refused.lock().unwrap();
                    refused.push(format!("{method} {path}: {why}"));
                    return json_answer(401, &json!({"message": "Unauthorized"}));
                }
            }
        };
        let event = self.event(&method, uri, headers, body, claims);
        let request = lambda_http::request::from_str(&event.to_string()).unwrap();
        let answer = deployed.deployment.broker.handle(request).await;
        let (parts, body) = answer.into_parts();
        (parts, axum::body::Body::from(body.to_vec())).into_response()
    }

    /// The token's claims, where its authorizer takes the token.
    fn authorized(&self, headers: &HeaderMap, scope: &str) -> Result<Map<String, Value>, String> {
        let bearer = headers.get(header::AUTHORIZATION).and_then(|a| a.to_str().ok());
        let token = bearer
            .and_then(|bearer| bearer.strip_prefix("Bearer "))
            .ok_or("no bearer token")?;
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_issuer(&[&self.0.issuer]);
        validation.set_audience(&[&self.0.address]);
        validation.set_required_spec_claims(&["exp", "iss", "aud"]);
        let data = jsonwebtoken::decode::<Map<String, Value>>(token, &self.0.key, &validation);
        let claims = data.map_err(|error| error.to_string())?.claims;
        let scopes = claims.get("scope").and_then(Value::as_str).unwrap_or_default();
        if !scopes.split(' ').any(|given| given == scope) {
            return Err(format!("no scope {scope}"));
        }
        Ok(claims)
    }

    /// The event API Gateway's HTTP API hands the broker, at the host the client asked
    /// at, as `crates/zae-tunnel-broker/tests/gateway/mod.rs` has its shape.
    fn event(
        &self,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
        body: &[u8],
        claims: Option<Map<String, Value>>,
    ) -> Value {
        let host = self.0.address.strip_prefix("https://").unwrap();
        let mut passed: Map<String, Value> = headers
            .iter()
            .filter_map(|(name, value)| Some((name.to_string(), json!(value.to_str().ok()?))))
            .collect();
        passed.insert("host".into(), json!(host));
        passed.insert("x-forwarded-proto".into(), json!("https"));
        let mut context = json!({
            "accountId": "111122223333",
            "apiId": "loopback",
            "domainName": host,
            "domainPrefix": "loopback",
            "http": {
                "method": method.as_str(),
                "path": uri.path(),
                "protocol": "HTTP/1.1",
                "sourceIp": "127.0.0.1",
                "userAgent": "zae-tunnel",
            },
            "requestId": uuid::Uuid::new_v4().to_string(),
            "routeKey": format!("{method} /{{proxy+}}"),
            "stage": "$default",
            "time": "12/Dec/2026:00:00:00 +0000",
            "timeEpoch": 1_796_169_600_000_u64,
        });
        if let Some(claims) = claims {
            let scopes: Vec<&str> = claims["scope"].as_str().unwrap().split(' ').collect();
            // API Gateway hands on each claim as a string, whatever the token holds.
            let claims: Map<String, Value> = claims
                .iter()
                .map(|(name, value)| {
                    let text = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
                    (name.clone(), json!(text))
                })
                .collect();
            context["authorizer"] = json!({"jwt": {"claims": claims, "scopes": scopes}});
        }
        json!({
            "version": "2.0",
            "routeKey": format!("{method} /{{proxy+}}"),
            "rawPath": uri.path(),
            "rawQueryString": uri.query().unwrap_or_default(),
            "headers": passed,
            "requestContext": context,
            "body": String::from_utf8_lossy(body),
            "isBase64Encoded": false,
        })
    }
}
