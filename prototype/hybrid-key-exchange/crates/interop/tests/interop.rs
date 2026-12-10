//! PROTOTYPE. The extended snow against itself and against clatter 2.3.0.

use clatter::{
    HybridHandshake, HybridHandshakeParams, KeyPair,
    bytearray::ByteArray,
    crypto::{cipher::ChaChaPoly, dh::X25519, hash::Sha256, kem::pqclean_ml_kem::MlKem768},
    handshakepattern::noise_hybrid_ik,
    traits::{Dh, Handshaker, Kem},
};
use interop::*;

type Clatter = HybridHandshake<X25519, MlKem768, MlKem768, ChaChaPoly, Sha256>;
type DhPublic = <X25519 as Dh>::PubKey;
type KemPublic = <MlKem768 as Kem>::PubKey;

/// What stands for the grant.
fn grant() -> Vec<u8> {
    (0..600).map(|i| b'a' + (i % 26) as u8).collect()
}

/// clatter's own keys, in its own forms; only the public halves cross to snow.
struct TheirKeys {
    dh: KeyPair<DhPublic, <X25519 as Dh>::PrivateKey>,
    kem: KeyPair<KemPublic, <MlKem768 as Kem>::SecretKey>,
}

impl TheirKeys {
    fn new() -> TheirKeys {
        TheirKeys {
            dh: X25519::genkey().unwrap(),
            kem: MlKem768::genkey().unwrap(),
        }
    }

    fn public(&self) -> Keys {
        Keys {
            dh_public: self.dh.public.as_slice().to_vec(),
            kem_public: self.kem.public.as_slice().to_vec(),
            dh: Vec::new(),
            kem: Vec::new(),
        }
    }
}

#[test]
fn extended_snow_initiates_and_clatter_responds() {
    let (client, agent) = (Keys::new(), TheirKeys::new());
    let tunnel = agent.public();
    let mut ours = initiator(HYBRID, &client, &tunnel, &Draws::default());
    let params = HybridHandshakeParams::new(noise_hybrid_ik(), false)
        .with_prologue(b"")
        .with_s(agent.dh)
        .with_s_kem(agent.kem);
    let mut theirs = Clatter::new(params).unwrap();

    let (mut wire, mut payload) = (vec![0; BUFFER], vec![0; BUFFER]);
    let n = ours.write_message(&grant(), &mut wire).unwrap();
    let read = theirs.read_message(&wire[..n], &mut payload).unwrap();
    assert_eq!(payload[..read], grant()[..]);
    let seen = theirs.get_remote_static().unwrap();
    assert_eq!(seen.dh().as_slice(), &client.dh_public[..]);
    assert_eq!(seen.kem().as_slice(), &client.kem_public[..]);

    let m = theirs.write_message(&[], &mut wire).unwrap();
    assert_eq!(ours.read_message(&wire[..m], &mut payload).unwrap(), 0);
    assert!(ours.is_handshake_finished() && theirs.is_finished());

    let hash = ours.get_handshake_hash().to_vec();
    let mut ours = ours.into_transport_mode().unwrap();
    let mut theirs = theirs.finalize().unwrap();
    assert_eq!(hash, theirs.get_handshake_hash().as_slice());

    let k = ours.write_message(b"from snow", &mut wire).unwrap();
    let got = theirs.receive(&wire[..k], &mut payload).unwrap();
    assert_eq!(&payload[..got], b"from snow");
    let k = theirs.send(b"from clatter", &mut wire).unwrap();
    let got = ours.read_message(&wire[..k], &mut payload).unwrap();
    assert_eq!(&payload[..got], b"from clatter");

    println!(
        "snow -> clatter: messages {n} and {m} bytes; handshake hash {}",
        hex(&hash)
    );
}

