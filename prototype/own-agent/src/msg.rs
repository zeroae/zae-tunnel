//! AgentMessage framing (120-byte header), adapted from prototype/wasm-core (client side) for the agent side.
use sha2::{Digest, Sha256};
pub struct Msg { pub mtype: String, pub seq: i64, pub flags: u64, pub id: [u8; 16], pub ptype: u32, pub payload: Vec<u8> }

pub fn uuid_str(b: &[u8; 16]) -> String {
    let h = hex::encode(b);
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}
pub fn new_id() -> [u8; 16] { *uuid::Uuid::new_v4().as_bytes() }

pub fn serialize(mtype: &str, seq: i64, flags: u64, id: [u8; 16], ptype: u32, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(120 + payload.len());
    v.extend_from_slice(&116u32.to_be_bytes());
    let mut t = [b' '; 32]; t[..mtype.len()].copy_from_slice(mtype.as_bytes()); v.extend_from_slice(&t);
    v.extend_from_slice(&1u32.to_be_bytes());
    v.extend_from_slice(&(chrono::Utc::now().timestamp_millis() as u64).to_be_bytes());
    v.extend_from_slice(&seq.to_be_bytes());
    v.extend_from_slice(&flags.to_be_bytes());
    v.extend_from_slice(&id[8..]); v.extend_from_slice(&id[..8]); // halves swapped on the wire
    v.extend_from_slice(&Sha256::digest(payload));
    v.extend_from_slice(&ptype.to_be_bytes());
    v.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    v.extend_from_slice(payload);
    v
}

pub fn parse(b: &[u8]) -> Result<Msg, String> {
    if b.len() < 120 { return Err(format!("short frame {}", b.len())); }
    let hl = u32::from_be_bytes(b[0..4].try_into().unwrap()) as usize;
    let plen = u32::from_be_bytes(b[hl..hl + 4].try_into().unwrap()) as usize;
    if b.len() < hl + 4 + plen { return Err("payload length".into()); }
    let mut id = [0u8; 16]; id[..8].copy_from_slice(&b[72..80]); id[8..].copy_from_slice(&b[64..72]);
    Ok(Msg { mtype: String::from_utf8_lossy(&b[4..36]).trim_matches(|c| c == '\0' || c == ' ').to_string(),
        seq: i64::from_be_bytes(b[48..56].try_into().unwrap()), flags: u64::from_be_bytes(b[56..64].try_into().unwrap()), id,
        ptype: u32::from_be_bytes(b[112..116].try_into().unwrap()), payload: b[hl + 4..hl + 4 + plen].to_vec() })
}
