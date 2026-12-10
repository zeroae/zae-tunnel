//! PROTOTYPE. A check of the wiring, not a proof: someone who has every ML-KEM secret of a
//! session, static and ephemeral, still needs every X25519 result that `Noise_IK` needs.
//!
//! One hybrid session is run, recording each X25519 output and each ML-KEM shared secret.
//! The test then reads the transcript with its own symmetric state, written from the Noise
//! specification and clatter's order of tokens, from those recorded values. With all of them
//! right it opens everything, which shows the reading is the handshake's. With a value
//! replaced by a wrong one it reports what still opens.

use std::sync::{Arc, Mutex};

use chacha20poly1305::{
    ChaCha20Poly1305, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use hmac::{Hmac, Mac};
use interop::*;
use sha2::{Digest, Sha256};
use snow::{
    Builder,
    params::{CipherChoice, DHChoice, HashChoice, KemChoice},
    resolvers::{CryptoResolver, DefaultResolver},
    types::{Cipher, Dh, Hash, Kem, Random},
};

type Log = Arc<Mutex<Vec<Vec<u8>>>>;

#[derive(Default, Clone)]
struct Recorder {
    dh: Log,
    kem: Log,
}

struct RecordingDh(Box<dyn Dh>, Log);

impl Dh for RecordingDh {
    fn name(&self) -> &'static str {
        self.0.name()
    }
    fn pub_len(&self) -> usize {
        self.0.pub_len()
    }
    fn priv_len(&self) -> usize {
        self.0.priv_len()
    }
    fn set(&mut self, key: &[u8]) {
        self.0.set(key)
    }
    fn generate(&mut self, rng: &mut dyn Random) -> Result<(), snow::Error> {
        self.0.generate(rng)
    }
    fn pubkey(&self) -> &[u8] {
        self.0.pubkey()
    }
    fn privkey(&self) -> &[u8] {
        self.0.privkey()
    }
    fn dh(&self, pubkey: &[u8], out: &mut [u8]) -> Result<(), snow::Error> {
        self.0.dh(pubkey, out)?;
        self.1.lock().unwrap().push(out[..32].to_vec());
        Ok(())
    }
}

struct RecordingKem(Box<dyn Kem>, Log);

impl Kem for RecordingKem {
    fn name(&self) -> &'static str {
        self.0.name()
    }
    fn pub_len(&self) -> usize {
        self.0.pub_len()
    }
    fn priv_len(&self) -> usize {
        self.0.priv_len()
    }
    fn ciphertext_len(&self) -> usize {
        self.0.ciphertext_len()
    }
    fn shared_secret_len(&self) -> usize {
        self.0.shared_secret_len()
    }
    fn set(&mut self, key: &[u8]) -> Result<(), snow::Error> {
        self.0.set(key)
    }
    fn generate(&mut self, rng: &mut dyn Random) {
        self.0.generate(rng)
    }
    fn try_generate(&mut self, rng: &mut dyn Random) -> Result<(), snow::Error> {
        self.0.try_generate(rng)
    }
    fn pubkey(&self) -> &[u8] {
        self.0.pubkey()
    }
    fn encapsulate(
        &self,
        p: &[u8],
        s: &mut [u8],
        c: &mut [u8],
    ) -> Result<(usize, usize), snow::Error> {
        self.0.encapsulate(p, s, c)
    }
    fn encapsulate_with_rng(
        &self,
        p: &[u8],
        rng: &mut dyn Random,
        s: &mut [u8],
        c: &mut [u8],
    ) -> Result<(usize, usize), snow::Error> {
        let lengths = self.0.encapsulate_with_rng(p, rng, s, c)?;
        self.1.lock().unwrap().push(s.to_vec());
        Ok(lengths)
    }
    fn decapsulate(&self, c: &[u8], s: &mut [u8]) -> Result<usize, snow::Error> {
        let length = self.0.decapsulate(c, s)?;
        self.1.lock().unwrap().push(s.to_vec());
        Ok(length)
    }
}

struct Rng;
impl Random for Rng {
    fn try_fill_bytes(&mut self, to: &mut [u8]) -> Result<(), snow::Error> {
        to.copy_from_slice(&random(to.len()));
        Ok(())
    }
}

