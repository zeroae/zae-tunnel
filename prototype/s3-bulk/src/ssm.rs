//! Registration, role token and heartbeat (SSM JSON 1.1). Registration key kept in state/registration.json.
use crate::sign::{sign, Key};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use rsa::{pkcs1::EncodeRsaPrivateKey, pkcs8::EncodePublicKey, RsaPrivateKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const REGION: &str = "us-east-1";
pub fn agent_name() -> String { std::env::var("OWN_AGENT_NAME").unwrap_or("zae-tunnel-agent".into()) }
pub fn agent_version() -> String { std::env::var("OWN_AGENT_VERSION").unwrap_or("0.0.1".into()) }
fn ua() -> String { format!("{}/{}", agent_name(), agent_version()) }
const STATE: &str = "state/registration.json";

#[derive(Serialize, Deserialize, Clone)]
pub struct Reg { pub instance_id: String, pub private_key: String, pub fingerprint: String }
#[derive(Clone)]
pub struct Creds { pub ak: String, pub sk: String, pub token: String, pub expires: f64 }

pub fn load() -> Reg { serde_json::from_slice(&std::fs::read(STATE).expect("no state; run register")).unwrap() }

async fn call(reg_key: Option<(&str, &str)>, creds: Option<&Creds>, target: &str, body: Value) -> Result<Value, String> {
    let url = url::Url::parse(&format!("https://ssm.{REGION}.amazonaws.com/")).unwrap();
    let bytes = serde_json::to_vec(&body).unwrap();
    let mut h = vec![("content-type".to_string(), "application/x-amz-json-1.1".to_string()), ("x-amz-target".into(), format!("AmazonSSM.{target}"))];
    if let Some((id, pk)) = reg_key { h = sign("POST", &url, h, &bytes, REGION, "ssm", id, Key::Rsa(pk)); }
    else if let Some(c) = creds { h = sign("POST", &url, h, &bytes, REGION, "ssm", &c.ak, Key::Secret(&c.sk, Some(&c.token))); }
    else { h.push(("x-amz-date".into(), chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string())); }
    let mut rb = reqwest::Client::new().post(url.as_str()).header("user-agent", ua()).body(bytes);
    for (k, v) in h { rb = rb.header(k, v); }
    let r = rb.send().await.map_err(|e| e.to_string())?;
    let st = r.status();
    let t = r.text().await.unwrap_or_default();
    println!("  <- {target} HTTP {st}: {}", if target == "RequestManagedInstanceRoleToken" && st.is_success() { "(credentials, masked)".into() } else { t.clone() });
    if st.is_success() { Ok(serde_json::from_str(&t).unwrap_or(json!({}))) } else { Err(t) }
}

pub async fn register(act_id: &str, act_code: &str) {
    let mut rng = rand::thread_rng();
    let key = RsaPrivateKey::new(&mut rng, 2048).unwrap();
    let pk = B64.encode(key.to_pkcs1_der().unwrap().as_bytes());
    let public = B64.encode(key.to_public_key().to_public_key_der().unwrap().as_bytes());
    let fp = uuid::Uuid::new_v4().to_string(); // constant per node; the official agent hashes hardware attributes
    println!("-> RegisterManagedInstance (anonymous), user-agent {}, fingerprint {fp}", ua());
    let r = call(None, None, "RegisterManagedInstance", json!({"ActivationCode":act_code,"ActivationId":act_id,"PublicKey":public,"PublicKeyType":"Rsa","Fingerprint":fp})).await.expect("register failed");
    let id = r["InstanceId"].as_str().expect("no InstanceId").to_string();
    std::fs::create_dir_all("state").unwrap();
    std::fs::write(STATE, serde_json::to_vec_pretty(&Reg { instance_id: id.clone(), private_key: pk, fingerprint: fp }).unwrap()).unwrap();
    println!("registered as {id}; state saved to {STATE}");
}

pub async fn role_token(reg: &Reg) -> Result<Creds, String> {
    println!("-> RequestManagedInstanceRoleToken (RSA signed), user-agent {}", ua());
    let r = call(Some((&reg.instance_id, &reg.private_key)), None, "RequestManagedInstanceRoleToken", json!({"Fingerprint":reg.fingerprint})).await?;
    let c = Creds { ak: r["AccessKeyId"].as_str().ok_or("no AccessKeyId")?.into(), sk: r["SecretAccessKey"].as_str().unwrap().into(), token: r["SessionToken"].as_str().unwrap().into(), expires: r["TokenExpirationDate"].as_f64().unwrap_or(0.0) };
    println!("  credentials: expires in {:.0}s, UpdateKeyPair={}", c.expires - chrono::Utc::now().timestamp() as f64, r["UpdateKeyPair"]);
    Ok(c)
}

pub async fn heartbeat(reg: &Reg, c: &Creds) -> Result<(), String> {
    println!("-> UpdateInstanceInformation AgentName={} AgentVersion={}", agent_name(), agent_version());
    let host = std::fs::read_to_string("/etc/hostname").unwrap_or("host".into());
    call(None, Some(c), "UpdateInstanceInformation", json!({
        "InstanceId": reg.instance_id, "AgentName": agent_name(), "AgentVersion": agent_version(), "AgentStatus": "Active",
        "PlatformType": platform_type(), "PlatformName": std::env::consts::OS, "PlatformVersion": "0",
        "ComputerName": host.trim(), "IPAddress": "127.0.0.1", "SSMConnectionChannel": "ssmmessages" })).await.map(|_| ())
}
pub fn platform_type() -> &'static str { match std::env::consts::OS { "windows" => "Windows", "macos" => "MacOS", _ => "Linux" } }
