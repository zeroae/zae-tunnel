//! What each reader of a recorded session opens: a check of the hybrid key exchange's
//! wiring on one session between two cores, not a proof of the construction (#306).
//!
//! The test owns the randomness, so it knows every secret of the session. It takes each
//! X25519 result and the ML-KEM shared secret from what the two cores drew, and reads the
//! recording with a symmetric state of its own, written from the Noise specification and the
//! order of the protocol's tokens. With every value right the reading opens everything, which
//! shows that it is the handshake's; with some of them wrong it shows what a reader who lacks
//! them still opens. A session of the first protocol is read the same way, to compare.

mod two_cores;

use std::{cell::RefCell, rc::Rc};

use chacha20poly1305::{
    ChaCha20Poly1305, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use hmac::{Hmac, Mac};
use ml_kem::{DecapsulationKey, KeyExport, MlKem768};
use sha2::{Digest, Sha256};
use snow::{
    params::DHChoice,
    resolvers::{CryptoResolver, DefaultResolver},
};
use two_cores::{
    End, Random, random,
    tunnel::{Core, TwoTunnels, agent_role, client_role, tunnel_key},
};
use zae_tunnel_core::{
    grant::Protocol,
    tunnel::{Event, Settings},
};

const FIRST: &str = "Noise_IK_25519_ChaChaPoly_SHA256";
const SECOND: &str = "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256";

/// A source of randomness, and what each draw from it took.
fn recorded(seed: u64) -> (Random, Rc<RefCell<Vec<Vec<u8>>>>) {
    let draws = Rc::new(RefCell::new(Vec::new()));
    let (mut source, noted) = (random(seed), draws.clone());
    let random: Random = Box::new(move |bytes: &mut [u8]| {
        source(bytes);
        noted.borrow_mut().push(bytes.to_vec());
    });
    (random, draws)
}

/// The one draw of so many bytes.
fn draw_of(draws: &RefCell<Vec<Vec<u8>>>, count: usize) -> Vec<u8> {
    let draws = draws.borrow();
    let mut of = draws.iter().filter(|draw| draw.len() == count);
    let draw = of.next().unwrap().clone();
    assert!(of.next().is_none(), "one draw of {count} bytes");
    draw
}

fn x25519(private: &[u8], public: &[u8]) -> Vec<u8> {
    let mut dh = DefaultResolver.resolve_dh(&DHChoice::Curve25519).unwrap();
    dh.set(private);
    let mut shared = [0; 32];
    dh.dh(public, &mut shared).unwrap();
    shared.to_vec()
}

fn public(private: &[u8]) -> Vec<u8> {
    let mut dh = DefaultResolver.resolve_dh(&DHChoice::Curve25519).unwrap();
    dh.set(private);
    dh.pubkey().to_vec()
}

/// A session as a recorder holds it, and the secrets that the test knows of it.
struct Recorded {
    name: &'static str,
    client_key: Vec<u8>,
    tunnel_key: Vec<u8>,
    grant: Vec<u8>,
    /// The client's first message and the agent's answer, without their lengths.
    first: Vec<u8>,
    answer: Vec<u8>,
    /// The first message of the channel after the handshake, the client's: what shows that
    /// it holds its key, which carries nothing.
    transport: Vec<u8>,
    /// The X25519 results, in the order the handshake mixes them: es, ss, ee, se.
    x25519: Vec<Vec<u8>>,
    /// The ML-KEM shared secret, in the second protocol.
    ml_kem: Vec<Vec<u8>>,
}

/// The messages of the channel that an end carried, without their lengths.
fn messages(cores: &TwoTunnels, from: End) -> Vec<Vec<u8>> {
    let sent = cores.sent.iter().filter(|(end, _)| *end == from);
    let sent: Vec<_> = sent.map(|(_, message)| message.clone()).collect();
    let carried = two_cores::stream(&sent).into_iter();
    let carried = carried.filter(|it| it.payload_type == 1);
    let mut carried: Vec<u8> = carried.flat_map(|it| it.payload).collect();
    let mut messages = Vec::new();
    while let [high, low, ..] = carried[..] {
        let end = 2 + usize::from(u16::from_be_bytes([high, low]));
        messages.push(carried[2..end].to_vec());
        carried.drain(..end);
    }
    messages
}

fn session(protocol: Protocol, name: &'static str) -> Recorded {
    let (client_source, client_draws) = recorded(1);
    let (agent_source, agent_draws) = recorded(2);
    let mut cores = TwoTunnels::of(
        Core::new(client_role(), Settings::default(), client_source),
        Core::new(agent_role(), Settings::default(), agent_source),
    );
    // The client's key, which it drew as its core was made.
    let client_private = draw_of(&client_draws.take().into(), 32);
    let grant = cores.grant_of(protocol).into_bytes();
    cores.connect();
    cores.run();
    assert!(matches!(cores.agent.events[..], [Event::Open { .. }]));

    // What each end drew for the handshake: its ephemeral key first, then in the second
    // protocol the seed of the client's ML-KEM key, and what the agent's encapsulation took.
    let second = name == SECOND;
    let client_drew = draw_of(&client_draws, if second { 96 } else { 32 });
    let agent_drew = draw_of(&agent_draws, if second { 64 } else { 32 });
    let (client_ephemeral, seed) = client_drew.split_at(32);
    let (agent_ephemeral, encapsulation) = agent_drew.split_at(32);
    let tunnel_private = [9; 32];

    let [first, answer] = [End::Client, End::Agent].map(|end| messages(&cores, end)[0].clone());
    let transport = messages(&cores, End::Client)[1].clone();
    // Each ephemeral key is the one the message carries in the clear.
    assert_eq!(first[..32], public(client_ephemeral));
    assert_eq!(answer[..32], public(agent_ephemeral));

    let tunnel_key = tunnel_key().public().0.to_vec();
    let x25519 = vec![
        x25519(client_ephemeral, &tunnel_key),
        x25519(&client_private, &tunnel_key),
        x25519(client_ephemeral, &answer[..32]),
        x25519(&client_private, &answer[..32]),
    ];
    assert_eq!(x25519[0], self::x25519(&tunnel_private, &first[..32]));
    let ml_kem = match second {
        false => Vec::new(),
        true => {
            let key = DecapsulationKey::<MlKem768>::from_seed(seed.try_into().unwrap());
            let encapsulation: [u8; 32] = encapsulation.try_into().unwrap();
            let public = key.encapsulation_key();
            let (_, shared) = public.encapsulate_deterministic(&encapsulation.into());
            assert_eq!(public.to_bytes().len(), 1184);
            vec![shared.to_vec()]
        }
    };
    Recorded {
        name,
        client_key: public(&client_private),
        tunnel_key,
        grant,
        first,
        answer,
        transport,
        x25519,
        ml_kem,
    }
}

/// Noise's symmetric state, as a reader of the recording keeps it.
struct Symmetric {
    hash: [u8; 32],
    chaining_key: [u8; 32],
    key: [u8; 32],
    /// The nonce: 0 for a new key, and one more for each message under it.
    nonce: u64,
}

fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).unwrap();
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

