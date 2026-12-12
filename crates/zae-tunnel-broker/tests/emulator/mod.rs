//! AWS's emulator, on loopback, and a deployment of the broker in it. Nothing here
//! can reach AWS: the credentials are made up, and the one certificate authority
//! that is trusted is the emulator's own.

// Each test program uses a part of it.
#![allow(dead_code)]

use std::{
    collections::{BTreeMap, HashMap},
    io::{BufRead, BufReader},
    num::NonZeroU32,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use aws_credential_types::{Credentials, provider::SharedCredentialsProvider};
use aws_sdk_dynamodb::{
    operation::query::QueryOutput,
    types::{
        AttributeDefinition, AttributeValue, BillingMode, GlobalSecondaryIndex, KeySchemaElement,
        KeyType, Projection, ProjectionType, ScalarAttributeType, TableStatus,
        TimeToLiveSpecification,
    },
};
use aws_sdk_kms::types::{KeySpec, KeyUsageType};
use aws_sdk_ssm::{
    primitives::DateTime,
    types::{Activation, DocumentType, Session, SessionState, Tag},
};
use aws_smithy_async::time::TimeSource;
use aws_smithy_http_client::{
    Builder,
    tls::{self, TlsContext, TrustStore, rustls_provider::CryptoMode},
};
use aws_smithy_runtime_api::client::behavior_version::BehaviorVersion;
use aws_types::{SdkConfig, region::Region};
use lambda_http::{Body, Response, http::HeaderValue};
use serde_json::{Value, json};
use tempfile::TempDir;
use uuid::Uuid;
use zae_tunnel_broker::{Broker, Issuer, OutsideIssuer, Settings};
use zae_tunnel_types::{RegistrationCode, SessionRecord, TunnelRecord};

use crate::{
    faults::Faults,
    gateway::{event, node_identity, sign_in, signed_event},
};

/// The one place that names the version.
const INSTALLER: &str = include_str!("../../../../scripts/install-aws-emulator.sh");

/// Where a tunnel's public key is.
pub const TUNNEL_X: &str = "3p7bfXt9wbTTW2HC7OQ1Nz-DQ8hbeGdNrfx-FG-IK08";

pub const NOISE: &str = "Noise_IK_25519_ChaChaPoly_SHA256";

/// The second encryption protocol, which a broker of 0.1.0 already kept and matched as a
/// name it did not know (spec #310, decision 10).
pub const HYBRID: &str = "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256";

/// A key as a JWK has it (RFC 8037).
pub fn jwk(x: &str) -> Value {
    json!({"kty": "OKP", "crv": "X25519", "x": x})
}

/// A running emulator. Dropped, it is gone, with all it holds.
struct Emulator {
    program: Child,
    url: String,
    authority: Vec<u8>,
    _home: TempDir,
}

impl Drop for Emulator {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}

/// Where `scripts/install-aws-emulator.sh` puts the version it names.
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
        "the broker's tests need AWS's emulator: run scripts/install-aws-emulator.sh",
    );
    program
}

impl Emulator {
    /// The emulator of every test that runs at this time.
    fn shared() -> Arc<Emulator> {
        static RUNNING: Mutex<Weak<Emulator>> = Mutex::new(Weak::new());
        let program = program();
        let mut running = RUNNING.lock().unwrap();
        running.upgrade().unwrap_or_else(|| {
            let emulator = Arc::new(Emulator::start(&program));
            *running = Arc::downgrade(&emulator);
            emulator
        })
    }

    fn start(program: &Path) -> Emulator {
        let home = tempfile::tempdir().unwrap();
        let mut program = Command::new(program)
            .args(["--port", "0", "--telemetry", "off", "--auth", "off"])
            // For when this process is killed.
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
        // It stops when what it prints is not read.
        std::thread::spawn(move || lines.for_each(drop));
        Emulator {
            program,
            url,
            authority: std::fs::read(authority).unwrap(),
            _home: home,
        }
    }

