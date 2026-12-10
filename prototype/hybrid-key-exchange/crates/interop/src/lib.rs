//! PROTOTYPE. What the tests share: the protocols' names, keys, and a resolver that, as the
//! core does, hands snow its random bytes itself and has no other source of them.

use std::sync::{Arc, Mutex};

use snow::{
    Builder, HandshakeState,
    params::{CipherChoice, DHChoice, HashChoice, KemChoice},
    resolvers::{CryptoResolver, DefaultResolver},
    types::{Cipher, Dh, Hash, Kem, Random},
};

pub const TODAY: &str = "Noise_IK_25519_ChaChaPoly_SHA256";
/// clatter's own string for `noise_hybrid_ik` with these primitives.
pub const HYBRID: &str = "Noise_hybridIK_25519+MLKEM768_ChaChaPoly_SHA256";

/// The core's handshake buffer.
pub const BUFFER: usize = 16 * 1024;

/// What a budget of random bytes was asked for, one entry a draw.
pub type Draws = Arc<Mutex<Vec<usize>>>;

/// `budget` bytes from the operating system, handed out in pieces, and after them none.
struct Budget {
    left: Vec<u8>,
    draws: Draws,
}

impl Random for Budget {
    fn try_fill_bytes(&mut self, to: &mut [u8]) -> Result<(), snow::Error> {
        if to.len() > self.left.len() {
            return Err(snow::Error::Rng);
        }
        let rest = self.left.split_off(to.len());
        to.copy_from_slice(&self.left);
        self.left = rest;
        self.draws.lock().unwrap().push(to.len());
        Ok(())
    }
}

pub fn random(len: usize) -> Vec<u8> {
    use std::io::Read;
    let mut bytes = vec![0; len];
    std::fs::File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut bytes)
        .unwrap();
    bytes
}

pub struct Given {
    budget: usize,
    draws: Draws,
}

impl CryptoResolver for Given {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        Some(Box::new(Budget {
            left: random(self.budget),
            draws: self.draws.clone(),
        }))
    }
    fn resolve_dh(&self, choice: &DHChoice) -> Option<Box<dyn Dh>> {
        DefaultResolver.resolve_dh(choice)
    }
    fn resolve_hash(&self, choice: &HashChoice) -> Option<Box<dyn Hash>> {
        DefaultResolver.resolve_hash(choice)
    }
    fn resolve_cipher(&self, choice: &CipherChoice) -> Option<Box<dyn Cipher>> {
        DefaultResolver.resolve_cipher(choice)
    }
    fn resolve_kem(&self, choice: &KemChoice) -> Option<Box<dyn Kem>> {
        DefaultResolver.resolve_kem(choice)
    }
}

/// The random bytes one hybrid handshake takes at each end.
pub const INITIATOR_BUDGET: usize = 32 + 32 + 64;
pub const RESPONDER_BUDGET: usize = 32 + 32 + 32 + 64;

/// A static key of either protocol: an X25519 private key and an ML-KEM-768 seed.
#[derive(Clone)]
pub struct Keys {
    pub dh: Vec<u8>,
    pub dh_public: Vec<u8>,
    pub kem: Vec<u8>,
    pub kem_public: Vec<u8>,
}

impl Keys {
    pub fn new() -> Keys {
        let (dh, kem) = (random(32), random(64));
        let mut x25519 = DefaultResolver.resolve_dh(&DHChoice::Curve25519).unwrap();
        x25519.set(&dh);
        let mut ml_kem = DefaultResolver.resolve_kem(&KemChoice::MlKem768).unwrap();
        ml_kem.set(&kem).unwrap();
        Keys {
            dh_public: x25519.pubkey().to_vec(),
            kem_public: ml_kem.pubkey().to_vec(),
            dh,
            kem,
        }
    }
}

impl Default for Keys {
    fn default() -> Keys {
        Keys::new()
    }
}

fn with(name: &str, budget: usize, draws: &Draws) -> Builder<'static> {
    Builder::with_resolver(
        name.parse().unwrap(),
        Box::new(Given {
            budget,
            draws: draws.clone(),
        }),
    )
}

pub fn initiator(name: &str, own: &Keys, tunnel: &Keys, draws: &Draws) -> HandshakeState {
    let mut builder = with(
        name,
        if name == TODAY { 32 } else { INITIATOR_BUDGET },
        draws,
    )
    .local_private_key(&own.dh)
    .unwrap()
    .remote_public_key(&tunnel.dh_public)
    .unwrap();
    if name == HYBRID {
        builder = builder
            .local_kem_private_key(&own.kem)
            .unwrap()
            .remote_kem_public_key(&tunnel.kem_public)
            .unwrap();
    }
    builder.build_initiator().unwrap()
}

pub fn responder(name: &str, own: &Keys, draws: &Draws) -> HandshakeState {
    let mut builder = with(
        name,
        if name == TODAY { 32 } else { RESPONDER_BUDGET },
        draws,
    )
    .local_private_key(&own.dh)
    .unwrap();
    if name == HYBRID {
        builder = builder.local_kem_private_key(&own.kem).unwrap();
    }
    builder.build_responder().unwrap()
}
