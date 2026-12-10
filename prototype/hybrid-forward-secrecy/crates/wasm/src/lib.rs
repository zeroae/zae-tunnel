//! PROTOTYPE. The client's end for the browser: no I/O, and no randomness but what the
//! host passes in, as in the core. Built over the patched snow here, and over unmodified
//! snow by `sizes/unmodified`.

use hfs::{Resolver, Source, budgets, params};
use snow::{
    Builder, HandshakeState, TransportState,
    params::DHChoice,
    resolvers::{CryptoResolver, DefaultResolver},
};
use wasm_bindgen::prelude::*;

fn js(error: snow::Error) -> JsError {
    JsError::new(&error.to_string())
}

#[wasm_bindgen]
pub struct Client {
    handshake: Option<HandshakeState>,
    transport: Option<TransportState>,
    key: Vec<u8>,
    hash: Vec<u8>,
}

#[wasm_bindgen]
impl Client {
    /// `seed` is the host's random bytes: the client's X25519 key (32), and then the
    /// handshake's own (32, or for HFS 96).
    #[wasm_bindgen(constructor)]
    pub fn new(protocol: &str, tunnel: &[u8], seed: &[u8]) -> Result<Client, JsError> {
        let (key, rest) = seed
            .split_at_checked(32)
            .filter(|(_, rest)| rest.len() == budgets(protocol).0)
            .ok_or_else(|| JsError::new("seed"))?;
        let mut x25519 = DefaultResolver
            .resolve_dh(&DHChoice::Curve25519)
            .ok_or_else(|| JsError::new("x25519"))?;
        x25519.set(key);
        let resolver = Box::new(Resolver(Source::new(rest.to_vec())));
        let handshake = Builder::with_resolver(params(protocol).map_err(js)?, resolver)
            .local_private_key(key)
            .and_then(|b| b.remote_public_key(tunnel))
            .and_then(Builder::build_initiator)
            .map_err(js)?;
        Ok(Client {
            handshake: Some(handshake),
            transport: None,
            key: x25519.pubkey().to_vec(),
            hash: Vec::new(),
        })
    }

    /// The client's static public key, which the broker would put in the grant.
    pub fn public_key(&self) -> Vec<u8> {
        self.key.clone()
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
