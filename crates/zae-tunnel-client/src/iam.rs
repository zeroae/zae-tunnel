//! A SigV4 caller of the selected broker's HTTPS origin.

use std::time::SystemTime;

use aws_config::{
    Region, default_provider::credentials::DefaultCredentialsChain, provider_config::ProviderConfig,
};
use aws_credential_types::{Credentials, provider::ProvideCredentials};
use aws_sigv4::{
    http_request::{SignableBody, SignableRequest, SigningSettings, sign},
    sign::v4,
};
use aws_smithy_http_client::{
    Builder,
    tls::{Provider, rustls_provider::CryptoMode},
};
use http::Request;
use serde_json::Value;
use tokio::sync::OnceCell;

use crate::{Error, broker::Broker, http::Http};

pub(crate) struct Iam {
    broker: Broker,
    region: OnceCell<Region>,
    chain: OnceCell<DefaultCredentialsChain>,
}

impl Iam {
    pub(crate) fn new(broker: &Broker, document: Option<&Value>) -> Result<Self, Error> {
        if !broker.as_str().starts_with("https://") {
            return Err(Error::SignInNeeded("IAM requires an HTTPS broker".into()));
        }
        let region = match document {
            Some(document) => Some(signing_region(broker, document)?),
            None => endpoint_region(broker).map(|r| Region::new(r.to_owned())),
        };
        Ok(Self {
            broker: broker.clone(),
            region: OnceCell::new_with(region),
            chain: OnceCell::new(),
        })
    }

    pub(crate) async fn credentials(&self, http: &Http) -> Result<Credentials, Error> {
        let region = self
            .region
            .get_or_try_init(|| async {
                let document = http
                    .get(&self.broker.join("/.well-known/zae-tunnel"))
                    .await?;
                let document = serde_json::from_slice(&document)
                    .map_err(|_| Error::BrokerUnreachable("invalid broker metadata".into()))?;
                signing_region(&self.broker, &document)
            })
            .await?;
        let chain = self
            .chain
            .get_or_init(|| async {
                let http = Builder::new()
                    .tls_provider(Provider::Rustls(CryptoMode::Ring))
                    .build_https();
                let config = ProviderConfig::without_region()
                    .with_behavior_version(Some(aws_config::BehaviorVersion::v2026_11_17()))
                    .with_http_client(http);
                DefaultCredentialsChain::builder()
                    .configure(config)
                    .region(region.clone())
                    .build()
                    .await
            })
            .await;
        chain.provide_credentials().await.map_err(|_| Error::SignInNeeded(
            "AWS credentials are unavailable. Check the active AWS profile or renew its SSO session".into()))
    }

    pub(crate) fn sign(
        &self,
        request: &mut Request<Vec<u8>>,
        credentials: &Credentials,
        time: SystemTime,
    ) -> Result<(), Error> {
        let uri = request.uri();
        if uri.scheme_str() != Some("https")
            || uri.authority().map(|host| host.as_str())
                != self.broker.as_str().strip_prefix("https://")
        {
            return Err(Error::SignInNeeded(
                "a signature is only for the selected broker origin".into(),
            ));
        }
        let region = self
            .region
            .get()
            .ok_or_else(|| Error::SignInNeeded("missing signing region".into()))?;
        let failed = |_| {
            Error::SignInNeeded("could not sign the broker request with AWS credentials".into())
        };
        let identity = credentials.clone().into();
        let params = v4::SigningParams::builder()
            .identity(&identity)
            .region(region.as_ref())
            .name("execute-api")
            .time(time)
            .settings(SigningSettings::default())
            .build()
            .expect("all signing parameters are set")
            .into();
        let url = request.uri().to_string();
        // The client builds this request itself, with only its JSON content type.
        let headers = request
            .headers()
            .iter()
            .map(|(name, value)| (name.as_str(), value.to_str().expect("ASCII content type")));
        let signable = SignableRequest::new(
            request.method().as_str(),
            &url,
            headers,
            SignableBody::Bytes(request.body()),
        )
        .map_err(failed)?;
        let (instructions, _) = sign(signable, &params).map_err(failed)?.into_parts();
        // Profile and credential_process values can be malformed. Validate their
        // header representation before applying the SDK's signing instructions.
        for (name, value) in instructions.headers() {
            let name =
                http::HeaderName::from_bytes(name.as_bytes()).expect("SDK signing header name");
            let mut value = http::HeaderValue::from_str(value).map_err(|_| {
                Error::SignInNeeded("AWS credentials contain an invalid header value".into())
            })?;
            value.set_sensitive(
                name == http::header::AUTHORIZATION || name == "x-amz-security-token",
            );
            request.headers_mut().insert(name, value);
        }
        Ok(())
    }
}

fn valid_region(region: &str) -> bool {
    if region.len() > 32 {
        return false;
    }
    let parts: Vec<_> = region.split('-').collect();
    let [prefix, middle @ .., number] = parts.as_slice() else {
        return false;
    };
    (prefix.len() == 2 || *prefix == "eusc")
        && prefix.bytes().all(|b| b.is_ascii_lowercase())
        && !middle.is_empty()
        && middle.iter().all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
}

