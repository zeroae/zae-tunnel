//! The registration of a new GitHub App from a manifest at an issuer that has none yet
//! (#418, ADR-0000-001), against AWS's emulator and a stand-in for GitHub on loopback. The
//! operator's wizard writes the one-time link into the issuer's table; these tests write it
//! as it does.
#![cfg(target_os = "linux")]

#[path = "world/registering.rs"]
mod registering;
mod world;

use std::time::Duration;

use registering::{Answered, ISSUER, ORGANIZATION, PARAMETER, SECRET, World, back, digest};
use serde_json::{Value, json};
use url::Url;
use zae_tunnel_issuer::setup;

#[tokio::test]
async fn a_registration_stores_the_credentials_and_says_where_the_app_is_installed() {
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    assert_eq!(page.status, 200, "{}", page.body);
    let (state, mut manifest) = world.form(&page.body);
    manifest.as_object_mut().unwrap().remove("description");
    assert_eq!(
        manifest,
        json!({
            "name": "zae-tunnel-example-org",
            "url": ISSUER,
            "redirect_url": format!("{ISSUER}/setup/github/callback"),
            "callback_urls": [format!("{ISSUER}/github/callback")],
            "hook_attributes": {"url": format!("{ISSUER}/github/webhook"), "active": false},
            "public": false,
            "default_permissions": {"members": "read"},
            "default_events": [],
        })
    );
    assert!(page.body.contains(&format!("{ISSUER}/github/callback")));

    let returned = world.get(&back("the-code", &state), Some(&cookie)).await;
    // Away from the address that holds the code.
    assert_eq!(returned.status, 303, "{}", returned.body);
    assert_eq!(returned.location.as_deref(), Some(setup::PAGE));
    assert_eq!(world.parameter().await.as_deref(), Some(SECRET));
    assert_eq!(world.key_state().await, "Enabled");
    assert!(world.signs_as_the_app().await);
    let result = world.result().await;
    assert_eq!(result["status"], "registered");
    assert_eq!(result["appId"], "424242");
    assert_eq!(result["clientId"], "Iv23liExampleClient");
    assert_eq!(result["slug"], "zae-tunnel-example-org");
    assert_eq!(result["key"], world.key);

    // The page a browser then has: the App's installation, asked for with its own key.
    let status = world.get(setup::PAGE, Some(&cookie)).await;
    assert!(
        status
            .body
            .contains("/apps/zae-tunnel-example-org/installations/new"),
        "{}",
        status.body
    );
    let checked = format!("{}?installed", setup::PAGE);
    let early = world.get(&checked, Some(&cookie)).await;
    assert!(early.body.contains("not installed yet"), "{}", early.body);
    *world.hub.installation.lock().unwrap() = Some(json!({
        "id": 7007, "app_id": 424242, "target_type": "Organization",
        "account": {"login": "Example-Org", "type": "Organization"},
        "permissions": {"members": "read", "metadata": "read"},
    }));
    let found = world.get(&checked, Some(&cookie)).await;
    assert_eq!(found.status, 200, "{}", found.body);
    assert_eq!(world.result().await["installationId"], "7007");

    // No secret, key or code is in any page, record or redirect.
    let records = world
        .store
        .kept::<Value>(setup::RESULT, setup::APP)
        .await
        .unwrap()
        .unwrap()
        .to_string();
    let jwts = world.hub.asked.lock().unwrap().jwts.clone();
    for text in [
        &page.body,
        &returned.body,
        &status.body,
        &found.body,
        &records,
    ] {
        assert!(!text.contains(SECRET), "{text}");
        assert!(!text.contains("It's a Secret"), "{text}");
        assert!(!text.contains("PRIVATE KEY"), "{text}");
        assert!(!text.contains("the-code"), "{text}");
        for jwt in &jwts {
            assert!(!text.contains(jwt.as_str()), "{text}");
        }
    }
}

