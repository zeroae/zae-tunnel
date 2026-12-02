//! AWS SDK for Rust against the emulator program (server mode). Needs AWS_ENDPOINT_URL, SSL_CERT_FILE
//! (the run's CA: the SDK ignores AWS_CA_BUNDLE) and test credentials in the environment: `source env.sh`.
use aws_sdk_dynamodb::types::{AttributeDefinition, AttributeValue, BillingMode, KeySchemaElement, KeyType, Put, ScalarAttributeType, TransactWriteItem};
use aws_sdk_kms::types::{KeySpec, KeyUsageType, MessageType, SigningAlgorithmSpec};
use p256::ecdsa::{signature::hazmat::PrehashVerifier, Signature, VerifyingKey};
use p256::pkcs8::DecodePublicKey;
use sha2::{Digest, Sha256};

#[tokio::main]
async fn main() {
    let cfg = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
    let ddb = aws_sdk_dynamodb::Client::new(&cfg);
    let kms = aws_sdk_kms::Client::new(&cfg);
    let ssm = aws_sdk_ssm::Client::new(&cfg);
    let s = |v: &str| AttributeValue::S(v.into());

    // DynamoDB
    ddb.create_table().table_name("zt-rust")
        .attribute_definitions(AttributeDefinition::builder().attribute_name("pk").attribute_type(ScalarAttributeType::S).build().unwrap())
        .attribute_definitions(AttributeDefinition::builder().attribute_name("sk").attribute_type(ScalarAttributeType::S).build().unwrap())
        .key_schema(KeySchemaElement::builder().attribute_name("pk").key_type(KeyType::Hash).build().unwrap())
        .key_schema(KeySchemaElement::builder().attribute_name("sk").key_type(KeyType::Range).build().unwrap())
        .billing_mode(BillingMode::PayPerRequest).send().await.expect("create_table");
    for _ in 0..50 { // CreateTable is asynchronous
        let st = ddb.describe_table().table_name("zt-rust").send().await.unwrap().table.unwrap().table_status.unwrap();
        if st.as_str() == "ACTIVE" { break; }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let put = |sk: &str| ddb.put_item().table_name("zt-rust").item("pk", s("T#1")).item("sk", s(sk)).condition_expression("attribute_not_exists(pk)");
    println!("conditional put #1: {:?}", put("META").send().await.map(|_| "ok"));
    println!("conditional put #2: {}", put("META").send().await.err().map(|e| format!("{:?}", e.into_service_error())).unwrap_or("ok (BAD)".into()).chars().take(60).collect::<String>());
    let item = |sk: &str| TransactWriteItem::builder().put(Put::builder().table_name("zt-rust").item("pk", s("T#1")).item("sk", s(sk)).build().unwrap()).build();
    println!("transact write: {:?}", ddb.transact_write_items().transact_items(item("MAP#a")).transact_items(item("MAP#b")).send().await.map(|_| "ok"));
    let q = ddb.query().table_name("zt-rust").key_condition_expression("pk = :p AND begins_with(sk, :s)")
        .expression_attribute_values(":p", s("T#1")).expression_attribute_values(":s", s("MAP#")).send().await.unwrap();
    println!("query begins_with: count={}", q.count);

    // KMS: sign a digest, verify with an independent library (p256, RustCrypto)
    let key = kms.create_key().key_spec(KeySpec::EccNistP256).key_usage(KeyUsageType::SignVerify).send().await.unwrap().key_metadata.unwrap().key_id;
    let digest = Sha256::digest(b"header.payload");
    let sig = kms.sign().key_id(&key).message(aws_sdk_kms::primitives::Blob::new(digest.to_vec())).message_type(MessageType::Digest)
        .signing_algorithm(SigningAlgorithmSpec::EcdsaSha256).send().await.unwrap().signature.unwrap();
    let pubkey = kms.get_public_key().key_id(&key).send().await.unwrap().public_key.unwrap();
    let vk = VerifyingKey::from_public_key_der(pubkey.as_ref()).unwrap();
    let sig = Signature::from_der(sig.as_ref()).unwrap();
    println!("kms sign + p256 verify: {:?}", vk.verify_prehash(&digest, &sig).map(|_| "ok"));

    // SSM: the call that matters for a session target
    let r = ssm.start_session().target("mi-0123456789abcdef0").send().await;
    println!("start_session on an unregistered mi- target: {}", r.err().map(|e| format!("{:?}", e.into_service_error())).unwrap_or_default().chars().take(90).collect::<String>());
}
