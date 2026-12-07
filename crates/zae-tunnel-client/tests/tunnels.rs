//! The calls to the broker, against a stand-in for a deployment. The sign-in is the
//! app's own, so these pass with the sign-in helper left out.

mod stand_in;

use std::time::Duration;

use serde_json::json;
use stand_in::Deployment;
use zae_tunnel_client::{AccessToken, Client, Error, Service};

/// A client whose app holds a token that the deployment takes.
async fn client() -> (Deployment, Client) {
    let deployment = Deployment::start().await;
    deployment.state().access_tokens.push("the-token".into());
    let client = client_with(&deployment, "the-token");
    (deployment, client)
}

fn client_with(deployment: &Deployment, token: &'static str) -> Client {
    let token = move || async move { Ok(AccessToken::new(token)) };
    Client::new(&deployment.url, token).unwrap()
}

#[tokio::test]
async fn an_owner_gets_a_registration_code_for_a_named_tunnel() {
    let (deployment, client) = client().await;

    let code = client.registration_code("home").await.unwrap();

    assert_eq!(code.secret(), deployment.state().registration_codes[0]);
    assert_eq!(code.expires_in(), Duration::from_secs(600));
    assert!(!format!("{code:?}").contains(code.secret()), "{code:?}");
}

#[tokio::test]
async fn an_owners_tunnels_are_listed_with_their_services() {
    let (deployment, client) = client().await;
    assert_eq!(client.tunnels().await.unwrap(), []);
    client.registration_code("home").await.unwrap();
    deployment.state().tunnels.push(json!({
        "name": "desk",
        "services": [
            {"name": "web", "host": "127.0.0.1", "port": 8080, "more": 1},
            // No service of this release, which hides nothing beside it.
            {"name": "No Name", "host": "127.0.0.1", "port": 8080},
        ],
        "more": 1,
    }));

    let tunnels = client.tunnels().await.unwrap();

    assert_eq!(tunnels.len(), 2);
    assert_eq!(tunnels[0].name.as_str(), "home");
    assert_eq!(tunnels[0].code_expires_in, Some(600));
    assert!(tunnels[0].services.is_empty());
    assert_eq!(tunnels[1].name.as_str(), "desk");
    assert_eq!(tunnels[1].code_expires_in, None);
    let web = Service::new("web".parse().unwrap(), "127.0.0.1:8080".parse().unwrap());
    let services: Vec<_> = tunnels[1].services.iter().collect();
    assert_eq!(services, [web]);
}

#[tokio::test]
async fn a_name_that_is_taken_is_its_own_error_with_the_brokers_reason() {
    let (_deployment, client) = client().await;
    client.registration_code("home").await.unwrap();

    let error = client.registration_code("home").await.unwrap_err();

    assert_eq!(
        error,
        Error::NameTaken("you already have that tunnel".into())
    );
    assert_eq!(error.name(), "name taken");
}

#[tokio::test]
async fn as_many_codes_as_an_owner_gets_is_its_own_error_with_the_time_to_wait() {
    let (deployment, client) = client().await;
    let refused = json!({
        "error": "cap_reached",
        "message": "you can get 10 registration codes within 10 minutes: ask again in 7 minutes",
        "retry_after": 405,
        "more": 1,
    });
    let answer = (429, "application/json", refused.to_string());
    deployment.state().answers.insert("/tunnels", answer);

    let error = client.registration_code("home").await.unwrap_err();

    let expected = Error::CapReached {
        reason: "you can get 10 registration codes within 10 minutes: ask again in 7 minutes"
            .into(),
        retry_after: Duration::from_secs(405),
    };
    assert_eq!(error, expected);
    assert_eq!(error.name(), "cap reached");
    assert_eq!(
        error.to_string(),
        "cap reached: you can get 10 registration codes within 10 minutes: ask again in 7 \
         minutes",
    );
}

#[tokio::test]
async fn a_name_that_no_tunnel_can_have_is_refused_before_anything_is_sent() {
    let deployment = Deployment::start().await;
    let token = || async { panic!("a token was asked for") };
    let client = Client::new(&deployment.url, token).unwrap();

    for name in ["", "Home", "my desk", "a/b"] {
        let error = client.registration_code(name).await.unwrap_err();
        assert!(matches!(error, Error::InvalidName(_)), "{error}");
        assert_eq!(error.name(), "invalid name");
    }
    assert_eq!(deployment.state().asked, [""; 0]);
}

#[tokio::test]
async fn a_token_the_broker_does_not_take_means_sign_in_needed() {
    let (deployment, _) = client().await;
    for token in ["another-token", "", "a\ntoken"] {
        let client = client_with(&deployment, token);
        for error in [
            client.tunnels().await.unwrap_err(),
            client.registration_code("home").await.unwrap_err(),
        ] {
            assert!(matches!(error, Error::SignInNeeded(_)), "{error}");
        }
    }
    // As API Gateway refuses a token without the scope.
    let forbidden = r#"{"message":"Forbidden"}"#.to_owned();
    let answer = (403, "application/json", forbidden);
    deployment.state().answers.insert("/tunnels", answer);
    let error = client_with(&deployment, "the-token").tunnels().await;
    assert!(matches!(error, Err(Error::SignInNeeded(_))), "{error:?}");
}

