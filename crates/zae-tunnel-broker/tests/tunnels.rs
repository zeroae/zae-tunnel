//! Registering and listing tunnels: the handler, with its AWS clients pointed at
//! AWS's emulator.
#![cfg(target_os = "linux")]

mod emulator;
#[allow(dead_code)]
mod faults;
mod gateway;

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use aws_sdk_dynamodb::types::AttributeValue;
use aws_sdk_ssm::primitives::DateTime;
use aws_smithy_async::time::TimeSource;
use emulator::{Answer, Deployment};
use faults::{Fault, SECRET};
use futures_util::future::join_all;
use gateway::event;
use serde_json::{Value, json};
use tokio::time::timeout;
use uuid::Uuid;
use zae_tunnel_broker::HEARD_WITHIN;

/// The life of a registration code here.
const LIFE: Duration = Duration::from_secs(600);

/// Two people, by their Cognito user ids.
const ALICE: &str = "11111111-2222-3333-4444-555555555555";
const BOB: &str = "66666666-7777-8888-9999-000000000000";

/// The calls to AWS that a registration makes, in their order. The last three are made
/// once the name is reserved.
const CALLS: [&str; 4] = [
    "UpdateItem ADD",
    "PutItem",
    "CreateActivation",
    "UpdateItem SET",
];
const HOLDING: [&str; 3] = ["PutItem", "CreateActivation", "UpdateItem SET"];

/// A tunnel's name for a call.
fn named(call: &str) -> String {
    call.to_lowercase().replace(' ', "-")
}

#[tokio::test]
async fn a_registration_code_is_an_activation_for_one_machine_that_expires_in_minutes() {
    let deployment = Deployment::new().await;
    let asked = SystemTime::now();

    let answer = deployment.ask(ALICE, "home").await;

    assert_eq!(answer.status, 201, "{answer:?}");
    assert_eq!(answer.kind.as_deref(), Some("application/json"));
    assert_eq!(answer.body["name"], "home");
    let holds = answer.body["expires_in"].as_u64().unwrap();
    assert!((LIFE.as_secs() - 5..=LIFE.as_secs()).contains(&holds));
    let activations = deployment.activations().await;
    assert_eq!(activations.len(), 1, "{activations:?}");
    let activation = &activations[0];
    assert_eq!(activation.registration_limit(), Some(1));
    let expires = activation.expiration_date().unwrap();
    let due = asked + LIFE;
    assert!(*expires >= DateTime::from(due - Duration::from_secs(1)));
    assert!(*expires <= DateTime::from(due + Duration::from_secs(30)));
    let mut tags: Vec<_> = activation.tags().iter().collect();
    tags.sort_by_key(|tag| tag.key());
    let tags: Vec<_> = tags.iter().map(|tag| (tag.key(), tag.value())).collect();
    assert_eq!(
        tags,
        [
            ("zae-tunnel-deployment", &*deployment.id),
            ("zae-tunnel-owner", &format!("user:{ALICE}")),
            ("zae-tunnel-tunnel", "home"),
        ],
    );
}

#[tokio::test]
async fn the_code_holds_what_the_device_needs_and_nothing_of_the_owner() {
    let deployment = Deployment::new().await;

    let code = deployment.code(ALICE, "home").await;

    // Where the owner called, and every address of the broker, so that the device knows
    // the tunnel under each.
    assert_eq!(code.broker, "https://broker.example");
    let addresses = [
        "https://abcde12345.execute-api.us-east-1.amazonaws.com",
        "https://broker.example",
    ];
    assert_eq!(code.addresses, addresses);
    assert_eq!(code.region, "us-east-1");
    assert_eq!(code.name.as_str(), "home");
    let activations = deployment.activations().await;
    assert_eq!(activations[0].activation_id(), Some(&*code.activation_id));
    assert!(!code.activation_code.is_empty());
    assert!(!format!("{:?}", serde_json::to_value(&code)).contains(ALICE));
}

#[tokio::test]
async fn a_name_the_owner_already_uses_is_refused() {
    let deployment = Deployment::new().await;
    let first = deployment.code(ALICE, "home").await;

    // Before the code is used,
    let refused = deployment.ask(ALICE, "home").await;
    assert_eq!(refused.status, 409, "{refused:?}");
    assert_eq!(refused.body["error"], "name_taken");
    assert_eq!(
        refused.body["message"],
        "a registration code for your tunnel home still holds, for 10 more minutes",
    );
    assert_eq!(deployment.activations().await.len(), 1);

    // and from then on.
    deployment.register(&first, ALICE).await;
    for time in [0, 3600] {
        deployment.clock.advance(Duration::from_secs(time));
        let refused = deployment.ask(ALICE, "home").await;
        assert_eq!(refused.status, 409, "{refused:?}");
        assert_eq!(refused.body["error"], "name_taken");
        assert_eq!(
            refused.body["message"],
            "you already have a tunnel named home",
        );
    }
    deployment.code(ALICE, "desk").await;
}