impl CryptoResolver for Recorder {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        Some(Box::new(Rng))
    }
    fn resolve_dh(&self, c: &DHChoice) -> Option<Box<dyn Dh>> {
        Some(Box::new(RecordingDh(
            DefaultResolver.resolve_dh(c)?,
            self.dh.clone(),
        )))
    }
    fn resolve_hash(&self, c: &HashChoice) -> Option<Box<dyn Hash>> {
        DefaultResolver.resolve_hash(c)
    }
    fn resolve_cipher(&self, c: &CipherChoice) -> Option<Box<dyn Cipher>> {
        DefaultResolver.resolve_cipher(c)
    }
    fn resolve_kem(&self, c: &KemChoice) -> Option<Box<dyn Kem>> {
        Some(Box::new(RecordingKem(
            DefaultResolver.resolve_kem(c)?,
            self.kem.clone(),
        )))
    }
}

struct Symmetric {
    h: [u8; 32],
    ck: [u8; 32],
    k: [u8; 32],
    /// The nonce: 0 for a new key, and one more for each message under it.
    n: u64,
}

fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).unwrap();
    parts.iter().for_each(|p| mac.update(p));
    mac.finalize().into_bytes().into()
}

fn hkdf(ck: &[u8], input: &[u8]) -> [[u8; 32]; 3] {
    let temp = hmac(ck, &[input]);
    let a = hmac(&temp, &[&[1]]);
    let b = hmac(&temp, &[&a, &[2]]);
    let c = hmac(&temp, &[&b, &[3]]);
    [a, b, c]
}

fn open(key: &[u8; 32], n: u64, aad: &[u8], data: &[u8]) -> bool {
    let mut nonce = [0; 12];
    nonce[4..].copy_from_slice(&n.to_le_bytes());
    ChaCha20Poly1305::new(key.into())
        .decrypt(Nonce::from_slice(&nonce), Payload { msg: data, aad })
        .is_ok()
}

impl Symmetric {
    fn mix_hash(&mut self, data: &[u8]) {
        self.h = Sha256::new()
            .chain_update(self.h)
            .chain_update(data)
            .finalize()
            .into();
    }
    fn mix_key(&mut self, input: &[u8]) {
        let [ck, k, _] = hkdf(&self.ck, input);
        (self.ck, self.k, self.n) = (ck, k, 0);
    }
    fn mix_key_and_hash(&mut self, input: &[u8]) {
        let [ck, h, k] = hkdf(&self.ck, input);
        self.ck = ck;
        self.mix_hash(&h);
        (self.k, self.n) = (k, 0);
    }
    /// Whether the key held now opens `data`. The state moves on either way, as the
    /// attacker's would: what is mixed in does not depend on the tag.
    fn decrypt(&mut self, data: &[u8]) -> bool {
        let opened = open(&self.k, self.n, &self.h, data);
        self.n += 1;
        self.mix_hash(data);
        opened
    }
}

struct Session {
    tunnel: Keys,
    one: Vec<u8>,
    two: Vec<u8>,
    transport: Vec<u8>,
    /// es, ss, ee, se
    dh: Vec<Vec<u8>>,
    /// skem to the tunnel, ekem, skem to the client
    kem: Vec<Vec<u8>>,
}

fn session() -> Session {
    let (client, tunnel) = (Keys::new(), Keys::new());
    let recorder = Recorder::default();
    let mut a = Builder::with_resolver(HYBRID.parse().unwrap(), Box::new(recorder.clone()))
        .local_private_key(&client.dh)
        .unwrap()
        .local_kem_private_key(&client.kem)
        .unwrap()
        .remote_public_key(&tunnel.dh_public)
        .unwrap()
        .remote_kem_public_key(&tunnel.kem_public)
        .unwrap()
        .build_initiator()
        .unwrap();
    let mut b = responder(HYBRID, &tunnel, &Draws::default());
    let (mut wire, mut payload) = (vec![0; BUFFER], vec![0; BUFFER]);
    let n = a.write_message(&[7; 600], &mut wire).unwrap();
    let one = wire[..n].to_vec();
    b.read_message(&one, &mut payload).unwrap();
    let m = b.write_message(&[], &mut wire).unwrap();
    let two = wire[..m].to_vec();
    a.read_message(&two, &mut payload).unwrap();
    let k = a
        .into_transport_mode()
        .unwrap()
        .write_message(b"a visitor's bytes", &mut wire)
        .unwrap();
    let transport = wire[..k].to_vec();
    let dh = recorder.dh.lock().unwrap().clone();
    let kem = recorder.kem.lock().unwrap().clone();
    assert_eq!((dh.len(), kem.len()), (4, 3));
    Session {
        tunnel,
        one,
        two,
        transport,
        dh,
        kem,
    }
}

