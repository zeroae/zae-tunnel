//! What the issuer's tests run against, all on loopback: AWS's emulator for DynamoDB
//! and KMS, and the issuer behind a socket of its own, handed each request as API
//! Gateway hands the Lambda one. Nothing here can reach AWS: the credentials are made
//! up, and the one certificate authority that is trusted is the emulator's own.

// Each test program uses a part of it.
#![allow(dead_code)]

use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};

use aws_credential_types::{Credentials, provider::SharedCredentialsProvider};
use aws_sdk_dynamodb::types::{
    AttributeDefinition, BillingMode, GlobalSecondaryIndex, KeySchemaElement, KeyType, Projection,
    ProjectionType, ScalarAttributeType, TableStatus, TimeToLiveSpecification,
};
use aws_sdk_kms::types::{KeySpec, KeyUsageType};
use aws_smithy_http_client::{
    Builder,
    tls::{self, TlsContext, TrustStore, rustls_provider::CryptoMode},
};
use aws_smithy_runtime_api::client::behavior_version::BehaviorVersion;
use aws_types::{SdkConfig, region::Region};
use axum::{Router, body::Bytes, extract::State, response::IntoResponse};
use serde_json::Value;
use tempfile::TempDir;
use zae_tunnel_issuer::{
    Issuer, Settings,
    store::{EXPIRES, FAMILIES, FAMILY, KEY},
};

/// The one place that names the version.
const INSTALLER: &str = include_str!("../../../../scripts/install-aws-emulator.sh");

/// A running emulator. Dropped, it is gone, with all it holds.
pub struct Emulator {
    program: Child,
    pub config: SdkConfig,
    _home: TempDir,
}

impl Drop for Emulator {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}

fn program() -> PathBuf {
    let version = INSTALLER.lines().find_map(|l| l.strip_prefix("VERSION="));
    let cache = match std::env::var_os("XDG_CACHE_HOME").filter(|folder| !folder.is_empty()) {
        Some(folder) => PathBuf::from(folder),
        None => Path::new(&std::env::var_os("HOME").expect("HOME is not set")).join(".cache"),
    };
    let installed = format!("zae-tunnel/aws-emulator-{}", version.unwrap());
    let program = cache
        .join(installed)
        .join("opt/aws-emulator/bin/aws-emulator");
    assert!(
        program.exists(),
        "these tests need AWS's emulator: run scripts/install-aws-emulator.sh",
    );
    program
}