#[tokio::test]
async fn two_owners_can_use_the_same_name() {
    let deployment = Deployment::new().await;

    let alices = deployment.code(ALICE, "home").await;
    let bobs = deployment.code(BOB, "home").await;

    assert_ne!(alices.tunnel, bobs.tunnel);
    assert_ne!(alices.activation_id, bobs.activation_id);
}

#[tokio::test]
async fn a_name_is_free_again_once_its_code_ran_out_unused() {
    let deployment = Deployment::new().await;
    let first = deployment.code(ALICE, "home").await;

    deployment.clock.advance(Duration::from_secs(540));
    assert_eq!(deployment.ask(ALICE, "home").await.status, 409);
    deployment.clock.advance(Duration::from_secs(60));
    let second = deployment.code(ALICE, "home").await;

    // Another registration, so another tunnel: a report of the first is not its own.
    assert_ne!(second.tunnel, first.tunnel);
    // And the first code is gone from the account.
    let activations = deployment.activations().await;
    let ids: Vec<_> = activations.iter().map(|a| a.activation_id()).collect();
    assert_eq!(ids, [Some(&*second.activation_id)]);
    // The second holds the name in its turn.
    assert_eq!(deployment.ask(ALICE, "home").await.status, 409);
}

#[tokio::test]
async fn what_aws_refuses_is_not_told_to_the_caller_and_holds_no_name() {
    let deployment = Deployment::new().await;
    for (count, call) in CALLS.into_iter().enumerate() {
        let name = named(call);
        deployment.faults.set(call, Fault::Refused);
        let answer = deployment.ask(ALICE, &name).await;

        assert_eq!(answer.status, 503, "{call} {answer:?}");
        assert_eq!(answer.body["error"], "unavailable");
        let told = answer.body.to_string();
        let operation = call.split(' ').next().unwrap();
        for internal in SECRET.split(", ").chain([operation, "Exception"]) {
            assert!(!told.contains(internal), "{call} {told}");
        }
        // Nothing is left that DynamoDB would keep for ever.
        deployment.kept(ALICE).await;
        // An activation whose code was given to nobody is not left there either.
        assert_eq!(deployment.activations().await.len(), count, "{call}");

        deployment.faults.clear();
        deployment.code(ALICE, &name).await;
    }
}

/// Drops a call to the broker, as when its process ends, once a call of its own has
/// reached AWS.
#[tokio::test]
async fn a_broker_that_stops_midway_holds_the_name_no_longer_than_the_codes_life() {
    let deployment = Deployment::new().await;
    for call in HOLDING {
        let name = named(call);
        deployment.faults.set(call, Fault::NoAnswer);
        tokio::select! {
            answer = deployment.ask(ALICE, &name) => panic!("{call} {answer:?}"),
            () = deployment.faults.reached() => {}
        }

        deployment.faults.clear();
        assert_eq!(deployment.ask(ALICE, &name).await.status, 409, "{call}");
        deployment.clock.advance(LIFE);
        deployment.code(ALICE, &name).await;
    }
}

#[tokio::test]
async fn a_call_that_is_made_again_because_its_answer_was_lost_still_gets_the_code() {
    let deployment = Deployment::new().await;
    for call in CALLS {
        deployment.faults.set(call, Fault::LostOnce);
        deployment.code(ALICE, &named(call)).await;
    }
    assert_eq!(deployment.list(ALICE).await.len(), CALLS.len());
}

#[tokio::test]
async fn a_name_whose_answers_are_all_lost_is_free_at_once() {
    let deployment = Deployment::new().await;
    for call in CALLS {
        let name = named(call);
        deployment.faults.set(call, Fault::Lost);
        let answer = deployment.ask(ALICE, &name).await;
        assert_eq!(answer.status, 503, "{call} {answer:?}");

        deployment.faults.clear();
        deployment.code(ALICE, &name).await;
    }
}

#[tokio::test]
async fn the_time_a_code_holds_is_what_is_left_of_it_when_it_is_answered() {
    let deployment = Deployment::new().await;
    deployment.faults.set("CreateActivation", Fault::None);
    let (answer, ()) = tokio::join!(deployment.ask(ALICE, "home"), async {
        deployment.faults.reached().await;
        deployment.clock.advance(Duration::from_secs(60));
    });

    assert_eq!(answer.status, 201, "{answer:?}");
    let holds = answer.body["expires_in"].as_u64().unwrap();
    assert!((535..=540).contains(&holds), "{holds}");
}

