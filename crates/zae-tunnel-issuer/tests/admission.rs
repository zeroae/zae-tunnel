//! Admission: a policy for each broker, of one organisation and its teams, written by
//! name and enforced by GitHub's ids (spec #360, decisions 19 and 20). Run against AWS's
//! emulator and the stand-in for GitHub.
#![cfg(target_os = "linux")]

mod world;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::StatusCode;
use serde_json::Value;
use world::{
    ALICE, BOB, BROKER, CAROL, CLIENT, ORGANIZATION, Running, TEAM,
    browser::{Browser, authorization, parameter, renew, signed_in},
};
use zae_tunnel_issuer::{Admission, Team, Teams};

/// A second broker on the same issuer.
const PROD: &str = "https://prod.example.test";
/// The team admitted to [`PROD`], and its one member.
const PROD_TEAM: &str = "prod-people";
const DAVE: u64 = 1004;

fn admission(addresses: &[&str], teams: Teams) -> Admission {
    Admission {
        addresses: addresses
            .iter()
            .map(|address| address.to_string())
            .collect(),
        organization: ORGANIZATION.to_owned(),
        teams,
    }
}

/// A token's claims, read and not verified: `tests/sign_in.rs` verifies the signature.
fn claims(token: &str) -> Value {
    let claims = token.split('.').nth(1).unwrap();
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(claims).unwrap()).unwrap()
}

/// Where a sign-in of `person` for `resource` leaves the client: with a code, or with
/// the error and why.
async fn sign_in(issuer: &Running, person: u64, resource: &str) -> Result<String, String> {
    let browser = Browser { issuer, person };
    let back = browser
        .sign_in(&authorization(CLIENT, Some(resource)))
        .await;
    let back = back.at();
    match parameter(&back, "code") {
        Some(code) => Ok(code),
        None => Err(format!(
            "{}: {}",
            parameter(&back, "error").unwrap_or_default(),
            parameter(&back, "error_description").unwrap_or_default()
        )),
    }
}

/// An issuer with [`BROKER`] admitting the team of the world and [`PROD`] admitting
/// [`PROD_TEAM`], whose one member is [`DAVE`].
async fn two_brokers() -> Running {
    let issuer = Running::with_github_and(|settings| {
        let prod = Teams::Of(vec![Team::named(PROD_TEAM)]);
        settings.admissions.push(admission(&[PROD], prod));
    })
    .await;
    issuer.github().person(DAVE, "dave");
    issuer.github().team(ORGANIZATION, 502, PROD_TEAM, &[DAVE]);
    issuer
}

