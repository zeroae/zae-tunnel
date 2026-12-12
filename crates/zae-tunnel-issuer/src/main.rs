//! The Lambda's program. It answers one request at a time, as the broker's does.

use std::sync::Arc;

use aws_credential_types::{Credentials, provider::SharedCredentialsProvider};
use aws_smithy_http_client::{
    Builder,
    tls::{Provider, rustls_provider::CryptoMode},
};
use aws_smithy_runtime_api::client::behavior_version::BehaviorVersion;
use aws_types::{SdkConfig, region::Region};
use lambda_http::{Error, Request, run, service_fn, tracing};
use zae_tunnel_issuer::{Clients, Issuer, Settings};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Error> {
    tracing::init_default_subscriber();
    // Every setting is read before anything is asked of AWS.
    let token_keys = words(&setting("ZAE_TUNNEL_ISSUER_TOKEN_KEYS")?);
    if token_keys.is_empty() {
        return Err("ZAE_TUNNEL_ISSUER_TOKEN_KEYS: no key".into());
    }
    let settings = Settings {
        address: setting("ZAE_TUNNEL_ISSUER")?,
        table: setting("ZAE_TUNNEL_ISSUER_TABLE")?,
        token_keys,
        // The construct gives no GitHub App, client, admission, lives or page yet, so the
        // issuer signs nobody in.
        github: None,
        clients: Clients::default(),
        // Documents are fetched from where their addresses say, and nowhere else.
        documents_from: None,
        admissions: Vec::new(),
        lives: Default::default(),
        page_origins: Vec::new(),
    };
    let issuer = Arc::new(Issuer::new(&aws()?, settings).await?);
    run(service_fn(move |request: Request| {
        let issuer = Arc::clone(&issuer);
        async move { Ok::<_, Error>(issuer.handle(request).await) }
    }))
    .await
}

fn setting(name: &str) -> Result<String, Error> {
    std::env::var(name).map_err(|error| format!("{name}: {error}").into())
}

fn words(setting: &str) -> Vec<String> {
    setting.split_whitespace().map(str::to_owned).collect()
}

/// How to call AWS, all from the variables Lambda sets, as the broker does. Nothing else
/// is looked at for credentials. Lambda starts another process before they expire.
fn aws() -> Result<SdkConfig, Error> {
    let credentials = Credentials::new(
        setting("AWS_ACCESS_KEY_ID")?,
        setting("AWS_SECRET_ACCESS_KEY")?,
        Some(setting("AWS_SESSION_TOKEN")?),
        None,
        "Lambda",
    );
    let http = Builder::new()
        .tls_provider(Provider::Rustls(CryptoMode::Ring))
        .build_https();
    Ok(SdkConfig::builder()
        .behavior_version(BehaviorVersion::v2026_11_17())
        .region(Region::new(setting("AWS_REGION")?))
        .credentials_provider(SharedCredentialsProvider::new(credentials))
        .http_client(http)
        .build())
}
