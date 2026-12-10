//! PROTOTYPE. Keys, random bytes from the operating system and handshakes, for the tests.

use std::io::Read;

use hfs::{Resolver, Source, budgets, params};
use snow::{
    Builder, HandshakeState,
    params::DHChoice,
    resolvers::{CryptoResolver, DefaultResolver},
};

pub fn random(len: usize) -> Vec<u8> {
    let mut bytes = vec![0; len];
    std::fs::File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut bytes)
        .unwrap();
    bytes
}

/// A static key of today: 32 bytes of X25519, and its public half.
pub struct Keys {
    pub private: Vec<u8>,
    pub public: Vec<u8>,
}

impl Keys {
    pub fn new() -> Keys {
        let private = random(32);
        let mut dh = DefaultResolver.resolve_dh(&DHChoice::Curve25519).unwrap();
        dh.set(&private);
        Keys {
            public: dh.pubkey().to_vec(),
            private,
        }
    }
}

pub fn initiator(name: &str, own: &Keys, tunnel: &Keys, source: &Source) -> HandshakeState {
    Builder::with_resolver(params(name).unwrap(), Box::new(Resolver(source.clone())))
        .local_private_key(&own.private)
        .unwrap()
        .remote_public_key(&tunnel.public)
        .unwrap()
        .build_initiator()
        .unwrap()
}

pub fn responder(name: &str, own: &Keys, source: &Source) -> HandshakeState {
    Builder::with_resolver(params(name).unwrap(), Box::new(Resolver(source.clone())))
        .local_private_key(&own.private)
        .unwrap()
        .build_responder()
        .unwrap()
}

/// Sources holding exactly what a handshake of this name takes at each end.
pub fn sources(name: &str) -> (Source, Source) {
    let (a, b) = budgets(name);
    (Source::new(random(a)), Source::new(random(b)))
}