#[tokio::test]
async fn outside_setup_mode_the_setup_paths_are_not_found_and_no_code_is_exchanged() {
    for app in [false, true] {
        let world = World::open(|settings| {
            if app {
                settings.github = Some(zae_tunnel_issuer::github::App {
                    web: Url::parse("http://127.0.0.1:1/").unwrap(),
                    api: Url::parse("http://127.0.0.1:1/").unwrap(),
                    id: "424242".to_owned(),
                    client_id: "Iv1.configured".to_owned(),
                    client_secret: "configured".to_owned(),
                    installation: "7".to_owned(),
                    key: settings.setup.as_ref().unwrap().key.clone(),
                });
            } else {
                settings.setup = None;
            }
        })
        .await;
        let token = world.link(false).await;
        for method in ["GET", "POST", "OPTIONS"] {
            for path in [
                setup::PAGE.to_owned(),
                format!("{}?link={token}", setup::PAGE),
                back("a-code", "a-state"),
            ] {
                let answer = world.ask(method, &path, None).await;
                assert_eq!(answer.status, 404, "{method} {path} with an App: {app}");
            }
        }
        assert_eq!(world.exchanged(), Vec::<String>::new());
    }
}

#[tokio::test]
async fn a_link_opens_once_and_a_return_is_taken_once_from_the_browser_that_opened_it() {
    let world = World::start().await;
    let gone = |answer: &Answered| (400..500).contains(&answer.status);

    // A link that does not exist, and one that has been used.
    let none = world.get(&format!("{}?link=none", setup::PAGE), None).await;
    assert!(gone(&none) && none.cookie.is_none(), "{}", none.body);
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let again = world
        .get(&format!("{}?link={token}", setup::PAGE), None)
        .await;
    assert!(gone(&again) && again.cookie.is_none(), "{}", again.body);
    // The page without the cookie of a link.
    let bare = world.get(setup::PAGE, None).await;
    assert!(gone(&bare), "{}", bare.body);

    let (state, _) = world.form(&page.body);
    // A return with a state that is not this page's, or from no browser of a link: it
    // spends the state it names and nothing else.
    let forged = world
        .get(&back("forged", "another-state"), Some(&cookie))
        .await;
    assert!(gone(&forged), "{}", forged.body);
    let other = world.get(&back("stolen", &state), Some("x=y")).await;
    assert!(gone(&other), "{}", other.body);
    assert_eq!(world.exchanged(), Vec::<String>::new());
    assert_eq!(world.parameter().await, None);
    assert_eq!(world.key_state().await, "PendingImport");

    // A page reloaded gives a state of its own, which is taken once.
    let page = world.get(setup::PAGE, Some(&cookie)).await;
    let (state, _) = world.form(&page.body);
    let taken = world.get(&back("the-code", &state), Some(&cookie)).await;
    assert_eq!(taken.status, 303, "{}", taken.body);
    let replayed = world.get(&back("the-code", &state), Some(&cookie)).await;
    assert!(gone(&replayed), "{}", replayed.body);
    assert_eq!(world.exchanged(), ["the-code"]);
}

#[tokio::test]
async fn a_link_past_its_life_opens_nothing() {
    let world = World::start().await;
    world
        .store
        .keep(
            setup::LINK,
            "expired",
            &json!({"again": false}),
            Duration::ZERO,
        )
        .await
        .unwrap();
    // A record's end is a whole second, the one after it was made.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let answer = world
        .get(&format!("{}?link=expired", setup::PAGE), None)
        .await;
    assert!((400..500).contains(&answer.status), "{}", answer.body);
    assert!(answer.cookie.is_none());
}

#[tokio::test]
async fn an_app_that_is_not_the_organisations_or_has_more_than_members_read_is_refused_with_nothing_written()
 {
    for (app, why) in [
        (
            json!({"owner": {"login": "someone-else", "type": "Organization"}}),
            "belongs to",
        ),
        (
            json!({"owner": {"login": ORGANIZATION, "type": "User"}}),
            "belongs to",
        ),
        (json!({"permissions": {"members": "write"}}), "permissions"),
        (
            json!({"permissions": {"members": "read", "contents": "read"}}),
            "permissions",
        ),
        (json!({"events": ["push"]}), "events"),
        (
            json!({"external_url": "https://elsewhere.example.com"}),
            "homepage",
        ),
    ] {
        let world = World::start().await;
        *world.hub.app.lock().unwrap() = app;
        let token = world.link(false).await;
        let (cookie, page) = world.open_link(&token).await;
        let (state, _) = world.form(&page.body);
        let returned = world.get(&back("the-code", &state), Some(&cookie)).await;
        assert_eq!(returned.status, 303, "{why}");
        let result = world.result().await;
        assert_eq!(result["status"], "refused", "{why}");
        assert!(
            result["problem"].as_str().unwrap().contains(why),
            "{result}"
        );
        assert_eq!(result.get("appId"), None, "{why}");
        assert_eq!(world.parameter().await, None, "{why}");
        assert_eq!(world.key_state().await, "PendingImport", "{why}");
    }
}

