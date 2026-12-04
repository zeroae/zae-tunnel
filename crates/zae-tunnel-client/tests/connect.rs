//! What a client makes of the broker's answer to its call for a session, against a
//! stand-in for a deployment. A session that opens is tested with an agent at its other
//! end, in the program's `tests/joined`.

mod stand_in;

use serde_json::{Value, json};
use stand_in::Deployment;
use zae_tunnel_client::{AccessToken, Client, Error};

/// What a client makes of the broker's answer.
async fn connect(status: u16, answer: Value) -> Error {
    let deployment = Deployment::start().await;
    deployment.state().access_tokens.push("the-token".into());
    let token = || async { Ok(AccessToken::new("the-token")) };
    let client = Client::new(&deployment.url, token).unwrap();
    let answer = (status, "application/json", answer.to_string());
    deployment.state().answers.insert("/sessions", answer);
    client.connect("home", "web").await.unwrap_err()
}

/// A session with its stream at an address. Its grant is one that can be read.
fn started(stream_url: &str) -> Value {
    json!({
        "session": "session-1",
        "stream_url": stream_url,
        "token": "the-sessions-token",
        "grant": concat!(
            "eyJhbGciOiJFUzI1NiIsImtpZCI6ImtleS0xIn0.",
            "eyJhdWQiOiJ0dW5uZWwtMSIsIm1hcHBpbmciOiJ3ZWIiLCJzdWIiOiJvd25lci0xIiwiY25mIjp7Imp3",
            "ayI6eyJrdHkiOiJPS1AiLCJjcnYiOiJYMjU1MTkiLCJ4IjoiM3A3YmZYdDl3YlRUVzJIQzdPUTFOei1E",
            "UThoYmVHZE5yZngtRkctSUswOCJ9fSwicHJvdG9jb2wiOiJOb2lzZV9JS18yNTUxOV9DaGFDaGFQb2x5",
            "X1NIQTI1NiIsImV4cCI6MTc2NDYzNzIwMH0.",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ),
        "tunnel_key": {"kty": "OKP", "crv": "X25519", "x": "hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo"},
    })
}

#[tokio::test]
async fn a_sessions_stream_is_reached_over_tls_unless_it_is_on_this_machine() {
    for stream_url in [
        "ws://192.0.2.1/stream",
        "ws://localhost/stream",
        "http://127.0.0.1/stream",
        "file:///stream",
        "stream",
        "",
    ] {
        let error = connect(201, started(stream_url)).await;
        assert!(matches!(error, Error::BrokerUnreachable(_)), "{error}");
        assert!(!error.to_string().contains("the-sessions-token"), "{error}");
    }
}

#[tokio::test]
async fn a_stream_that_is_not_there_is_a_session_that_is_lost() {
    // Nothing listens at that port, and what does listen at the other is no stream.
    let error = connect(201, started("ws://127.0.0.1:9/stream")).await;
    assert!(matches!(error, Error::SessionLost(_)), "{error}");
    let deployment = Deployment::start().await;
    let elsewhere = deployment.url.replace("http://", "ws://");
    let error = connect(201, started(&format!("{elsewhere}/stream"))).await;
    assert!(matches!(error, Error::SessionLost(_)), "{error}");
}

#[tokio::test]
async fn an_answer_that_is_no_session_is_broker_unreachable() {
    for answer in [json!({}), json!("a session")] {
        let error = connect(201, answer).await;
        assert!(matches!(error, Error::BrokerUnreachable(_)), "{error}");
    }
}
