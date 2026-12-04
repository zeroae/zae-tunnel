//! What a listener is before anything connects to it, against a stand-in for a
//! deployment. What connects is tested with an agent at the other end, in the program's
//! `tests/joined`.

mod stand_in;

use std::{
    net::{IpAddr, Ipv4Addr},
    time::Duration,
};

use serde_json::json;
use stand_in::Deployment;
use tokio::{
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};
use zae_tunnel_client::{AccessToken, Client, Error, ListenOptions};

/// A deployment whose broker says that the person has the mapping, and their client.
async fn client() -> (Deployment, Client) {
    let deployment = Deployment::start().await;
    deployment.state().access_tokens.push("the-token".into());
    let token = || async { Ok(AccessToken::new("the-token")) };
    let client = Client::new(&deployment.url, token).unwrap();
    let has = json!({"tunnel": "home", "mapping": "web"}).to_string();
    let has = (200, "application/json", has);
    deployment.state().answers.insert("/check", has);
    (deployment, client)
}

#[tokio::test]
async fn a_name_that_is_not_the_callers_fails_at_once_and_starts_no_session() {
    let (deployment, client) = client().await;
    let none = json!({"error": "no_such_mapping", "message": "you have none"}).to_string();
    let none = (404, "application/json", none);
    deployment.state().answers.insert("/check", none);

    let listened = client.listen("hoem", "web", ListenOptions::default()).await;

    let error = listened.unwrap_err();
    assert_eq!(error, Error::NoSuchMapping("you have none".into()));
    assert_eq!(deployment.state().asked, ["/check"]);

    // What no name can be is sent to nobody.
    for (tunnel, mapping) in [("", "web"), ("My Home", "web"), ("home", "a/b")] {
        let listened = client.listen(tunnel, mapping, ListenOptions::default());
        let error = listened.await.unwrap_err();
        assert!(matches!(error, Error::InvalidName(_)), "{error}");
    }
    assert_eq!(deployment.state().asked, ["/check"]);
}

#[tokio::test]
async fn a_broker_that_does_not_answer_the_check_fails_it_by_its_name() {
    let (deployment, client) = client().await;
    let refused = (401, "application/json", "{}".to_owned());
    deployment.state().answers.insert("/check", refused);
    let listened = client.listen("home", "web", ListenOptions::default());
    let error = listened.await.unwrap_err();
    assert!(matches!(error, Error::SignInNeeded(_)), "{error}");

    // Over a connection of its own.
    let (deployment, client) = self::client().await;
    deployment.stop();
    let listened = client.listen("home", "web", ListenOptions::default());
    let error = listened.await.unwrap_err();
    assert!(matches!(error, Error::BrokerUnreachable(_)), "{error}");
}

#[tokio::test]
async fn a_listener_binds_this_machine_alone_on_a_port_the_system_picks() {
    let (deployment, client) = client().await;

    let listen = || client.listen("home", "web", ListenOptions::default());
    let (first, second) = (listen().await.unwrap(), listen().await.unwrap());

    for listener in [&first, &second] {
        let address = listener.local_addr();
        assert_eq!(address.ip(), IpAddr::from(Ipv4Addr::LOCALHOST));
        assert_ne!(address.port(), 0);
    }
    assert_ne!(first.local_addr(), second.local_addr());
    // Not at another address of the machine's, which not every system has.
    if cfg!(target_os = "linux") {
        let another = IpAddr::from([127, 0, 0, 2]);
        let another = TcpStream::connect((another, first.local_addr().port())).await;
        assert!(another.is_err(), "{another:?}");
    }
    assert_eq!(deployment.state().asked, ["/check", "/check"]);
}

#[tokio::test]
async fn a_listener_takes_the_port_that_the_app_names_and_says_when_it_is_taken() {
    let (_deployment, client) = client().await;
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = taken.local_addr().unwrap().port();

    let options = || ListenOptions::default().port(port);
    let error = client.listen("home", "web", options()).await.unwrap_err();
    assert!(matches!(error, Error::PortUnavailable(_)), "{error}");
    assert_eq!(error.name(), "port unavailable");
    let named = format!("127.0.0.1:{port}");
    assert!(error.to_string().contains(&named), "{error}");

    drop(taken);
    let listener = client.listen("home", "web", options()).await.unwrap();
    assert_eq!(listener.local_addr().to_string(), named);
    // Its port is free once the listener is gone.
    drop(listener);
    let again = async {
        while TcpListener::bind(&named).await.is_err() {
            sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(Duration::from_secs(10), again).await.unwrap();
}

/// Not every system has another address of its own.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn another_address_is_one_that_the_app_names() {
    let (_deployment, client) = client().await;
    let address = IpAddr::from([127, 0, 0, 2]);

    let options = ListenOptions::default().address(address);
    let listener = client.listen("home", "web", options).await.unwrap();

    assert_eq!(listener.local_addr().ip(), address);
}
