//! A service that the tunnel's owner adds from elsewhere: the client asks the broker, the
//! broker hands it to the agent, and the device decides (ADR-0001-002, decision 10; spec #151,
//! decisions 21 to 23).

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zae_tunnel_client::{Added, Error, LocalTarget, Outcome, Refused};

use crate::ends::Ends;

const PATIENCE: Duration = Duration::from_secs(5);

fn at(target: impl ToString) -> LocalTarget {
    target.to_string().parse().unwrap()
}

#[tokio::test]
async fn a_service_added_from_elsewhere_reaches_the_device_and_a_client_reaches_it() {
    let ends = Ends::start().await;
    ends.allow(&ends.app.echo.to_string());

    let outcome = ends
        .client
        .add_service("home", "echo", &at(ends.app.echo), PATIENCE)
        .await;

    assert_eq!(outcome, Ok(Outcome::Taken));
    let tunnels = ends.client.tunnels().await.unwrap();
    let echo = tunnels[0].services.get("echo").unwrap();
    assert_eq!(
        (echo.target.clone(), echo.added),
        (at(ends.app.echo), Added::Elsewhere)
    );
    let mut stream = ends.client.connect("home", "echo").await.unwrap();
    stream.write_all(b"hello").await.unwrap();
    let mut answer = [0; 5];
    stream.read_exact(&mut answer).await.unwrap();
    assert_eq!(&answer, b"hello");
}

#[tokio::test]
async fn the_device_refuses_a_target_it_does_not_allow_and_a_name_it_has_with_the_reason() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.allow(&ends.app.http.to_string());

    let not_allowed = ends
        .client
        .add_service("home", "web", &at(ends.app.sink), PATIENCE)
        .await;
    let taken = ends
        .client
        .add_service("home", "echo", &at(ends.app.http), PATIENCE)
        .await;

    let sink = ends.app.sink;
    assert_eq!(
        not_allowed,
        Ok(Outcome::Refused {
            refusal: Refused::NotAllowed,
            reason: format!(
                "{sink} is not a target that the device allows to be added from elsewhere"
            ),
        })
    );
    assert_eq!(
        taken,
        Ok(Outcome::Refused {
            refusal: Refused::NameTaken,
            reason: "the tunnel has a service echo already, set on the device".into(),
        })
    );
    // Nothing is changed.
    let tunnels = ends.client.tunnels().await.unwrap();
    let names: Vec<_> = tunnels[0]
        .services
        .iter()
        .map(|it| it.to_string())
        .collect();
    assert_eq!(names, [format!("echo  {}", ends.app.echo)]);
}

#[tokio::test]
async fn a_device_that_is_offline_takes_it_up_later_and_the_owner_is_told_so() {
    let ends = Ends::start().await;
    ends.allow(&ends.app.echo.to_string());
    ends.state().offline = true;

    let outcome = ends
        .client
        .add_service(
            "home",
            "echo",
            &at(ends.app.echo),
            Duration::from_millis(300),
        )
        .await;

    assert_eq!(outcome, Ok(Outcome::Waiting));
    let tunnels = ends.client.tunnels().await.unwrap();
    assert_eq!(tunnels[0].asked.len(), 1);
    assert_eq!(tunnels[0].asked[0].answer, None);
    assert!(tunnels[0].services.is_empty());
}

#[tokio::test]
async fn a_tunnel_the_person_does_not_have_is_no_such_service() {
    let ends = Ends::start().await;
    ends.allow(&ends.app.echo.to_string());

    let outcome = ends
        .client
        .add_service("nas", "echo", &at(ends.app.echo), PATIENCE)
        .await;

    assert!(
        matches!(outcome, Err(Error::NoSuchService(_))),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn a_service_from_elsewhere_is_given_another_target_and_removed_from_elsewhere() {
    let ends = Ends::start().await;
    ends.allow(&ends.app.sink.to_string());
    ends.allow(&ends.app.echo.to_string());
    let added = ends
        .client
        .add_service("home", "app", &at(ends.app.sink), PATIENCE)
        .await;
    assert_eq!(added, Ok(Outcome::Taken));

    let set = ends
        .client
        .set_service("home", "app", &at(ends.app.echo), PATIENCE)
        .await;

    assert_eq!(set, Ok(Outcome::Taken));
    let tunnels = ends.client.tunnels().await.unwrap();
    let app = tunnels[0].services.get("app").unwrap();
    assert_eq!(
        (app.target.clone(), app.added),
        (at(ends.app.echo), Added::Elsewhere)
    );
    // A client reaches it where it leads now.
    let mut stream = ends.client.connect("home", "app").await.unwrap();
    stream.write_all(b"hello").await.unwrap();
    let mut answer = [0; 5];
    stream.read_exact(&mut answer).await.unwrap();
    assert_eq!(&answer, b"hello");

    let removed = ends.client.remove_service("home", "app", PATIENCE).await;

    assert_eq!(removed, Ok(Outcome::Taken));
    let tunnels = ends.client.tunnels().await.unwrap();
    assert!(tunnels[0].services.is_empty());
    // The device refuses a stream to it.
    let mut stream = ends.client.connect("home", "app").await.unwrap();
    let _ = stream.write_all(b"hello").await;
    let refused = stream.read(&mut answer).await;
    assert!(matches!(refused, Err(_) | Ok(0)), "{refused:?}");
}

#[tokio::test]
async fn what_was_set_on_the_device_is_its_alone_and_another_target_has_to_be_allowed() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.allow(&ends.app.sink.to_string());
    ends.allow(&ends.app.http.to_string());
    let added = ends
        .client
        .add_service("home", "web", &at(ends.app.http), PATIENCE)
        .await;
    assert_eq!(added, Ok(Outcome::Taken));

    let set_echo = ends
        .client
        .set_service("home", "echo", &at(ends.app.sink), PATIENCE)
        .await;
    let remove_echo = ends.client.remove_service("home", "echo", PATIENCE).await;
    let set_web = ends
        .client
        .set_service("home", "web", &at(ends.app.echo), PATIENCE)
        .await;
    let remove_none = ends.client.remove_service("home", "nas", PATIENCE).await;

    let refused = |refusal, reason: String| Ok(Outcome::Refused { refusal, reason });
    assert_eq!(
        set_echo,
        refused(
            Refused::SetOnDevice,
            "echo was set on the device, which alone changes it".into()
        )
    );
    assert_eq!(
        remove_echo,
        refused(
            Refused::SetOnDevice,
            "echo was set on the device, which alone removes it".into()
        )
    );
    let echo = ends.app.echo;
    assert_eq!(
        set_web,
        refused(
            Refused::NotAllowed,
            format!("{echo} is not a target that the device allows to be added from elsewhere")
        )
    );
    assert_eq!(
        remove_none,
        refused(
            Refused::NoSuchService,
            "the tunnel has no service nas".into()
        )
    );
    // Nothing is changed.
    let tunnels = ends.client.tunnels().await.unwrap();
    let names: Vec<_> = tunnels[0]
        .services
        .iter()
        .map(|it| it.to_string())
        .collect();
    let http = ends.app.http;
    assert_eq!(
        names,
        [
            format!("echo  {echo}"),
            format!("web  {http}  added from elsewhere")
        ]
    );
}