    fn config(&self, clock: &Clock) -> (SdkConfig, Faults) {
        let trust = TrustStore::empty().with_pem_certificate(self.authority.clone());
        let tls = TlsContext::builder().with_trust_store(trust).build();
        let faults = Faults::in_front_of(
            Builder::new()
                .tls_provider(tls::Provider::Rustls(CryptoMode::Ring))
                .tls_context(tls.unwrap())
                .build_https(),
        );
        let credentials = Credentials::new("test", "test", None, None, "made up");
        let config = SdkConfig::builder()
            .behavior_version(BehaviorVersion::v2026_11_17())
            .endpoint_url(&self.url)
            .region(Region::from_static("us-east-1"))
            .credentials_provider(SharedCredentialsProvider::new(credentials))
            .http_client(faults.clone())
            .time_source(clock.clone())
            .build();
        (config, faults)
    }
}

/// The time as the broker sees it.
#[derive(Clone, Debug, Default)]
pub struct Clock(Arc<AtomicU64>);

impl Clock {
    /// Lets time pass.
    pub fn advance(&self, time: Duration) {
        self.0.fetch_add(time.as_secs(), Ordering::SeqCst);
    }
}

impl TimeSource for Clock {
    fn now(&self) -> SystemTime {
        SystemTime::now() + Duration::from_secs(self.0.load(Ordering::SeqCst))
    }
}

/// A deployment of its own: a table, a node role, a key for grants and a broker.
pub struct Deployment {
    pub broker: Broker,
    pub clock: Clock,
    pub faults: Faults,
    pub id: String,
    pub table: String,
    pub node_role: String,
    pub dynamodb: aws_sdk_dynamodb::Client,
    pub ssm: aws_sdk_ssm::Client,
    pub kms: aws_sdk_kms::Client,
    pub settings: Settings,
    /// The issuer outside the deployment that the broker takes, where it is not the
    /// deployment's own pool.
    outside: Option<OutsideIssuer>,
    config: SdkConfig,
    emulator: Arc<Emulator>,
}

impl Deployment {
    pub async fn new() -> Deployment {
        let emulator = Emulator::shared();
        let clock = Clock::default();
        let (config, faults) = emulator.config(&clock);
        let id = Uuid::new_v4().to_string()[..8].to_owned();
        let table = format!("zae-tunnel-{id}");
        let dynamodb = aws_sdk_dynamodb::Client::new(&config);
        create_table(&dynamodb, &table).await;
        let node_role = format!("zae-tunnel-{id}-node");
        create_role(&emulator, &node_role, "ssm.amazonaws.com").await;
        let kms = aws_sdk_kms::Client::new(&config);
        let ssm = aws_sdk_ssm::Client::new(&config);
        let settings = Settings {
            deployment: id.clone(),
            table: table.clone(),
            node_role: node_role.clone(),
            node_identity: node_identity(&node_role),
            lowest_agent_version: "0.1.0".into(),
            lowest_client_version: None,
            code_life: crate::LIFE,
            code_limit: NonZeroU32::new(10).unwrap(),
            grant_key: create_grant_key(&kms).await,
            other_grant_keys: Vec::new(),
            document: create_document(&ssm, &id).await,
            grant_life: Duration::from_secs(3600),
            live_limit: NonZeroU32::new(10).unwrap(),
            start_limit: NonZeroU32::new(200).unwrap(),
            deployment_start_limit: NonZeroU32::new(1000).unwrap(),
        };
        Deployment {
            broker: broker(&config, settings.clone(), None),
            settings,
            outside: None,
            ssm,
            kms,
            config,
            clock,
            faults,
            id,
            table,
            node_role,
            dynamodb,
            emulator,
        }
    }

    /// The broker as it is deployed now.
    fn deployed(&self) -> Broker {
        broker(&self.config, self.settings.clone(), self.outside.clone())
    }

