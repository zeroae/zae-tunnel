//! The issuer's store, on DynamoDB in AWS's emulator, held to the storage contract of
//! `oauth-as` by the library's own conformance check: every record the library keeps,
//! each atomic take and swap, the barriers a revocation leaves.
#![cfg(target_os = "linux")]

mod world;

use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use oauth_as::{
    ClientId,
    scope::ScopeSet,
    storage_conformance::StorageConformance,
    store::{RevocationWindow, Storage, WriteOutcome},
    token::{IssuedToken, RefreshTokenRecord},
};
use world::Emulator;
use zae_tunnel_issuer::store::{EXPIRES, KEY, Store};

/// What a check that fails on purpose says, by why it fails.
const NO_DEVICE_GRANT: &str = "the issuer offers no device grant";
const NO_DELETION: &str = "the issuer deletes no client";
const NO_SWEEP: &str = "sweep_expired reclaimed nothing";

/// The checks of the library's that this store fails on purpose, each with what every
/// one of its violations says:
///
/// - the device authorization grant, which the issuer does not offer (spec #360,
///   decision 33), so the store answers each of its methods with an error;
/// - the deletion of a client, which only the library's management of a dynamic
///   registration asks for, and the issuer offers no registration (decision 33);
/// - the sweep of what has expired, which DynamoDB's time to live does in its place.
///
/// A check that also stops on something else fails this test.
const NOT_KEPT: &[(&str, &str)] = &[
    ("round_trip/device_grant", NO_DEVICE_GRANT),
    ("atomic_take/take_device_grant", NO_DEVICE_GRANT),
    (
        "compare_and_swap_device_grant/applies_when_the_state_matches",
        NO_DEVICE_GRANT,
    ),
    (
        "compare_and_swap_device_grant/retires_the_old_user_code",
        NO_DEVICE_GRANT,
    ),
    (
        "compare_and_swap_device_grant/atomic_under_a_race",
        NO_DEVICE_GRANT,
    ),
    ("user_code_index/retires_old_entry", NO_DEVICE_GRANT),
    ("user_code_index/cleared_by_take", NO_DEVICE_GRANT),
    ("user_code_index/refuses_duplicate", NO_DEVICE_GRANT),
    // Each plants a device grant before anything else.
    ("sweep_expired/removes_dead", NO_DEVICE_GRANT),
    ("delete_client/cascades", NO_DEVICE_GRANT),
    // Each deletes a client, after its checks of a family's barrier where it has any.
    ("revocation_barrier/refuses_put_token", NO_DELETION),
    ("revocation_barrier/admits_a_later_grant", NO_DELETION),
    ("revocation_barrier/repeat_revocation_moves_it", NO_DELETION),
    ("compare_and_swap_client/never_resurrects", NO_DELETION),
    ("revocation_barrier/swept_at_its_deadline", NO_SWEEP),
];

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_store_keeps_the_librarys_storage_contract_on_dynamodb() {
    let emulator = Arc::new(Emulator::start());
    let made = Arc::new(AtomicU32::new(0));
    let check = StorageConformance::new(|| {
        let (emulator, made) = (Arc::clone(&emulator), Arc::clone(&made));
        async move {
            // A table of its own for each store, so that each starts empty.
            let table = format!("issuer-{}", made.fetch_add(1, Ordering::Relaxed));
            Store::new(emulator.table(&table).await, table)
        }
    })
    .with_spawn(|task| {
        tokio::spawn(task);
    });
    let violations = check.run().await;
    for violation in &violations {
        println!("{violation}");
    }
    let failed: BTreeSet<&str> = violations.iter().map(|v| v.check).collect();
    let expected: BTreeSet<&str> = NOT_KEPT.iter().map(|(check, _)| *check).collect();
    assert_eq!(failed, expected);
    for violation in &violations {
        let (_, says) = NOT_KEPT
            .iter()
            .find(|(check, _)| *check == violation.check)
            .unwrap();
        assert!(violation.detail.contains(says), "{violation}");
    }
}

/// When DynamoDB may remove the item whose key starts with `kind`, in seconds since the
/// epoch, if it may at all.
async fn removable(dynamodb: &aws_sdk_dynamodb::Client, table: &str, kind: &str) -> Option<u64> {
    let items = dynamodb.scan().table_name(table).send().await.unwrap();
    let mut found = items.items().iter().filter(|item| {
        let key = item[KEY].as_s().unwrap();
        key.starts_with(kind)
    });
    let item = found.next().unwrap_or_else(|| panic!("no item {kind}"));
    assert!(found.next().is_none(), "two items {kind}");
    let expires = item
        .get(EXPIRES)
        .map(|value| value.as_n().unwrap().parse().unwrap());
    println!("{kind}: {expires:?}");
    expires
}

/// Whether DynamoDB may remove an item at `expires` only once `end` has passed.
fn not_before(expires: Option<u64>, end: SystemTime) -> bool {
    expires.is_some_and(|expires| UNIX_EPOCH + Duration::from_secs(expires) >= end)
}

#[tokio::test(flavor = "multi_thread")]
async fn dynamodb_removes_what_the_store_keeps_only_after_its_end() {
    let emulator = Emulator::start();
    let dynamodb = emulator.table("issuer").await;
    let store = Store::new(dynamodb.clone(), "issuer");
    let now = SystemTime::now();
    let scope = ScopeSet::parse("tunnels").unwrap();
    let client = ClientId::new("a-client");

    let ends = now + Duration::from_mins(5);
    let mut token = IssuedToken::new(
        "an-access-token",
        client.clone(),
        None,
        scope.clone(),
        now,
        ends,
    );
    token.family_id = Some("a-family".to_owned());
    assert_eq!(store.put_token(token).await.unwrap(), WriteOutcome::Applied);
    assert!(not_before(
        removable(&dynamodb, "issuer", "token#").await,
        ends
    ));

    let ends = now + Duration::from_hours(8);
    let mut renewal = RefreshTokenRecord::new(
        "a-refresh-token",
        client.clone(),
        None,
        scope.clone(),
        "a-family",
    );
    renewal.grant_established_at = now;
    renewal.expires_at = Some(ends);
    assert_eq!(
        store.put_refresh_token(renewal).await.unwrap(),
        WriteOutcome::Applied
    );
    assert!(not_before(
        removable(&dynamodb, "issuer", "refresh#").await,
        ends
    ));

    // A chain with no end of its own is not dead, and stays until the library removes it.
    let mut endless =
        RefreshTokenRecord::new("an-endless-token", client, None, scope, "another-family");
    endless.grant_established_at = now;
    assert_eq!(
        store.put_refresh_token(endless.clone()).await.unwrap(),
        WriteOutcome::Applied
    );
    let items = dynamodb.scan().table_name("issuer").send().await.unwrap();
    let kept = items
        .items()
        .iter()
        .filter(|item| item[KEY].as_s().unwrap().starts_with("refresh#"));
    assert_eq!(kept.clone().count(), 2);
    assert_eq!(kept.filter(|item| !item.contains_key(EXPIRES)).count(), 1);

    // A family's barrier stands until its deadline, and a second revocation with an
    // earlier one does not shorten it.
    let until = now + Duration::from_hours(9);
    let window = RevocationWindow {
        recorded_at: now,
        until,
    };
    store.revoke_token_family("a-family", window).await.unwrap();
    let earlier = RevocationWindow {
        recorded_at: now,
        until: now + Duration::from_mins(1),
    };
    store
        .revoke_token_family("a-family", earlier)
        .await
        .unwrap();
    assert!(not_before(
        removable(&dynamodb, "issuer", "barrier#family#a-family").await,
        until
    ));
}