#[tokio::test]
async fn an_error_of_the_apps_function_is_the_calls() {
    let deployment = Deployment::start().await;
    let token = || async { Err(Error::SignInNeeded("the app's session ended".into())) };
    let client = Client::new(&deployment.url, token).unwrap();

    let error = client.tunnels().await.unwrap_err();

    assert_eq!(error, Error::SignInNeeded("the app's session ended".into()));
    assert_eq!(deployment.state().asked, [""; 0]);
}

#[tokio::test]
async fn an_answer_that_is_not_the_brokers_is_broker_unreachable_and_shows_no_token() {
    let (deployment, client) = client().await;
    let unavailable = r#"{"error":"unavailable","message":"try again"}"#;
    let another = "{\"error\":\"of_a_later_release\",\"message\":\"why\u{1b}[31m not\"}";
    for (status, body) in [
        (200, "<html>"),
        // Neither is a code, and nothing but a code is printed as one.
        (
            201,
            r#"{"code":"zt1_\u001b]52;c;eA==\u0007","expires_in":600}"#,
        ),
        (201, r#"{"code":"","expires_in":600}"#),
        (200, "{}"),
        (200, r#"{"tunnels":[{"name":"No Name","services":[]}]}"#),
        (404, r#"{"message":"Not Found"}"#),
        (400, another),
        (503, unavailable),
        // As API Gateway refuses too many calls, and no broker of ours.
        (429, r#"{"message":"Too Many Requests"}"#),
        (
            429,
            r#"{"error":"cap_reached","message":"no time to wait"}"#,
        ),
        (500, ""),
        // To another server, with the token.
        (302, "https://elsewhere.example/"),
        (200, &"a".repeat(2 << 20)),
    ] {
        let answer = (status, "application/json", body.to_owned());
        deployment.state().answers.insert("/tunnels", answer);
        for error in [
            client.tunnels().await.unwrap_err(),
            client.registration_code("home").await.unwrap_err(),
        ] {
            assert!(matches!(error, Error::BrokerUnreachable(_)), "{error}");
            let printed = error.to_string();
            assert!(!printed.contains("the-token"), "{printed}");
            assert!(!printed.contains('\u{1b}'), "{printed}");
            assert!(printed.len() < 600, "{printed}");
        }
    }

    deployment.stop();
    let error = client.tunnels().await.unwrap_err();
    assert!(matches!(error, Error::BrokerUnreachable(_)), "{error}");
}

#[tokio::test]
async fn an_owner_removes_a_tunnel_by_its_name_through_the_broker() {
    let (deployment, client) = client().await;
    client.registration_code("home").await.unwrap();
    client.registration_code("desk").await.unwrap();

    client.remove("home").await.unwrap();

    let tunnels = client.tunnels().await.unwrap();
    let names: Vec<_> = tunnels.iter().map(|tunnel| tunnel.name.as_str()).collect();
    assert_eq!(names, ["desk"]);
    let error = client.remove("home").await.unwrap_err();
    assert_eq!(
        error,
        Error::NoSuchService("you have no tunnel named home".into())
    );
    assert_eq!(error.name(), "no such service");
    // Nothing is sent for a name that no tunnel can have.
    let asked = deployment.state().asked.len();
    let error = client.remove("Home").await.unwrap_err();
    assert!(matches!(error, Error::InvalidName(_)), "{error}");
    assert_eq!(deployment.state().asked.len(), asked);
}

/// Once the broker has kept the change, the device makes it whatever the command hears
/// after: a listing that fails while it waits is no error, but one more wait.
#[tokio::test]
async fn a_change_the_broker_kept_is_waited_for_through_a_listing_that_fails() {
    let (deployment, client) = client().await;
    deployment
        .state()
        .tunnels
        .push(json!({"name": "desk", "services": []}));
    deployment.state().device_answers = vec![json!({"outcome": "taken"})];
    deployment.state().listings_failing = 1;
    let patience = Duration::from_secs(3);

    let web = "8080".parse().unwrap();
    let taken = client.add_service("desk", "web", &web, patience).await;

    assert_eq!(taken.unwrap(), zae_tunnel_client::Outcome::Taken);
    assert_eq!(deployment.state().listings_failing, 0);
    // And when every listing fails, the change is still kept: the device takes it up.
    deployment.state().listings_failing = usize::MAX;
    let patience = Duration::from_millis(300);
    let waiting = client.remove_service("desk", "web", patience).await;
    assert_eq!(waiting.unwrap(), zae_tunnel_client::Outcome::Waiting);
}

/// A failed listing is waited through only while it may pass: a sign-in that no longer
/// holds is said at once, not taken for a device that is offline.
#[tokio::test]
async fn a_change_the_broker_kept_ends_on_a_sign_in_that_no_longer_holds() {
    let (deployment, client) = client().await;
    deployment
        .state()
        .tunnels
        .push(json!({"name": "desk", "services": []}));
    deployment.state().listings_refuse_the_token = true;

    let web = "8080".parse().unwrap();
    let asked = client
        .add_service("desk", "web", &web, Duration::from_secs(3))
        .await;

    assert!(matches!(asked, Err(Error::SignInNeeded(_))), "{asked:?}");
    assert_eq!(deployment.state().service_requests.len(), 1);
}