#[tokio::test]
async fn of_two_that_ask_at_once_for_a_name_one_gets_the_code() {
    let deployment = Deployment::new().await;
    // The first time the name is new, and the second its code ran out.
    for _ in 0..2 {
        let answers = tokio::join!(
            deployment.ask(ALICE, "home"),
            deployment.ask(ALICE, "home"),
            deployment.ask(ALICE, "home"),
            deployment.ask(ALICE, "home"),
        );
        let mut statuses = [&answers.0, &answers.1, &answers.2, &answers.3].map(|a| a.status);
        statuses.sort();
        assert_eq!(statuses, [201, 409, 409, 409], "{answers:?}");
        assert_eq!(deployment.activations().await.len(), 1);
        deployment.clock.advance(LIFE);
    }
}

#[tokio::test]
async fn an_owner_is_listed_their_own_tunnels_and_nobody_elses() {
    let deployment = Deployment::new().await;
    let home = deployment.code(ALICE, "home").await;
    deployment.code(ALICE, "desk").await;
    deployment.code(BOB, "bobs").await;
    // Whose id begins as another's.
    deployment.code(&ALICE[..30], "other").await;
    deployment.register(&home, ALICE).await;

    let alices = deployment.list(ALICE).await;
    assert_eq!(alices.len(), 2, "{alices:?}");
    assert_eq!(alices[0]["name"], "desk");
    assert_eq!(alices[0]["services"], json!([]));
    let left = alices[0]["code_expires_in"].as_u64().unwrap();
    assert!((1..=LIFE.as_secs()).contains(&left), "{left}");
    assert_eq!(
        alices[1],
        json!({
            "name": "home",
            // Its node is one that AWS does not list.
            "online": false,
            "services": [{"name": "web", "host": "127.0.0.1", "port": 8080}],
        }),
    );
    assert_eq!(deployment.list(BOB).await[0]["name"], "bobs");
    assert_eq!(deployment.list("nobody").await, [Value::Null; 0]);
}

/// Each listed tunnel's `online`, by its name, or `None` where it has none.
fn online(listed: &[Value]) -> HashMap<String, Option<bool>> {
    let online = listed.iter().map(|tunnel| {
        let name = tunnel["name"].as_str().unwrap().to_owned();
        (name, tunnel.get("online").map(|it| it.as_bool().unwrap()))
    });
    online.collect()
}

#[tokio::test]
async fn each_registered_tunnel_is_listed_with_whether_aws_has_its_device_online() {
    let deployment = Deployment::new().await;
    deployment
        .reported(ALICE, "desk", "mi-0000000000000000a")
        .await;
    deployment
        .reported(ALICE, "home", "mi-0000000000000000b")
        .await;
    // A node that AWS no longer lists, as one deregistered behind the broker's back.
    deployment
        .reported(ALICE, "gone", "mi-0000000000000000c")
        .await;
    deployment.code(ALICE, "new").await;
    deployment.faults.list_node("mi-0000000000000000a", None);
    deployment.faults.list_node("mi-0000000000000000b", None);
    deployment.faults.lose_node("mi-0000000000000000b");

    let online = online(&deployment.list(ALICE).await);
    let expected = [
        ("desk", Some(true)),
        ("home", Some(false)),
        ("gone", Some(false)),
        // No device has it.
        ("new", None),
    ];
    let expected = expected.map(|(name, online)| (name.to_owned(), online));
    assert_eq!(online, HashMap::from(expected));
}

/// AWS goes on listing a stopped device's node `Online` for about 15 minutes after its last
/// heartbeat, and its `LastPingDateTime` stays at that heartbeat
/// (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 11).
#[tokio::test]
async fn a_device_aws_still_lists_online_is_offline_once_aws_last_heard_from_it_too_long_ago() {
    let deployment = Deployment::new().await;
    deployment
        .reported(ALICE, "desk", "mi-0000000000000000a")
        .await;
    deployment.faults.list_node("mi-0000000000000000a", None);
    let last = deployment.clock.now();
    deployment.faults.ping_node("mi-0000000000000000a", last);

    // Seconds either side, for the time the test itself takes.
    deployment
        .clock
        .advance(HEARD_WITHIN - Duration::from_secs(5));
    let online_before = online(&deployment.list(ALICE).await);
    deployment.clock.advance(Duration::from_secs(10));
    let online_after = online(&deployment.list(ALICE).await);

    assert_eq!(
        online_before,
        HashMap::from([("desk".to_owned(), Some(true))])
    );
    assert_eq!(
        online_after,
        HashMap::from([("desk".to_owned(), Some(false))])
    );
}

#[tokio::test]
async fn a_device_aws_lists_online_with_no_last_ping_is_online() {
    let deployment = Deployment::new().await;
    deployment
        .reported(ALICE, "desk", "mi-0000000000000000a")
        .await;
    deployment.faults.list_node("mi-0000000000000000a", None);

    deployment.clock.advance(HEARD_WITHIN * 2);

    let online = online(&deployment.list(ALICE).await);
    assert_eq!(online, HashMap::from([("desk".to_owned(), Some(true))]));
}

