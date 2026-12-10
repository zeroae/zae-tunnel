//! PROTOTYPE. The client of `crates/wasm`, written on clatter.

use std::cell::RefCell;

use clatter::{
    HybridHandshakeCore, HybridHandshakeParams,
    bytearray::ByteArray,
    crypto::{cipher::ChaChaPoly, dh::X25519, hash::Sha256, kem::rust_crypto_ml_kem::MlKem768},
    handshakepattern::noise_hybrid_ik,
    traits::{Dh, Handshaker, Kem},
    transportstate::TransportState,
};
use wasm_bindgen::prelude::*;

thread_local!(static SEED: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) });

/// The host's bytes, handed out in pieces. clatter makes its RNG by `Default`, so the
/// bytes are held beside it.
#[derive(Default, Clone)]
pub struct Given;

impl rand_core::RngCore for Given {
    fn next_u32(&mut self) -> u32 {
        rand_core::impls::next_u32_via_fill(self)
    }
    fn next_u64(&mut self) -> u64 {
        rand_core::impls::next_u64_via_fill(self)
    }
    fn fill_bytes(&mut self, to: &mut [u8]) {
        SEED.with_borrow_mut(|seed| {
            to.copy_from_slice(&seed[..to.len()]);
            seed.drain(..to.len());
        });
    }
    fn try_fill_bytes(&mut self, to: &mut [u8]) -> Result<(), rand_core::Error> {
        self.fill_bytes(to);
        Ok(())
    }
}
impl rand_core::CryptoRng for Given {}

type Handshake = HybridHandshakeCore<X25519, MlKem768, MlKem768, ChaChaPoly, Sha256, Given>;

fn js(error: impl core::fmt::Display) -> JsError {
    JsError::new(&error.to_string())
}

#[wasm_bindgen]
pub struct ClatterClient {
    handshake: Option<Handshake>,
    transport: Option<TransportState<ChaChaPoly, Sha256>>,
    keys: Vec<u8>,
    hash: Vec<u8>,
}

#[wasm_bindgen]
impl ClatterClient {
    #[wasm_bindgen(constructor)]
    pub fn new(tunnel_dh: &[u8], tunnel_kem: &[u8], seed: &[u8]) -> Result<ClatterClient, JsError> {
        SEED.set(seed.to_vec());
        let dh = X25519::genkey_rng(&mut Given).map_err(js)?;
        let kem = MlKem768::genkey_rng(&mut Given).map_err(js)?;
        let mut keys = dh.public.as_slice().to_vec();
        keys.extend_from_slice(kem.public.as_slice());
        let params = HybridHandshakeParams::new(noise_hybrid_ik(), true)
            .with_prologue(b"")
            .with_s(dh)
            .with_s_kem(kem)
            .with_rs(<X25519 as Dh>::PubKey::from_slice(tunnel_dh))
            .with_rs_kem(<MlKem768 as Kem>::PubKey::from_slice(tunnel_kem));
        Ok(ClatterClient {
            handshake: Some(Handshake::new(params).map_err(js)?),
            transport: None,
            keys,
            hash: Vec::new(),
        })
    }

    pub fn public_keys(&self) -> Vec<u8> {
        self.keys.clone()
    }

    pub fn hello(&mut self, grant: &[u8]) -> Result<Vec<u8>, JsError> {
        let mut out = vec![0; 16 * 1024];
        let handshake = self.handshake.as_mut().ok_or_else(|| JsError::new("done"))?;
        let n = handshake.write_message(grant, &mut out).map_err(js)?;
        out.truncate(n);
        Ok(out)
    }

    pub fn finish(&mut self, answer: &[u8]) -> Result<(), JsError> {
        let mut handshake = self.handshake.take().ok_or_else(|| JsError::new("done"))?;
        let mut payload = vec![0; answer.len()];
        handshake.read_message(answer, &mut payload).map_err(js)?;
        let transport = handshake.finalize().map_err(js)?;
        self.hash = transport.get_handshake_hash().as_slice().to_vec();
        self.transport = Some(transport);
        Ok(())
    }

    pub fn handshake_hash(&self) -> Vec<u8> {
        self.hash.clone()
    }

    pub fn seal(&mut self, plain: &[u8]) -> Result<Vec<u8>, JsError> {
        let mut out = vec![0; plain.len() + 16];
        let transport = self.transport.as_mut().ok_or_else(|| JsError::new("no session"))?;
        let n = transport.send(plain, &mut out).map_err(js)?;
        out.truncate(n);
        Ok(out)
    }

    pub fn open(&mut self, sealed: &[u8]) -> Result<Vec<u8>, JsError> {
        let mut out = vec![0; sealed.len()];
        let transport = self.transport.as_mut().ok_or_else(|| JsError::new("no session"))?;
        let n = transport.receive(sealed, &mut out).map_err(js)?;
        out.truncate(n);
        Ok(out)
    }
}