/// What opens, in order: the client's key, the grant, the answer's tag, a transport message.
fn read(s: &Session, dh: &[Vec<u8>], kem: &[Vec<u8>]) -> [bool; 4] {
    let h: [u8; 32] = Sha256::digest(HYBRID.as_bytes()).into();
    let mut state = Symmetric {
        h,
        ck: h,
        k: [0; 32],
        n: 0,
    };
    state.mix_hash(b""); // prologue
    state.mix_hash(&s.tunnel.dh_public);
    state.mix_hash(&s.tunnel.kem_public);

    let mut m = &s.one[..];
    let mut take = |n: usize| {
        let (now, rest) = m.split_at(n);
        m = rest;
        now
    };
    state.mix_hash(take(1088)); // skem
    state.mix_key_and_hash(&kem[0]);
    state.mix_hash(take(32)); // e
    state.mix_hash(take(1184));
    state.mix_key(&dh[0]); // es
    let client_dh = state.decrypt(take(48)); // s
    let client_kem = state.decrypt(take(1200));
    state.mix_key(&dh[1]); // ss
    let grant = state.decrypt(take(616));
    assert!(m.is_empty());

    let mut m = &s.two[..];
    let mut take = |n: usize| {
        let (now, rest) = m.split_at(n);
        m = rest;
        now
    };
    state.mix_hash(take(1088)); // ekem
    state.mix_key(&kem[1]);
    let ciphertext = take(1104); // skem
    state.decrypt(ciphertext);
    state.mix_key_and_hash(&kem[2]);
    state.mix_hash(take(32)); // e
    state.mix_hash(take(1184));
    state.mix_key(&dh[2]); // ee
    state.mix_key(&dh[3]); // se
    let answer = state.decrypt(take(16));
    assert!(m.is_empty());

    let [to_responder, ..] = hkdf(&state.ck, b"");
    [
        client_dh && client_kem,
        grant,
        answer,
        open(&to_responder, 0, b"", &s.transport),
    ]
}

#[test]
fn every_kem_secret_alone_does_not_open_the_session() {
    let s = session();
    let wrong = |v: &[Vec<u8>], which: &[usize]| {
        let mut v = v.to_vec();
        which.iter().for_each(|&i| v[i] = random(32));
        v
    };
    println!(
        "{:<52} {:>10} {:>6} {:>6} {:>9}",
        "what the reader holds", "client key", "grant", "answer", "transport"
    );
    let row = |what: &str, got: [bool; 4]| {
        let c = got.map(|b| if b { "opens" } else { "no" });
        println!(
            "{what:<52} {:>10} {:>6} {:>6} {:>9}",
            c[0], c[1], c[2], c[3]
        );
        got
    };

    assert_eq!(
        row("everything (control)", read(&s, &s.dh, &s.kem)),
        [true; 4]
    );
    let all = row(
        "every KEM secret, no X25519 result",
        read(&s, &wrong(&s.dh, &[0, 1, 2, 3]), &s.kem),
    );
    assert_eq!(all, [false; 4]);

    // Each X25519 result is needed from where Noise_IK needs it.
    let expect = [
        [false, false, false, false], // es
        [true, false, false, false],  // ss
        [true, true, false, false],   // ee
        [true, true, false, false],   // se
    ];
    for (i, name) in ["es", "ss", "ee", "se"].into_iter().enumerate() {
        let got = row(
            &format!("every KEM secret, X25519 results but {name}"),
            read(&s, &wrong(&s.dh, &[i]), &s.kem),
        );
        assert_eq!(got, expect[i], "{name}");
    }

    // The other way about: X25519 broken, the KEM not.
    let none = row(
        "every X25519 result, no KEM secret",
        read(&s, &s.dh, &wrong(&s.kem, &[0, 1, 2])),
    );
    assert_eq!(none, [false; 4]);
}
