//! IAM credentials are resolved only for an explicitly selected execute-api origin.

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
use tokio::sync::OnceCell;

use crate::{Error, broker::Broker};

pub(crate) struct Iam {
    region: Region,
    chain: OnceCell<DefaultCredentialsChain>,
}

impl Iam {
    pub(crate) fn new(broker: &Broker) -> Result<Self, Error> {
        let invalid = || {
            Error::SignInNeeded("IAM requires the HTTPS execute-api address of the broker".into())
        };
        let host = broker
            .as_str()
            .strip_prefix("https://")
            .ok_or_else(invalid)?;
        let (id, regional) = host.split_once(".execute-api.").ok_or_else(invalid)?;
        let region = regional
            .strip_suffix(".amazonaws.com")
            .ok_or_else(invalid)?;
        if id.is_empty()
            || !id.bytes().all(|b| b.is_ascii_alphanumeric())
            || region.is_empty()
            || !region
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(invalid());
        }
        Ok(Self {
            region: Region::new(region.to_owned()),
            chain: OnceCell::new(),
        })
    }

    pub(crate) async fn credentials(&self) -> Result<Credentials, Error> {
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
                    .region(self.region.clone())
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
        let failed = |_| {
            Error::SignInNeeded("could not sign the broker request with AWS credentials".into())
        };
        let identity = credentials.clone().into();
        let params = v4::SigningParams::builder()
            .identity(&identity)
            .region(self.region.as_ref())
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    const BROKER: &str = "https://abcde12345.execute-api.us-east-1.amazonaws.com";

    #[test]
    fn iam_signs_only_for_an_https_execute_api_origin() {
        for url in [
            "http://127.0.0.1",
            "https://broker.example",
            "https://x.execute-api.us-east-1.amazonaws.com.example",
            "https://a.b.execute-api.us-east-1.amazonaws.com",
        ] {
            assert!(Iam::new(&Broker::parse(url).unwrap()).is_err(), "{url}");
        }
    }

    #[test]
    fn iam_signs_the_final_method_path_headers_and_exact_body() {
        let signer = Iam::new(&Broker::parse(BROKER).unwrap()).unwrap();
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
