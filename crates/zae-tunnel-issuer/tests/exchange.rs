//! An authorization code exchanged: before the issuer gives a token for one it asks GitHub
//! again whether the person is admitted. Run against AWS's emulator and the stand-in for
//! GitHub.
#![cfg(target_os = "linux")]

mod world;

use aws_smithy_runtime_api::{
    client::{
        http::{
            HttpClient, HttpConnector, HttpConnectorFuture, HttpConnectorSettings,
            SharedHttpClient, SharedHttpConnector,
        },
        orchestrator::{HttpRequest, HttpResponse},
        runtime_components::RuntimeComponents,
    },
    http::StatusCode as Answered,
};
use aws_smithy_types::body::SdkBody;
use reqwest::StatusCode;
use world::{
    ALICE, BROKER, CLIENT, REDIRECT, Running, TEAM,
    browser::{Browser, VERIFIER, authorization, exchange, parameter, renew, verified},
    github::Answering,
};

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

/// A sign-in of `person` as far as the code the issuer sends the client back with.
async fn code_for(issuer: &Running, person: u64) -> String {
    let browser = Browser { issuer, person };
    let back = browser
        .sign_in(&authorization(CLIENT, Some(BROKER)))
        .await
        .at();
    parameter(&back, "code").unwrap_or_else(|| panic!("no code: {back}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_taken_off_the_team_before_their_code_is_exchanged_gets_no_token() {
    let issuer = Running::with_github().await;
    let code = code_for(&issuer, ALICE).await;
    on_the_team(&issuer, ALICE, false);
    let (status, refused) = exchange(&issuer, &code).await;
    println!("exchange after removal: {status} {refused}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"], "invalid_grant");
    assert!(refused.get("access_token").is_none(), "{refused}");
    assert!(refused.get("refresh_token").is_none(), "{refused}");

    // Put back, the code stays dead, as a refused renewal's refresh token does.
    on_the_team(&issuer, ALICE, true);
    let (status, refused) = exchange(&issuer, &code).await;
    println!("back on the team, the old code: {status} {refused}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"], "invalid_grant");
    let code = code_for(&issuer, ALICE).await;
    let (status, tokens) = exchange(&issuer, &code).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_still_on_the_team_exchanges_their_code_for_both_tokens() {
    let issuer = Running::with_github().await;
    let code = code_for(&issuer, ALICE).await;
    let (status, tokens) = exchange(&issuer, &code).await;
    println!("exchange while on the team: {status}");
    assert_eq!(status, StatusCode::OK, "{tokens}");
    assert!(tokens["refresh_token"].is_string(), "{tokens}");
    let (_, claims) = verified(&issuer, tokens["access_token"].as_str().unwrap()).await;
    assert_eq!(claims["aud"], BROKER);
    assert_eq!(claims["sub"], format!("github:{ALICE}"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_exchange_while_github_cannot_be_asked_gives_no_token_and_spends_nothing() {
    let issuer = Running::with_github().await;
    let code = code_for(&issuer, ALICE).await;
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
        let (answered, body) = exchange(&issuer, &code).await;
        println!("{answering:?}: {answered} {body}");
        assert_eq!(answered, status, "{answering:?}");
        assert_eq!(body["error"], error, "{answering:?}");
        assert!(body.get("access_token").is_none(), "{body}");
        assert!(body.get("refresh_token").is_none(), "{body}");
    }
    issuer.github().answering(Answering::AsGitHub);
    let (status, tokens) = exchange(&issuer, &code).await;
    println!("GitHub answers again: {status}");
    assert_eq!(status, StatusCode::OK, "{tokens}");
}

/// A code exchanged once is the library's to refuse, and it revokes what the code gave:
/// the check before an exchange does not take that over, also for a person removed since.
#[tokio::test(flavor = "multi_thread")]
async fn a_code_exchanged_twice_revokes_the_sign_in_it_gave() {
    let issuer = Running::with_github().await;
    let code = code_for(&issuer, ALICE).await;
    let (status, tokens) = exchange(&issuer, &code).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    on_the_team(&issuer, ALICE, false);
    let (status, refused) = exchange(&issuer, &code).await;
    println!("the code again: {status} {refused}");
    assert_eq!(refused["error"], "invalid_grant");
    on_the_team(&issuer, ALICE, true);
    let (status, refused) = renew(&issuer, tokens["refresh_token"].as_str().unwrap()).await;
    println!("the refresh token it gave: {status} {refused}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"], "invalid_grant");
}

/// What DynamoDB answers to a read of a code, in place of the emulator.
#[derive(Clone, Debug)]
enum CodeRead {
    /// Nothing there, as while another exchange holds the code.
    Nothing,
    Fails,
    /// A record as it was before, or as it never was.
    Stale(String),
}

#[derive(Clone, Debug)]
struct CodesAnswered {
    emulator: SharedHttpClient,
    read: CodeRead,
}

#[derive(Debug)]
struct Connector {
    emulator: SharedHttpConnector,
    read: CodeRead,
}

impl HttpClient for CodesAnswered {
    fn http_connector(
        &self,
        settings: &HttpConnectorSettings,
        components: &RuntimeComponents,
    ) -> SharedHttpConnector {
        SharedHttpConnector::new(Connector {
            emulator: self.emulator.http_connector(settings, components),
            read: self.read.clone(),
        })
    }
}

impl HttpConnector for Connector {
    fn call(&self, request: HttpRequest) -> HttpConnectorFuture {
        let reads = request.headers().get("x-amz-target") == Some("DynamoDB_20120810.GetItem");
        let body = request.body().bytes().unwrap_or_default();
        if !(reads && String::from_utf8_lossy(body).contains("\"code#")) {
            return self.emulator.call(request);
        }
        let (status, body) = match &self.read {
            CodeRead::Nothing => (200, "{}".to_owned()),
            CodeRead::Fails => (400, r#"{"__type":"ValidationException"}"#.to_owned()),
            CodeRead::Stale(data) => {
                let item = serde_json::json!({"Item": {"data": {"S": data}}});
                (200, item.to_string())
            }
        };
        let status = Answered::try_from(status).expect("a status");
        HttpConnectorFuture::ready(Ok(HttpResponse::new(status, SdkBody::from(body))))
    }
}

/// Starts the issuer again with its reads of a code answered as `read` says.
async fn reading_codes(issuer: &mut Running, read: CodeRead) {
    let emulator = issuer.emulator.config.http_client().expect("a client");
    issuer.emulator.config = issuer
        .emulator
        .config
        .to_builder()
        .http_client(CodesAnswered { emulator, read })
        .build();
    issuer.configure(|_| ()).await;
}

/// The library takes a code to check it and puts back one whose exchange it refuses. So a
/// code that the check finds nothing of may be there again when the library takes it, and
/// is not passed on: a person removed would otherwise get a token by sending the same code
/// twice at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_code_the_check_finds_nothing_of_is_not_passed_on() {
    let mut issuer = Running::with_github().await;
    let code = code_for(&issuer, ALICE).await;
    on_the_team(&issuer, ALICE, false);
    reading_codes(&mut issuer, CodeRead::Nothing).await;
    let (status, refused) = exchange(&issuer, &code).await;
    println!("the read finds nothing: {status} {refused}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"], "invalid_grant");
    assert!(refused.get("access_token").is_none(), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_exchange_whose_code_cannot_be_read_gives_no_token() {
    let mut issuer = Running::with_github().await;
    let code = code_for(&issuer, ALICE).await;
    on_the_team(&issuer, ALICE, false);
    reading_codes(&mut issuer, CodeRead::Fails).await;
    let (status, refused) = exchange(&issuer, &code).await;
    println!("the read fails: {status} {refused}");
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused["error"], "temporarily_unavailable");
    assert!(refused.get("access_token").is_none(), "{refused}");
}

/// The record of the one code in the issuer's table, as its item holds it.
async fn code_record(issuer: &Running) -> String {
    let items = issuer.dynamodb.scan().table_name(&issuer.table);
    let items = items.send().await.unwrap();
    let mut codes = items.items().iter().filter(|item| {
        let key = item["pk"].as_s().unwrap();
        key.starts_with("code#")
    });
    codes.next().expect("a code")["data"]
        .as_s()
        .unwrap()
        .clone()
}

/// The check asks GitHub between its read of a code and the refusal, and another exchange
/// of the code may be answered meanwhile. Its record is how a replay of the code is known,
/// and the refusal leaves it.
#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_leaves_the_record_of_a_code_exchanged_meanwhile() {
    let mut issuer = Running::with_github().await;
    let code = code_for(&issuer, ALICE).await;
    let before = code_record(&issuer).await;
    let (status, tokens) = exchange(&issuer, &code).await;
    assert_eq!(status, StatusCode::OK, "{tokens}");
    on_the_team(&issuer, ALICE, false);
    let config = issuer.emulator.config.clone();
    reading_codes(&mut issuer, CodeRead::Stale(before)).await;
    let (status, refused) = exchange(&issuer, &code).await;
    println!("refused on what was read before: {status} {refused}");
    assert_eq!(refused["error"], "invalid_grant");

    issuer.emulator.config = config;
    issuer.configure(|_| ()).await;
    on_the_team(&issuer, ALICE, true);
    let (status, refused) = exchange(&issuer, &code).await;
    println!("the code again: {status} {refused}");
    assert_eq!(refused["error"], "invalid_grant");
    let (status, refused) = renew(&issuer, tokens["refresh_token"].as_str().unwrap()).await;
    println!("the refresh token it gave: {status} {refused}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"], "invalid_grant");
}