#[tokio::test]
async fn a_write_that_fails_leaves_the_other_written_and_nothing_written_over() {
    // The parameter appears while the operator is at GitHub.
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    let ssm = aws_sdk_ssm::Client::new(&world.emulator.config);
    ssm.put_parameter()
        .name(PARAMETER)
        .value("another-app-s-secret")
        .r#type(aws_sdk_ssm::types::ParameterType::SecureString)
        .send()
        .await
        .unwrap();
    world.get(&back("the-code", &state), Some(&cookie)).await;
    let result = world.result().await;
    assert_eq!(result["status"], "incomplete", "{result}");
    assert_eq!(result["secretStored"], false);
    assert_eq!(result["keyImported"], true);
    assert_eq!(result["appId"], "424242");
    assert_eq!(
        world.parameter().await.as_deref(),
        Some("another-app-s-secret")
    );
    assert!(world.signs_as_the_app().await);

    // The key cannot take it: the secret is stored all the same.
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    let kms = aws_sdk_kms::Client::new(&world.emulator.config);
    kms.schedule_key_deletion()
        .key_id(&world.key)
        .pending_window_in_days(7)
        .send()
        .await
        .unwrap();
    world.get(&back("the-code", &state), Some(&cookie)).await;
    let result = world.result().await;
    assert_eq!(result["status"], "incomplete", "{result}");
    assert_eq!(result["secretStored"], true);
    assert_eq!(result["keyImported"], false);
    assert_eq!(world.parameter().await.as_deref(), Some(SECRET));
}

#[tokio::test]
async fn another_app_is_registered_only_where_the_operator_asks_after_one_may_exist() {
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    // GitHub made it and the exchange failed.
    world.get(&back("lost-code", &state), Some(&cookie)).await;
    assert_eq!(world.result().await["status"], "lost");

    let token = world.link(false).await;
    let (_, refused) = world.open_link(&token).await;
    assert!(!refused.body.contains("<form"), "{}", refused.body);
    assert!(refused.body.contains("wizard"), "{}", refused.body);

    let token = world.link(true).await;
    let (_, offered) = world.open_link(&token).await;
    assert!(offered.body.contains("<form"), "{}", offered.body);

    // Once an App is registered, no link offers another: not even one that asks.
    let token = world.link(true).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    world.get(&back("the-code", &state), Some(&cookie)).await;
    let token = world.link(true).await;
    let (_, registered) = world.open_link(&token).await;
    assert!(!registered.body.contains("<form"), "{}", registered.body);
    assert!(
        registered.body.contains("installations/new"),
        "{}",
        registered.body
    );
    assert_eq!(world.exchanged(), ["lost-code", "the-code"]);
}

// An issuer set up again, with a new key, is not held to what became of an App before.
#[tokio::test]
async fn a_record_of_a_registration_with_another_key_counts_for_nothing() {
    let world = World::start().await;
    world
        .store
        .keep(
            setup::RESULT,
            setup::APP,
            &json!({
                "status": "registered", "key": "arn:aws:kms:us-east-1:111122223333:key/an-old-one",
                "parameter": PARAMETER, "appId": "1", "slug": "old", "secretStored": true,
                "keyImported": true,
            }),
            Duration::from_secs(3600),
        )
        .await
        .unwrap();
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    assert!(page.body.contains("<form"), "{}", page.body);
    let (state, _) = world.form(&page.body);
    world.get(&back("the-code", &state), Some(&cookie)).await;
    assert_eq!(world.result().await["appId"], "424242");
}

// Two tabs, or a page reloaded, leave two forms out. Once one return is in, the other
// registers nothing, whatever became of the first.
#[tokio::test]
async fn a_second_form_s_return_is_not_exchanged_once_a_first_has_come_back() {
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let (first, _) = world.form(&page.body);
    let reloaded = world.get(setup::PAGE, Some(&cookie)).await;
    let (second, _) = world.form(&reloaded.body);
    world.get(&back("lost-code", &first), Some(&cookie)).await;
    assert_eq!(world.result().await["status"], "lost");

    world.get(&back("the-code", &second), Some(&cookie)).await;
    assert_eq!(world.exchanged(), ["lost-code"]);
    assert_eq!(world.parameter().await, None);
    assert_eq!(world.key_state().await, "PendingImport");
}

