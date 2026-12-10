//! PROTOTYPE. Both protocols complete over the patched snow; the sizes and the draws; and the
//! same bytes come out of snow 0.10.3 from crates.io.

mod common;

use common::*;
use hfs::{HFS, Source, TODAY};
use snow::HandshakeState;

/// The two messages of a completed handshake and a transport message each way.
struct Run {
    one: Vec<u8>,
    two: Vec<u8>,
    there: Vec<u8>,
    back: Vec<u8>,
    hash: Vec<u8>,
}

fn run(mut a: HandshakeState, mut b: HandshakeState, client_public: &[u8]) -> Run {
    let grant = [7; 600];
    let (mut wire, mut payload) = (vec![0; 65535], vec![0; 65535]);
    let n = a.write_message(&grant, &mut wire).unwrap();
    let one = wire[..n].to_vec();
    let n = b.read_message(&one, &mut payload).unwrap();
    assert_eq!(payload[..n], grant);
    assert_eq!(b.get_remote_static(), Some(client_public));
    let n = b.write_message(b"answer", &mut wire).unwrap();
    let two = wire[..n].to_vec();
    let n = a.read_message(&two, &mut payload).unwrap();
    assert_eq!(&payload[..n], b"answer");
    assert_eq!(a.get_handshake_hash(), b.get_handshake_hash());
    let hash = a.get_handshake_hash().to_vec();
    let mut a = a.into_transport_mode().unwrap();
    let mut b = b.into_transport_mode().unwrap();
    let n = a.write_message(b"there", &mut wire).unwrap();
    let there = wire[..n].to_vec();
    let m = b.read_message(&there, &mut payload).unwrap();
    assert_eq!(&payload[..m], b"there");
    let n = b.write_message(b"back", &mut wire).unwrap();
    let back = wire[..n].to_vec();
    let m = a.read_message(&back, &mut payload).unwrap();
    assert_eq!(&payload[..m], b"back");
    Run { one, two, there, back, hash }
}

fn both(name: &str) -> (Run, Source, Source) {
    let (client, tunnel) = (Keys::new(), Keys::new());
    let (a, b) = sources(name);
    let run = run(
        initiator(name, &client, &tunnel, &a),
        responder(name, &tunnel, &b),
        &client.public,
    );
    (run, a, b)
}

#[test]
fn todays_protocol_completes() {
    let (run, a, b) = both(TODAY);
    // The payload of the second message is the 6 bytes of "answer"; empty, it is 48.
    assert_eq!((run.one.len(), run.two.len()), (696, 48 + 6));
    println!("{TODAY}\n  message 1: {} bytes; message 2 with an empty payload: {} bytes", run.one.len(), run.two.len() - 6);
    println!("  draws: initiator {:?}, responder {:?}", a.draws(), b.draws());
    assert_eq!((a.draws(), b.draws(), a.left(), b.left()), (vec![32], vec![32], 0, 0));
}

#[test]
fn hfs_completes() {
    let (run, a, b) = both(HFS);
    println!("{HFS}\n  message 1: {} bytes; message 2 with an empty payload: {} bytes", run.one.len(), run.two.len() - 6);
    println!("  draws: initiator {:?}, responder {:?}", a.draws(), b.draws());
    assert_eq!((run.one.len(), run.two.len() - 6), (1896, 1152));
    assert_eq!((a.draws(), b.draws(), a.left(), b.left()), (vec![32, 64], vec![32, 32], 0, 0));
}

#[test]
fn another_tunnel_does_not_read_the_first_message() {
    let (client, tunnel, other) = (Keys::new(), Keys::new(), Keys::new());
    let (a, b) = sources(HFS);
    let mut a = initiator(HFS, &client, &tunnel, &a);
    let mut b = responder(HFS, &other, &b);
    let (mut wire, mut payload) = (vec![0; 65535], vec![0; 65535]);
    let n = a.write_message(&[7; 600], &mut wire).unwrap();
    assert_eq!(b.read_message(&wire[..n], &mut payload), Err(snow::Error::Decrypt));
}

