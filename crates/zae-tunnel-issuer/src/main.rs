//! PROTOTYPE (issue #352). The issuer's Lambda.

use std::sync::Arc;

use aws_credential_types::{Credentials, provider::SharedCredentialsProvider};
use aws_smithy_http_client::{
    Builder,
    tls::{Provider, rustls_provider::CryptoMode},
};
use aws_smithy_runtime_api::client::behavior_version::BehaviorVersion;
use aws_types::{SdkConfig, region::Region};
use lambda_http::{Error, Request, run, service_fn, tracing};
use zae_tunnel_issuer::{
    Issuer, Policy,
    github::{App, GitHub},
    keys::{Key, TokenKey},
    store::Store,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Error> {
    tracing::init_default_subscriber();
    let aws = aws()?;
    let kms = aws_sdk_kms::Client::new(&aws);
    let policy: Policy = serde_json::from_str(&setting("ZAE_TUNNEL_ISSUER_POLICY")?)
        .map_err(|error| format!("ZAE_TUNNEL_ISSUER_POLICY: {error}"))?;
    let mut keys = Vec::new();
    for id in setting("ZAE_TUNNEL_ISSUER_TOKEN_KEYS")?.split_whitespace() {
        keys.push(TokenKey::read(Key::new(kms.clone(), id)).await?);
    }
    // Before the App is registered the issuer serves its metadata and its keys, which
    // API Gateway reads when a broker's authorizer is made, and admits nobody: every
    // question to GitHub fails.
    let app_id = setting("ZAE_TUNNEL_ISSUER_APP_ID")?;
    // The App's client secret, the one secret this program reads.
    let client_secret = match app_id.is_empty() {
        true => Some(String::new()),
        false => {
            let parameter = aws_sdk_ssm::Client::new(&aws)
                .get_parameter()
                .name(setting("ZAE_TUNNEL_ISSUER_APP_SECRET")?)
                .with_decryption(true)
                .send()
                .await
                .map_err(|error| format!("the App's client secret: {error:?}"))?;
            parameter.parameter.and_then(|parameter| parameter.value)
        }
    };
    let url = |name: &str, default: &str| {
        let text = std::env::var(name).unwrap_or_else(|_| default.to_owned());
        url::Url::parse(&text).map_err(|error| format!("{name}: {error}"))
    };
    let github = GitHub::new(App {
        web: url("ZAE_TUNNEL_ISSUER_GITHUB", "https://github.com/")?,
        api: url("ZAE_TUNNEL_ISSUER_GITHUB_API", "https://api.github.com/")?,
        id: app_id,
        client_id: setting("ZAE_TUNNEL_ISSUER_APP_CLIENT_ID")?,
        client_secret: client_secret.ok_or("the App's client secret is empty")?,
        installation: setting("ZAE_TUNNEL_ISSUER_APP_INSTALLATION")?,
        key: Key::new(kms, setting("ZAE_TUNNEL_ISSUER_APP_KEY")?),
    })?;
    let store = Store::new(
        aws_sdk_dynamodb::Client::new(&aws),
        setting("ZAE_TUNNEL_ISSUER_TABLE")?,
    );
    let address = setting("ZAE_TUNNEL_ISSUER")?;
    let issuer = Arc::new(Issuer::new(&address, policy, store, keys, github).await?);
    run(service_fn(move |request: Request| {
        let issuer = Arc::clone(&issuer);
        async move { Ok::<_, Error>(issuer.handle(request).await) }
    }))
    .await
}

fn setting(name: &str) -> Result<String, Error> {
    std::env::var(name).map_err(|error| format!("{name}: {error}").into())
}

/// How to call AWS, all from the variables Lambda sets, as the broker does.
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