#[tokio::test(flavor = "multi_thread")]
async fn two_brokers_on_one_issuer_admit_each_its_own_team_and_share_nobody() {
    let issuer = two_brokers().await;
    for (person, login, admitted, refused) in
        [(ALICE, "alice", BROKER, PROD), (DAVE, "dave", PROD, BROKER)]
    {
        let body = signed_in(&issuer, person, admitted).await;
        let token = body["access_token"].as_str().unwrap();
        let claims = claims(token);
        println!("{login} at {admitted}: aud {}", claims["aud"]);
        assert_eq!(claims["aud"], admitted);

        let left = sign_in(&issuer, person, refused).await;
        println!("{login} at {refused}: {left:?}");
        let why = format!("access_denied: {login} is not admitted to {refused}; ask its operator");
        assert_eq!(left, Err(why));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_and_a_refresh_token_cannot_be_retargeted_to_another_broker() {
    let issuer = two_brokers().await;
    let code = sign_in(&issuer, ALICE, BROKER).await.unwrap();
    let tokens = signed_in(&issuer, ALICE, BROKER).await;
    let refresh = tokens["refresh_token"].as_str().unwrap();

    // Both resources are known to the issuer. Only BROKER admitted Alice.
    for mut form in [
        vec![
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", world::REDIRECT),
            ("code_verifier", world::browser::VERIFIER),
        ],
        vec![("grant_type", "refresh_token"), ("refresh_token", refresh)],
    ] {
        form.extend([("client_id", CLIENT), ("resource", PROD)]);
        let answer = issuer.post("/token", &form).await;
        let status = answer.status();
        let body: Value = answer.json().await.unwrap();
        assert_eq!(status, StatusCode::BAD_REQUEST, "{}", form[0].1);
        assert_eq!(body["error"], "invalid_target", "{}", form[0].1);
        assert!(body.get("access_token").is_none());
        assert!(body.get("refresh_token").is_none());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_broker_with_several_addresses_admits_by_one_policy_and_a_token_names_the_one_asked_for()
{
    const ALIAS: &str = "https://tunnels.example.test";
    let issuer = Running::with_github_and(|settings| {
        settings.admissions[0].addresses.push(ALIAS.to_owned());
    })
    .await;
    for address in [BROKER, ALIAS] {
        let body = signed_in(&issuer, ALICE, address).await;
        let aud = &claims(body["access_token"].as_str().unwrap())["aud"];
        println!("alice at {address}: aud {aud}");
        assert_eq!(aud, address);
        let (status, renewed) = renew(&issuer, body["refresh_token"].as_str().unwrap()).await;
        let aud = &claims(renewed["access_token"].as_str().unwrap())["aud"];
        println!("alice renewed at {address}: {status}, aud {aud}");
        assert_eq!(aud, address);

        let left = sign_in(&issuer, BOB, address).await;
        println!("bob at {address}: {left:?}");
        let why = format!("access_denied: bob is not admitted to {address}; ask its operator");
        assert_eq!(left, Err(why));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_on_any_of_a_policy_s_teams_is_admitted() {
    let issuer = Running::with_github_and(|settings| {
        let Teams::Of(teams) = &mut settings.admissions[0].teams else {
            unreachable!()
        };
        teams.push(Team::named("ops-people"));
    })
    .await;
    issuer
        .github()
        .team(ORGANIZATION, 503, "ops-people", &[BOB]);
    for (person, login) in [(ALICE, "alice"), (BOB, "bob")] {
        let left = sign_in(&issuer, person, BROKER).await;
        println!(
            "{login}: {}",
            if left.is_ok() { "a code" } else { "no code" }
        );
        assert!(left.is_ok(), "{login}: {left:?}");
    }
    let left = sign_in(&issuer, CAROL, BROKER).await;
    println!("carol: {left:?}");
    let why = format!("access_denied: carol is not admitted to {BROKER}; ask its operator");
    assert_eq!(left, Err(why));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_broker_with_an_empty_list_of_teams_or_with_no_policy_admits_nobody() {
    const EMPTY: &str = "https://empty.example.test";
    const NOWHERE: &str = "https://nowhere.example.test";
    let issuer = Running::with_github_and(|settings| {
        settings
            .admissions
            .push(admission(&[EMPTY], Teams::Of(Vec::new())));
    })
    .await;
    for (person, login) in [(ALICE, "alice"), (BOB, "bob"), (CAROL, "carol")] {
        let left = sign_in(&issuer, person, EMPTY).await;
        println!("{login} at {EMPTY}: {left:?}");
        let why = format!("access_denied: {login} is not admitted to {EMPTY}; ask its operator");
        assert_eq!(left, Err(why));
        let left = sign_in(&issuer, person, NOWHERE).await;
        println!("{login} at {NOWHERE}: {left:?}");
        assert!(left.unwrap_err().starts_with("invalid_target:"));
    }
}

/// The id of [`TEAM`] in the world.
const TEAM_ID: u64 = 501;

#[tokio::test(flavor = "multi_thread")]
async fn a_renamed_team_keeps_its_members_and_its_old_name_given_to_another_team_admits_nobody_new()
{
    let issuer = Running::with_github().await;
    let first = signed_in(&issuer, ALICE, BROKER).await;
    let mut refresh = first["refresh_token"].as_str().unwrap().to_owned();

    issuer.github().rename_team(TEAM_ID, "tunnel-folk");
    let (status, renewed) = renew(&issuer, &refresh).await;
    println!("alice renews after the rename: {status}");
    assert_eq!(status, StatusCode::OK, "{renewed}");
    refresh = renewed["refresh_token"].as_str().unwrap().to_owned();
    let left = sign_in(&issuer, ALICE, BROKER).await;
    println!(
        "alice signs in after the rename: {}",
        if left.is_ok() { "a code" } else { "no code" }
    );
    assert!(left.is_ok(), "{left:?}");

    // Another team takes the old name, with Bob on it.
    issuer.github().team(ORGANIZATION, 601, TEAM, &[BOB]);
    let left = sign_in(&issuer, BOB, BROKER).await;
    println!("bob, on the team that took the name: {left:?}");
    let why = format!("access_denied: bob is not admitted to {BROKER}; ask its operator");
    assert_eq!(left, Err(why));
    let (status, renewed) = renew(&issuer, &refresh).await;
    println!("alice renews after the name was taken: {status}");
    assert_eq!(status, StatusCode::OK, "{renewed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn with_its_team_deleted_a_broker_refuses_everybody_even_on_a_new_team_of_the_same_name() {
    let issuer = Running::with_github().await;
    let first = signed_in(&issuer, ALICE, BROKER).await;
    let refresh = first["refresh_token"].as_str().unwrap();

    issuer.github().delete_team(TEAM_ID);
    issuer.github().team(ORGANIZATION, 601, TEAM, &[ALICE, BOB]);
    let (status, refused) = renew(&issuer, refresh).await;
    println!("alice renews after the delete: {status} {refused}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"], "invalid_grant");
    for (person, login) in [(ALICE, "alice"), (BOB, "bob"), (CAROL, "carol")] {
        let left = sign_in(&issuer, person, BROKER).await;
        println!("{login} after the delete: {left:?}");
        let why = format!("access_denied: {login} is not admitted to {BROKER}; ask its operator");
        assert_eq!(left, Err(why));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_whole_organisation_is_admitted_where_its_policy_says_so() {
    const EVERYONE: &str = "https://everyone.example.test";
    let issuer = Running::with_github_and(|settings| {
        let whole = admission(&[EVERYONE], Teams::WholeOrganization);
        settings.admissions.push(whole);
    })
    .await;
    for (person, login) in [(ALICE, "alice"), (BOB, "bob")] {
        let body = signed_in(&issuer, person, EVERYONE).await;
        let (status, renewed) = renew(&issuer, body["refresh_token"].as_str().unwrap()).await;
        println!("{login} at {EVERYONE}: a token, renewed {status}");
        assert_eq!(status, StatusCode::OK, "{renewed}");
    }
    let left = sign_in(&issuer, CAROL, EVERYONE).await;
    println!("carol, of another organisation, at {EVERYONE}: {left:?}");
    let why = format!("access_denied: carol is not admitted to {EVERYONE}; ask its operator");
    assert_eq!(left, Err(why));
    // The team's broker is not opened to the organisation by it.
    let left = sign_in(&issuer, BOB, BROKER).await;
    println!("bob at {BROKER}: {left:?}");
    assert!(left.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_operator_points_a_policy_at_another_team_of_the_same_name_by_its_id_and_the_old_team_s_members_get_no_token()
 {
    let mut issuer = Running::with_github().await;
    let first = signed_in(&issuer, ALICE, BROKER).await;
    let refresh = first["refresh_token"].as_str().unwrap();
    issuer.github().rename_team(TEAM_ID, "tunnel-folk");
    issuer.github().team(ORGANIZATION, 601, TEAM, &[BOB]);
    let left = sign_in(&issuer, BOB, BROKER).await;
    println!("bob, before the policy names team 601: {left:?}");
    assert!(left.is_err());

    // As the crate's README tells an operator: the team's id written beside its name.
    issuer
        .configure(|settings| {
            let id = Some(601);
            let team = Team {
                name: TEAM.to_owned(),
                id,
            };
            settings.admissions[0].teams = Teams::Of(vec![team]);
        })
        .await;
    let (status, refused) = renew(&issuer, refresh).await;
    println!("alice renews after: {status} {refused}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"], "invalid_grant");
    let left = sign_in(&issuer, ALICE, BROKER).await;
    println!("alice signs in after: {left:?}");
    let why = format!("access_denied: alice is not admitted to {BROKER}; ask its operator");
    assert_eq!(left, Err(why));
    let left = sign_in(&issuer, BOB, BROKER).await;
    println!(
        "bob signs in after: {}",
        if left.is_ok() { "a code" } else { "no code" }
    );
    assert!(left.is_ok(), "{left:?}");
}