fn hkdf(chaining_key: &[u8], input: &[u8]) -> [[u8; 32]; 2] {
    let temporary = hmac(chaining_key, &[input]);
    let first = hmac(&temporary, &[&[1]]);
    let second = hmac(&temporary, &[&first, &[2]]);
    [first, second]
}

fn open(key: &[u8; 32], nonce: u64, associated: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = [0; 12];
    bytes[4..].copy_from_slice(&nonce.to_le_bytes());
    let cipher = ChaCha20Poly1305::new_from_slice(key).unwrap();
    let payload = Payload {
        msg: sealed,
        aad: associated,
    };
    cipher.decrypt(&Nonce::from(bytes), payload).ok()
}

impl Symmetric {
    fn new(name: &str) -> Symmetric {
        // The name itself, padded, where it fits in 32 bytes, as the first protocol's does
        // exactly, and its SHA-256 otherwise.
        let hash: [u8; 32] = match name.len() <= 32 {
            true => {
                let mut hash = [0; 32];
                hash[..name.len()].copy_from_slice(name.as_bytes());
                hash
            }
            false => Sha256::digest(name.as_bytes()).into(),
        };
        Symmetric {
            hash,
            chaining_key: hash,
            key: [0; 32],
            nonce: 0,
        }
    }

    fn mix_hash(&mut self, data: &[u8]) {
        self.hash = Sha256::new()
            .chain_update(self.hash)
            .chain_update(data)
            .finalize()
            .into();
    }

    fn mix_key(&mut self, input: &[u8]) {
        let [chaining_key, key] = hkdf(&self.chaining_key, input);
        (self.chaining_key, self.key, self.nonce) = (chaining_key, key, 0);
    }

    /// What the key held now opens the bytes to. The state moves on either way, as the
    /// reader's would: what is mixed in is the ciphertext, whatever its tag.
    fn decrypt(&mut self, sealed: &[u8]) -> Option<Vec<u8>> {
        let opened = open(&self.key, self.nonce, &self.hash, sealed);
        self.nonce += 1;
        self.mix_hash(sealed);
        opened
    }
}

