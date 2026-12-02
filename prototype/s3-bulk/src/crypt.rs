//! Chunked authenticated encryption in the payload format of `age` v1 (https://age-encryption.org/v1, "Payload"):
//! 64 KiB plaintext segments, ChaCha20-Poly1305, nonce = 11-byte big-endian counter || 1 byte (0x01 on the last segment),
//! payload key = HKDF-SHA256(file key, salt = 16-byte random nonce stored as the object's header, info = "payload").
//! This is the STREAM construction (Hoang, Reyhanitabar, Rogaway, Vizar 2015) as age uses it. We skip age's recipient
//! stanzas: the file key is derived from the transfer key shared over the control socket and the object's name, so
//! each object has its own key. Segments are independent given their counter, so parts can be (de)crypted in parallel.
use chacha20poly1305::{aead::{AeadInPlace, KeyInit}, ChaCha20Poly1305, Key, Nonce, Tag};
use hkdf::Hkdf;
use sha2::Sha256;

pub const SEG: usize = 65536;
pub const TAG: usize = 16;
pub const CSEG: usize = SEG + TAG;
pub const HDR: usize = 16;

pub fn n_seg(pt_len: usize) -> usize { std::cmp::max(1, (pt_len + SEG - 1) / SEG) }
pub fn ct_len(pt_len: usize) -> usize { HDR + n_seg(pt_len) * TAG + pt_len }
/// ciphertext byte range [start, end) of the segments [s0, s1) (the header belongs to part 0)
pub fn seg_range(pt_len: usize, s0: usize, s1: usize) -> (usize, usize) {
    let total = ct_len(pt_len);
    let start = if s0 == 0 { 0 } else { HDR + s0 * CSEG };
    let end = if s1 >= n_seg(pt_len) { total } else { HDR + s1 * CSEG };
    (start, end)
}

pub fn payload_key(transfer_key: &[u8; 32], name: &str, nonce: &[u8; 16]) -> [u8; 32] {
    let mut file_key = [0u8; 32];
    Hkdf::<Sha256>::new(None, transfer_key).expand(format!("zae-tunnel-bulk object {name}").as_bytes(), &mut file_key).unwrap();
    let mut k = [0u8; 32];
    Hkdf::<Sha256>::new(Some(nonce), &file_key).expand(b"payload", &mut k).unwrap();
    k
}

fn seg_nonce(counter: u64, last: bool) -> Nonce {
    let mut n = [0u8; 12];
    n[3..11].copy_from_slice(&counter.to_be_bytes());
    n[11] = last as u8;
    *Nonce::from_slice(&n)
}

/// Encrypt segments [s0, s1) of `pt` (the whole plaintext). Part 0 includes the header.
pub fn encrypt_segs(key: &[u8; 32], nonce: &[u8; 16], pt: &[u8], s0: usize, s1: usize) -> Vec<u8> {
    let c = ChaCha20Poly1305::new(Key::from_slice(key));
    let total = n_seg(pt.len());
    let (a, b) = seg_range(pt.len(), s0, s1);
    let mut out = Vec::with_capacity(b - a);
    if s0 == 0 { out.extend_from_slice(nonce); }
    for s in s0..s1.min(total) {
        let lo = s * SEG;
        let hi = std::cmp::min(lo + SEG, pt.len());
        let at = out.len();
        out.extend_from_slice(&pt[lo..hi]);
        let tag = c.encrypt_in_place_detached(&seg_nonce(s as u64, s == total - 1), b"", &mut out[at..]).unwrap();
        out.extend_from_slice(&tag);
    }
    out
}

/// Decrypt a ciphertext slice that holds the segments [s0, s1) (no header) of an object of `pt_len` plaintext bytes.
pub fn decrypt_segs(key: &[u8; 32], ct: &[u8], pt_len: usize, s0: usize) -> Result<Vec<u8>, String> {
    let c = ChaCha20Poly1305::new(Key::from_slice(key));
    let total = n_seg(pt_len);
    let mut out = Vec::with_capacity(ct.len());
    let mut s = s0;
    for piece in ct.chunks(CSEG) {
        if piece.len() < TAG { return Err("short segment".into()); }
        let (body, tag) = piece.split_at(piece.len() - TAG);
        let at = out.len();
        out.extend_from_slice(body);
        c.decrypt_in_place_detached(&seg_nonce(s as u64, s == total - 1), b"", &mut out[at..], Tag::from_slice(tag)).map_err(|_| format!("segment {s} failed to authenticate"))?;
        s += 1;
    }
    Ok(out)
}

/// Whole object (pipeline chunks): header + segments.
pub fn encrypt_obj(tkey: &[u8; 32], name: &str, pt: &[u8]) -> Vec<u8> {
    let nonce: [u8; 16] = rand::random();
    let k = payload_key(tkey, name, &nonce);
    encrypt_segs(&k, &nonce, pt, 0, n_seg(pt.len()))
}
pub fn decrypt_obj(tkey: &[u8; 32], name: &str, ct: &[u8]) -> Result<Vec<u8>, String> {
    if ct.len() < HDR + TAG { return Err("short object".into()); }
    let nonce: [u8; 16] = ct[..HDR].try_into().unwrap();
    let k = payload_key(tkey, name, &nonce);
    let body = &ct[HDR..];
    let nseg = (body.len() + CSEG - 1) / CSEG;
    // plaintext length from ciphertext length
    let pt_len = body.len() - nseg * TAG;
    decrypt_segs(&k, body, pt_len, 0)
}
