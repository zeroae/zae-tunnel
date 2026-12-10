//! PROTOTYPE. A check of the wiring on one session, not a proof: what each kind of reader of
//! a recording opens.
//!
//! One session of a protocol is run, recording each X25519 result and each ML-KEM shared
//! secret at the initiator. The test then reads the transcript with a symmetric state of its
//! own, written from the Noise specification and the order of snow's tokens. With every
//! recorded value right it opens everything, which shows the reading is the handshake's. With
//! some replaced by random ones it reports what still opens. Today's protocol is read the
//! same way, to compare.

mod common;

use std::sync::{Arc, Mutex};

use chacha20poly1305::{
    ChaCha20Poly1305, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use common::*;
use hfs::{HFS, Resolver, Source, TODAY, budgets, params};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use snow::{
    Builder,
    params::{CipherChoice, DHChoice, HashChoice, KemChoice},
    resolvers::CryptoResolver,
    types::{Cipher, Dh, Hash, Kem, Random},
};

type Log = Arc<Mutex<Vec<Vec<u8>>>>;

struct Recorder {
    inner: Resolver,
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
    fn ciphertext_len(&self) -> usize {
        self.0.ciphertext_len()
    }
    fn shared_secret_len(&self) -> usize {
        self.0.shared_secret_len()
    }
    fn generate(&mut self, rng: &mut dyn Random) {
        self.0.generate(rng)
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
    fn decapsulate(&self, c: &[u8], s: &mut [u8]) -> Result<usize, snow::Error> {
        let length = self.0.decapsulate(c, s)?;
        self.1.lock().unwrap().push(s.to_vec());
        Ok(length)
    }
}

impl CryptoResolver for Recorder {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        self.inner.resolve_rng()
    }
    fn resolve_dh(&self, c: &DHChoice) -> Option<Box<dyn Dh>> {
        Some(Box::new(RecordingDh(self.inner.resolve_dh(c)?, self.dh.clone())))
    }
    fn resolve_hash(&self, c: &HashChoice) -> Option<Box<dyn Hash>> {
        self.inner.resolve_hash(c)
    }
    fn resolve_cipher(&self, c: &CipherChoice) -> Option<Box<dyn Cipher>> {
        self.inner.resolve_cipher(c)
    }
    fn resolve_kem(&self, c: &KemChoice) -> Option<Box<dyn Kem>> {
        Some(Box::new(RecordingKem(self.inner.resolve_kem(c)?, self.kem.clone())))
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

fn hkdf(ck: &[u8], input: &[u8]) -> [[u8; 32]; 2] {
    let temp = hmac(ck, &[input]);
    let a = hmac(&temp, &[&[1]]);
    let b = hmac(&temp, &[&a, &[2]]);
    [a, b]
}

fn open(key: &[u8; 32], n: u64, aad: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let mut nonce = [0; 12];
    nonce[4..].copy_from_slice(&n.to_le_bytes());
    ChaCha20Poly1305::new(key.into())
        .decrypt(Nonce::from_slice(&nonce), Payload { msg: data, aad })
        .ok()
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
        let [ck, k] = hkdf(&self.ck, input);
        (self.ck, self.k, self.n) = (ck, k, 0);
    }
    /// What the key held now opens `data` to. The state moves on either way, as the
    /// reader's would: what is mixed in does not depend on the tag.
    fn decrypt(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        let opened = open(&self.k, self.n, &self.h, data);
        self.n += 1;
        self.mix_hash(data);
        opened
    }
}

struct Session {
    name: &'static str,
    client: Vec<u8>,
    tunnel: Vec<u8>,
    one: Vec<u8>,
    two: Vec<u8>,
    transport: Vec<u8>,
    /// es, ss, ee, se
    dh: Vec<Vec<u8>>,
    /// ekem1's, in HFS
    kem: Vec<Vec<u8>>,
}

const GRANT: [u8; 600] = [7; 600];
const ANSWER: &[u8] = b"the second payload";
const SENT: &[u8] = b"a visitor's bytes";

fn session(name: &'static str) -> Session {
    let (client, tunnel) = (Keys::new(), Keys::new());
    let (dh, kem) = (Log::default(), Log::default());
    let recorder = Recorder {
        inner: Resolver(Source::new(random(budgets(name).0))),
        dh: dh.clone(),
        kem: kem.clone(),
    };
    let mut a = Builder::with_resolver(params(name).unwrap(), Box::new(recorder))
        .local_private_key(&client.private)
        .unwrap()
        .remote_public_key(&tunnel.public)
        .unwrap()
        .build_initiator()
        .unwrap();
    let mut b = responder(name, &tunnel, &sources(name).1);
    let (mut wire, mut payload) = (vec![0; 65535], vec![0; 65535]);
    let n = a.write_message(&GRANT, &mut wire).unwrap();
    let one = wire[..n].to_vec();
    b.read_message(&one, &mut payload).unwrap();
    let n = b.write_message(ANSWER, &mut wire).unwrap();
    let two = wire[..n].to_vec();
    a.read_message(&two, &mut payload).unwrap();
    let n = a
        .into_transport_mode()
        .unwrap()
        .write_message(SENT, &mut wire)
        .unwrap();
    let transport = wire[..n].to_vec();
    let dh = dh.lock().unwrap().clone();
    let kem = kem.lock().unwrap().clone();
    assert_eq!((dh.len(), kem.len()), (4, usize::from(name == HFS)));
    Session {
        name,
        client: client.public,
        tunnel: tunnel.public,
        one,
        two,
        transport,
        dh,
        kem,
    }
}

/// What opens, in order: the client's static key, the first payload, the second payload, a
/// transport message from the client.
fn read(s: &Session, dh: &[Vec<u8>], kem: &[Vec<u8>]) -> [bool; 4] {
    // The name itself, padded, if it fits in 32 bytes (today's is exactly 32), else its
    // SHA-256.
    let h: [u8; 32] = if s.name.len() <= 32 {
        let mut h = [0; 32];
        h[..s.name.len()].copy_from_slice(s.name.as_bytes());
        h
    } else {
        Sha256::digest(s.name.as_bytes()).into()
    };
    let mut state = Symmetric {
        h,
        ck: h,
        k: [0; 32],
        n: 0,
    };
    state.mix_hash(b""); // prologue
    state.mix_hash(&s.tunnel);

    let mut m = &s.one[..];
    let mut take = |n: usize| {
        let (now, rest) = m.split_at(n);
        m = rest;
        now
    };
    state.mix_hash(take(32)); // e
    state.mix_key(&dh[0]); // es
    if s.name == HFS {
        state.decrypt(take(1184 + 16)); // e1
    }
    let client = state.decrypt(take(32 + 16)); // s
    state.mix_key(&dh[1]); // ss
    let grant = state.decrypt(take(GRANT.len() + 16));
    assert!(m.is_empty());

    let mut m = &s.two[..];
    let mut take = |n: usize| {
        let (now, rest) = m.split_at(n);
        m = rest;
        now
    };
    state.mix_hash(take(32)); // e
    state.mix_key(&dh[2]); // ee
    if s.name == HFS {
        state.decrypt(take(1088 + 16)); // ekem1
        state.mix_key(&kem[0]);
    }
    state.mix_key(&dh[3]); // se
    let answer = state.decrypt(take(ANSWER.len() + 16));
    assert!(m.is_empty());

    let [to_responder, _] = hkdf(&state.ck, b"");
    [
        client.is_some_and(|key| key == s.client),
        grant.is_some_and(|payload| payload == GRANT),
        answer.is_some_and(|payload| payload == ANSWER),
        open(&to_responder, 0, b"", &s.transport).is_some_and(|sent| sent == SENT),
    ]
}

fn wrong(values: &[Vec<u8>], which: &[usize]) -> Vec<Vec<u8>> {
    let mut values = values.to_vec();
    which.iter().for_each(|&i| values[i] = random(32));
    values
}

fn rows(s: &Session) -> Vec<(String, [bool; 4])> {
    let all_dh = &[0, 1, 2, 3][..];
    let kem = |which| wrong(&s.kem, which);
    let mut rows = vec![
        ("everything (control)".to_owned(), read(s, &s.dh, &s.kem)),
        (
            "every ML-KEM secret, no X25519 result".to_owned(),
            read(s, &wrong(&s.dh, all_dh), &s.kem),
        ),
    ];
    for (i, name) in ["es", "ss", "ee", "se"].into_iter().enumerate() {
        rows.push((
            format!("every ML-KEM secret, X25519 results but {name}"),
            read(s, &wrong(&s.dh, &[i]), &s.kem),
        ));
    }
    let none: &[usize] = if s.name == HFS { &[0] } else { &[] };
    rows.push((
        "every X25519 result, no ML-KEM secret".to_owned(),
        read(s, &s.dh, &kem(none)),
    ));
    println!("\n{}", s.name);
    println!(
        "{:<48} {:>10} {:>9} {:>10} {:>9}",
        "what the reader holds", "client key", "payload 1", "payload 2", "transport"
    );
    for (what, got) in &rows {
        let c = got.map(|b| if b { "opens" } else { "no" });
        println!("{what:<48} {:>10} {:>9} {:>10} {:>9}", c[0], c[1], c[2], c[3]);
    }
    rows
}

#[test]
fn what_each_reader_opens() {
    let today = rows(&session(TODAY));
    let hfs = rows(&session(HFS));
    let (y, n) = (true, false);
    let expect = [
        [y, y, y, y], // control
        [n, n, n, n], // no X25519
        [n, n, n, n], // but es
        [y, n, n, n], // but ss
        [y, y, n, n], // but ee
        [y, y, n, n], // but se
    ];
    for (i, want) in expect.into_iter().enumerate() {
        assert_eq!(hfs[i].1, want, "{}", hfs[i].0);
        // A reader with every ML-KEM secret is no better off than against today's protocol.
        assert_eq!(hfs[i].1, today[i].1, "{}", hfs[i].0);
    }
    // The reader who breaks X25519 alone: the first message, and nothing after it.
    assert_eq!(hfs[6].1, [y, y, n, n]);
    // Today the same reader has no ML-KEM secret to lack, and opens everything.
    assert_eq!(today[6].1, [y, y, y, y]);
}
