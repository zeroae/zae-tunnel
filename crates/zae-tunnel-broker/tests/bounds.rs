//! What a call takes when AWS does not answer. Nothing is on the network here.

mod alone;
mod gateway;

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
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

/// The Lambda has 25 seconds, and API Gateway gives it 30.
#[tokio::test(start_paused = true)]
async fn a_call_that_aws_does_not_answer_is_answered_before_the_lambda_stops() {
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
        assert!(took <= Duration::from_secs(23), "{method} {took:?}");
        assert_eq!(answer.status(), 503);
        let body: Value = serde_json::from_slice(answer.body()).unwrap();
        assert_eq!(body["error"], "unavailable");
    }
}

/// However slow the calls before it are.
#[tokio::test(start_paused = true)]
async fn a_name_that_comes_to_nothing_is_freed_before_the_call_is_stopped() {
    let slow = Slow::default();
    let calls = Arc::clone(&slow.0);
    let broker = alone::broker_with(gateway::sign_in(), slow);
    let event = gateway::event("a-person", "POST", "/tunnels", r#"{"name":"home"}"#);
    let request = lambda_http::request::from_str(&event.to_string()).unwrap();

    let answer = broker.handle(request).await;

    assert_eq!(answer.status(), 503);
    let calls = calls.lock().unwrap();
    // The first try of each was lost and the second went through.
    for call in [
        "PutItem",
        "CreateActivation",
        "DeleteItem",
        "DeleteActivation",
    ] {
        assert_eq!(calls.get(call), Some(&2), "{calls:?}");
    }
}

/// AWS, where each call takes a second try, and the record is never completed. It
/// counts the calls it has done or lost, by name.
#[derive(Debug, Default)]
struct Slow(Arc<Mutex<HashMap<String, u32>>>);

impl HttpConnector for Slow {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let target = request.headers().get("x-amz-target").unwrap_or_default();
        let call = target.rsplit('.').next().unwrap_or_default().to_owned();
        let calls = Arc::clone(&self.0);
        HttpConnectorFuture::new(async move {
            if call == "UpdateItem" {
                return std::future::pending().await;
            }
            let tries = calls.lock().unwrap().get(&call).copied().unwrap_or(0);
            let (time, status) = if tries == 0 { (2900, 500) } else { (900, 200) };
            tokio::time::sleep(Duration::from_millis(time)).await;
            *calls.lock().unwrap().entry(call).or_default() += 1;
            let body = json!({"ActivationId": "an-activation", "ActivationCode": "its-code"});
            let status = StatusCode::try_from(status).unwrap();
            Ok(HttpResponse::new(status, SdkBody::from(body.to_string())))
        })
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
