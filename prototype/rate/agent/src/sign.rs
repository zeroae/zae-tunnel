//! SigV4 with a secret key (role credentials) and the RSA-flavoured SigV4 the agent uses with the node's key.
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use hmac::{Hmac, Mac};
use rsa::{pkcs1::DecodeRsaPrivateKey, pss::SigningKey, signature::{RandomizedSigner, SignatureEncoding}, RsaPrivateKey};
use sha2::{Digest, Sha256};

pub enum Key<'a> {
    /// secret access key and optional session token
    Secret(&'a str, Option<&'a str>),
    /// node's base64 PKCS#1 private key; the access key id is the instance id
    Rsa(&'a str),
}

fn hmac(k: &[u8], d: &str) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(k).unwrap();
    m.update(d.as_bytes());
    m.finalize().into_bytes().to_vec()
}

/// Returns the full header list to send (including host-less extras, Authorization, X-Amz-Date).
pub fn sign(method: &str, url: &url::Url, mut headers: Vec<(String, String)>, body: &[u8], region: &str, service: &str, access_key: &str, key: Key) -> Vec<(String, String)> {
    let now = chrono::Utc::now();
    let amz = now.format("%Y%m%dT%H%M%SZ").to_string();
    let day = now.format("%Y%m%d").to_string();
    headers.push(("x-amz-date".into(), amz.clone()));
    if let Key::Secret(_, Some(t)) = &key { headers.push(("x-amz-security-token".into(), t.to_string())); }
    let mut canon: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_lowercase(), v.trim().to_string())).collect();
    canon.push(("host".into(), url.host_str().unwrap().to_string()));
    canon.sort();
    let signed = canon.iter().map(|x| x.0.clone()).collect::<Vec<_>>().join(";");
    let ch: String = canon.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let mut q: Vec<(String, String)> = url.query_pairs().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    q.sort();
    let enc = |s: &str| -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() };
    let cq = q.iter().map(|(a, b)| format!("{}={}", enc(a), enc(b))).collect::<Vec<_>>().join("&");
    let creq = format!("{method}\n{}\n{cq}\n{ch}\n{signed}\n{}", enc_path(url.path()), hex::encode(Sha256::digest(body)));
    let scope = format!("{day}/{region}/{service}/aws4_request");
    let sts = format!("AWS4-HMAC-SHA256\n{amz}\n{scope}\n{}", hex::encode(Sha256::digest(creq.as_bytes())));
    let (sig, extra) = match key {
        Key::Secret(sk, _) => {
            let k = hmac(format!("AWS4{sk}").as_bytes(), &day);
            let k = hmac(&k, region); let k = hmac(&k, service); let k = hmac(&k, "aws4_request");
            (hex::encode(hmac(&k, &sts)), String::new())
        }
        Key::Rsa(pk) => {
            let rk = RsaPrivateKey::from_pkcs1_der(&B64.decode(pk).unwrap()).unwrap();
            let s = SigningKey::<Sha256>::new_with_salt_len(rk, 32).sign_with_rng(&mut rand::thread_rng(), sts.as_bytes());
            // the agent appends ", SignedHeaderValues=k=v;k=v" (all signed headers except host)
            let mut hv: Vec<String> = canon.iter().filter(|x| x.0 != "host").map(|(k, v)| format!("{k}={v}")).collect();
            hv.sort();
            (B64.encode(s.to_bytes()), format!(", SignedHeaderValues={}", hv.join(";")))
        }
    };
    headers.push(("authorization".into(), format!("AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={signed}, Signature={sig}{extra}")));
    headers
}

/// SigV4 (non-S3) canonical path: percent-encode everything except unreserved and "/" ("@" in session ids must become %40).
fn enc_path(p: &str) -> String {
    let d = url::form_urlencoded::parse(format!("x={}", p.replace('+', "%2B")).as_bytes()).next().map(|x| x.1.to_string()).unwrap_or_default();
    d.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
