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
use zae_tunnel_issuer::{Issuer, variables};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Error> {
    tracing::init_default_subscriber();
    // Every setting is read before anything is asked of AWS.
    let given = variables::read(|name| std::env::var(name).ok())?;
    let aws = aws()?;
    let mut settings = given.settings;
    // With no App the issuer serves its metadata and its keys, and signs nobody in.
    if let Some(app) = given.app {
        let secret = client_secret(&aws, &app.client_secret_parameter).await?;
        settings.github = Some(app.with_secret(secret));
    }
    let issuer = Arc::new(Issuer::new(&aws, settings).await?);
    run(service_fn(move |request: Request| {
        let issuer = Arc::clone(&issuer);
        async move { Ok::<_, Error>(issuer.handle(request).await) }
    }))
    .await
}

fn setting(name: &str) -> Result<String, Error> {
    std::env::var(name).map_err(|error| format!("{name}: {error}").into())
}

/// The App's client secret, the one secret the program reads: from the `SecureString`
/// parameter the construct names, which the Lambda's role may read and nothing else of
/// Systems Manager's.
async fn client_secret(aws: &SdkConfig, parameter: &str) -> Result<String, Error> {
    let read = aws_sdk_ssm::Client::new(aws)
        .get_parameter()
        .name(parameter)
        .with_decryption(true)
        .send()
        .await
        // Its debug form names what AWS refused, and holds no value of the parameter.
        .map_err(|error| format!("the App's client secret, {parameter}: {error:?}"))?;
    match read.parameter.and_then(|parameter| parameter.value) {
        Some(secret) if !secret.is_empty() => Ok(secret),
        _ => Err(format!("the App's client secret, {parameter}: empty").into()),
    }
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
