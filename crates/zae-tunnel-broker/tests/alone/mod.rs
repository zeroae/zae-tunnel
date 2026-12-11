//! A broker with no AWS to reach.

// Each test program uses a part of it.
#![allow(dead_code)]

use std::{num::NonZeroU32, time::Duration};

use aws_credential_types::{Credentials, provider::SharedCredentialsProvider};
use aws_smithy_runtime_api::client::{
    behavior_version::BehaviorVersion,
    http::{HttpConnector, HttpConnectorFuture, SharedHttpConnector, http_client_fn},
    orchestrator::HttpRequest,
};
use aws_types::{SdkConfig, region::Region};
use zae_tunnel_broker::{Broker, Issuer, Settings};

/// AWS, with nobody there.
#[derive(Debug)]
struct Nobody;

impl HttpConnector for Nobody {
    fn call(&self, _: HttpRequest) -> HttpConnectorFuture {
        HttpConnectorFuture::new(std::future::pending())
    }
}

pub fn broker(sign_in: impl Into<Issuer>) -> Broker {
    broker_with(sign_in, Nobody)
}

/// A broker with settings of its own, and nobody in place of AWS.
pub fn configured(sign_in: impl Into<Issuer>, change: impl FnOnce(&mut Settings)) -> Broker {
    deployed(sign_in, Nobody, change)
}

/// A broker with something in place of AWS.
pub fn broker_with(sign_in: impl Into<Issuer>, aws: impl HttpConnector + 'static) -> Broker {
    deployed(sign_in, aws, |_| {})
}

fn deployed(
    sign_in: impl Into<Issuer>,
    aws: impl HttpConnector + 'static,
    change: impl FnOnce(&mut Settings),
) -> Broker {
    let aws = SharedHttpConnector::new(aws);
    let credentials = Credentials::new("test", "test", None, None, "made up");
    let config = SdkConfig::builder()
        .behavior_version(BehaviorVersion::v2026_11_17())
        .region(Region::from_static("us-east-1"))
        .credentials_provider(SharedCredentialsProvider::new(credentials))
        .http_client(http_client_fn(move |_, _| aws.clone()))
        .build();
    let mut settings = Settings {
        deployment: "test".into(),
        table: "a-table".into(),
        node_role: "a-role".into(),
        node_identity: "arn:aws:sts::111122223333:assumed-role/a-role/".into(),
        lowest_agent_version: "0.1.0".into(),
        lowest_client_version: None,
        code_life: Duration::from_secs(600),
        code_limit: NonZeroU32::new(10).unwrap(),
        grant_key: "a-key".into(),
        other_grant_keys: Vec::new(),
        document: "a-document".into(),
        grant_life: Duration::from_secs(3600),
        live_limit: NonZeroU32::new(10).unwrap(),
        start_limit: NonZeroU32::new(200).unwrap(),
        deployment_start_limit: NonZeroU32::new(1000).unwrap(),
    };
    change(&mut settings);
    Broker::new(sign_in, "the-build".into(), &config, settings)
}
