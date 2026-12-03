//! What a call takes when AWS does not answer. Nothing is on the network here.

mod alone;
mod gateway;

use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use aws_smithy_runtime_api::{
    client::{
        http::{HttpConnector, HttpConnectorFuture},
        orchestrator::{HttpRequest, HttpResponse},
    },
    http::StatusCode,
};
use aws_smithy_types::body::SdkBody;
use serde_json::{Value, json};
use tokio::time::Instant;

/// The Lambda has 20 seconds, and API Gateway gives it 30.
#[tokio::test(start_paused = true)]
async fn a_call_that_aws_does_not_answer_is_answered_within_fifteen_seconds() {
    let alone = || alone::broker(gateway::sign_in());
    let pages = alone::broker_with(gateway::sign_in(), EndlessPages::default());
    for (broker, method, body) in [
        (alone(), "GET", ""),
        (alone(), "POST", r#"{"name":"home"}"#),
        (pages, "GET", ""),
    ] {
        let event = gateway::event("a-person", method, "/tunnels", body);
        let request = lambda_http::request::from_str(&event.to_string()).unwrap();
        let asked = Instant::now();

        let answer = broker.handle(request).await;

        let took = asked.elapsed();
        assert!(took <= Duration::from_secs(15), "{method} {took:?}");
        assert_eq!(answer.status(), 503);
        let body: Value = serde_json::from_slice(answer.body()).unwrap();
        assert_eq!(body["error"], "unavailable");
    }
}

/// DynamoDB, with a query that has always one page more.
#[derive(Debug, Default)]
struct EndlessPages(AtomicU64);

impl HttpConnector for EndlessPages {
    fn call(&self, _: HttpRequest) -> HttpConnectorFuture {
        let page = self.0.fetch_add(1, Ordering::SeqCst).to_string();
        HttpConnectorFuture::new(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let next = json!({"pk": {"S": "owner"}, "sk": {"S": page}});
            let body = json!({"Items": [], "Count": 0, "LastEvaluatedKey": next});
            let status = StatusCode::try_from(200).unwrap();
            Ok(HttpResponse::new(status, SdkBody::from(body.to_string())))
        })
    }
}