#[test]
fn a_short_buffer_is_an_error() {
    let (client, tunnel) = (Keys::new(), Keys::new());
    let (a, _) = sources(HFS);
    let mut a = initiator(HFS, &client, &tunnel, &a);
    // The size noise.rs would allocate today for this payload: two keys, two tags.
    let mut wire = vec![0; 32 + 32 + 16 + 600 + 16];
    assert_eq!(a.write_message(&[7; 600], &mut wire), Err(snow::Error::Input));
}

/// With too few bytes for the ML-KEM key, `generate` has no error to return.
#[test]
#[should_panic(expected = "too few random bytes")]
fn too_few_bytes_for_the_kem_key_panics() {
    let (client, tunnel) = (Keys::new(), Keys::new());
    let mut a = initiator(HFS, &client, &tunnel, &Source::new(random(32)));
    let _ = a.write_message(&[], &mut vec![0; 65535]);
}

/// And too few at the responder reach the caller as `Error::Kem`, not `Error::Rng`.
#[test]
fn too_few_bytes_for_the_encapsulation_is_a_kem_error() {
    let (client, tunnel) = (Keys::new(), Keys::new());
    let (a, _) = sources(HFS);
    let mut a = initiator(HFS, &client, &tunnel, &a);
    let mut b = responder(HFS, &tunnel, &Source::new(random(32)));
    let (mut wire, mut payload) = (vec![0; 65535], vec![0; 65535]);
    let n = a.write_message(&[], &mut wire).unwrap();
    b.read_message(&wire[..n], &mut payload).unwrap();
    assert_eq!(b.write_message(&[], &mut wire), Err(snow::Error::Kem));
}

/// The same keys and the same random bytes through the patched snow (name parsed) and
/// through snow 0.10.3 from crates.io (`NoiseParams::new`): every byte is the same.
#[test]
fn unmodified_snow_gives_the_same_bytes() {
    let (client, tunnel) = (Keys::new(), Keys::new());
    let (first, second) = (random(96), random(64));
    let patched = run(
        initiator(HFS, &client, &tunnel, &Source::new(first.clone())),
        responder(HFS, &tunnel, &Source::new(second.clone())),
        &client.public,
    );

    let params = || unmodified::params(HFS).unwrap();
    let resolver = |bytes: &[u8]| Box::new(unmodified::Resolver(unmodified::Source::new(bytes.to_vec())));
    let mut a = registry_snow::Builder::with_resolver(params(), resolver(&first))
        .local_private_key(&client.private)
        .unwrap()
        .remote_public_key(&tunnel.public)
        .unwrap()
        .build_initiator()
        .unwrap();
    let mut b = registry_snow::Builder::with_resolver(params(), resolver(&second))
        .local_private_key(&tunnel.private)
        .unwrap()
        .build_responder()
        .unwrap();
    let (mut wire, mut payload) = (vec![0; 65535], vec![0; 65535]);
    let n = a.write_message(&[7; 600], &mut wire).unwrap();
    assert_eq!(wire[..n], patched.one);
    b.read_message(&patched.one, &mut payload).unwrap();
    let n = b.write_message(b"answer", &mut wire).unwrap();
    assert_eq!(wire[..n], patched.two);
    a.read_message(&patched.two, &mut payload).unwrap();
    assert_eq!(a.get_handshake_hash(), patched.hash);
    let mut a = a.into_transport_mode().unwrap();
    let mut b = b.into_transport_mode().unwrap();
    let n = a.write_message(b"there", &mut wire).unwrap();
    assert_eq!(wire[..n], patched.there);
    let n = b.write_message(b"back", &mut wire).unwrap();
    assert_eq!(wire[..n], patched.back);
    println!("snow 0.10.3 from crates.io and the patched snow: the same bytes in all four messages");
}
