//! A sign-in renewed, refused at a renewal, and ended: before every renewal the issuer asks
//! GitHub again whether the person is admitted. Run against AWS's emulator and the
//! stand-in for GitHub.
#![cfg(target_os = "linux")]

mod world;

use reqwest::StatusCode;
use std::time::Duration;
use world::{
    ALICE, BROKER, CLIENT, REDIRECT, Running, TEAM,
    browser::{Browser, authorization, parameter, renew, signed_in, verified},
    github::Answering,
};

use zae_tunnel_issuer::{Lives, renewal::RETRY};

/// Takes `person` off the team admitted to [`BROKER`], or puts them back, at GitHub.
fn on_the_team(issuer: &Running, person: u64, on: bool) {
    let mut github = issuer.github().world();
    let team = github.teams.iter_mut().find(|team| team.slug == TEAM);
    let members = &mut team.unwrap().members;
    match on {
        true => members.insert(person),
        false => members.remove(&person),
    };
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renewal_with_no_secret_gives_a_token_for_the_same_broker_person_and_client() {
    let issuer = Running::with_github().await;
    let first = signed_in(&issuer, ALICE, BROKER).await;
    let refresh = first["refresh_token"].as_str().expect("a refresh token");
    let (status, renewed) = renew(&issuer, refresh).await;
    println!("{status}: {renewed:#}");
    assert_eq!(status, StatusCode::OK, "{renewed}");
    let next = renewed["refresh_token"]
        .as_str()
        .expect("a new refresh token");
    assert_ne!(next, refresh);
    let (_, claims) = verified(&issuer, renewed["access_token"].as_str().unwrap()).await;
    println!("{claims:#}");
    assert_eq!(claims["aud"], BROKER);
    assert_eq!(claims["sub"], format!("github:{ALICE}"));
    assert_eq!(claims["client_id"], CLIENT);
    let (_, before) = verified(&issuer, first["access_token"].as_str().unwrap()).await;
    assert_ne!(claims["jti"], before["jti"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_taken_off_the_team_is_refused_at_the_next_renewal_and_stays_out_until_they_sign_in_again()
 {
    let issuer = Running::with_github().await;
    let first = signed_in(&issuer, ALICE, BROKER).await;
    let (status, renewed) = renew(&issuer, first["refresh_token"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{renewed}");
    let refresh = renewed["refresh_token"].as_str().unwrap();

    on_the_team(&issuer, ALICE, false);
    let (status, refused) = renew(&issuer, refresh).await;
    println!("off the team: {status} {refused}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"], "invalid_grant");

    // Put back, the refresh token stays dead: the refusal revoked its family.
    on_the_team(&issuer, ALICE, true);
    let (status, refused) = renew(&issuer, refresh).await;
    println!("back on the team, the old refresh token: {status} {refused}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"], "invalid_grant");
    let again = signed_in(&issuer, ALICE, BROKER).await;
    let (_, before) = verified(&issuer, first["access_token"].as_str().unwrap()).await;
    let (_, after) = verified(&issuer, again["access_token"].as_str().unwrap()).await;
    println!("a new sign-in: sub {}", after["sub"]);
    assert_eq!(after["sub"], before["sub"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renewal_while_github_cannot_be_asked_spends_nothing_and_the_same_refresh_token_renews_later()
 {
    let issuer = Running::with_github().await;
    let first = signed_in(&issuer, ALICE, BROKER).await;
    let refresh = first["refresh_token"].as_str().unwrap();
    for (answering, status, error) in [
        (
            Answering::Unavailable,
            StatusCode::SERVICE_UNAVAILABLE,
            "temporarily_unavailable",
        ),
        (
            Answering::Silent,
            StatusCode::SERVICE_UNAVAILABLE,
            "temporarily_unavailable",
        ),
        // A rate limit is GitHub not answering for now, and no refusal of the App.
        (
            Answering::RateLimited,
            StatusCode::SERVICE_UNAVAILABLE,
            "temporarily_unavailable",
        ),
        (
            Answering::SlowedDown,
            StatusCode::SERVICE_UNAVAILABLE,
            "temporarily_unavailable",
        ),
        // GitHub refuses the App itself, which its operator puts right.
        (
            Answering::Refusing,
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
        ),
    ] {
        issuer.github().answering(answering);
        let (answered, body) = renew(&issuer, refresh).await;
        println!("{answering:?}: {answered} {body}");
        assert_eq!(answered, status, "{answering:?}");
        assert_eq!(body["error"], error, "{answering:?}");
        assert!(body.get("access_token").is_none(), "{body}");
    }
    // A sign-in meanwhile comes back with no code.
    issuer.github().answering(Answering::Unavailable);
    let browser = Browser {
        issuer: &issuer,
        person: ALICE,
    };
    let back = browser
        .sign_in(&authorization(CLIENT, Some(BROKER)))
        .await
        .at();
    println!("a sign-in meanwhile: {back}");
    assert!(back.as_str().starts_with(REDIRECT), "{back}");
    let error = parameter(&back, "error");
    assert_eq!(error.as_deref(), Some("temporarily_unavailable"));

    issuer.github().answering(Answering::AsGitHub);
    let (status, renewed) = renew(&issuer, refresh).await;
    println!("GitHub answers again: {status}");
    assert_eq!(status, StatusCode::OK, "{renewed}");
    let (_, claims) = verified(&issuer, renewed["access_token"].as_str().unwrap()).await;
    assert_eq!(claims["sub"], format!("github:{ALICE}"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renewal_while_the_token_key_cannot_sign_spends_nothing_and_the_same_refresh_token_renews_later()
 {
    let issuer = Running::with_github().await;
    let first = signed_in(&issuer, ALICE, BROKER).await;
    let refresh = first["refresh_token"].as_str().unwrap();
    let kms = aws_sdk_kms::Client::new(&issuer.emulator.config);
    kms.disable_key()
        .key_id(&issuer.token_key)
        .send()
        .await
        .unwrap();
    let (status, body) = renew(&issuer, refresh).await;
    println!("the token key disabled: {status} {body}");
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body.get("access_token").is_none(), "{body}");

    kms.enable_key()
        .key_id(&issuer.token_key)
        .send()
        .await
        .unwrap();
    let (status, renewed) = renew(&issuer, refresh).await;
    println!("the token key enabled: {status}");
    assert_eq!(status, StatusCode::OK, "{renewed}");
    let (_, claims) = verified(&issuer, renewed["access_token"].as_str().unwrap()).await;
    assert_eq!(claims["sub"], format!("github:{ALICE}"));
}

/// The library hands a renewal's answer back for the refresh token it spent, for
/// [`RETRY`]: a person removed within it gets nothing, because GitHub is asked first.
#[tokio::test(flavor = "multi_thread")]
async fn within_the_retry_window_a_replay_of_a_spent_refresh_token_by_a_person_removed_gets_nothing()
 {
    // Fixed, and no setting (spec #360, decision 24).
    assert_eq!(RETRY, Duration::from_secs(30));
    let issuer = Running::with_github().await;
    let first = signed_in(&issuer, ALICE, BROKER).await;
    let spent = first["refresh_token"].as_str().unwrap();
    let started = std::time::Instant::now();
    let (status, renewed) = renew(&issuer, spent).await;
    assert_eq!(status, StatusCode::OK, "{renewed}");
    // A retry, as after an answer lost on the way: the same answer, while admitted.
    let (status, again) = renew(&issuer, spent).await;
    println!("a retry while on the team: {status}");
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["refresh_token"], renewed["refresh_token"]);
    assert_eq!(again["access_token"], renewed["access_token"]);

    on_the_team(&issuer, ALICE, false);
    let (status, replayed) = renew(&issuer, spent).await;
    let after = started.elapsed();
    println!("a replay {after:?} after the renewal, off the team: {status} {replayed}");
    assert!(after < RETRY, "the replay came after the window");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(replayed["error"], "invalid_grant");
    assert!(replayed.get("access_token").is_none(), "{replayed}");
    let next = renewed["refresh_token"].as_str().unwrap();
    let (status, refused) = renew(&issuer, next).await;
    println!("the refresh token it gave: {status} {refused}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(refused.get("access_token").is_none(), "{refused}");
}

/// An access token's life from its claims, and from the token endpoint's answer.
async fn lasts(issuer: &Running, answer: &serde_json::Value) -> Duration {
    let (_, claims) = verified(issuer, answer["access_token"].as_str().unwrap()).await;
    let (iat, exp) = (
        claims["iat"].as_u64().unwrap(),
        claims["exp"].as_u64().unwrap(),
    );
    assert_eq!(answer["expires_in"].as_u64(), Some(exp - iat), "{answer}");
    Duration::from_secs(exp - iat)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_access_token_lasts_five_minutes_by_default_and_as_long_as_the_issuer_is_set_to() {
    // Spec #360, decision 25.
    let lives = Lives::default();
    assert_eq!(lives.sign_in, Duration::from_hours(8));
    assert_eq!(lives.access_token, Duration::from_mins(5));
    let issuer = Running::with_github().await;
    let answer = signed_in(&issuer, ALICE, BROKER).await;
    let by_default = lasts(&issuer, &answer).await;
    println!("by default: {by_default:?}");
    assert_eq!(by_default, lives.access_token);

    let set = Duration::from_mins(2);
    let issuer = Running::with_github_and(|settings| settings.lives.access_token = set).await;
    let answer = signed_in(&issuer, ALICE, BROKER).await;
    let signed = lasts(&issuer, &answer).await;
    let (_, renewed) = renew(&issuer, answer["refresh_token"].as_str().unwrap()).await;
    let renewed = lasts(&issuer, &renewed).await;
    println!("set to {set:?}: {signed:?}, and renewed {renewed:?}");
    assert_eq!((signed, renewed), (set, set));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_ends_its_life_after_the_sign_in_at_github_whatever_was_renewed_in_between() {
    // Short, so that the test waits it out.
    let life = Duration::from_secs(4);
    let issuer = Running::with_github_and(|settings| settings.lives.sign_in = life).await;
    // The sign-in at GitHub happens between the two.
    let before = std::time::Instant::now();
    let first = signed_in(&issuer, ALICE, BROKER).await;
    let after = std::time::Instant::now();
    let (status, renewed) = renew(&issuer, first["refresh_token"].as_str().unwrap()).await;
    println!(
        "renewed {:?} after the sign-in began: {status}",
        before.elapsed()
    );
    assert_eq!(status, StatusCode::OK, "{renewed}");
    assert!(before.elapsed() < life);
    tokio::time::sleep_until((after + life).into()).await;
    let (status, refused) = renew(&issuer, renewed["refresh_token"].as_str().unwrap()).await;
    println!(
        "{:?} after the sign-in: {status} {refused}",
        after.elapsed()
    );
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"], "invalid_grant");
    assert!(refused.get("access_token").is_none(), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_request_that_names_a_parameter_twice_is_refused_and_a_removed_person_gets_nothing()
{
    let issuer = Running::with_github().await;
    let first = signed_in(&issuer, ALICE, BROKER).await;
    let refresh = first["refresh_token"].as_str().unwrap();
    on_the_team(&issuer, ALICE, false);
    let twice = [
        (
            "refresh_token twice",
            vec![
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh),
                ("refresh_token", refresh),
                ("client_id", CLIENT),
            ],
        ),
        (
            "grant_type twice",
            vec![
                ("grant_type", "refresh_token"),
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh),
                ("client_id", CLIENT),
            ],
        ),
        (
            "scope twice",
            vec![
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh),
                ("scope", "tunnels"),
                ("scope", "tunnels"),
                ("client_id", CLIENT),
            ],
        ),
    ];
    for (case, form) in twice {
        let answer = issuer.post("/token", &form).await;
        let status = answer.status();
        let body: serde_json::Value = answer.json().await.unwrap();
        println!("{case}: {status} {body}");
        assert_eq!(status, StatusCode::BAD_REQUEST, "{case}");
        assert_eq!(body["error"], "invalid_request", "{case}");
        assert!(body.get("access_token").is_none(), "{case}");
    }
    // Asked once, the renewal is GitHub's to decide, and it is refused.
    let (status, refused) = renew(&issuer, refresh).await;
    println!("once: {status} {refused}");
    assert_eq!(refused["error"], "invalid_grant");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renewal_after_github_ends_the_installation_s_token_early_asks_for_a_new_one() {
    let issuer = Running::with_github().await;
    let first = signed_in(&issuer, ALICE, BROKER).await;
    issuer.github().end_installation_tokens();
    let (status, body) = renew(&issuer, first["refresh_token"].as_str().unwrap()).await;
    println!("the installation's token ended: {status} {body}");
    assert_eq!(status, StatusCode::OK, "{body}");
    let browser = Browser {
        issuer: &issuer,
        person: ALICE,
    };
    issuer.github().end_installation_tokens();
    let back = browser
        .sign_in(&authorization(CLIENT, Some(BROKER)))
        .await
        .at();
    println!("a sign-in after: {back}");
    assert!(parameter(&back, "code").is_some(), "{back}");
}
