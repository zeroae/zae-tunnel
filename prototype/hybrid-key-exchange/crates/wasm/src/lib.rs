//! PROTOTYPE. The client's end for the browser: no I/O, and no randomness but what the
//! host passes in, as in the core. The same source is built against unmodified snow by
//! `sizes/today`, without the feature `hybrid`.

use std::cell::RefCell;

use snow::{
    Builder, HandshakeState, TransportState,
    params::{CipherChoice, DHChoice, HashChoice},
    resolvers::{CryptoResolver, DefaultResolver},
    types::{Cipher, Dh, Hash, Random},
};
use wasm_bindgen::prelude::*;

#[cfg(feature = "hybrid")]
const HYBRID: &str = "Noise_hybridIK_25519+MLKEM768_ChaChaPoly_SHA256";

/// The host's bytes, handed out in pieces and never twice.
struct Budget(Vec<u8>);

impl Random for Budget {
    fn try_fill_bytes(&mut self, to: &mut [u8]) -> Result<(), snow::Error> {
        if to.len() > self.0.len() {
            return Err(snow::Error::Rng);
        }
        to.copy_from_slice(&self.0[..to.len()]);
        self.0.drain(..to.len());
        Ok(())
    }
}

struct Resolver(RefCell<Option<Budget>>);

impl CryptoResolver for Resolver {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        Some(Box::new(self.0.borrow_mut().take()?))
    }
    fn resolve_dh(&self, c: &DHChoice) -> Option<Box<dyn Dh>> {
        DefaultResolver.resolve_dh(c)
    }
    fn resolve_hash(&self, c: &HashChoice) -> Option<Box<dyn Hash>> {
        DefaultResolver.resolve_hash(c)
    }
    fn resolve_cipher(&self, c: &CipherChoice) -> Option<Box<dyn Cipher>> {
        DefaultResolver.resolve_cipher(c)
    }
    #[cfg(feature = "hybrid")]
    fn resolve_kem(&self, c: &snow::params::KemChoice) -> Option<Box<dyn snow::types::Kem>> {
        DefaultResolver.resolve_kem(c)
    }
}

fn js(error: snow::Error) -> JsError {
    JsError::new(&error.to_string())
}

#[wasm_bindgen]
pub struct Client {
    handshake: Option<HandshakeState>,
    transport: Option<TransportState>,
    keys: Vec<u8>,
    hash: Vec<u8>,
}

#[wasm_bindgen]
impl Client {
    /// `seed` is the host's random bytes: the client's X25519 key (32), for the hybrid
    /// protocol its ML-KEM key (64), and then the handshake's own (32, or 128).
    #[wasm_bindgen(constructor)]
    pub fn new(protocol: &str, tunnel_dh: &[u8], tunnel_kem: &[u8], seed: &[u8]) -> Result<Client, JsError> {
        let mut seed = Budget(seed.to_vec());
        let mut key = [0; 32];
        seed.try_fill_bytes(&mut key).map_err(js)?;
        let mut x25519 = DefaultResolver.resolve_dh(&DHChoice::Curve25519).ok_or_else(|| JsError::new("x25519"))?;
        x25519.set(&key);
        #[allow(unused_mut)]
        let mut keys = x25519.pubkey().to_vec();

        #[cfg(feature = "hybrid")]
        let mut kem_key = [0; 64];
        #[cfg(feature = "hybrid")]
        let hybrid = protocol == HYBRID;
        #[cfg(feature = "hybrid")]
        if hybrid {
            seed.try_fill_bytes(&mut kem_key).map_err(js)?;
            let mut kem = DefaultResolver
                .resolve_kem(&snow::params::KemChoice::MlKem768)
                .ok_or_else(|| JsError::new("ml-kem"))?;
            kem.set(&kem_key).map_err(js)?;
            keys.extend_from_slice(kem.pubkey());
        }
        #[cfg(not(feature = "hybrid"))]
        let _ = tunnel_kem;

        let resolver = Box::new(Resolver(RefCell::new(Some(seed))));
        let builder = Builder::with_resolver(protocol.parse().map_err(js)?, resolver)
            .local_private_key(&key)
            .and_then(|b| b.remote_public_key(tunnel_dh))
            .map_err(js)?;
        #[cfg(feature = "hybrid")]
        let builder = if hybrid {
            builder
                .local_kem_private_key(&kem_key)
                .and_then(|b| b.remote_kem_public_key(tunnel_kem))
                .map_err(js)?
        } else {
            builder
        };
        Ok(Client {
            handshake: Some(builder.build_initiator().map_err(js)?),
            transport: None,
            keys,
            hash: Vec::new(),
        })
    }

    /// The client's static public keys, which the broker would put in the grant.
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
        self.hash = handshake.get_handshake_hash().to_vec();
        self.transport = Some(handshake.into_transport_mode().map_err(js)?);
        Ok(())
    }

    pub fn handshake_hash(&self) -> Vec<u8> {
        self.hash.clone()
    }

    pub fn seal(&mut self, plain: &[u8]) -> Result<Vec<u8>, JsError> {
        let mut out = vec![0; plain.len() + 16];
        let transport = self.transport.as_mut().ok_or_else(|| JsError::new("no session"))?;
        let n = transport.write_message(plain, &mut out).map_err(js)?;
        out.truncate(n);
        Ok(out)
    }

    pub fn open(&mut self, sealed: &[u8]) -> Result<Vec<u8>, JsError> {
        let mut out = vec![0; sealed.len()];
        let transport = self.transport.as_mut().ok_or_else(|| JsError::new("no session"))?;
        let n = transport.read_message(sealed, &mut out).map_err(js)?;
        out.truncate(n);
        Ok(out)
    }
}
