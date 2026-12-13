//! An issuer in setup mode on loopback, for a test in another language
//! (`scripts/github-app-wizard.test.mjs`): the production issuer, with the settings the
//! construct gives its Lambda, read from its own variables as the Lambda reads them, on
//! the AWS emulator the test runs, and with a stand-in for GitHub. Nothing here reaches
//! AWS or GitHub. Linux alone, where the emulator runs.
//!
//!   cargo run -p zae-tunnel-issuer --example setup_on_loopback
//!
//! It takes the construct's variables, `ZAE_TUNNEL_ISSUER_*`, and the emulator's from the
//! AWS SDK's own, `AWS_ENDPOINT_URL` and `AWS_CA_BUNDLE`, and the address of the stand-in
//! for GitHub from `ZAE_SETUP_GITHUB`. It prints one line, `{"address": <where it serves>}`,
//! and serves until its standard input ends.

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("the issuer on loopback runs on AWS's emulator, on Linux alone");
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
#[tokio::main]
async fn main() {
    use std::sync::Arc;

    use aws_credential_types::{Credentials, provider::SharedCredentialsProvider};
    use aws_smithy_http_client::{
        Builder,
        tls::{self, TlsContext, TrustStore, rustls_provider::CryptoMode},
    };
    use aws_smithy_runtime_api::client::behavior_version::BehaviorVersion;
    use aws_types::{SdkConfig, region::Region};
    use axum::{Router, body::Bytes, extract::Request, response::IntoResponse};
    use tokio::io::{AsyncReadExt, stdin};
    use url::Url;
    use zae_tunnel_issuer::{Issuer, variables};

    let env = |name: &str| std::env::var(name).expect(name);
    let trust = TrustStore::empty()
        .with_pem_certificate(std::fs::read(env("AWS_CA_BUNDLE")).expect("the emulator's CA"));
    let tls = TlsContext::builder().with_trust_store(trust).build();
    let http = Builder::new()
        .tls_provider(tls::Provider::Rustls(CryptoMode::Ring))
        .tls_context(tls.expect("TLS"))
        .build_https();
    let credentials = Credentials::new("test", "test", None, None, "made up");
    let aws = SdkConfig::builder()
        .behavior_version(BehaviorVersion::v2026_11_17())
        .endpoint_url(env("AWS_ENDPOINT_URL"))
        .region(Region::from_static("us-east-1"))
        .credentials_provider(SharedCredentialsProvider::new(credentials))
        .http_client(http)
        .build();

    let given = variables::read(|name| std::env::var(name).ok()).expect("the variables");
    assert!(given.app.is_none(), "an issuer that registers has no App");
    let mut settings = given.settings;
    let setup = settings
        .setup
        .as_mut()
        .expect("the registration's variables");
    let github = Url::parse(&format!("{}/", env("ZAE_SETUP_GITHUB"))).expect("the stand-in");
    setup.web = github.clone();
    setup.api = github;
    let issuer = Arc::new(Issuer::new(&aws, settings).await.expect("an issuer"));

    // Each request as API Gateway hands the Lambda one.
    let handed = move |request: Request| {
        let issuer = Arc::clone(&issuer);
        async move {
            let (parts, body) = request.into_parts();
            let body = axum::body::to_bytes(body, 1 << 20)
                .await
                .unwrap_or_default();
            let body = lambda_http::Body::Text(String::from_utf8_lossy(&body).into_owned());
            let answer = issuer.handle(http::Request::from_parts(parts, body)).await;
            let (parts, body) = answer.into_parts();
            let body = axum::body::Body::from(Bytes::copy_from_slice(&body));
            http::Response::from_parts(parts, body).into_response()
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port");
    let address = listener.local_addr().expect("an address");
    println!(
        "{}",
        serde_json::json!({"address": format!("http://{address}")})
    );
    let router = Router::new().fallback(handed);
    tokio::spawn(async move { axum::serve(listener, router).await });
    let mut given = Vec::new();
    let _ = stdin().read_to_end(&mut given).await;
}