#[test]
fn clatter_initiates_and_extended_snow_responds() {
    let (client, agent) = (TheirKeys::new(), Keys::new());
    let client_public = client.public();
    let params = HybridHandshakeParams::new(noise_hybrid_ik(), true)
        .with_prologue(b"")
        .with_s(client.dh)
        .with_s_kem(client.kem)
        .with_rs(DhPublic::from_slice(&agent.dh_public))
        .with_rs_kem(KemPublic::from_slice(&agent.kem_public));
    let mut theirs = Clatter::new(params).unwrap();
    let mut ours = responder(HYBRID, &agent, &Draws::default());

    let (mut wire, mut payload) = (vec![0; BUFFER], vec![0; BUFFER]);
    let n = theirs.write_message(&grant(), &mut wire).unwrap();
    let read = ours.read_message(&wire[..n], &mut payload).unwrap();
    assert_eq!(payload[..read], grant()[..]);
    assert_eq!(
        ours.get_remote_static().unwrap(),
        &client_public.dh_public[..]
    );
    assert_eq!(
        ours.get_remote_static_kem().unwrap(),
        &client_public.kem_public[..]
    );

    let m = ours.write_message(&[], &mut wire).unwrap();
    assert_eq!(theirs.read_message(&wire[..m], &mut payload).unwrap(), 0);
    assert!(ours.is_handshake_finished() && theirs.is_finished());

    let hash = ours.get_handshake_hash().to_vec();
    let mut ours = ours.into_transport_mode().unwrap();
    let mut theirs = theirs.finalize().unwrap();
    assert_eq!(hash, theirs.get_handshake_hash().as_slice());

    let k = theirs.send(b"from clatter", &mut wire).unwrap();
    let got = ours.read_message(&wire[..k], &mut payload).unwrap();
    assert_eq!(&payload[..got], b"from clatter");
    let k = ours.write_message(b"from snow", &mut wire).unwrap();
    let got = theirs.receive(&wire[..k], &mut payload).unwrap();
    assert_eq!(&payload[..got], b"from snow");

    println!(
        "clatter -> snow: messages {n} and {m} bytes; handshake hash {}",
        hex(&hash)
    );
}

/// clatter mixes a prologue into the hash only where one is given; snow and the Noise
/// specification always mix one, the empty one included.
#[test]
fn clatter_without_an_empty_prologue_does_not_agree() {
    let (client, agent) = (Keys::new(), TheirKeys::new());
    let mut ours = initiator(HYBRID, &client, &agent.public(), &Draws::default());
    let params = HybridHandshakeParams::new(noise_hybrid_ik(), false)
        .with_s(agent.dh)
        .with_s_kem(agent.kem);
    let mut theirs = Clatter::new(params).unwrap();
    let (mut wire, mut payload) = (vec![0; BUFFER], vec![0; BUFFER]);
    let n = ours.write_message(&grant(), &mut wire).unwrap();
    assert!(theirs.read_message(&wire[..n], &mut payload).is_err());
}

#[test]
fn todays_pattern_still_completes() {
    let (client, agent) = (Keys::new(), Keys::new());
    messages(TODAY, &client, &agent);
}

/// The sizes of both protocols' messages, and the random bytes each end draws.
#[test]
fn message_sizes_and_randomness() {
    let (client, agent) = (Keys::new(), Keys::new());
    for name in [TODAY, HYBRID] {
        messages(name, &client, &agent);
    }
}

fn messages(name: &str, client: &Keys, agent: &Keys) {
    let (drawn_i, drawn_r) = (Draws::default(), Draws::default());
    let mut a = initiator(name, client, agent, &drawn_i);
    let mut b = responder(name, agent, &drawn_r);
    let (mut wire, mut payload) = (vec![0; BUFFER], vec![0; BUFFER]);
    let n = a.write_message(&grant(), &mut wire).unwrap();
    let read = b.read_message(&wire[..n], &mut payload).unwrap();
    assert_eq!(payload[..read], grant()[..]);
    let m = b.write_message(&[], &mut wire).unwrap();
    a.read_message(&wire[..m], &mut payload).unwrap();
    assert_eq!(a.get_handshake_hash(), b.get_handshake_hash());
    let (mut a, mut b) = (
        a.into_transport_mode().unwrap(),
        b.into_transport_mode().unwrap(),
    );
    let k = a.write_message(b"hello", &mut wire).unwrap();
    assert_eq!(b.read_message(&wire[..k], &mut payload).unwrap(), 5);
    println!("{name}");
    println!("  message 1 (600-byte payload): {n} bytes; message 2 (empty payload): {m} bytes");
    println!(
        "  16 KiB buffer: {}; 65535: {}",
        n.max(m) <= BUFFER,
        n.max(m) <= 65535
    );
    println!(
        "  random draws, initiator {:?}, responder {:?}",
        drawn_i.lock().unwrap(),
        drawn_r.lock().unwrap()
    );
}

/// The client knows the tunnel's keys before the handshake. An agent that holds the
/// X25519 half and not the ML-KEM half cannot read the first message, so cannot answer it.
#[test]
fn an_agent_without_the_ml_kem_key_cannot_read_the_first_message() {
    let (client, agent) = (Keys::new(), Keys::new());
    let impostor = Keys {
        kem: random(64),
        ..agent.clone()
    };
    let mut a = initiator(HYBRID, &client, &agent, &Draws::default());
    let mut b = responder(HYBRID, &impostor, &Draws::default());
    let (mut wire, mut payload) = (vec![0; BUFFER], vec![0; BUFFER]);
    let n = a.write_message(&grant(), &mut wire).unwrap();
    assert_eq!(
        b.read_message(&wire[..n], &mut payload),
        Err(snow::Error::Decrypt)
    );
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
