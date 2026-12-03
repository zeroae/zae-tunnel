//! The client and what an app gives it. Its sign-in is the app's own, so these
//! pass with the sign-in helper left out.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use zae_tunnel_client::{AccessToken, Client, Error};

async fn unused() -> Result<AccessToken, Error> {
    Err(Error::SignInNeeded("unused".into()))
}

#[tokio::test]
async fn a_client_takes_its_access_token_from_the_function_the_app_gives_it() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let client = Client::new("https://broker.example", move || {
        let call = counted.fetch_add(1, Ordering::SeqCst);
        async move { Ok(AccessToken::new(format!("token-{call}"))) }
    })
    .unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 0);
    for expected in ["token-0", "token-1"] {
        assert_eq!(client.access_token().await.unwrap().secret(), expected);
    }
}

#[tokio::test]
async fn an_error_of_the_apps_function_keeps_its_name_and_reason() {
    let client = Client::new("https://broker.example", || async {
        Err(Error::SignInNeeded("the app's session ended".into()))
    })
    .unwrap();

    let error = client.access_token().await.unwrap_err();
    assert!(matches!(&error, Error::SignInNeeded(reason) if reason == "the app's session ended"));
}

#[test]
fn an_error_prints_its_name_and_then_its_reason() {
    let error = Error::SignInNeeded("nobody signed in".into());
    assert_eq!(error.name(), "sign-in needed");
    assert_eq!(error.to_string(), "sign-in needed: nobody signed in");

    let error = Error::BrokerUnreachable("connection refused".into());
    assert_eq!(error.name(), "broker unreachable");
    assert_eq!(error.to_string(), "broker unreachable: connection refused");
}

#[test]
fn a_token_is_not_in_what_an_app_prints_to_debug() {
    let token = AccessToken::new("the-secret");
    assert!(!format!("{token:?}").contains("the-secret"));
    let client = Client::new("https://broker.example", unused).unwrap();
    assert!(format!("{client:?}").contains("https://broker.example"));
}

#[test]
fn a_brokers_url_is_an_https_origin() {
    for (url, broker) in [
        ("https://broker.example", "https://broker.example"),
        ("https://broker.example/", "https://broker.example"),
        ("https://Broker.Example:443", "https://broker.example"),
        ("https://broker.example:8443", "https://broker.example:8443"),
        // A broker on this machine, as in these tests.
        ("http://127.0.0.1:8080", "http://127.0.0.1:8080"),
        ("http://[::1]:8080", "http://[::1]:8080"),
    ] {
        let client = Client::new(url, unused).unwrap();
        assert_eq!(client.broker(), broker, "{url}");
    }

    for url in [
        "",
        "broker.example",
        "http://broker.example",
        "http://127.0.0.1.example",
        "http://localhost:8080",
        "ftp://127.0.0.1",
        "https://broker.example/a-path",
        "https://broker.example?a=query",
        "https://broker.example#a-fragment",
        "https://a-user@broker.example",
        "https://:a-password@broker.example",
    ] {
        let error = Client::new(url, unused).unwrap_err();
        assert!(matches!(error, Error::BrokerUnreachable(_)), "{url}");
    }
}