    /// Deploys the broker again at an issuer outside the deployment, with the same table.
    pub fn at(&mut self, issuer: OutsideIssuer) {
        self.outside = Some(issuer);
        self.broker = self.deployed();
    }

    /// Every item of an owner's, as the broker names the owner.
    pub async fn items(&self, owner: &str) -> Vec<HashMap<String, AttributeValue>> {
        let partition = AttributeValue::S(format!("owner#{owner}"));
        let query = self.dynamodb.query().table_name(&self.table);
        let query = query
            .key_condition_expression("pk = :owner")
            .expression_attribute_values(":owner", partition);
        query.send().await.unwrap().items.unwrap_or_default()
    }

    /// Deploys the broker again with another limit on an owner's codes.
    pub fn limit_codes(&mut self, limit: u32) {
        self.settings.code_limit = NonZeroU32::new(limit).unwrap();
        self.broker = self.deployed();
    }

    /// Deploys the broker again with other caps on sessions: on an owner's live ones, on
    /// those an owner starts in a day, and on those the deployment starts in a day.
    pub fn limit_sessions(&mut self, live: u32, starts: u32, deployment_starts: u32) {
        self.settings.live_limit = NonZeroU32::new(live).unwrap();
        self.settings.start_limit = NonZeroU32::new(starts).unwrap();
        self.settings.deployment_start_limit = NonZeroU32::new(deployment_starts).unwrap();
        self.broker = self.deployed();
    }

    /// Deploys the broker again with another life for a code.
    pub fn codes_hold(&mut self, life: Duration) {
        self.settings.code_life = life;
        self.broker = self.deployed();
    }

    /// Deploys the broker again with another life for a grant.
    pub fn grants_live(&mut self, life: Duration) {
        self.settings.grant_life = life;
        self.broker = self.deployed();
    }

    /// Deploys the broker again with another key for grants, in front of the ones it has.
    pub async fn add_grant_key(&mut self) {
        let key = create_grant_key(&self.kms).await;
        let before = std::mem::replace(&mut self.settings.grant_key, key);
        self.settings.other_grant_keys.push(before);
        self.broker = self.deployed();
    }

    /// Makes an activation that no record names, for this deployment's node role.
    pub async fn activation(&self, tag: Option<&str>, life: Duration) -> String {
        let tag = tag.map(|tag| Tag::builder().key("zae-tunnel-deployment").value(tag));
        let created = self.ssm.create_activation().iam_role(&self.node_role);
        let created = created
            .set_tags(tag.map(|tag| vec![tag.build().unwrap()]))
            .expiration_date(DateTime::from(SystemTime::now() + life));
        created.send().await.unwrap().activation_id.unwrap()
    }

    /// A call as API Gateway passes it on.
    pub async fn event(&self, event: &Value) -> Answer {
        let request = lambda_http::request::from_str(&event.to_string()).unwrap();
        self.broker.handle(request).await.into()
    }

    /// A call with no token, as API Gateway passes on at a path that takes none.
    pub async fn open(&self, method: &str, path: &str) -> Answer {
        let mut event = event("nobody", method, path, "");
        let context = event["requestContext"].as_object_mut().unwrap();
        context.remove("authorizer");
        self.event(&event).await
    }

    /// A call signed with AWS credentials, which API Gateway has verified.
    pub async fn signed(&self, user_arn: &str, path: &str, body: &Value) -> Answer {
        self.event(&signed_event(user_arn, "POST", path, &body.to_string()))
            .await
    }

    /// A report of a tunnel's agent, signed as a node of this deployment.
    pub async fn report(&self, node: &str, report: &Value) -> Answer {
        let user_arn = format!("{}{node}", node_identity(&self.node_role));
        self.signed(&user_arn, "/report", report).await
    }

    /// A call of a person, whose token API Gateway has verified.
    pub async fn call(&self, person: &str, method: &str, path: &str, body: &Value) -> Answer {
        self.event(&event(person, method, path, &body.to_string()))
            .await
    }