impl Emulator {
    pub fn start() -> Emulator {
        let home = tempfile::tempdir().unwrap();
        let mut program = Command::new(program())
            .args(["--port", "0", "--telemetry", "off", "--auth", "off"])
            .args(["--idle-timeout", "300"])
            .env_clear()
            .env("HOME", home.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(program.stdout.take().unwrap()).lines();
        let started = lines.find_map(|line| {
            let line: Value = serde_json::from_str(&line.unwrap()).ok()?;
            let field = |name: &str| line["fields"][name].as_str().map(str::to_owned);
            Some((field("endpoint_url")?, field("ca_file")?))
        });
        let (url, authority) = started.expect("the emulator does not start");
        std::thread::spawn(move || lines.for_each(drop));
        let trust = TrustStore::empty().with_pem_certificate(std::fs::read(authority).unwrap());
        let tls = TlsContext::builder().with_trust_store(trust).build();
        let http = Builder::new()
            .tls_provider(tls::Provider::Rustls(CryptoMode::Ring))
            .tls_context(tls.unwrap())
            .build_https();
        let credentials = Credentials::new("test", "test", None, None, "made up");
        let config = SdkConfig::builder()
            .behavior_version(BehaviorVersion::v2026_11_17())
            .endpoint_url(&url)
            .region(Region::from_static("us-east-1"))
            .credentials_provider(SharedCredentialsProvider::new(credentials))
            .http_client(http)
            .build();
        Emulator {
            program,
            config,
            _home: home,
        }
    }

    /// The issuer's table, made from the shape the store names.
    pub async fn table(&self, name: &str) -> aws_sdk_dynamodb::Client {
        let dynamodb = aws_sdk_dynamodb::Client::new(&self.config);
        let attribute = |name: &str| {
            AttributeDefinition::builder()
                .attribute_name(name)
                .attribute_type(ScalarAttributeType::S)
                .build()
                .unwrap()
        };
        let key = |name: &str| {
            KeySchemaElement::builder()
                .attribute_name(name)
                .key_type(KeyType::Hash)
                .build()
                .unwrap()
        };
        let keys_only = Projection::builder().projection_type(ProjectionType::KeysOnly);
        let families = GlobalSecondaryIndex::builder()
            .index_name(FAMILIES)
            .key_schema(key(FAMILY))
            .projection(keys_only.build())
            .build()
            .unwrap();
        dynamodb
            .create_table()
            .table_name(name)
            .billing_mode(BillingMode::PayPerRequest)
            .attribute_definitions(attribute(KEY))
            .attribute_definitions(attribute(FAMILY))
            .key_schema(key(KEY))
            .global_secondary_indexes(families)
            .send()
            .await
            .unwrap();
        // The emulator makes a table in its own time.
        loop {
            let table = dynamodb.describe_table().table_name(name).send().await;
            let status = table.ok().and_then(|table| table.table?.table_status);
            if status == Some(TableStatus::Active) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let expiry = TimeToLiveSpecification::builder()
            .enabled(true)
            .attribute_name(EXPIRES)
            .build()
            .unwrap();
        dynamodb
            .update_time_to_live()
            .table_name(name)
            .time_to_live_specification(expiry)
            .send()
            .await
            .unwrap();
        dynamodb
    }

    /// A KMS key of the given kind, by its id.
    pub async fn key_of(&self, spec: KeySpec, usage: KeyUsageType) -> String {
        let kms = aws_sdk_kms::Client::new(&self.config);
        let made = kms.create_key().key_spec(spec).key_usage(usage);
        made.send().await.unwrap().key_metadata.unwrap().key_id
    }

    /// An RSA 2048 key that signs, as the construct makes the token key.
    pub async fn key(&self) -> String {
        self.key_of(KeySpec::Rsa2048, KeyUsageType::SignVerify)
            .await
    }
}

/// The issuer's address, which it is given before it serves: a socket of this machine.
pub struct Socket {
    listener: tokio::net::TcpListener,
    pub address: String,
}

impl Socket {
    pub async fn open() -> Socket {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        Socket { listener, address }
    }
}

/// The issuer behind a socket, as API Gateway would hand it each request.
async fn handed(
    State(issuer): State<Arc<Issuer>>,
    request: axum::extract::Request,
) -> impl IntoResponse {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, 1 << 20).await.unwrap();
    let body = lambda_http::Body::Text(String::from_utf8_lossy(&body).into_owned());
    let answer = issuer.handle(http::Request::from_parts(parts, body)).await;
    let (parts, body) = answer.into_parts();
    http::Response::from_parts(parts, axum::body::Body::from(Bytes::copy_from_slice(&body)))
}

/// An issuer of one emulator: its table, its token key, and its address.
pub struct Running {
    pub address: String,
    pub table: String,
    pub token_key: String,
    pub dynamodb: aws_sdk_dynamodb::Client,
    pub http: reqwest::Client,
    pub emulator: Emulator,
}

impl Running {
    /// An issuer with a table and a token key of its own, as the construct makes them,
    /// and no GitHub App.
    pub async fn start() -> Running {
        let emulator = Emulator::start();
        let table = "issuer".to_owned();
        let dynamodb = emulator.table(&table).await;
        let token_key = emulator.key().await;
        let socket = Socket::open().await;
        let settings = Settings {
            address: socket.address.clone(),
            table: table.clone(),
            token_keys: vec![token_key.clone()],
        };
        let issuer = Issuer::new(&emulator.config, settings).await.unwrap();
        let router = Router::new().fallback(handed).with_state(Arc::new(issuer));
        tokio::spawn(async move { axum::serve(socket.listener, router).await.unwrap() });
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        Running {
            address: socket.address,
            table,
            token_key,
            dynamodb,
            http,
            emulator,
        }
    }

    pub async fn get(&self, path: &str) -> reqwest::Response {
        let url = format!("{}{path}", self.address);
        self.http.get(url).send().await.unwrap()
    }

    pub async fn post(&self, path: &str, form: &[(&str, &str)]) -> reqwest::Response {
        let url = format!("{}{path}", self.address);
        self.http.post(url).form(form).send().await.unwrap()
    }
}