/// The table may still hold a code that has expired, and nobody is asked about it.
#[tokio::test(flavor = "multi_thread")]
async fn an_expired_code_is_refused_without_github_being_asked() {
    let mut issuer = Running::with_github().await;
    let code = code_for(&issuer, ALICE).await;
    let mut record: serde_json::Value = serde_json::from_str(&code_record(&issuer).await).unwrap();
    record["expires_at"] = serde_json::json!({"secs_since_epoch": 1, "nanos_since_epoch": 0});
    reading_codes(&mut issuer, CodeRead::Stale(record.to_string())).await;
    issuer.github().answering(Answering::Unavailable);
    let (status, refused) = exchange(&issuer, &code).await;
    println!("an expired code: {status} {refused}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"], "invalid_grant");
}

/// Sent twice, a parameter reads as absent to the check, while the library takes the first.
#[tokio::test(flavor = "multi_thread")]
async fn an_exchange_that_names_a_parameter_twice_is_refused_and_a_removed_person_gets_nothing() {
    let issuer = Running::with_github().await;
    let code = code_for(&issuer, ALICE).await;
    on_the_team(&issuer, ALICE, false);
    let once = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", REDIRECT),
        ("client_id", CLIENT),
        ("code_verifier", VERIFIER),
    ];
    for again in [once[0], once[1]] {
        let mut form = once.to_vec();
        form.push(again);
        let answer = issuer.post("/token", &form).await;
        let status = answer.status();
        let body: serde_json::Value = answer.json().await.unwrap();
        println!("{} twice: {status} {body}", again.0);
        assert_eq!(status, StatusCode::BAD_REQUEST, "{}", again.0);
        assert_eq!(body["error"], "invalid_request", "{}", again.0);
        assert!(body.get("access_token").is_none(), "{}", again.0);
    }
}
