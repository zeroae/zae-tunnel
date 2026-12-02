//! Grant: compact JWT, alg EdDSA, claims tun/own/exp/cnf{jwk}/proto. Verification only (signing lives in the test setup).
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;

#[derive(Deserialize, Debug)]
pub struct Jwk { pub kty: String, pub crv: String, pub x: String }
#[derive(Deserialize, Debug)]
pub struct Cnf { pub jwk: Jwk }
#[derive(Deserialize, Debug)]
pub struct Claims { pub tun: String, pub own: String, pub exp: u64, pub cnf: Cnf, pub proto: String }
#[derive(Deserialize)]
struct Header { alg: String }

#[derive(Debug, PartialEq)]
pub enum Refusal { Malformed, BadSignature, Expired, WrongKey, UnknownProtocol }
impl std::fmt::Display for Refusal { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "{:?}", self) } }

pub fn b64u_decode(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for c in s.bytes() {
        let v = match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'-' => 62, b'_' => 63, _ => return None } as u32;
        acc = acc << 6 | v; bits += 6;
        if bits >= 8 { bits -= 8; out.push((acc >> bits) as u8); acc &= (1 << bits) - 1; }
    }
    Some(out)
}
pub fn b64u_encode(d: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() { s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char); }
    }
    s
}

/// Verify signature (broker key), expiry, that `cnf` is `noise_remote_static` (what Noise authenticated), and the protocol in use.
pub fn verify(jwt: &[u8], broker_pk: &[u8; 32], now_secs: u64, noise_remote_static: &[u8], proto_in_use: &str) -> Result<Claims, Refusal> {
    let s = std::str::from_utf8(jwt).map_err(|_| Refusal::Malformed)?;
    let mut it = s.split('.');
    let (h, p, g) = (it.next(), it.next(), it.next());
    let (h, p, g) = match (h, p, g, it.next()) { (Some(h), Some(p), Some(g), None) => (h, p, g), _ => return Err(Refusal::Malformed) };
    let hdr: Header = serde_json::from_slice(&b64u_decode(h).ok_or(Refusal::Malformed)?).map_err(|_| Refusal::Malformed)?;
    if hdr.alg != "EdDSA" { return Err(Refusal::Malformed); }
    let sig = Signature::from_slice(&b64u_decode(g).ok_or(Refusal::Malformed)?).map_err(|_| Refusal::Malformed)?;
    let vk = VerifyingKey::from_bytes(broker_pk).map_err(|_| Refusal::BadSignature)?;
    vk.verify_strict(s[..h.len() + 1 + p.len()].as_bytes(), &sig).map_err(|_| Refusal::BadSignature)?;
    let c: Claims = serde_json::from_slice(&b64u_decode(p).ok_or(Refusal::Malformed)?).map_err(|_| Refusal::Malformed)?;
    if c.exp <= now_secs { return Err(Refusal::Expired); }
    let key = b64u_decode(&c.cnf.jwk.x).ok_or(Refusal::Malformed)?;
    if c.cnf.jwk.kty != "OKP" || c.cnf.jwk.crv != "X25519" || key != noise_remote_static { return Err(Refusal::WrongKey); }
    if c.proto != proto_in_use || c.proto != crate::PROTO_NAME { return Err(Refusal::UnknownProtocol); }
    Ok(c)
}