// What became of a registration is what stops another being offered unasked, so it is
// kept for as long as the deployment may be, and not for a month.
#[tokio::test]
async fn what_became_of_a_registration_is_kept_for_years() {
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    world.get(&back("the-code", &state), Some(&cookie)).await;

    let dynamodb = aws_sdk_dynamodb::Client::new(&world.emulator.config);
    let items = dynamodb.scan().table_name("issuer").send().await.unwrap();
    let item = items.items().iter().find(|item| {
        item["pk"]
            .as_s()
            .is_ok_and(|pk| pk.starts_with("setup-result#"))
    });
    let ends: u64 = item.expect("the record")["expires"]
        .as_n()
        .unwrap()
        .parse()
        .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    // As long as it says, less the seconds this test has taken since the record was made.
    let taken = 60;
    assert!(
        ends >= now + setup::REMEMBERED.as_secs() - taken,
        "{}",
        ends - now
    );
}

fn seconds_from_now(seconds: i64) -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    now.checked_add_signed(seconds).unwrap()
}

/// What the page at [`setup::PAGE`] shows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shown {
    /// The form, with nothing to warn of.
    Form,
    /// The form again, saying that GitHub may have made the App from it.
    FormAgain,
    /// What became of this browser's own return, and no form.
    Problem,
    /// That an App may exist, and no form.
    MayExist,
    /// That the credentials are being written, and no form.
    Writing,
    /// What is left to do with the registered App.
    Registered,
}

fn shown(page: &Answered) -> Shown {
    let form = page.body.contains("<form");
    let says = |text: &str| page.body.contains(text);
    match page.status {
        200 if form && says("GitHub may have made the App from this page") => Shown::FormAgain,
        200 if form => Shown::Form,
        200 if says("installations/new") => Shown::Registered,
        200 if says("being stored") => Shown::Writing,
        409 if !form && says("did not finish") => Shown::Problem,
        409 if !form && says("may exist already") => Shown::MayExist,
        status => panic!("{status}: {}", page.body),
    }
}