fn endpoint_region(broker: &Broker) -> Option<&str> {
    let host = broker.as_str().strip_prefix("https://")?;
    let (id, regional) = host.split_once(".execute-api.")?;
    let region = regional.strip_suffix(".amazonaws.com")?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()) && valid_region(region))
        .then_some(region)
}

fn signing_region(broker: &Broker, metadata: &Value) -> Result<Region, Error> {
    if metadata.get("authentication").and_then(Value::as_str) != Some("aws_iam") {
        return Err(Error::SignInNeeded(
            "the broker does not advertise IAM authentication".into(),
        ));
    }
    if ["authorization_server", "entra", "oidc"]
        .iter()
        .any(|name| metadata.get(*name).is_some())
    {
        return Err(Error::SignInNeeded(
            "multiple sign-in providers in broker metadata".into(),
        ));
    }
    let endpoint = endpoint_region(broker);
    let region = match metadata.get("region") {
        Some(value) => value
            .as_str()
            .filter(|region| valid_region(region) && endpoint.is_none_or(|r| r == *region)),
        // The first prototype advertised IAM without a region at its AWS endpoint.
        None => endpoint,
    }
    .ok_or_else(|| {
        Error::SignInNeeded("invalid or missing signing region in IAM broker metadata".into())
    })?;
    Ok(Region::new(region.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    const BROKER: &str = "https://abcde12345.execute-api.us-east-1.amazonaws.com";

    #[test]
    fn iam_validates_the_region_and_binds_the_signature_to_the_selected_https_origin() {
        use serde_json::json;
        assert!(Iam::new(&Broker::parse("http://127.0.0.1").unwrap(), None).is_err());
        let custom = Broker::parse("https://tunnel.zeroae.com").unwrap();
        for region in [
            Value::Null,
            json!(""),
            json!("us-east-1/example"),
            json!("evil.example"),
            json!("us--1"),
        ] {
            assert!(
                Iam::new(
                    &custom,
                    Some(&json!({"authentication":"aws_iam", "region":region}))
                )
                .is_err()
            );
        }
        let old = json!({"authentication":"aws_iam"});
        assert!(Iam::new(&custom, Some(&old)).is_err());
        let canonical = Broker::parse(BROKER).unwrap();
        assert!(Iam::new(&canonical, Some(&old)).is_ok());
        let metadata = json!({"authentication":"aws_iam", "region":"eu-west-1"});
        assert!(Iam::new(&canonical, Some(&metadata)).is_err());
        let signer = Iam::new(&custom, Some(&metadata)).unwrap();
        let credentials = Credentials::new("example", "secret", None, None, "fixture");
        for origin in [
            "https://other.example",
            "http://tunnel.zeroae.com",
            "https://tunnel.zeroae.com:444",
        ] {
            let mut request = Request::get(format!("{origin}/whoami"))
                .body(vec![])
                .unwrap();
            assert!(signer.sign(&mut request, &credentials, UNIX_EPOCH).is_err());
            assert!(!request.headers().contains_key("authorization"));
        }
    }

    #[test]
    fn iam_signs_the_final_method_path_headers_and_exact_body() {
        let signer = Iam::new(&Broker::parse(BROKER).unwrap(), None).unwrap();
        let time = UNIX_EPOCH + Duration::from_secs(1767323045);
        // Fixed vectors computed separately with Python's hashlib and hmac.
        for (method, body, token, names, signature) in [
            (
                "GET",
                "",
                None,
                "host;x-amz-date",
                "585448b33e1ef7165a9f458c1b434d1ae90545c4ddb09a6325729042a52e0777",
            ),
            (
                "POST",
                r#"{"name":"desk"}"#,
                Some("temporary"),
                "content-type;host;x-amz-date;x-amz-security-token",
                "c1b08e1270af612116ea86c4709519b61420a483b1e9f7f3a938f328ce1d504e",
            ),
        ] {
            let credentials = Credentials::new(
                "example-id",
                "example-secret",
                token.map(str::to_owned),
                None,
                "fixture",
            );
            let mut builder = Request::builder()
                .method(method)
                .uri(format!("{BROKER}/tunnels"));
            if !body.is_empty() {
                builder = builder.header("content-type", "application/json");
            }
            let mut request = builder.body(body.as_bytes().to_vec()).unwrap();
            signer.sign(&mut request, &credentials, time).unwrap();
            let headers = request.headers();
            assert_eq!(headers["x-amz-date"], "20260102T030405Z");
            assert_eq!(
                headers
                    .get("x-amz-security-token")
                    .map(|v| v.to_str().unwrap()),
                token
            );
            assert_eq!(
                headers["authorization"],
                format!(
                    "AWS4-HMAC-SHA256 Credential=example-id/20260102/us-east-1/execute-api/aws4_request, SignedHeaders={names}, Signature={signature}"
                )
            );
        }
    }
}