/// What a reader who holds these opens, in order: the client's key, the first message's
/// payload (the grant), the agent's answer (an empty payload), and the first message of the
/// channel after the handshake.
fn read(session: &Recorded, x25519: &[Vec<u8>], ml_kem: &[Vec<u8>]) -> [bool; 4] {
    let second = session.name == SECOND;
    let mut state = Symmetric::new(session.name);
    // No prologue, then the tunnel's key, which the client knew before it wrote.
    state.mix_hash(b"");
    state.mix_hash(&session.tunnel_key);

    // -> e, es, [e1,] s, ss
    let (ephemeral, mut rest) = session.first.split_at(32);
    state.mix_hash(ephemeral);
    state.mix_key(&x25519[0]);
    if second {
        let (ml_kem_key, after) = rest.split_at(1184 + 16);
        state.decrypt(ml_kem_key);
        rest = after;
    }
    let (client_key, rest) = rest.split_at(32 + 16);
    let client_key = state.decrypt(client_key);
    state.mix_key(&x25519[1]);
    let grant = state.decrypt(rest);

    // <- e, ee, [ekem1,] se
    let (ephemeral, mut rest) = session.answer.split_at(32);
    state.mix_hash(ephemeral);
    state.mix_key(&x25519[2]);
    if second {
        let (ciphertext, after) = rest.split_at(1088 + 16);
        state.decrypt(ciphertext);
        state.mix_key(&ml_kem[0]);
        rest = after;
    }
    state.mix_key(&x25519[3]);
    let answer = state.decrypt(rest);

    let [to_agent, _] = hkdf(&state.chaining_key, b"");
    [
        client_key.is_some_and(|key| key == session.client_key),
        grant.is_some_and(|grant| grant == session.grant),
        answer.is_some_and(|answer| answer.is_empty()),
        open(&to_agent, 0, b"", &session.transport).is_some(),
    ]
}

/// Values in place of these, which the reader does not hold.
fn without(values: &[Vec<u8>], which: &[usize]) -> Vec<Vec<u8>> {
    let mut values = values.to_vec();
    let mut other = random(7);
    for &at in which {
        other(&mut values[at]);
    }
    values
}

/// What each reader opens, in the order of `READERS`, and the table, printed.
fn rows(session: &Recorded) -> Vec<[bool; 4]> {
    let mut rows = vec![
        read(session, &session.x25519, &session.ml_kem),
        read(
            session,
            &without(&session.x25519, &[0, 1, 2, 3]),
            &session.ml_kem,
        ),
    ];
    for missing in 0..4 {
        let x25519 = without(&session.x25519, &[missing]);
        rows.push(read(session, &x25519, &session.ml_kem));
    }
    let ml_kem = without(
        &session.ml_kem,
        &(0..session.ml_kem.len()).collect::<Vec<_>>(),
    );
    rows.push(read(session, &session.x25519, &ml_kem));

    println!("\n{}", session.name);
    let header = ["client key", "grant", "answer", "transport"];
    println!(
        "{:<48} {:>10} {:>6} {:>6} {:>9}",
        "what the reader holds", header[0], header[1], header[2], header[3]
    );
    for (reader, row) in READERS.iter().zip(&rows) {
        let row = row.map(|opens| if opens { "opens" } else { "no" });
        println!(
            "{reader:<48} {:>10} {:>6} {:>6} {:>9}",
            row[0], row[1], row[2], row[3]
        );
    }
    rows
}

const READERS: [&str; 7] = [
    "everything",
    "every ML-KEM secret, no X25519 result",
    "every ML-KEM secret, every X25519 result but es",
    "every ML-KEM secret, every X25519 result but ss",
    "every ML-KEM secret, every X25519 result but ee",
    "every ML-KEM secret, every X25519 result but se",
    "every X25519 result, no ML-KEM secret",
];

#[test]
fn a_recorder_who_later_breaks_x25519_opens_the_first_message_and_nothing_after_it() {
    let first = rows(&session(Protocol::NoiseIk, FIRST));
    let second = rows(&session(Protocol::NoiseIkHfs, SECOND));

    // The reading is the handshake's: with everything, all of it opens.
    assert_eq!(second[0], [true; 4]);
    assert_eq!(first[0], [true; 4]);
    // A reader with every ML-KEM secret and any X25519 result missing opens nothing that it
    // would not against the first protocol.
    for reader in 1..6 {
        assert_eq!(second[reader], first[reader], "{}", READERS[reader]);
    }
    // The recorder who breaks X25519 alone: the client's key and the grant, and neither the
    // answer nor what the channel carries (ADR-0003-001, decision 3).
    assert_eq!(second[6], [true, true, false, false]);
    // Against the first protocol that recorder has no ML-KEM secret to lack, and opens all.
    assert_eq!(first[6], [true; 4]);
}
