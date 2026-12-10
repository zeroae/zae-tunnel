//! PROTOTYPE. libp2p's seeded vectors for `Noise_XXhfs_25519+MLKEM768_ChaChaPoly_SHA256`,
//! written by @chainsafe/libp2p-noise with @noble/post-quantum: the patched snow and our
//! `Kem` produce them byte for byte. `interop.sh` fetches them and names them in `VECTORS`.

use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce, aead::Aead};
use hfs::{Resolver, Source, params};
use snow::{Builder, HandshakeState};

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
#[ignore = "needs the vectors: run ./interop.sh"]
fn libp2p_xxhfs_vectors() {
    let file = std::fs::read_to_string(std::env::var("VECTORS").unwrap()).unwrap();
    let file: serde_json::Value = serde_json::from_str(&file).unwrap();
    let name = file["protocol"].as_str().unwrap();
    assert_eq!(name, "Noise_XXhfs_25519+MLKEM768_ChaChaPoly_SHA256");
    let vectors = file["vectors"].as_array().unwrap();
    assert_eq!(vectors.len(), 5);
    for (index, v) in vectors.iter().enumerate() {
        let get = |key: &str| hex(v[key].as_str().unwrap());
        // The generator's seeds are one byte repeated: base + 5 for the ML-KEM key.
        let kem_seed = vec![0x05 + 0x10 * (index as u8 + 1); 64];
        let side = |initiator: bool| -> HandshakeState {
            let (own, ephemeral, random) = if initiator {
                (get("static_i_private"), get("ephemeral_dh_i_private"), kem_seed.clone())
            } else {
                (get("static_r_private"), get("ephemeral_dh_r_private"), get("encap_seed_hex"))
            };
            let builder = Builder::with_resolver(
                params(name).unwrap(),
                Box::new(Resolver(Source::new(random))),
            )
            .local_private_key(&own)
            .unwrap()
            .fixed_ephemeral_key_for_testing_only(&ephemeral);
            if initiator {
                builder.build_initiator().unwrap()
            } else {
                builder.build_responder().unwrap()
            }
        };
        let (mut a, mut b) = (side(true), side(false));
        let (mut wire, mut payload) = (vec![0; 65535], vec![0; 65535]);

        let n = a.write_message(&[], &mut wire).unwrap();
        assert_eq!(wire[..n], get("msg_a"), "message A of vector {index}");
        b.read_message(&get("msg_a"), &mut payload).unwrap();
        let n = b.write_message(&[], &mut wire).unwrap();
        assert_eq!(wire[..n], get("msg_b"), "message B of vector {index}");
        a.read_message(&get("msg_b"), &mut payload).unwrap();
        let n = a.write_message(&[], &mut wire).unwrap();
        assert_eq!(wire[..n], get("msg_c"), "message C of vector {index}");
        b.read_message(&get("msg_c"), &mut payload).unwrap();
        assert_eq!(a.get_handshake_hash(), get("handshake_hash"));
        assert_eq!(b.get_handshake_hash(), get("handshake_hash"));

        // The transport keys, by encrypting under the vector's own.
        let sealed_under = |key: Vec<u8>| {
            ChaCha20Poly1305::new_from_slice(&key)
                .unwrap()
                .encrypt(&Nonce::default(), &b"x"[..])
                .unwrap()
        };
        let mut a = a.into_transport_mode().unwrap();
        let mut b = b.into_transport_mode().unwrap();
        let n = a.write_message(b"x", &mut wire).unwrap();
        assert_eq!(wire[..n], sealed_under(get("cs1_k")));
        let n = b.write_message(b"x", &mut wire).unwrap();
        assert_eq!(wire[..n], sealed_under(get("cs2_k")));
        println!("vector {}: messages A, B, C, the handshake hash and both transport keys match", index + 1);
    }
}
