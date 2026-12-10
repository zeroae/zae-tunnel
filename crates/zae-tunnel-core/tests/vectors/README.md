# Others' test vectors

## `libp2p-xxhfs-mlkem768.json`

libp2p's five seeded vectors for `Noise_XXhfs_25519+MLKEM768_ChaChaPoly_SHA256`: each holds the keys, the randomness of the ML-KEM key and of its encapsulation, the three messages of a handshake, its hash and both transport keys. They were written by `@chainsafe/libp2p-noise` (js-libp2p-noise) with `@noble/post-quantum`, and nothing of ours made a byte of them.

- **Where:** `vectors/pqc-test-vectors.json` of [paschal533/pq-noise-artifacts](https://github.com/paschal533/pq-noise-artifacts), at commit `197ea3fb4e6e0400c311fe2dc5d6d0f5c3467148` (2026-12-03), beside the script that generated them, `vectors/generate-pqc-vectors.js`.
- **When:** read on 2026-12-10, for the prototype of #306, and copied here on the same day as it was, byte for byte. Its SHA-256 is `8c787a5819c2fee37cc067f8793f10c1d200fad6dabada0b8d6702472ddfbe5c`, so the formatter leaves it alone (`biome.json`).
- **Licence:** the vectors are under CC BY 4.0, by Paschal Okwuosa, as that repository's README and `LICENSE` say.

The ML-KEM key of each is made from 64 bytes that are all one byte, `0x05` and sixteen times the vector's number, as the script makes them: the file names the seed of the encapsulation (`encap_seed_hex`) and not that one.

They are of the pattern `XX`, not of our `IK`, so they cannot pass through two cores. What they hold is the core's resolver, its ML-KEM-768, and how `snow` is given it: the test in `src/tunnel/noise.rs` reproduces each message, the hash and both keys through them. None was found for `IKhfs` with ML-KEM-768 (#306, `RESULTS.md`).