    /// Asks for a registration code.
    pub async fn ask(&self, person: &str, name: &str) -> Answer {
        self.call(person, "POST", "/tunnels", &json!({"name": name}))
            .await
    }

    /// Asks for a registration code and gets one.
    pub async fn code(&self, person: &str, name: &str) -> RegistrationCode {
        let answer = self.ask(person, name).await;
        assert_eq!(answer.status, 201, "{answer:?}");
        answer.body["code"].as_str().unwrap().parse().unwrap()
    }

    /// The tunnels a person is listed, each as its name and its services, without its id,
    /// which is a new random one for each tunnel: [`Deployment::ids`] reads that.
    pub async fn list(&self, person: &str) -> Vec<Value> {
        let mut listed = self.listed(person).await;
        for tunnel in &mut listed {
            tunnel.as_object_mut().unwrap().remove("id");
        }
        listed
    }

    /// The id of each tunnel a person is listed, by its name.
    pub async fn ids(&self, person: &str) -> Vec<(String, Value)> {
        let listed = self.listed(person).await.into_iter();
        let ids = listed.map(|it| (it["name"].as_str().unwrap().to_owned(), it["id"].clone()));
        ids.collect()
    }

    async fn listed(&self, person: &str) -> Vec<Value> {
        let answer = self.call(person, "GET", "/tunnels", &Value::Null).await;
        assert_eq!(answer.status, 200, "{answer:?}");
        answer.body["tunnels"].as_array().unwrap().clone()
    }

    /// Every activation for this deployment's node role.
    pub async fn activations(&self) -> Vec<Activation> {
        let listed = self.ssm.describe_activations().into_paginator().items();
        let listed: Result<Vec<_>, _> = listed.send().collect().await;
        let mut activations = listed.unwrap();
        activations.retain(|activation| activation.iam_role() == Some(&self.node_role));
        activations
    }

    /// Every item of a person's, by its sort key, and the attribute that keeps it.
    pub async fn kept(&self, person: &str) -> HashMap<String, AttributeValue> {
        let items = self.query(person).await.items.unwrap_or_default();
        let items = items.into_iter().map(|mut item| {
            let name = item["sk"].as_s().unwrap().clone();
            let kept = item.remove("kept");
            (name, kept.expect("an item without what keeps it"))
        });
        items.collect()
    }

    /// The live sessions that AWS has with this deployment's document.
    pub async fn active_sessions(&self) -> Vec<Session> {
        let listed = self.ssm.describe_sessions().state(SessionState::Active);
        let listed: Result<Vec<_>, _> = listed.into_paginator().items().send().collect().await;
        let mut sessions = listed.unwrap();
        sessions.retain(|session| session.document_name() == Some(&self.settings.document));
        sessions
    }

    /// The items of a person's sessions.
    pub async fn session_records(&self, person: &str) -> Vec<SessionRecord> {
        let items = self.query(person).await.items.unwrap_or_default();
        let sessions = items.into_iter().filter(|item| {
            let key = item["sk"].as_s().unwrap();
            key.starts_with(SessionRecord::PREFIX)
        });
        let sessions = sessions.map(|item| serde_dynamo::from_item(item).unwrap());
        sessions.collect()
    }

    /// The item of a person's tunnel.
    pub async fn tunnel_record(&self, person: &str, name: &str) -> TunnelRecord {
        let items = self.query(person).await.items.unwrap_or_default();
        let key = AttributeValue::S(format!("tunnel#{name}"));
        let mut items = items.into_iter();
        let item = items.find(|item| item["sk"] == key).unwrap();
        serde_dynamo::from_item(item).unwrap()
    }

