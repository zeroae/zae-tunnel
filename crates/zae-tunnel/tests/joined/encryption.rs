//! What a tunnel requires of its sessions' encryption, which a person at its device sets
//! (ADR 0011, decision 9; spec #310, decisions 11 to 13 and 16).

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zae_tunnel_agent::{Encryption, Event};
use zae_tunnel_client::{Error, Refusal};
use zae_tunnel_core::grant::Protocol;

use crate::Ends;

/// The words that the agent ends a session with whose protocol its tunnel accepts no more.
const NOT_ACCEPTED: &str = "its tunnel accepts the session's encryption protocol no more";

/// Writes to a stream and reads back what the test app's echo sends.
async fn echoes(stream: &mut (impl AsyncReadExt + AsyncWriteExt + Unpin), bytes: &[u8]) {
    stream.write_all(bytes).await.unwrap();
    let mut answer = vec![0; bytes.len()];
    stream.read_exact(&mut answer).await.unwrap();
    assert_eq!(answer, bytes);
}

#[tokio::test]
async fn a_tunnel_set_to_hybrid_reports_the_second_protocol_alone_and_gives_a_session_of_it() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;

    ends.require(Encryption::Hybrid);

    assert_eq!(ends.state().reported, [Protocol::NoiseIkHfs]);
    // The client offers both, as a client of this release always does.
    let mut stream = ends.client.connect("home", "echo").await.unwrap();
    echoes(&mut stream, b"hello").await;
    assert_eq!(ends.state().granted, [Protocol::NoiseIkHfs]);
    assert!(stream.encryption().is_hybrid(), "{}", stream.encryption());
    let offered = ends.state().asked[0]["protocols"].clone();
    let both = [Protocol::NoiseIk, Protocol::NoiseIkHfs];
    assert_eq!(offered, serde_json::json!(both));
}

#[tokio::test]
async fn a_client_that_offers_the_first_protocol_alone_is_refused_until_the_tunnel_is_any_again() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.state().offers = Some(vec![Protocol::NoiseIk]);

    ends.require(Encryption::Hybrid);
    let refused = ends.client.connect("home", "echo").await;

    assert_eq!(
        refused.err(),
        Some(Error::Refused(Refusal::ProtocolUnsupported))
    );
    ends.require(Encryption::Any);
    let mut stream = ends.client.connect("home", "echo").await.unwrap();
    echoes(&mut stream, b"hello").await;
    assert_eq!(ends.state().granted, [Protocol::NoiseIk]);
    assert!(!stream.encryption().is_hybrid(), "{}", stream.encryption());
}

#[tokio::test]
async fn a_broker_that_grants_the_first_protocol_to_a_tunnel_set_to_hybrid_gets_no_session() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    ends.require(Encryption::Hybrid);
    ends.state().grants_protocol = Some(Protocol::NoiseIk);

    let refused = ends.client.connect("home", "echo").await;

    assert!(refused.is_err(), "{refused:?}");
    let silent = |event: &Event| matches!(event, Event::SessionRefused(_));
    let Event::SessionRefused(why) = ends.event("a refusal", silent).await else {
        unreachable!()
    };
    assert_eq!(
        why,
        "not a client the broker vouched for: a first message not for this tunnel"
    );
    assert_eq!(ends.state().granted, [Protocol::NoiseIk]);
}

#[tokio::test]
async fn setting_hybrid_ends_an_open_session_of_the_first_protocol_and_keeps_one_of_the_second() {
    let ends = Ends::start().await;
    ends.add_app_service("echo").await;
    let (second, first) = (ends.client_of("ann"), ends.client_of("bob"));
    ends.require(Encryption::Hybrid);
    let mut kept = second.connect("home", "echo").await.unwrap();
    ends.require(Encryption::Any);
    let mut ended = first.connect("home", "echo").await.unwrap();
    echoes(&mut kept, b"before").await;
    echoes(&mut ended, b"before").await;
    assert!(kept.encryption().is_hybrid() && !ended.encryption().is_hybrid());
    let both = [Protocol::NoiseIkHfs, Protocol::NoiseIk];
    assert_eq!(ends.state().granted, both);

    ends.require(Encryption::Hybrid);

    let over = |event: &Event| matches!(event, Event::SessionEnded(_));
    let event = ends.event("the end of a session", over).await;
    assert_eq!(event, Event::SessionEnded(NOT_ACCEPTED.into()));
    let mut rest = Vec::new();
    let read = ended.read_to_end(&mut rest).await;
    assert!(read.is_err(), "{read:?}");
    echoes(&mut kept, b"after").await;
    let events = ends.state().events.clone();
    assert_eq!(events.iter().filter(|it| over(it)).count(), 1, "{events:?}");
}