#[tokio::test]
async fn a_registered_tunnel_is_listed_without_online_when_aws_does_not_say() {
    let deployment = Deployment::new().await;
    deployment
        .reported(ALICE, "desk", "mi-0000000000000000a")
        .await;
    deployment.faults.list_node("mi-0000000000000000a", None);
    deployment
        .faults
        .set("DescribeInstanceInformation", Fault::Refused);

    let answer = deployment
        .call(ALICE, "GET", "/tunnels", &Value::Null)
        .await;
    assert_eq!(answer.status, 200, "{answer:?}");
    assert!(!format!("{answer:?}").contains(SECRET), "{answer:?}");
    let listed = answer.body["tunnels"].as_array().unwrap();
    assert_eq!(online(listed), HashMap::from([("desk".to_owned(), None)]));
}

/// AWS's model of `DescribeInstanceInformation` has a filter take at most 100 values.
#[tokio::test]
async fn more_registered_tunnels_than_one_filter_takes_are_each_listed_with_online() {
    let mut deployment = Deployment::new().await;
    deployment.limit_codes(1000);
    let mut names = Vec::new();
    for count in 0..101 {
        let name = format!("home-{count}");
        let node = format!("mi-{count:017x}");
        let code = deployment.code(ALICE, &name).await;
        deployment.register(&code, ALICE).await;
        deployment
            .change(&code, ALICE, "kept", AttributeValue::S(node.clone()))
            .await;
        deployment.faults.list_node(&node, None);
        names.push(name);
    }

    let online = online(&deployment.list(ALICE).await);
    let expected = names.into_iter().map(|name| (name, Some(true)));
    assert_eq!(online, expected.collect());
}

#[tokio::test]
async fn a_tunnel_whose_code_ran_out_unused_is_not_listed() {
    let deployment = Deployment::new().await;
    let code = deployment.code(ALICE, "home").await;

    deployment.clock.advance(LIFE);
    assert_eq!(deployment.list(ALICE).await, [Value::Null; 0]);

    // The code was used in its last second, and the device's report comes after it.
    deployment.register(&code, ALICE).await;
    assert_eq!(deployment.list(ALICE).await[0]["name"], "home");
    assert_eq!(deployment.ask(ALICE, "home").await.status, 409);
}

#[tokio::test]
async fn each_tunnel_is_listed_with_its_id_and_a_new_tunnel_of_a_name_with_a_new_one() {
    let deployment = Deployment::new().await;
    let home = deployment.code(ALICE, "home").await;
    deployment.register(&home, ALICE).await;
    let first = deployment.code(ALICE, "desk").await;

    let id = |code: &zae_tunnel_types::RegistrationCode| json!(code.tunnel);
    let ids = [
        ("desk".to_owned(), id(&first)),
        ("home".to_owned(), id(&home)),
    ];
    assert_eq!(deployment.ids(ALICE).await, ids);

    // A device may still hold the first, and the second is another tunnel.
    deployment.clock.advance(LIFE);
    let second = deployment.code(ALICE, "desk").await;
    assert_ne!(id(&second), id(&first));
    let ids = [
        ("desk".to_owned(), id(&second)),
        ("home".to_owned(), id(&home)),
    ];
    assert_eq!(deployment.ids(ALICE).await, ids);
}

/// Checks that an answer refuses a code for how many its owner was given, and returns
/// the seconds it says to wait.
fn capped(answer: &Answer) -> u64 {
    assert_eq!(answer.status, 429, "{answer:?}");
    assert_eq!(answer.body["error"], "cap_reached");
    let wait = answer.body["retry_after"].as_u64().unwrap();
    assert_eq!(answer.retry_after, Some(wait.to_string()));
    wait
}

#[tokio::test]
async fn an_owner_gets_ten_codes_within_one_codes_life() {
    let deployment = Deployment::new().await;
    for count in 0..10 {
        deployment.code(ALICE, &format!("home-{count}")).await;
    }

    let refused = deployment.ask(ALICE, "another").await;

    let wait = capped(&refused);
    assert!((LIFE.as_secs() - 30..=LIFE.as_secs()).contains(&wait));
    assert_eq!(
        refused.body["message"],
        "you can get 10 registration codes within 10 minutes: ask again in 10 minutes",
    );
    // Before anything was made of it, and the count is no tunnel.
    assert_eq!(deployment.list(ALICE).await.len(), 10);
    assert_eq!(deployment.activations().await.len(), 10);
    let items = deployment.kept(ALICE).await;
    assert!(!items.contains_key("tunnel#another"), "{items:?}");
    // Whatever name it is, also one that is taken.
    capped(&deployment.ask(ALICE, "home-0").await);
    // And nobody else is refused.
    deployment.code(BOB, "another").await;

    // The wait that was told is enough.
    deployment.clock.advance(Duration::from_secs(wait));
    deployment.code(ALICE, "another").await;
}