    /// Lets the time of a person's item pass, as DynamoDB sees it.
    pub async fn age(&self, person: &str, item: &str) {
        let past = SystemTime::now() - Duration::from_secs(60);
        let past = past.duration_since(UNIX_EPOCH).unwrap().as_secs();
        self.dynamodb
            .update_item()
            .table_name(&self.table)
            .key("pk", AttributeValue::S(format!("owner#user:{person}")))
            .key("sk", AttributeValue::S(item.into()))
            .update_expression("SET kept = :past")
            .condition_expression("attribute_type(kept, :number)")
            .expression_attribute_values(":past", AttributeValue::N(past.to_string()))
            .expression_attribute_values(":number", AttributeValue::S("N".into()))
            .send()
            .await
            .unwrap();
    }

    /// What one query for all that a person has returns.
    pub async fn query(&self, person: &str) -> QueryOutput {
        let partition = AttributeValue::S(format!("owner#user:{person}"));
        let query = self.dynamodb.query().table_name(&self.table);
        query
            .key_condition_expression("pk = :owner")
            .expression_attribute_values(":owner", partition)
            .send()
            .await
            .unwrap()
    }

    /// A tunnel whose agent has reported what a session needs, at this node.
    pub async fn reported(&self, person: &str, name: &str, node: &str) -> RegistrationCode {
        let code = self.code(person, name).await;
        self.register(&code, person).await;
        self.change(&code, person, "kept", AttributeValue::S(node.into()))
            .await;
        let key = serde_dynamo::to_attribute_value(jwk(TUNNEL_X)).unwrap();
        self.change(&code, person, "public_key", key).await;
        self.report_protocols(&code, person, &[NOISE]).await;
        code
    }

    /// Reports what a tunnel's agent speaks.
    pub async fn report_protocols(&self, code: &RegistrationCode, person: &str, all: &[&str]) {
        let all = all.iter().map(|&it| AttributeValue::S(it.into()));
        let all = AttributeValue::L(all.collect());
        self.change(code, person, "protocols", all).await;
    }

    /// Reports the services of a tunnel's device.
    pub async fn report_services(&self, code: &RegistrationCode, person: &str, names: &[&str]) {
        let service = |name: &&str| json!({"name": name, "host": "127.0.0.1", "port": 8080});
        let services: Vec<_> = names.iter().map(service).collect();
        let services = serde_dynamo::to_attribute_value(services).unwrap();
        self.change(code, person, "services", services).await;
    }

    /// Sets a member of a tunnel's record.
    pub async fn change(
        &self,
        code: &RegistrationCode,
        person: &str,
        member: &str,
        value: AttributeValue,
    ) {
        self.dynamodb
            .update_item()
            .table_name(&self.table)
            .key("pk", AttributeValue::S(format!("owner#user:{person}")))
            .key("sk", AttributeValue::S(format!("tunnel#{}", code.name)))
            .update_expression("SET #member = :value")
            .condition_expression("id = :id")
            .expression_attribute_names("#member", member)
            .expression_attribute_values(":id", AttributeValue::S(code.tunnel.to_string()))
            .expression_attribute_values(":value", value)
            .send()
            .await
            .unwrap();
    }

    /// A managed node that is online.
    pub async fn node(&self) -> String {
        let name = format!("zae-tunnel-{}-device-{}", self.id, Uuid::new_v4());
        create_node(&self.emulator, &name).await
    }

    /// Marks a tunnel registered, as the broker does once its device has reported.
    pub async fn register(&self, code: &RegistrationCode, person: &str) {
        self.register_as(code, person, "web").await;
    }

    /// The same, with a name for its service.
    pub async fn register_as(&self, code: &RegistrationCode, person: &str, service: &str) {
        let text = |text: String| AttributeValue::S(text);
        self.dynamodb
            .update_item()
            .table_name(&self.table)
            .key("pk", text(format!("owner#user:{person}")))
            .key("sk", text(format!("tunnel#{}", code.name)))
            .update_expression("SET kept = :node, services = :services")
            .condition_expression("id = :id")
            .expression_attribute_values(":id", text(code.tunnel.to_string()))
            .expression_attribute_values(":node", text("mi-0123456789abcdef0".into()))
            .expression_attribute_values(
                ":services",
                AttributeValue::L(vec![AttributeValue::M(
                    [
                        ("name".into(), text(service.into())),
                        ("host".into(), text("127.0.0.1".into())),
                        ("port".into(), AttributeValue::N("8080".into())),
                    ]
                    .into(),
                )]),
            )
            .send()
            .await
            .unwrap();
    }
}

