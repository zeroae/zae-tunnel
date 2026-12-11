//! The Lambda's program. The construct in `packages/zae-tunnel-cdk` builds it
//! and gives it its settings.

use std::{num::NonZeroU32, sync::Arc, time::Duration};

use aws_credential_types::{Credentials, provider::SharedCredentialsProvider};
use aws_smithy_http_client::{
    Builder,
    tls::{Provider, rustls_provider::CryptoMode},
};
use aws_smithy_runtime_api::client::behavior_version::BehaviorVersion;
use aws_types::{SdkConfig, region::Region};
use lambda_http::{Error, Request, run, service_fn, tracing};
use zae_tunnel_broker::{Broker, Settings, SignIn};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Error> {
    tracing::init_default_subscriber();
    // PROTOTYPE (issue #352): set, the issuer is outside the deployment.
    let outside = std::env::var("ZAE_TUNNEL_OUTSIDE_ISSUER").is_ok_and(|set| !set.is_empty());
    let own = |name: &str| match outside {
        true => Ok(String::new()),
        false => setting(name),
    };
    let sign_in = SignIn {
        issuer: setting("ZAE_TUNNEL_ISSUER")?,
        address: own("ZAE_TUNNEL_SIGN_IN_ADDRESS")?,
        client_id: own("ZAE_TUNNEL_CLIENT_ID")?,
        addresses: words(&setting("ZAE_TUNNEL_ADDRESSES")?),
        scope: setting("ZAE_TUNNEL_SCOPE")?,
        signed_out: words(&own("ZAE_TUNNEL_SIGNED_OUT")?),
        outside,
    };
    let build = setting("ZAE_TUNNEL_BUILD")?;
    let mut grant_keys = words(&setting("ZAE_TUNNEL_GRANT_KEYS")?).into_iter();
    let settings = Settings {
        deployment: setting("ZAE_TUNNEL_DEPLOYMENT")?,
        table: setting("ZAE_TUNNEL_TABLE")?,
        node_role: setting("ZAE_TUNNEL_NODE_ROLE")?,
        node_identity: setting("ZAE_TUNNEL_NODE_IDENTITY")?,
        lowest_agent_version: setting("ZAE_TUNNEL_LOWEST_AGENT_VERSION")?,
        code_life: Duration::from_mins(number("ZAE_TUNNEL_CODE_MINUTES")?.get().into()),
        code_limit: number("ZAE_TUNNEL_CODE_LIMIT")?,
        grant_key: grant_keys.next().ok_or("ZAE_TUNNEL_GRANT_KEYS: no key")?,
        other_grant_keys: grant_keys.collect(),
        document: setting("ZAE_TUNNEL_DOCUMENT")?,
        grant_life: Duration::from_mins(number("ZAE_TUNNEL_GRANT_MINUTES")?.get().into()),
        live_limit: number("ZAE_TUNNEL_LIVE_SESSION_LIMIT")?,
        start_limit: number("ZAE_TUNNEL_START_LIMIT")?,
        deployment_start_limit: number("ZAE_TUNNEL_DEPLOYMENT_START_LIMIT")?,
    };
    let broker = Arc::new(Broker::new(sign_in, build, &aws()?, settings));
    run(service_fn(move |request: Request| {
        let broker = Arc::clone(&broker);
        async move { Ok::<_, Error>(broker.handle(request).await) }
    }))
    .await
}

fn setting(name: &str) -> Result<String, Error> {
    std::env::var(name).map_err(|error| format!("{name}: {error}").into())
}

fn words(setting: &str) -> Vec<String> {
    setting.split_whitespace().map(str::to_owned).collect()
}

fn number(name: &str) -> Result<NonZeroU32, Error> {
    let number = setting(name)?.parse();
    number.map_err(|error| format!("{name}: {error}").into())
}

/// How to call AWS, all from the variables Lambda sets. Nothing else is looked at for
/// credentials. Lambda starts another process before they expire.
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
