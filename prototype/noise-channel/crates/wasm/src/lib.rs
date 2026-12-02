//! Thin wasm-bindgen shim: the existing core's Tunnel (verbatim) plus the Noise channel. The page owns the WebSocket and passes seeds.
use wasm_bindgen::prelude::*;
use zt_core::demo::Tunnel as Inner;

#[wasm_bindgen]
pub struct Tunnel(Inner);
#[wasm_bindgen]
impl Tunnel {
    #[wasm_bindgen(constructor)]
    pub fn new(seed: &[u8], token: &str, inner_host: &str) -> Tunnel {
        Tunnel(Inner::new(seed[..32].try_into().expect("32-byte seed"), token, inner_host))
    }
    pub fn open_frame(&mut self) -> Option<String> { self.0.take_open_frame().map(|b| String::from_utf8(b).unwrap()) }
    pub fn input(&mut self, now_ms: f64, frame: &[u8]) { self.0.input(now_ms as u64, frame) }
    pub fn next_tx(&mut self) -> Option<Vec<u8>> { self.0.poll_transmit() }
    pub fn next_event(&mut self) -> Option<String> { self.0.poll_app_event() }
    pub fn send_text(&mut self, t: &str) { self.0.send_text(t) }
    pub fn close(&mut self) { self.0.close() }
}

#[cfg(feature = "noise")]
mod noise {
    use super::*;
    use sha2::{Digest, Sha256};
    use zt_chan::Channel;
    fn s32(x: &[u8]) -> Result<[u8; 32], JsError> { x.try_into().map_err(|_| JsError::new("need 32 bytes")) }
    fn je(x: String) -> JsError { JsError::new(&x) }

    /// 64 bytes: private || public.
    #[wasm_bindgen] pub fn keypair(seed: &[u8]) -> Result<Vec<u8>, JsError> {
        let (a, b) = zt_chan::keypair(s32(seed)?).map_err(je)?; Ok([a, b].concat())
    }
    #[wasm_bindgen] pub struct Chan { c: Channel, hello: Vec<u8> }
    #[wasm_bindgen] impl Chan {
        pub fn client(seed: &[u8], my_private: &[u8], agent_public: &[u8], grant: &[u8]) -> Result<Chan, JsError> {
            let (c, hello) = Channel::client(s32(seed)?, &s32(my_private)?, &s32(agent_public)?, grant).map_err(je)?; Ok(Chan { c, hello })
        }
        pub fn hello(&self) -> Vec<u8> { self.hello.clone() }
        pub fn finish(&mut self, msg2: &[u8]) -> Result<(), JsError> { self.c.client_finish(msg2).map_err(je) }
        pub fn encrypt(&mut self, plain: &[u8]) -> Result<Vec<u8>, JsError> { self.c.encrypt(plain).map_err(je) }
        pub fn decrypt(&mut self, wire: &[u8]) -> Result<Vec<u8>, JsError> { self.c.decrypt(wire).map_err(je) }
    }
    #[wasm_bindgen] pub struct Sha(Sha256);
    #[wasm_bindgen] impl Sha {
        #[wasm_bindgen(constructor)] pub fn new() -> Sha { Sha(Sha256::new()) }
        pub fn update(&mut self, d: &[u8]) { self.0.update(d) }
        pub fn finish(&mut self) -> Vec<u8> { self.0.finalize_reset().to_vec() }
    }
    /// Encrypt/decrypt both ends inside wasm, no WebSocket: isolates the crypto speed.
    #[wasm_bindgen] pub struct Bench { a: Channel, b: Channel, q: std::collections::VecDeque<Vec<u8>>, data: Vec<u8> }
    #[wasm_bindgen] impl Bench {
        #[wasm_bindgen(constructor)] pub fn new(seed: &[u8]) -> Result<Bench, JsError> {
            let sd = s32(seed)?; let mut s2 = sd; s2[0] ^= 1; let mut s3 = sd; s3[0] ^= 2;
            let (ask, apk) = zt_chan::keypair(s2).map_err(je)?; let (csk, _) = zt_chan::keypair(s3).map_err(je)?;
            let (mut a, hello) = Channel::client(sd, &csk, &apk, b"").map_err(je)?;
            let (mut b, _, _) = Channel::agent_read_hello(s2, &ask, &hello).map_err(je)?;
            let m2 = b.agent_accept().map_err(je)?; a.client_finish(&m2).map_err(je)?;
            Ok(Bench { a, b, q: Default::default(), data: vec![0x5a; 65519] })
        }
        pub fn encrypt_batch(&mut self, n: u32) { for _ in 0..n { let w = self.a.encrypt(&self.data).unwrap(); self.q.push_back(w); } }
        pub fn decrypt_batch(&mut self) -> f64 { let mut t = 0; while let Some(w) = self.q.pop_front() { t += self.b.decrypt(&w).unwrap().len(); } t as f64 }
    }
}
#[cfg(feature = "jwt")]
#[wasm_bindgen]
/// Returns "ok:<tun>" or the refusal name.
pub fn verify_grant(jwt: &[u8], broker_pk: &[u8], now_secs: f64, remote_static: &[u8]) -> String {
    let pk: [u8; 32] = broker_pk.try_into().unwrap();
    match zt_chan::grant::verify(jwt, &pk, now_secs as u64, remote_static, zt_chan::PROTO_NAME) { Ok(c) => format!("ok:{}", c.tun), Err(r) => r.to_string() }
}