/// However the life is laid over them: it starts anew at no time of its own.
#[tokio::test]
async fn no_life_of_a_code_has_more_than_ten_of_them_in_it() {
    let deployment = Deployment::new().await;
    let start = deployment.clock.now();
    let mut given: Vec<Duration> = Vec::new();
    for step in 0..90_u64 {
        let answer = deployment.ask(ALICE, &format!("home-{step}")).await;
        let now = deployment.clock.now().duration_since(start).unwrap();
        // As the broker counts, in seconds.
        let held = |given: &&Duration| **given + LIFE > now + Duration::from_secs(1);
        let within = given.iter().filter(held).count();
        if answer.status == 201 {
            assert!(within < 10, "{within} at {now:?}");
            given.push(now);
        } else {
            capped(&answer);
            let within = given
                .iter()
                .filter(|given| **given + LIFE + Duration::from_secs(3) > now);
            assert!(within.count() >= 10, "refused at {now:?}");
        }
        // Few, then many, then few.
        let pause = if (20..60).contains(&step) { 11 } else { 47 };
        deployment.clock.advance(Duration::from_secs(pause));
    }
    assert!(given.len() > 40, "{}", given.len());
    // 11 seconds apart, an owner was at the limit.
    assert!(given.len() < 90, "nothing was refused");
}

/// Asks for a code for each name, all at once, and returns the statuses.
async fn ask_at_once(deployment: &Deployment, names: &[String]) -> HashMap<u16, usize> {
    let asked = names.iter().map(|name| deployment.ask(ALICE, name));
    let answers = join_all(asked).await;
    let mut statuses = HashMap::new();
    for answer in answers {
        *statuses.entry(answer.status).or_default() += 1;
    }
    statuses
}

#[tokio::test]
async fn owners_calls_at_the_same_time_get_no_more_codes_than_the_limit() {
    let deployment = Deployment::new().await;
    let names = |round| -> Vec<_> { (0..40).map(|n| format!("home-{round}-{n}")).collect() };

    // First with none counted, and then with ten that ran out.
    for round in 0..3 {
        let statuses = ask_at_once(&deployment, &names(round)).await;
        assert_eq!(statuses, HashMap::from([(201, 10), (429, 30)]), "{round}");
        assert_eq!(deployment.list(ALICE).await.len(), 10);
        deployment.clock.advance(LIFE);
    }

    // And with some that ran out and some that did not.
    for _ in 0..4 {
        deployment
            .ask(ALICE, &format!("more-{}", Uuid::new_v4()))
            .await;
    }
    deployment.clock.advance(LIFE / 2);
    let statuses = ask_at_once(&deployment, &names(3)).await;
    assert_eq!(statuses, HashMap::from([(201, 6), (429, 34)]));
    deployment.clock.advance(LIFE / 2);
    let statuses = ask_at_once(&deployment, &names(4)).await;
    assert_eq!(statuses, HashMap::from([(201, 4), (429, 36)]));
}

#[tokio::test]
async fn a_registration_that_is_refused_or_fails_uses_up_no_code() {
    let deployment = Deployment::new().await;
    deployment.code(ALICE, "home").await;
    for _ in 0..12 {
        assert_eq!(deployment.ask(ALICE, "home").await.status, 409);
    }
    for call in CALLS {
        for fault in [Fault::Refused, Fault::Lost] {
            deployment.faults.set(call, fault);
            let answer = deployment.ask(ALICE, &named(call)).await;
            assert_eq!(answer.status, 503, "{call} {fault:?} {answer:?}");
            deployment.faults.clear();
        }
    }
    // Nor do those that are made at the same time.
    let same = vec!["home".to_owned(); 9];
    let statuses = ask_at_once(&deployment, &same).await;
    assert_eq!(statuses, HashMap::from([(409, 9)]));

    for count in 0..9 {
        deployment.code(ALICE, &format!("more-{count}")).await;
    }
    capped(&deployment.ask(ALICE, "another").await);
}

/// Also when its answer is lost at the last one that is left.
#[tokio::test]
async fn the_last_code_of_the_limit_is_given_when_its_count_is_made_again() {
    let mut deployment = Deployment::new().await;
    deployment.limit_codes(1);
    deployment.faults.set("UpdateItem ADD", Fault::LostOnce);

    deployment.code(ALICE, "home").await;
    capped(&deployment.ask(ALICE, "another").await);
}

#[tokio::test]
async fn a_broker_that_stops_midway_uses_up_a_code_no_longer_than_its_life() {
    let mut deployment = Deployment::new().await;
    deployment.limit_codes(1);
    for call in CALLS {
        deployment.faults.set(call, Fault::NoAnswer);
        let name = named(call);
        tokio::select! {
            answer = deployment.ask(ALICE, &name) => panic!("{call} {answer:?}"),
            () = deployment.faults.reached() => {}
        }
        deployment.faults.clear();
        capped(&deployment.ask(ALICE, "another").await);
        deployment.clock.advance(LIFE);
    }
    deployment.code(ALICE, "another").await;
}

