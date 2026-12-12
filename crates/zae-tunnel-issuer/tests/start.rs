//! What the issuer refuses as it starts, before it answers anything. Run against AWS's
//! emulator.
#![cfg(target_os = "linux")]

mod world;

use aws_sdk_kms::types::{KeySpec, KeyUsageType};
use world::Emulator;
use zae_tunnel_issuer::{Issuer, Settings};

async fn started(emulator: &Emulator, token_keys: Vec<String>) -> Result<(), String> {
    let settings = Settings {
        address: "https://issuer.example.test".to_owned(),
        table: "issuer".to_owned(),
        token_keys,
        ..Settings::default()
    };
    Issuer::new(&emulator.config, settings).await.map(drop)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_issuer_stops_at_its_start_on_a_token_key_that_does_not_sign_rs256() {
    let emulator = Emulator::start();
    emulator.table("issuer").await;
    let signs = emulator.key().await;
    for (spec, usage) in [
        (KeySpec::Rsa2048, KeyUsageType::EncryptDecrypt),
        (KeySpec::EccNistP256, KeyUsageType::SignVerify),
    ] {
        let key = emulator.key_of(spec.clone(), usage.clone()).await;
        // As the one key, and as a retired one beside a key that signs.
        for keys in [vec![key.clone()], vec![signs.clone(), key.clone()]] {
            let refused = started(&emulator, keys).await;
            println!("{spec:?} {usage:?}: {refused:?}");
            let refused = refused.expect_err("a key that does not sign RS256");
            assert!(refused.contains(&key), "{refused}");
        }
    }
    assert_eq!(started(&emulator, vec![signs]).await, Ok(()));
    assert_eq!(
        started(&emulator, vec![]).await,
        Err("no token key".to_owned())
    );
}