/// What the broker answered.
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub status: u16,
    /// Every header, by its name.
    pub headers: BTreeMap<String, String>,
    pub kind: Option<String>,
    /// The header of that name.
    pub retry_after: Option<String>,
    pub body: Value,
}

impl From<Response<Body>> for Answer {
    fn from(response: Response<Body>) -> Answer {
        let header = |name| {
            let value = response.headers().get(name)?;
            Some(value.to_str().unwrap().to_owned())
        };
        let text = |value: &HeaderValue| value.to_str().unwrap().to_owned();
        let headers = response.headers().iter();
        Answer {
            status: response.status().as_u16(),
            headers: headers
                .map(|(name, value)| (name.to_string(), text(value)))
                .collect(),
            kind: header("content-type"),
            retry_after: header("retry-after"),
            body: serde_json::from_slice(response.body()).unwrap_or(Value::Null),
        }
    }
}

fn broker(config: &SdkConfig, settings: Settings, outside: Option<OutsideIssuer>) -> Broker {
    let issuer = match outside {
        Some(outside) => Issuer::at(outside).unwrap(),
        None => sign_in().into(),
    };
    Broker::new(issuer, "the-build".into(), config, settings)
}

/// The table as the construct makes it.
async fn create_table(dynamodb: &aws_sdk_dynamodb::Client, table: &str) {
    let mut create = dynamodb
        .create_table()
        .table_name(table)
        .billing_mode(BillingMode::PayPerRequest);
    for (name, kind) in [("pk", KeyType::Hash), ("sk", KeyType::Range)] {
        let attribute = AttributeDefinition::builder()
            .attribute_name(name)
            .attribute_type(ScalarAttributeType::S);
        let key = KeySchemaElement::builder()
            .attribute_name(name)
            .key_type(kind);
        create = create
            .attribute_definitions(attribute.build().unwrap())
            .key_schema(key.build().unwrap());
    }
    // What a tunnel's record is found by.
    let ids = [("id", KeyType::Hash), ("sk", KeyType::Range)].map(|(name, kind)| {
        let key = KeySchemaElement::builder()
            .attribute_name(name)
            .key_type(kind);
        key.build().unwrap()
    });
    let id = AttributeDefinition::builder()
        .attribute_name("id")
        .attribute_type(ScalarAttributeType::S);
    let keys = Projection::builder().projection_type(ProjectionType::KeysOnly);
    let index = GlobalSecondaryIndex::builder()
        .index_name(TunnelRecord::INDEX)
        .set_key_schema(Some(ids.into()))
        .projection(keys.build());
    create = create
        .attribute_definitions(id.build().unwrap())
        .global_secondary_indexes(index.build().unwrap());
    create.send().await.unwrap();
    loop {
        let described = dynamodb.describe_table().table_name(table).send().await;
        if described.unwrap().table.unwrap().table_status == Some(TableStatus::Active) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let expiry = TimeToLiveSpecification::builder()
        .enabled(true)
        .attribute_name("kept");
    let expiry = dynamodb
        .update_time_to_live()
        .table_name(table)
        .time_to_live_specification(expiry.build().unwrap());
    expiry.send().await.unwrap();
}

/// The session document, as the construct makes it.
async fn create_document(ssm: &aws_sdk_ssm::Client, id: &str) -> String {
    let name = format!("zae-tunnel-{id}-port");
    let content = json!({
        "schemaVersion": "1.0",
        "description": "A zae-tunnel session",
        "sessionType": "Port",
        "properties": {"type": "LocalPortForwarding", "portNumber": "1"},
    });
    let document = ssm
        .create_document()
        .name(&name)
        .document_type(DocumentType::Session)
        .content(content.to_string());
    document.send().await.unwrap();
    name
}

async fn create_grant_key(kms: &aws_sdk_kms::Client) -> String {
    let key = kms
        .create_key()
        .key_spec(KeySpec::EccNistP256)
        .key_usage(KeyUsageType::SignVerify);
    let created = key.send().await.unwrap();
    created.key_metadata.unwrap().key_id
}

/// A call to one of the emulator's query APIs. It checks no signature, so this needs no
/// SDK of theirs.
async fn query(emulator: &Emulator, service: &str, version: &str, form: &[(&str, &str)]) -> String {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let authority = reqwest::Certificate::from_pem(&emulator.authority).unwrap();
    let http = reqwest::Client::builder()
        .tls_certs_only([authority])
        .build()
        .unwrap();
    let scope = format!("Credential=test/20261202/us-east-1/{service}/aws4_request");
    let mut form = form.to_vec();
    form.push(("Version", version));
    let answer = http
        .post(&emulator.url)
        .header(
            "authorization",
            format!("AWS4-HMAC-SHA256 {scope}, SignedHeaders=host, Signature=0"),
        )
        .form(&form)
        .send()
        .await
        .unwrap();
    let status = answer.status();
    let text = answer.text().await.unwrap();
    assert!(status.is_success(), "{form:?} {text}");
    text
}

async fn iam(emulator: &Emulator, form: &[(&str, &str)]) {
    query(emulator, "iam", "2010-05-08", form).await;
}

async fn ec2(emulator: &Emulator, form: &[(&str, &str)]) -> String {
    query(emulator, "ec2", "2016-11-15", form).await
}

/// The text of the first element of that name.
fn element<'a>(xml: &'a str, name: &str) -> &'a str {
    let (_, rest) = xml.split_once(&format!("<{name}>")).expect(name);
    rest.split_once('<').unwrap().0
}