/// An activation's life at AWS, which goes by its own clock, and the time after which
/// it ran out.
const SHORT: Duration = Duration::from_secs(2);
const PAST: Duration = Duration::from_secs(3);

async fn activation_ids(deployment: &Deployment) -> HashSet<String> {
    let activations = deployment.activations().await.into_iter();
    activations.filter_map(|a| a.activation_id).collect()
}

#[tokio::test]
async fn a_registration_deletes_its_deployments_expired_activations_and_no_other() {
    let mut deployment = Deployment::new().await;
    let own = deployment.id.clone();
    // One that a record names, and two that none does.
    deployment.codes_hold(SHORT);
    deployment.code(ALICE, "home").await;
    deployment.codes_hold(LIFE);
    for _ in 0..2 {
        deployment.activation(Some(&own), SHORT).await;
    }
    // Of another deployment, however alike, or of nobody's.
    let mut stay = HashSet::new();
    for tag in [
        Some("another"),
        Some(&*format!("{own}-2")),
        Some(&own[..7]),
        None,
    ] {
        stay.insert(deployment.activation(tag, SHORT).await);
    }
    // Of this one, and still good: more than AWS lists at once.
    stay.insert(deployment.code(ALICE, "desk").await.activation_id);
    for _ in 0..60 {
        stay.insert(deployment.activation(Some(&own), LIFE).await);
    }
    tokio::time::sleep(PAST).await;
    assert_eq!(deployment.activations().await.len(), 3 + stay.len());

    // Another owner's does it.
    stay.insert(deployment.code(BOB, "bobs").await.activation_id);

    assert_eq!(activation_ids(&deployment).await, stay);
}

/// AWS says when an activation runs out: it is what refuses the device.
#[tokio::test]
async fn an_activation_that_aws_still_takes_is_not_deleted_whatever_the_brokers_clock() {
    let deployment = Deployment::new().await;
    let first = deployment.code(ALICE, "home").await.activation_id;

    deployment.clock.advance(LIFE * 2);
    let second = deployment.code(ALICE, "desk").await.activation_id;

    let both = HashSet::from([first, second]);
    assert_eq!(activation_ids(&deployment).await, both);
}

#[tokio::test]
async fn registrations_at_the_same_time_delete_the_same_activations_and_all_succeed() {
    let deployment = Deployment::new().await;
    for _ in 0..15 {
        deployment.activation(Some(&deployment.id), SHORT).await;
    }
    tokio::time::sleep(PAST).await;

    let names: Vec<_> = (0..10).map(|n| format!("home-{n}")).collect();
    let statuses = ask_at_once(&deployment, &names).await;

    assert_eq!(statuses, HashMap::from([(201, 10)]));
    assert_eq!(deployment.activations().await.len(), 10);
}

#[tokio::test]
async fn a_sweep_that_fails_fails_no_registration() {
    let deployment = Deployment::new().await;
    let ran_out = deployment.activation(Some(&deployment.id), SHORT).await;
    tokio::time::sleep(PAST).await;
    let faults = ["DescribeActivations", "DeleteActivation"]
        .into_iter()
        .flat_map(|call| [Fault::Refused, Fault::NoAnswer].map(|fault| (call, fault)));
    for (count, (call, fault)) in faults.enumerate() {
        deployment.faults.set(call, fault);
        deployment.code(ALICE, &format!("home-{count}")).await;
        deployment.faults.clear();
    }
    // The last reached AWS. The answer to it did not.
    assert!(!activation_ids(&deployment).await.contains(&ran_out));
    assert_eq!(deployment.list(ALICE).await.len(), 4);
}

#[tokio::test]
async fn a_lower_limit_counts_the_codes_that_were_given_before_it() {
    let mut deployment = Deployment::new().await;
    for count in 0..4 {
        deployment.code(ALICE, &format!("home-{count}")).await;
        deployment.clock.advance(Duration::from_secs(100));
    }
    deployment.limit_codes(2);

    // The first two run out, and then the third: 300 seconds from now and more.
    let wait = capped(&deployment.ask(ALICE, "another").await);
    assert!((395..=400).contains(&wait), "{wait}");
    deployment.clock.advance(Duration::from_secs(300));
    capped(&deployment.ask(ALICE, "another").await);
    deployment.clock.advance(Duration::from_secs(100));
    deployment.code(ALICE, "another").await;
}

