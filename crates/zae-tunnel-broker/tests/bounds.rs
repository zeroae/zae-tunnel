//! What a call takes when AWS does not answer. Nothing is on the network here.

mod alone;
mod gateway;

use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

/// The Lambda has 20 seconds, and API Gateway gives it 30.
#[tokio::test(start_paused = true)]
async fn a_call_that_aws_does_not_answer_is_answered_within_fifteen_seconds() {
    let broker = alone::broker(gateway::sign_in());

    for (method, body) in [("GET", ""), ("POST", r#"{"name":"home"}"#)] {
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