// Every state the page can find: what was recorded, whether this browser's form or
// return recorded it, and whether the operator's link asks for another App.
#[tokio::test]
async fn the_page_offers_a_registration_only_where_one_is_not_made_again_unasked() {
    use Shown::*;
    let world = World::start().await;
    let writing = seconds_from_now(setup::WRITING.as_secs() as i64);
    let written = seconds_from_now(-1);
    // The status, how long its writes may still run, and what a browser is shown: this
    // browser's record and another's, each with a link that does not ask and one that does.
    let states = [
        (None, None, [Form, Form, Form, Form]),
        (Some("opened"), None, [FormAgain, FormAgain, MayExist, Form]),
        (Some("lost"), None, [Problem, Problem, MayExist, Form]),
        (Some("refused"), None, [Problem, Problem, MayExist, Form]),
        (Some("incomplete"), Some(writing), [Writing; 4]),
        (Some("incomplete"), Some(written), [Registered; 4]),
        (Some("incomplete"), None, [Registered; 4]),
        (Some("registered"), None, [Registered; 4]),
    ];
    let mut wrong = Vec::new();
    for (status, until, expected) in states {
        let browsers = [(true, false), (true, true), (false, false), (false, true)];
        for ((this, again), expected) in browsers.into_iter().zip(expected) {
            let token = world.link(again).await;
            let link = format!("{}?link={token}", setup::PAGE);
            let cookie = world.get(&link, None).await.cookie.expect("a cookie");
            if let Some(status) = status {
                let value = cookie.split_once('=').unwrap().1;
                let browser = if this {
                    digest(value)
                } else {
                    digest("another")
                };
                let mut record = json!({
                    "status": status, "key": world.key, "browser": browser,
                    "problem": "GitHub answered 404", "appId": "424242",
                    "slug": "zae-tunnel-example-org",
                    "secretStored": false, "keyImported": false,
                });
                if let Some(until) = until {
                    record["writingUntil"] = json!(until);
                }
                let kept = Duration::from_secs(3600);
                let keep = world.store.keep(setup::RESULT, setup::APP, &record, kept);
                keep.await.unwrap();
            } else if this && !again {
                // The first row of all, before anything is recorded.
                assert_eq!(world.result().await, Value::Null);
            }
            let got = shown(&world.get(setup::PAGE, Some(&cookie)).await);
            if got != expected {
                wrong.push(format!(
                    "{status:?} until {until:?}, this browser's: {this}, again: {again}: \
                     {got:?}, not {expected:?}"
                ));
            }
            if status.is_none() {
                break;
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// A second registration that fails leaves the browser told why, and its record.
#[tokio::test]
async fn a_browser_is_told_what_became_of_its_own_return_also_when_its_link_asked_again() {
    let world = World::start().await;
    *world.hub.app.lock().unwrap() = json!({"events": ["push"]});
    let token = world.link(true).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    let returned = world.get(&back("the-code", &state), Some(&cookie)).await;
    assert_eq!(returned.status, 303, "{}", returned.body);
    let page = world.get(setup::PAGE, Some(&cookie)).await;
    assert_eq!(shown(&page), Shown::Problem, "{}", page.body);
    assert!(page.body.contains("events"), "{}", page.body);
    assert_eq!(world.result().await["status"], "refused");
}

#[tokio::test]
async fn a_registration_is_marked_as_being_written_until_all_credentials_are() {
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    let before = seconds_from_now(0);
    world.get(&back("the-code", &state), Some(&cookie)).await;
    let after = seconds_from_now(0);
    let at_writes = world.watched.at_writes.lock().unwrap().clone();
    assert_eq!(at_writes.len(), 3, "{at_writes:?}");
    for record in at_writes {
        let until = record["writingUntil"].as_u64().expect("a mark");
        let life = setup::WRITING.as_secs();
        assert!((before + life..=after + life).contains(&until), "{record}");
    }
    assert_eq!(world.result().await.get("writingUntil"), None);
}

// KMS takes the key and then does not sign: the key is there, and not shown to be the
// App's until GitHub answers to it.
#[tokio::test]
async fn a_key_that_could_not_be_checked_is_checked_by_github_at_the_installation() {
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    world
        .watched
        .refuse_a_sign
        .store(true, std::sync::atomic::Ordering::SeqCst);
    world.get(&back("the-code", &state), Some(&cookie)).await;
    let result = world.result().await;
    assert_eq!(result["status"], "incomplete", "{result}");
    assert_eq!(result["keyImported"], false);
    assert_eq!(world.key_state().await, "Enabled");
    let page = world.get(setup::PAGE, Some(&cookie)).await;
    assert!(page.body.contains("did not confirm"), "{}", page.body);

    *world.hub.installation.lock().unwrap() = Some(json!({
        "id": 7007, "app_id": 424242, "target_type": "Organization",
        "account": {"login": ORGANIZATION, "type": "Organization"},
        "permissions": {"members": "read", "metadata": "read"},
    }));
    let checked = format!("{}?installed", setup::PAGE);
    let found = world.get(&checked, Some(&cookie)).await;
    let result = world.result().await;
    assert_eq!(result["installationId"], "7007", "{result}");
    assert_eq!(result["keyImported"], true);
    assert_eq!(result["status"], "registered");
    let page = world.get(setup::PAGE, Some(&cookie)).await;
    for body in [&found.body, &page.body] {
        assert!(!body.contains("did not confirm"), "{body}");
    }
}

async fn ping(issuer: &zae_tunnel_issuer::Issuer, event: &str, signature: &str, body: &str) -> u16 {
    let request = http::Request::post("/github/webhook")
        .header("X-GitHub-Event", event)
        .header("X-Hub-Signature-256", signature)
        .body(lambda_http::Body::Text(body.to_owned()))
        .unwrap();
    issuer.handle(request).await.status().as_u16()
}

#[tokio::test]
async fn only_signed_pings_are_acknowledged_after_the_secret_arrives() {
    // GitHub's "Validating webhook deliveries" test vector checks the exact body bytes.
    let signature = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";
    let body = "Hello, World!";
    let world = World::start().await;
    let token = world.link(false).await;
    let (cookie, page) = world.open_link(&token).await;
    let (state, _) = world.form(&page.body);
    assert_eq!(ping(&world.issuer, "ping", signature, body).await, 503);
    world.get(&back("the-code", &state), Some(&cookie)).await;
    let name = format!("{PARAMETER}-webhook");
    let read = aws_sdk_ssm::Client::new(&world.emulator.config)
        .get_parameter()
        .name(&name)
        .with_decryption(true)
        .send()
        .await
        .unwrap()
        .parameter
        .unwrap();
    assert_eq!(
        read.r#type,
        Some(aws_sdk_ssm::types::ParameterType::SecureString)
    );
    assert_eq!(read.value.as_deref(), Some("It's a Secret to Everybody"));
    let result = world.result().await;
    assert_eq!(result["webhookStored"], true);
    assert!(!result.to_string().contains("It's a Secret"));
    assert_eq!(ping(&world.issuer, "ping", signature, body).await, 204);
    assert_eq!(
        ping(&world.issuer, "ping", signature, "Hello, World!\n").await,
        401
    );
    for bad in [
        "",
        "sha1=abcd",
        "sha256=invalid",
        &format!("{signature}, {signature}"),
    ] {
        assert_eq!(ping(&world.issuer, "ping", bad, body).await, 401);
    }
    assert_eq!(ping(&world.issuer, "push", signature, body).await, 404);
    assert_eq!(world.ask("GET", "/github/webhook", None).await.status, 404);
    assert_eq!(world.result().await, result);
}

#[tokio::test]
async fn an_existing_app_accepts_only_pings_signed_with_its_configured_webhook_secret() {
    let world = World::open(|settings| {
        settings.webhook_secret_parameter = Some("/separate/ping".into());
        settings.github = Some(zae_tunnel_issuer::github::App {
            web: Url::parse("http://127.0.0.1:1/").unwrap(),
            api: Url::parse("http://127.0.0.1:1/").unwrap(),
            id: "424242".to_owned(),
            client_id: "Iv1.configured".to_owned(),
            client_secret: SECRET.to_owned(),
            installation: "7".to_owned(),
            key: settings.setup.as_ref().unwrap().key.clone(),
        });
    })
    .await;
    let ssm = aws_sdk_ssm::Client::new(&world.emulator.config);
    let body = r#"{"zen":"test"}"#;
    let signed = |secret: &str| {
        let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
        format!(
            "sha256={}",
            hex::encode(ring::hmac::sign(&key, body.as_bytes()))
        )
    };
    let secret = "only for this ping";
    let signature = signed(secret);
    for (kind, expected) in [
        (aws_sdk_ssm::types::ParameterType::String, 503),
        (aws_sdk_ssm::types::ParameterType::SecureString, 204),
    ] {
        ssm.put_parameter()
            .name("/separate/ping")
            .value(secret)
            .r#type(kind)
            .send()
            .await
            .unwrap();
        assert_eq!(
            ping(&world.issuer, "ping", &signature, body).await,
            expected
        );
        if expected == 503 {
            ssm.delete_parameter()
                .name("/separate/ping")
                .send()
                .await
                .unwrap();
        }
    }
    assert_eq!(
        ping(&world.issuer, "ping", &signed(SECRET), body).await,
        401
    );
    let request = http::Request::post("/github/webhook")
        .header("x-github-event", "ping")
        .header("x-hub-signature-256", &signature)
        .header("x-hub-signature-256", &signature)
        .body(lambda_http::Body::Binary(body.as_bytes().to_vec()))
        .unwrap();
    assert_eq!(world.issuer.handle(request).await.status(), 401);
    assert_eq!(world.result().await, Value::Null);
}

#[tokio::test]
async fn a_missing_or_occupied_webhook_secret_does_not_cost_the_sign_in_credentials() {
    for collision in [false, true] {
        let world = World::start().await;
        let token = world.link(false).await;
        let (cookie, page) = world.open_link(&token).await;
        let (state, _) = world.form(&page.body);
        let ssm = aws_sdk_ssm::Client::new(&world.emulator.config);
        let name = format!("{PARAMETER}-webhook");
        if collision {
            ssm.put_parameter()
                .name(&name)
                .value("already here")
                .r#type(aws_sdk_ssm::types::ParameterType::SecureString)
                .send()
                .await
                .unwrap();
        } else {
            *world.hub.app.lock().unwrap() = json!({"webhook_secret":null});
        }
        world.get(&back("the-code", &state), Some(&cookie)).await;
        let result = world.result().await;
        assert_eq!(result["webhookStored"], false);
        assert_eq!(result["status"], "registered");
        assert_eq!(world.parameter().await.as_deref(), Some(SECRET));
        assert!(world.signs_as_the_app().await);
        let page = world.get(setup::PAGE, Some(&cookie)).await;
        assert!(page.body.contains("webhook secret was not stored"));
        let found = ssm
            .get_parameter()
            .name(&name)
            .with_decryption(true)
            .send()
            .await
            .ok()
            .and_then(|r| r.parameter?.value);
        assert_eq!(found.as_deref(), collision.then_some("already here"));
    }
}
