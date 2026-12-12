//! A person signs in at GitHub through the issuer, from a browser, and the client they
//! came from gets a token for one broker; or they read why not. Run against AWS's
//! emulator and the stand-in for GitHub.
#![cfg(target_os = "linux")]

mod world;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::StatusCode;
use world::{
    ALICE, BOB, BROKER, CAROL, CLIENT, REDIRECT, Running,
    browser::{Browser, Left, authorization, exchange, parameter, signed_in, verified},
    github::Answering,
};
use zae_tunnel_issuer::github::PATIENCE;

#[tokio::test(flavor = "multi_thread")]
async fn a_member_of_the_team_gets_a_token_for_the_one_broker_asked_for() {
    let issuer = Running::with_github().await;
    let body = signed_in(&issuer, ALICE, BROKER).await;
    let token = body["access_token"].as_str().expect("an access token");
    let (header, claims) = verified(&issuer, token).await;
    println!("{header:?}\n{claims:#}");
    assert_eq!(header.alg, jsonwebtoken::Algorithm::RS256);
    assert_eq!(header.typ.as_deref(), Some("at+jwt"));
    assert_eq!(claims["iss"], issuer.address);
    assert_eq!(claims["aud"], BROKER);
    assert_eq!(claims["sub"], format!("github:{ALICE}"));
    assert_eq!(claims["client_id"], CLIENT);
    assert_eq!(claims["scope"], "tunnels");
    assert!(claims["jti"].as_str().is_some_and(|jti| !jti.is_empty()));
    let (iat, exp) = (
        claims["iat"].as_u64().unwrap(),
        claims["exp"].as_u64().unwrap(),
    );
    assert!(iat < exp, "{claims}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_sign_in_of_the_same_person_has_the_same_subject() {
    let issuer = Running::with_github().await;
    let mut subjects = Vec::new();
    for _ in 0..2 {
        let body = signed_in(&issuer, ALICE, BROKER).await;
        let (_, claims) = verified(&issuer, body["access_token"].as_str().unwrap()).await;
        println!("sub {} jti {}", claims["sub"], claims["jti"]);
        subjects.push(claims["sub"].clone());
    }
    assert_eq!(subjects[0], subjects[1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_off_the_team_is_sent_back_with_why_and_no_code() {
    let issuer = Running::with_github().await;
    // A member of the organisation outside the team, and a person outside the organisation.
    for (person, login) in [(BOB, "bob"), (CAROL, "carol")] {
        let browser = Browser {
            issuer: &issuer,
            person,
        };
        let back = browser.sign_in(&authorization(CLIENT, Some(BROKER))).await;
        let back = back.at();
        println!("{login}: {back}");
        assert!(back.as_str().starts_with(REDIRECT), "{back}");
        assert_eq!(parameter(&back, "error").as_deref(), Some("access_denied"));
        let why = format!("{login} is not admitted to {BROKER}; ask its operator");
        assert_eq!(parameter(&back, "error_description"), Some(why));
        assert_eq!(parameter(&back, "state").as_deref(), Some("client-state"));
        assert_eq!(parameter(&back, "code"), None);
    }
}

/// The library signs a token that names no resource for its own default audience, so the
/// issuer refuses such a request itself, before GitHub is asked anything.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_for_no_resource_or_one_outside_the_policy_is_refused_as_invalid_target() {
    let issuer = Running::with_github().await;
    for resource in [None, Some("https://other.example.test")] {
        let browser = Browser {
            issuer: &issuer,
            person: ALICE,
        };
        let back = browser.sign_in(&authorization(CLIENT, resource)).await.at();
        println!("{resource:?}: {back}");
        if let Some(code) = parameter(&back, "code") {
            let (_, body) = exchange(&issuer, &code).await;
            let token = body["access_token"].as_str().unwrap_or_default();
            let claims = token.split('.').nth(1).unwrap_or_default();
            let claims = URL_SAFE_NO_PAD.decode(claims).unwrap_or_default();
            let claims = String::from_utf8_lossy(&claims);
            panic!("{resource:?} was signed for: {claims}");
        }
        assert_eq!(parameter(&back, "error").as_deref(), Some("invalid_target"));
        assert_eq!(parameter(&back, "state").as_deref(), Some("client-state"));
        if resource.is_none() {
            // Our words, and not the library's.
            let why = "ask for one resource, the address of a broker this issuer admits to";
            assert_eq!(parameter(&back, "error_description").as_deref(), Some(why));
        }
    }
    let asked = issuer.github().world().asked.clone();
    assert!(asked.is_empty(), "GitHub was asked {asked:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_other_than_the_registered_one_is_refused_with_no_redirect() {
    use oauth_as::{Client, ClientAuth, ClientId, GrantType, ScopeSet, store::Storage};
    let issuer = Running::with_github().await;
    // A client a configuration before this one registered, still in the table.
    let earlier = Client {
        client_id: ClientId::new("an-earlier-client"),
        auth: ClientAuth::Public,
        grant_types: vec![GrantType::AuthorizationCode, GrantType::RefreshToken],
        redirect_uris: vec![REDIRECT.to_owned()],
        allowed_scopes: ScopeSet::parse("tunnels").unwrap(),
        default_scopes: ScopeSet::empty(),
        name: None,
        registration: None,
    };
    let store = zae_tunnel_issuer::store::Store::new(issuer.dynamodb.clone(), &issuer.table);
    store.put_client(earlier).await.unwrap();
    for client in [
        "another-client",
        "an-earlier-client",
        "https://clients.example.test/cli.json",
    ] {
        let browser = Browser {
            issuer: &issuer,
            person: ALICE,
        };
        let left = browser.sign_in(&authorization(client, Some(BROKER))).await;
        println!("{client}: {left:?}");
        let Left::Page(status, text) = left else {
            panic!("{client} was sent on");
        };
        assert_eq!(status, StatusCode::BAD_REQUEST, "{client}");
        assert!(text.starts_with("invalid_client"), "{client}: {text}");
    }
    let asked = issuer.github().world().asked.clone();
    assert!(asked.is_empty(), "GitHub was asked {asked:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_callback_without_its_cookie_or_with_a_state_used_before_signs_nobody_in() {
    let issuer = Running::with_github().await;
    let browser = Browser {
        issuer: &issuer,
        person: ALICE,
    };
    let request = authorization(CLIENT, Some(BROKER));
    for another_browser_s in [false, true] {
        let github = browser.to_github(&request).await.ok().unwrap();
        // Another browser's cookie, of the name this sign-in's has.
        let (name, _) = github.cookie.split_once('=').unwrap();
        let other = format!("{name}=another-browser-s");
        let cookie = another_browser_s.then_some(other.as_str());
        let left = browser.back(&github.back, cookie).await;
        println!("with {cookie:?}: {left:?}");
        assert!(
            matches!(left, Left::Page(StatusCode::BAD_REQUEST, _)),
            "{left:?}"
        );
        // Nor does the right cookie, once the state has been tried.
        let left = browser.back(&github.back, Some(&github.cookie)).await;
        assert!(
            matches!(left, Left::Page(StatusCode::BAD_REQUEST, _)),
            "{left:?}"
        );
    }
    let github = browser.to_github(&request).await.ok().unwrap();
    let first = browser.back(&github.back, Some(&github.cookie)).await.at();
    assert!(parameter(&first, "code").is_some(), "{first}");
    let again = browser.back(&github.back, Some(&github.cookie)).await;
    println!("the same state again: {again:?}");
    assert!(
        matches!(again, Left::Page(StatusCode::BAD_REQUEST, _)),
        "{again:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_table_holds_nothing_github_gave_after_a_sign_in() {
    let issuer = Running::with_github().await;
    signed_in(&issuer, ALICE, BROKER).await;
    let browser = Browser {
        issuer: &issuer,
        person: BOB,
    };
    browser
        .sign_in(&authorization(CLIENT, Some(BROKER)))
        .await
        .at();
    let given = issuer.github().world().given.clone();
    println!("GitHub gave {given:?}");
    // A person's token, a code for one, and the installation's token.
    for prefix in ["ghu_", "code_", "ghs_"] {
        assert!(
            given.iter().any(|given| given.starts_with(prefix)),
            "{prefix}"
        );
    }
    let table = issuer.dynamodb.scan().table_name(&issuer.table).send();
    let items = format!("{:?}", table.await.unwrap().items());
    for given in &given {
        assert!(!items.contains(given.as_str()), "the table holds {given}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_while_github_refuses_or_does_not_answer_comes_back_with_no_code() {
    let issuer = Running::with_github().await;
    for (answering, error) in [
        (Answering::Refusing, "access_denied"),
        (Answering::Unavailable, "temporarily_unavailable"),
        (Answering::Silent, "temporarily_unavailable"),
    ] {
        issuer.github().answering(answering);
        let browser = Browser {
            issuer: &issuer,
            person: ALICE,
        };
        let started = std::time::Instant::now();
        let back = browser.sign_in(&authorization(CLIENT, Some(BROKER))).await;
        let took = started.elapsed();
        let back = back.at();
        println!("{answering:?} after {took:?}: {back}");
        assert!(back.as_str().starts_with(REDIRECT), "{back}");
        assert_eq!(
            parameter(&back, "error").as_deref(),
            Some(error),
            "{answering:?}"
        );
        assert_eq!(parameter(&back, "code"), None);
        if answering == Answering::Silent {
            // The first question, the code's exchange, is given up after its patience.
            assert!(took >= PATIENCE && took < 2 * PATIENCE, "{took:?}");
        }
    }
    issuer.github().answering(Answering::AsGitHub);
    signed_in(&issuer, ALICE, BROKER).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_while_github_refuses_the_app_itself_tells_the_person_to_tell_the_operator() {
    let issuer = Running::with_github().await;
    // GitHub knows the App by another id than the issuer's, so takes none of its proofs.
    issuer.github().world().app.id = "another-app".to_owned();
    let browser = Browser {
        issuer: &issuer,
        person: ALICE,
    };
    let back = browser
        .sign_in(&authorization(CLIENT, Some(BROKER)))
        .await
        .at();
    println!("{back}");
    assert_eq!(parameter(&back, "error").as_deref(), Some("server_error"));
    let why = "GitHub refused this issuer; tell its operator";
    assert_eq!(parameter(&back, "error_description").as_deref(), Some(why));
    assert_eq!(parameter(&back, "code"), None);
}

/// The authorization request of `authorization`, with its PKCE parameters changed by
/// `change`.
fn with_pkce(change: impl Fn(&str, &str) -> Option<(String, String)>) -> String {
    let request = url::Url::parse(&format!(
        "http://issuer{}",
        authorization(CLIENT, Some(BROKER))
    ))
    .unwrap();
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in request.query_pairs() {
        if let Some((key, value)) = change(&key, &value) {
            query.append_pair(&key, &value);
        }
    }
    format!("/authorize?{}", query.finish())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_takes_only_an_s256_challenge_and_a_code_only_with_its_verifier() {
    let issuer = Running::with_github().await;
    let browser = Browser {
        issuer: &issuer,
        person: ALICE,
    };
    let keep = |key: &str, value: &str| Some((key.to_owned(), value.to_owned()));
    let requests = [
        (
            "no challenge",
            with_pkce(|key, value| {
                (!key.starts_with("code_challenge"))
                    .then(|| keep(key, value))
                    .flatten()
            }),
        ),
        (
            "a plain challenge",
            with_pkce(|key, value| match key {
                "code_challenge" => keep(key, "verifier-verifier-verifier-verifier-verifier"),
                "code_challenge_method" => keep(key, "plain"),
                _ => keep(key, value),
            }),
        ),
    ];
    for (case, request) in requests {
        let left = browser.sign_in(&request).await;
        println!("{case}: {left:?}");
        if let Left::At(back) = &left {
            assert_eq!(parameter(back, "code"), None, "{case}: a code");
            assert_eq!(parameter(back, "error").as_deref(), Some("invalid_request"));
        }
        let asked = issuer.github().world().asked.clone();
        assert!(asked.is_empty(), "{case}: GitHub was asked {asked:?}");
    }

    let back = browser
        .sign_in(&authorization(CLIENT, Some(BROKER)))
        .await
        .at();
    let code = parameter(&back, "code").expect("a code");
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", REDIRECT),
        ("client_id", CLIENT),
        (
            "code_verifier",
            "another-verifier-another-verifier-another-verifier",
        ),
    ];
    let answer = issuer.post("/token", &form).await;
    let status = answer.status();
    let body: serde_json::Value = answer.json().await.unwrap();
    println!("another verifier: {status} {body}");
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "invalid_grant");
    assert!(body.get("access_token").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn two_sign_ins_begun_in_one_browser_each_come_back_with_a_code() {
    let issuer = Running::with_github().await;
    let browser = Browser {
        issuer: &issuer,
        person: ALICE,
    };
    let request = authorization(CLIENT, Some(BROKER));
    let first = browser.to_github(&request).await.expect("at GitHub");
    let second = browser.to_github(&request).await.expect("at GitHub");
    // What a browser keeps: a cookie of the same name replaces the one before it.
    let mut jar = std::collections::BTreeMap::new();
    for cookie in [&first.cookie, &second.cookie] {
        let (name, value) = cookie.split_once('=').unwrap();
        jar.insert(name.to_owned(), value.to_owned());
    }
    let jar: Vec<_> = jar
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    let jar = jar.join("; ");
    for (which, sign_in) in [("the first", &first), ("the second", &second)] {
        let back = browser.back(&sign_in.back, Some(&jar)).await;
        println!("{which}: {back:?}");
        let Left::At(back) = back else {
            panic!("{which}: {back:?}");
        };
        assert!(parameter(&back, "code").is_some(), "{which}: {back}");
    }
}
