//! The Lambda's program. The construct in `packages/zae-tunnel-cdk` builds it
//! and gives it its settings.

use std::sync::Arc;

use lambda_http::{Error, Request, run, service_fn, tracing};
use zae_tunnel_broker::{Broker, SignIn};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Error> {
    tracing::init_default_subscriber();
    let sign_in = SignIn {
        issuer: setting("ZAE_TUNNEL_ISSUER")?,
        address: setting("ZAE_TUNNEL_SIGN_IN_ADDRESS")?,
        client_id: setting("ZAE_TUNNEL_CLIENT_ID")?,
        scope: setting("ZAE_TUNNEL_SCOPE")?,
    };
    let broker = Arc::new(Broker::new(sign_in, setting("ZAE_TUNNEL_BUILD")?));
    run(service_fn(move |request: Request| {
        let broker = Arc::clone(&broker);
        async move { Ok::<_, Error>(broker.handle(request).await) }
    }))
    .await
}

fn setting(name: &str) -> Result<String, Error> {
    std::env::var(name).map_err(|error| format!("{name}: {error}").into())
}