/// A managed node that is online. The emulator lets nothing register with an
/// activation, and takes an EC2 instance whose role may report to Systems Manager for
/// one.
async fn create_node(emulator: &Emulator, name: &str) -> String {
    create_role(emulator, name, "ec2.amazonaws.com").await;
    let policy = json!({
        "Version": "2012-10-17",
        "Statement": [{
            "Effect": "Allow",
            "Action": "ssm:UpdateInstanceInformation",
            "Resource": "*",
        }],
    });
    let (role, profile) = (("RoleName", name), ("InstanceProfileName", name));
    let policy = ("PolicyDocument", &*policy.to_string());
    let action = |action| ("Action", action);
    iam(
        emulator,
        &[
            action("PutRolePolicy"),
            role,
            ("PolicyName", "node"),
            policy,
        ],
    )
    .await;
    iam(emulator, &[action("CreateInstanceProfile"), profile]).await;
    iam(
        emulator,
        &[action("AddRoleToInstanceProfile"), profile, role],
    )
    .await;
    let images = ec2(emulator, &[action("DescribeImages")]).await;
    let instance = [
        action("RunInstances"),
        ("ImageId", element(&images, "imageId")),
        ("InstanceType", "t3.micro"),
        ("IamInstanceProfile.Name", name),
        ("MinCount", "1"),
        ("MaxCount", "1"),
    ];
    element(&ec2(emulator, &instance).await, "instanceId").to_owned()
}

/// The node role, which AWS wants to be there, or a role like it.
async fn create_role(emulator: &Emulator, name: &str, service: &str) {
    let trust = json!({
        "Version": "2012-10-17",
        "Statement": [{
            "Effect": "Allow",
            "Principal": {"Service": service},
            "Action": "sts:AssumeRole",
        }],
    });
    let form = [
        ("Action", "CreateRole"),
        ("RoleName", name),
        ("AssumeRolePolicyDocument", &trust.to_string()),
    ];
    iam(emulator, &form).await;
}