/// DynamoDB's own expiry goes by `kept`, as the construct sets it.
#[tokio::test]
async fn dynamodb_removes_the_record_of_a_code_that_ran_out_unused_and_no_tunnel() {
    let deployment = Deployment::new().await;
    deployment.code(ALICE, "home").await;
    let desk = deployment.code(ALICE, "desk").await;

    // Some time after the code, for a device whose report comes late.
    let left = SystemTime::now() + LIFE + Duration::from_secs(3600);
    let left = left.duration_since(UNIX_EPOCH).unwrap().as_secs();
    for (item, kept) in deployment.kept(ALICE).await {
        let until: u64 = kept.as_n().unwrap().parse().unwrap();
        assert!((left..left + 7 * 86400).contains(&until), "{item} {until}");
    }

    // All that keeps a tunnel is its device's report.
    deployment.register(&desk, ALICE).await;
    deployment.age(ALICE, "tunnel#home").await;
    deployment.age(ALICE, "codes").await;
    let kept = AttributeValue::S("mi-0123456789abcdef0".into());
    let gone = async {
        while deployment.kept(ALICE).await.len() > 1 {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    timeout(Duration::from_secs(60), gone).await.unwrap();
    assert_eq!(deployment.kept(ALICE).await["tunnel#desk"], kept);
    let listed = deployment.list(ALICE).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["name"], "desk");
}

/// As DynamoDB may leave it for days.
#[tokio::test]
async fn a_record_that_ran_out_and_is_still_there_holds_nothing() {
    let deployment = Deployment::new().await;
    deployment.code(ALICE, "home").await;

    deployment.clock.advance(Duration::from_secs(20 * 86400));
    assert_eq!(deployment.list(ALICE).await, [Value::Null; 0]);
    assert!(deployment.kept(ALICE).await.contains_key("tunnel#home"));
    deployment.code(ALICE, "home").await;
    assert_eq!(deployment.list(ALICE).await.len(), 1);
}

/// DynamoDB returns at most 1 MB of items to one query.
#[tokio::test]
async fn every_tunnel_is_listed_when_they_do_not_fit_in_one_page() {
    let deployment = Deployment::new().await;
    let services = "a".repeat(300_000);
    for count in 0..8 {
        let code = deployment.code(ALICE, &format!("home-{count}")).await;
        deployment.register_as(&code, ALICE, &services).await;
    }
    let pages = deployment.query(ALICE).await;
    assert!(pages.last_evaluated_key.is_some(), "all fit in one page");

    let listed = deployment.list(ALICE).await;
    let names: Vec<_> = listed.iter().map(|tunnel| &tunnel["name"]).collect();
    assert_eq!(names.len(), 8, "{names:?}");
}

#[tokio::test]
async fn the_owner_is_who_api_gateway_verified_and_never_what_the_caller_sends() {
    let deployment = Deployment::new().await;
    let code = deployment.code(ALICE, "home").await;
    deployment.register(&code, ALICE).await;

    let sent = json!({"name": "bobs", "owner": ALICE, "sub": ALICE}).to_string();
    for method in ["GET", "POST"] {
        let mut event = event(BOB, method, "/tunnels", &sent);
        event["headers"]["x-owner"] = ALICE.into();
        event["headers"]["authorization"] = format!("Bearer {ALICE}").into();
        event["rawQueryString"] = format!("owner={ALICE}&sub={ALICE}").into();
        let answer = deployment.event(&event).await;
        assert!((200..300).contains(&answer.status), "{answer:?}");
        assert!(!answer.body.to_string().contains("home"), "{answer:?}");
    }
    let alices = deployment.list(ALICE).await;
    assert_eq!(alices.len(), 1, "{alices:?}");
}

#[tokio::test]
async fn a_call_with_no_persons_verified_token_is_not_served() {
    let deployment = Deployment::new().await;
    let claims = |claims: Value| json!({"jwt": {"claims": claims, "scopes": []}});
    for authorizer in [
        Value::Null,
        json!({}),
        claims(json!({})),
        claims(json!({"username": ALICE})),
        claims(json!({"sub": ""})),
        claims(json!({"sub": ALICE})),
        // Another client's of the same pool, and no access token.
        claims(json!({"sub": ALICE, "token_use": "access", "client_id": "another"})),
        claims(json!({"sub": ALICE, "token_use": "access"})),
        claims(json!({"sub": ALICE, "token_use": "id", "client_id": "the-client"})),
        claims(json!({"sub": ALICE, "client_id": "the-client"})),
        claims(json!({"sub": "", "token_use": "access", "client_id": "the-client"})),
        // An agent's, when its route comes to be.
        json!({"iam": {"userId": format!("AROAEXAMPLE:{ALICE}"), "accountId": "111122223333"}}),
        json!({"lambda": {"sub": ALICE}}),
    ] {
        for (method, path) in [
            ("GET", "/tunnels"),
            ("POST", "/tunnels"),
            ("POST", "/check"),
            ("POST", "/sessions"),
        ] {
            let body = json!({"name": "home"}).to_string();
            let mut event = event(ALICE, method, path, &body);
            event["requestContext"]["authorizer"] = authorizer.clone();
            let answer = deployment.event(&event).await;
            assert_eq!(answer.status, 401, "{authorizer} {answer:?}");
            assert_eq!(answer.body["error"], "sign_in_needed");
        }
    }
    assert_eq!(deployment.query(ALICE).await.count(), 0);
    assert_eq!(deployment.activations().await.len(), 0);
}

#[tokio::test]
async fn a_name_that_is_not_a_tunnels_is_refused() {
    let deployment = Deployment::new().await;
    for name in ["", "Home", "my desk", "a#b", "-a", &"a".repeat(64)] {
        let answer = deployment.ask(ALICE, name).await;
        assert_eq!(answer.status, 400, "{name:?} {answer:?}");
        assert_eq!(answer.body["error"], "invalid_name");
        let why = answer.body["message"].as_str().unwrap();
        assert!(why.contains("lower case letters"), "{why}");
    }
    for body in [
        "",
        "home",
        "{}",
        "[]",
        r#"{"name":1}"#,
        &json!({"name": "home", "more": "a".repeat(5000)}).to_string(),
    ] {
        let answer = deployment
            .event(&event(ALICE, "POST", "/tunnels", body))
            .await;
        assert_eq!(answer.status, 400, "{body:.20} {answer:?}");
        assert_eq!(answer.body["error"], "invalid_request");
    }
    assert_eq!(deployment.query(ALICE).await.count(), 0);
}

#[tokio::test]
async fn entra_delegated_calls_are_owned_by_the_directory_and_object_id() {
    use zae_tunnel_broker::Provider;
    use zae_tunnel_types::Entra;

    let mut deployment = Deployment::new().await;
    let entra: Entra = serde_json::from_value(json!({
        "tenant_id": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
        "api_id": "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
        "client_id": "cccccccc-cccc-cccc-cccc-cccccccccccc"
    }))
    .unwrap();
    deployment.sign_in_with(Provider::Entra {
        registration: entra.clone(),
        page_redirects: vec!["https://app.example/".into()],
    });
    let doc = deployment.open("GET", "/.well-known/zae-tunnel").await.body;
    assert_eq!(doc["entra"], json!(entra));
    assert_eq!(doc["page_redirect_uris"], json!(["https://app.example/"]));
    assert_eq!(
        doc["authorization_server"]["end_session_endpoint"],
        entra.end_session_endpoint()
    );
    assert_eq!(doc["scope"], entra.scope("https://broker.example"));
    assert_eq!(doc["authorization_server"]["issuer"], entra.issuer());

    let mut claims = json!({
        "iss": entra.issuer(), "tid": entra.tenant_id, "ver": "2.0",
        "aud": entra.api_id, "azp": entra.client_id, "scp": "profile broker.broker.example",
        "oid": ALICE, "preferred_username": "one@example.com", "sub": "pairwise-id"
    });
    let call = |method, claims: &Value| {
        let mut e = event("ignored", method, "/tunnels", r#"{"name":"home"}"#);
        e["requestContext"]["authorizer"]["jwt"] =
            json!({"claims": claims, "scopes": ["broker.broker.example"]});
        e
    };
    let registered = deployment.event(&call("POST", &claims)).await;
    assert_eq!(registered.status, 201, "{registered:?}");
    let activations = deployment.activations().await;
    assert!(
        activations[0]
            .tags()
            .iter()
            .any(|tag| tag.key() == "zae-tunnel-owner"
                && tag.value() == format!("entra:{}:{ALICE}", entra.tenant_id))
    );
    claims["preferred_username"] = json!("new@example.com");
    claims["sub"] = json!("different-pairwise-id");
    let listed = deployment.event(&call("GET", &claims)).await;
    assert_eq!(listed.body["tunnels"][0]["name"], "home");
    claims["oid"] = json!(BOB);
    assert_eq!(
        deployment.event(&call("GET", &claims)).await.body["tunnels"],
        json!([])
    );

    for (claim, wrong) in [
        (
            "iss",
            json!("https://login.microsoftonline.com/common/v2.0"),
        ),
        ("tid", json!(BOB)),
        ("aud", json!(entra.client_id)),
        ("azp", json!(ALICE)),
        ("ver", json!("1.0")),
        ("scp", json!("broker.broker.example broker.evil.example")),
        ("scp", json!("broker.broker.example read")),
        ("scp", json!("broker.evil.example")),
        ("scp", json!("broker")),
        ("oid", json!("")),
        ("idtyp", json!("app")),
    ] {
        let mut bad = claims.clone();
        bad[claim] = wrong;
        assert_eq!(
            deployment.event(&call("GET", &bad)).await.status,
            401,
            "{claim}"
        );
    }
    for missing in ["scp", "aud", "tid", "azp", "oid", "iss"] {
        let mut bad = claims.clone();
        bad.as_object_mut().unwrap().remove(missing);
        bad["roles"] = json!("broker");
        assert_eq!(
            deployment.event(&call("GET", &bad)).await.status,
            401,
            "{missing}"
        );
    }
    let id_token = json!({"iss": entra.issuer(), "tid": entra.tenant_id, "ver": "2.0",
        "aud": entra.client_id, "oid": ALICE, "sub": "pairwise-id", "nonce": "nonce"});
    assert_eq!(deployment.event(&call("GET", &id_token)).await.status, 401);
}
