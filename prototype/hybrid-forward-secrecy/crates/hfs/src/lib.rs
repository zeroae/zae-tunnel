//! PROTOTYPE (issue #306). All that `Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256` takes
//! outside snow: a resolver that is the one source of random bytes, and ML-KEM-768 as snow's
//! `Kem`. The same source is built over the patched snow (this crate, which parses the name)
//! and over snow 0.10.3 from crates.io (`crates/unmodified`, which cannot).

use std::sync::{Arc, Mutex};

use ml_kem::{Decapsulate, DecapsulationKey, EncapsulationKey, KeyExport, MlKem768, TryKeyInit};
use snow::{
    Error,
    params::{CipherChoice, DHChoice, HashChoice, KemChoice, NoiseParams},
    resolvers::{CryptoResolver, DefaultResolver},
    types::{Cipher, Dh, Hash, Kem, Random},
};

pub const TODAY: &str = "Noise_IK_25519_ChaChaPoly_SHA256";
pub const HFS: &str = "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256";

/// The parameters of either name.
#[cfg(feature = "parsed-name")]
pub fn params(name: &str) -> Result<NoiseParams, Error> {
    name.parse()
}

/// The parameters of either name, without a change to snow: the name is given as it is to be
/// hashed, and `Kyber1024` stands in for the KEM in the only enum snow has, which nothing but
/// our resolver reads.
#[cfg(not(feature = "parsed-name"))]
pub fn params(name: &str) -> Result<NoiseParams, Error> {
    use snow::params::BaseChoice;
    if name != HFS {
        return name.parse();
    }
    Ok(NoiseParams::new(
        name.to_owned(),
        BaseChoice::Noise,
        "IKhfs".parse()?,
        DHChoice::Curve25519,
        Some(KemChoice::Kyber1024),
        CipherChoice::ChaChaPoly,
        HashChoice::SHA256,
    ))
}

/// The host's random bytes, handed out in order and never twice, and a note of each draw.
#[derive(Clone, Default)]
pub struct Source(Arc<Mutex<(Vec<u8>, Vec<usize>)>>);

impl Source {
    pub fn new(bytes: Vec<u8>) -> Source {
        Source(Arc::new(Mutex::new((bytes, Vec::new()))))
    }

    pub fn draws(&self) -> Vec<usize> {
        self.0.lock().unwrap().1.clone()
    }

    pub fn left(&self) -> usize {
        self.0.lock().unwrap().0.len()
    }
}

impl Random for Source {
    fn try_fill_bytes(&mut self, to: &mut [u8]) -> Result<(), Error> {
        let mut state = self.0.lock().unwrap();
        if to.len() > state.0.len() {
            return Err(Error::Rng);
        }
        to.copy_from_slice(&state.0[..to.len()]);
        state.0.drain(..to.len());
        state.1.push(to.len());
        Ok(())
    }
}

pub struct Resolver(pub Source);

impl CryptoResolver for Resolver {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        Some(Box::new(self.0.clone()))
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
    // The choice is not looked at: ML-KEM-768 is the only KEM this resolver has.
    fn resolve_kem(&self, _choice: &KemChoice) -> Option<Box<dyn Kem>> {
        Some(Box::new(MlKem {
            source: self.0.clone(),
            key: None,
            public: Vec::new(),
        }))
    }
}

/// ML-KEM-768 from RustCrypto. It holds the source because `Kem::encapsulate` is handed no
/// randomness.
struct MlKem {
    source: Source,
    key: Option<Box<DecapsulationKey<MlKem768>>>,
    public: Vec<u8>,
}

impl Kem for MlKem {
    fn name(&self) -> &'static str {
        "MLKEM768"
    }
    fn pub_len(&self) -> usize {
        1184
    }
    fn ciphertext_len(&self) -> usize {
        1088
    }
    fn shared_secret_len(&self) -> usize {
        32
    }

    // `generate` cannot report a failure. A host that gives too few bytes is a programming
    // error here, so it panics.
    fn generate(&mut self, rng: &mut dyn Random) {
        let mut seed = [0; 64];
        rng.try_fill_bytes(&mut seed)
            .expect("the host gave too few random bytes");
        let key = DecapsulationKey::<MlKem768>::from_seed(seed.into());
        self.public = key.encapsulation_key().to_bytes().to_vec();
        self.key = Some(Box::new(key));
    }

    fn pubkey(&self) -> &[u8] {
        &self.public
    }

    fn encapsulate(
        &self,
        public: &[u8],
        secret_out: &mut [u8],
        ciphertext_out: &mut [u8],
    ) -> Result<(usize, usize), Error> {
        let key =
            EncapsulationKey::<MlKem768>::new_from_slice(public).map_err(|_| Error::Kem)?;
        let mut message = [0; 32];
        self.source.clone().try_fill_bytes(&mut message)?;
        let (ciphertext, secret) = key.encapsulate_deterministic(&message.into());
        secret_out.copy_from_slice(&secret);
        ciphertext_out.copy_from_slice(&ciphertext);
        Ok((secret.len(), ciphertext.len()))
    }

    fn decapsulate(&self, ciphertext: &[u8], secret_out: &mut [u8]) -> Result<usize, Error> {
        let key = self.key.as_ref().ok_or(Error::Kem)?;
        let secret = key
            .decapsulate_slice(ciphertext)
            .map_err(|_| Error::Kem)?;
        secret_out.copy_from_slice(&secret);
        Ok(secret.len())
    }
}

/// The random bytes one handshake takes at the initiator and at the responder.
pub fn budgets(name: &str) -> (usize, usize) {
    if name == HFS { (32 + 64, 32 + 32) } else { (32, 32) }
}
