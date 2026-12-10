//! The encryption protocols of the tunnel layer (ADR 0011), and how their messages
//! are cut out of the bytes a session carries: each has its length before it, as two
//! bytes, the first the more significant (the Noise specification, section 13).

use std::{
    fmt,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use bytes::{Buf, BytesMut};
use ml_kem::{Decapsulate, DecapsulationKey, EncapsulationKey, KeyExport, MlKem768, TryKeyInit};
use snow::{
    Builder, HandshakeState, TransportState,
    params::{CipherChoice, DHChoice, HashChoice, KemChoice, NoiseParams},
    resolvers::{CryptoResolver, DefaultResolver},
    types::{Cipher, Dh, Hash, Kem, Random},
};
use zae_tunnel_grant::{Protocol, PublicKey};

/// What a message of the channel takes up beside what it encrypts.
pub(super) const OVERHEAD: usize = LENGTH + TAG;

const TAG: usize = 16;
/// An X25519 key, either half.
const KEY: usize = 32;

const LENGTH: usize = 2;

/// ML-KEM-768's public key, its ciphertext and its shared secret (FIPS 203, table 3).
const KEM_PUBLIC: usize = 1184;
const KEM_CIPHERTEXT: usize = 1088;
const KEM_SECRET: usize = 32;
/// What its key is made from, and what its encapsulation draws.
const KEM_SEED: usize = 64;
const KEM_RANDOMNESS: usize = 32;

/// An encryption protocol, as the core builds a handshake of it: the name snow is given,
/// and what each end draws and writes.
pub(super) struct Encryption {
    /// What a grant names it.
    pub(super) protocol: Protocol,
    /// Its name, which is hashed into its handshake.
    name: &'static str,
    /// How many random bytes a handshake draws at the client, and at the agent.
    client_draws: usize,
    agent_draws: usize,
    /// What the client's message, and the agent's answer, hold beside their payload.
    first: usize,
    answer: usize,
}

/// `-> e, es, s, ss` and `<- e, ee, se`: each end draws its ephemeral key alone. The
/// client's message holds that key, its own encrypted and the payload's tag; the agent's
/// answer its ephemeral key and the payload's tag.
const NOISE_IK: Encryption = Encryption {
    protocol: Protocol::NoiseIk,
    name: "Noise_IK_25519_ChaChaPoly_SHA256",
    client_draws: KEY,
    agent_draws: KEY,
    first: KEY + KEY + TAG + TAG,
    answer: KEY + TAG,
};

/// `-> e, es, e1, s, ss` and `<- e, ee, ekem1, se`: the same, with an ML-KEM-768 key that
/// the client makes for the session (`e1`) and the agent's encapsulation to it (`ekem1`),
/// each encrypted. The client draws its ephemeral key and the seed of its ML-KEM key; the
/// agent its ephemeral key and what its encapsulation takes (#306).
const NOISE_IK_HFS: Encryption = Encryption {
    protocol: Protocol::NoiseIkHfs,
    name: "Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256",
    client_draws: KEY + KEM_SEED,
    agent_draws: KEY + KEM_RANDOMNESS,
    first: KEY + KEM_PUBLIC + TAG + KEY + TAG + TAG,
    answer: KEY + KEM_CIPHERTEXT + TAG + TAG,
};

impl Encryption {
    /// The one a grant's protocol names, if the core speaks it.
    pub(super) fn of(protocol: &Protocol) -> Option<&'static Encryption> {
        match protocol {
            Protocol::NoiseIk => Some(&NOISE_IK),
            Protocol::NoiseIkHfs => Some(&NOISE_IK_HFS),
            Protocol::Unknown(_) => None,
        }
    }
}

/// The private half of an X25519 key.
#[derive(Clone)]
pub struct SecretKey([u8; 32]);

impl fmt::Debug for SecretKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "SecretKey")
    }
}

impl SecretKey {
    /// Any 32 random bytes are a key.
    pub fn new(bytes: [u8; 32]) -> SecretKey {
        SecretKey(bytes)
    }

    pub(super) fn random(random: &mut impl FnMut(&mut [u8])) -> SecretKey {
        SecretKey(draw(random))
    }

    pub fn public(&self) -> PublicKey {
        let dh = DefaultResolver.resolve_dh(&DHChoice::Curve25519);
        let mut dh = dh.expect("snow is built with X25519");
        dh.set(&self.0);
        PublicKey(dh.pubkey().try_into().expect("a key is 32 bytes"))
    }
}

fn draw(random: &mut impl FnMut(&mut [u8])) -> [u8; 32] {
    let mut bytes = [0; 32];
    random(&mut bytes);
    bytes
}

/// The random bytes drawn for a handshake from the core's source, and all that snow
/// and the ML-KEM of its handshake are given in place of a source of their own: they take
/// them in order, as many at a time as they ask for. Asked for more than are left, it fails,
/// and never panics, and says so after (ADR 0011, decision 7).
#[derive(Clone)]
pub(super) struct Drawn(Arc<Mutex<Left>>);

#[derive(Default)]
struct Left {
    bytes: Vec<u8>,
    taken: usize,
    /// It was asked for more than was left.
    short: bool,
}

impl Drawn {
    pub(super) fn new(random: &mut impl FnMut(&mut [u8]), count: usize) -> Drawn {
        let drawn = Drawn(Arc::default());
        drawn.draw(random, count);
        drawn
    }

    /// So many bytes more, from the core's source.
    fn draw(&self, random: &mut impl FnMut(&mut [u8]), count: usize) {
        let mut left = self.left();
        let from = left.bytes.len();
        left.bytes.resize(from + count, 0);
        random(&mut left.bytes[from..]);
    }

    /// Nothing panics while it is held, so a poisoned lock is not a thing to fear.
    fn left(&self) -> MutexGuard<'_, Left> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether it was asked for more than was drawn, even where what asked could not say.
    fn ran_short(&self) -> bool {
        self.left().short
    }
}

impl Random for Drawn {
    fn try_fill_bytes(&mut self, to: &mut [u8]) -> Result<(), snow::Error> {
        let mut left = self.left();
        let rest = left.bytes.get(left.taken..).unwrap_or_default();
        let Some(bytes) = rest.get(..to.len()) else {
            left.short = true;
            return Err(snow::Error::Rng);
        };
        to.copy_from_slice(bytes);
        left.taken += to.len();
        Ok(())
    }
}

struct Resolver(Drawn);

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

    /// The choice is snow's Kyber1024, which stands in for ML-KEM-768 ([`params`]): the
    /// only KEM the core has.
    fn resolve_kem(&self, _: &KemChoice) -> Option<Box<dyn Kem>> {
        Some(Box::new(MlKem {
            drawn: self.0.clone(),
            key: None,
            public: Vec::new(),
        }))
    }
}

/// ML-KEM-768, RustCrypto's, on the bytes the core drew. snow hands its key's making the
/// source and its encapsulation none, so it holds the source too.
struct MlKem {
    drawn: Drawn,
    key: Option<Box<DecapsulationKey<MlKem768>>>,
    public: Vec<u8>,
}

impl Kem for MlKem {
    fn name(&self) -> &'static str {
        "MLKEM768"
    }

    fn pub_len(&self) -> usize {
        KEM_PUBLIC
    }

    fn ciphertext_len(&self) -> usize {
        KEM_CIPHERTEXT
    }

    fn shared_secret_len(&self) -> usize {
        KEM_SECRET
    }

    /// snow takes no failure here. Too few bytes leave a key of zeros that is never sent:
    /// the source says it ran short, and the handshake's message is then an error.
    fn generate(&mut self, random: &mut dyn Random) {
        let mut seed = [0; KEM_SEED];
        self.key = None;
        self.public = vec![0; KEM_PUBLIC];
        if random.try_fill_bytes(&mut seed).is_ok() {
            let key = DecapsulationKey::<MlKem768>::from_seed(seed.into());
            self.public = key.encapsulation_key().to_bytes().to_vec();
            self.key = Some(Box::new(key));
        }
    }

    fn pubkey(&self) -> &[u8] {
        &self.public
    }

    fn encapsulate(
        &self,
        public: &[u8],
        secret: &mut [u8],
        ciphertext: &mut [u8],
    ) -> Result<(usize, usize), snow::Error> {
        let public = EncapsulationKey::<MlKem768>::new_from_slice(public);
        let public = public.map_err(|_| snow::Error::Kem)?;
        let mut randomness = [0; KEM_RANDOMNESS];
        self.drawn.clone().try_fill_bytes(&mut randomness)?;
        let (encapsulated, shared) = public.encapsulate_deterministic(&randomness.into());
        secret.copy_from_slice(&shared);
        ciphertext.copy_from_slice(&encapsulated);
        Ok((shared.len(), encapsulated.len()))
    }

    fn decapsulate(&self, ciphertext: &[u8], secret: &mut [u8]) -> Result<usize, snow::Error> {
        let key = self.key.as_ref().ok_or(snow::Error::Kem)?;
        let shared = key.decapsulate_slice(ciphertext);
        let shared = shared.map_err(|_| snow::Error::Kem)?;
        secret.copy_from_slice(&shared);
        Ok(shared.len())
    }
}

/// What snow is given for a protocol's name. Its list of KEMs is closed, and holds no
/// ML-KEM-768: so it parses the name with its own Kyber1024 standing in for `MLKEM768`, and
/// is given the name itself to hash. Nothing but the core's resolver reads which KEM it is,
/// and it has ML-KEM-768 alone, so the bytes are those of a snow that knew the name (#306;
/// ADR 0011, decision 7).
fn params(name: &str) -> NoiseParams {
    let stand_in = name.replace("+MLKEM768_", "+Kyber1024_");
    let parsed: NoiseParams = stand_in.parse().expect("snow knows the pattern");
    NoiseParams {
        name: name.into(),
        ..parsed
    }
}

/// A handshake that is not complete.
pub(super) struct Handshake {
    state: Box<HandshakeState>,
    encryption: &'static Encryption,
    /// What was drawn for it, which snow and its ML-KEM take from.
    drawn: Drawn,
    /// What the message this end writes holds beside its payload.
    beside: usize,
}

impl Handshake {
    /// The client's, with a tunnel whose key it knows, for the encryption protocol its grant
    /// names. It draws what the handshake takes now.
    pub(super) fn client(
        encryption: &'static Encryption,
        key: &SecretKey,
        random: &mut impl FnMut(&mut [u8]),
        tunnel: &PublicKey,
    ) -> Handshake {
        let count = encryption.client_draws;
        // A test of this crate's own can have a core draw too little, on its own thread.
        // Nothing else can: that is compiled into those tests alone.
        #[cfg(test)]
        let count = count.saturating_sub(tests::SHORT.get().client);
        let drawn = Drawn::new(random, count);
        let state = builder(encryption, drawn.clone())
            .local_private_key(&key.0)
            .and_then(|builder| builder.remote_public_key(&tunnel.0))
            .and_then(Builder::build_initiator);
        Handshake {
            state: Box::new(state.expect("it has the keys it needs")),
            encryption,
            drawn,
            beside: encryption.first,
        }
    }

    /// The agent's, with a client's first message in one of the encryption protocols its
    /// tunnel accepts, and the message's payload. Nothing travels before the handshake that
    /// says which protocol it is, so the message is read with each in turn, the preferred
    /// first: a protocol's name is hashed into its handshake, so a message of one does not
    /// open as another (spec #310, decision 6). Only then is what the handshake takes drawn.
    pub(super) fn agent(
        accepts: &[Protocol],
        key: &SecretKey,
        message: &[u8],
        random: &mut impl FnMut(&mut [u8]),
    ) -> Option<(Handshake, Vec<u8>)> {
        let (handshake, payload) = accepts.iter().find_map(|protocol| {
            let encryption = Encryption::of(protocol)?;
            let drawn = Drawn(Arc::default());
            let state = builder(encryption, drawn.clone())
                .local_private_key(&key.0)
                .and_then(Builder::build_responder);
            let mut handshake = Handshake {
                state: Box::new(state.expect("it has the key it needs")),
                encryption,
                drawn,
                beside: encryption.answer,
            };
            let payload = handshake.read(message).ok()?;
            Some((handshake, payload))
        })?;
        let count = handshake.encryption.agent_draws;
        #[cfg(test)]
        let count = count.saturating_sub(tests::SHORT.get().agent);
        handshake.drawn.draw(random, count);
        Some((handshake, payload))
    }

    /// The encryption protocol it is of.
    pub(super) fn protocol(&self) -> &'static Protocol {
        &self.encryption.protocol
    }

    /// The next message, with its length before it. Snow's [`snow::Error::Rng`] says
    /// that the handshake asked for more random bytes than were drawn for it, where snow
    /// or its ML-KEM said so or not.
    pub(super) fn write(&mut self, payload: &[u8]) -> Result<Vec<u8>, snow::Error> {
        let most = self.beside + payload.len();
        let message = framed(most, |message| self.state.write_message(payload, message));
        match self.drawn.ran_short() {
            true => Err(snow::Error::Rng),
            false => message,
        }
    }

    /// The payload of the next message.
    pub(super) fn read(&mut self, message: &[u8]) -> Result<Vec<u8>, snow::Error> {
        let mut payload = vec![0; message.len()];
        let count = self.state.read_message(message, &mut payload)?;
        payload.truncate(count);
        Ok(payload)
    }

    /// The key of the other end.
    pub(super) fn peer(&self) -> Option<PublicKey> {
        let key = self.state.get_remote_static()?;
        key.try_into().ok().map(PublicKey)
    }

    pub(super) fn complete(self) -> Result<Channel, snow::Error> {
        Ok(Channel(Box::new(self.state.into_transport_mode()?)))
    }
}

fn builder(encryption: &Encryption, drawn: Drawn) -> Builder<'static> {
    Builder::with_resolver(params(encryption.name), Box::new(Resolver(drawn)))
}

/// What the handshake made.
pub(super) struct Channel(Box<TransportState>);

impl Channel {
    /// The next message, with its length before it. It has no more than 65,535
    /// bytes, the tag's among them.
    pub(super) fn write(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, snow::Error> {
        let most = plaintext.len() + TAG;
        framed(most, |message| self.0.write_message(plaintext, message))
    }

    pub(super) fn read(&mut self, message: &[u8]) -> Result<Vec<u8>, snow::Error> {
        let mut plaintext = vec![0; message.len()];
        let count = self.0.read_message(message, &mut plaintext)?;
        plaintext.truncate(count);
        Ok(plaintext)
    }
}

/// A message of so many bytes at most, with its length before it.
fn framed(
    most: usize,
    write: impl FnOnce(&mut [u8]) -> Result<usize, snow::Error>,
) -> Result<Vec<u8>, snow::Error> {
    let mut framed = vec![0; LENGTH + most];
    let count = write(&mut framed[LENGTH..])?;
    let length = u16::try_from(count).map_err(|_| snow::Error::Input)?;
    framed[..LENGTH].copy_from_slice(&length.to_be_bytes());
    framed.truncate(LENGTH + count);
    Ok(framed)
}

/// Takes the first message out of what came in, once it is whole.
pub(super) fn next(incoming: &mut BytesMut) -> Option<BytesMut> {
    let length = u16::from_be_bytes(*incoming.first_chunk()?).into();
    if incoming.len() < LENGTH + length {
        return None;
    }
    incoming.advance(LENGTH);
    Some(incoming.split_to(length))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce, aead::Aead};
    use data_encoding::HEXLOWER;
    use serde_json::Value;
    use snow::{Builder, HandshakeState, types::Random};

    use super::{Drawn, Resolver, params};
    use crate::{
        grant::Protocol,
        tunnel::{Error, Event, Settings},
        two_cores::{
            End, random,
            tunnel::{Core, TwoTunnels, agent_role, client_role},
        },
    };

    /// How many bytes fewer than a handshake asks for the client's core draws, and the
    /// agent's.
    #[derive(Clone, Copy, Default)]
    pub(super) struct Short {
        pub(super) client: usize,
        pub(super) agent: usize,
    }

    thread_local! {
        /// So many, on this test's thread.
        pub(super) static SHORT: Cell<Short> = Cell::new(Short::default());
    }

    /// A source whose bytes count up from 0, so that each says where it was drawn.
    fn counting() -> impl FnMut(&mut [u8]) {
        let mut next = 0u8;
        move |bytes: &mut [u8]| {
            for byte in bytes {
                *byte = next;
                next = next.wrapping_add(1);
            }
        }
    }

    #[test]
    fn snow_takes_what_was_drawn_in_order_over_more_than_one_draw() {
        let mut drawn = Drawn::new(&mut counting(), 64);
        let (mut first, mut second, mut third) = ([0; 32], [0; 20], [0; 12]);
        assert!(drawn.try_fill_bytes(&mut first).is_ok());
        assert!(drawn.try_fill_bytes(&mut second).is_ok());
        assert!(drawn.try_fill_bytes(&mut third).is_ok());
        let taken = [&first[..], &second, &third].concat();
        assert_eq!(taken, (0..64).collect::<Vec<u8>>());

        // Then nothing: one byte more than was drawn is an error.
        let more = drawn.try_fill_bytes(&mut [0; 1]);
        assert!(matches!(more, Err(snow::Error::Rng)), "{more:?}");
        let mut drawn = Drawn::new(&mut counting(), 31);
        let short = drawn.try_fill_bytes(&mut [0; 32]);
        assert!(matches!(short, Err(snow::Error::Rng)), "{short:?}");
    }

    #[test]
    fn a_handshake_that_asks_for_more_random_bytes_than_were_drawn_ends_the_session() {
        // In the second protocol the client's ML-KEM key, and the agent's encapsulation,
        // are what find a byte too few: the last things each end draws.
        for protocol in [Protocol::NoiseIk, Protocol::NoiseIkHfs] {
            for short in [End::Client, End::Agent] {
                SHORT.set(match short {
                    End::Client => Short {
                        client: 1,
                        agent: 0,
                    },
                    End::Agent => Short {
                        client: 0,
                        agent: 1,
                    },
                });
                let mut cores = TwoTunnels::of(
                    Core::new(client_role(), Settings::default(), random(1)),
                    Core::new(agent_role(), Settings::default(), random(2)),
                );
                cores.grant_of(protocol.clone());
                cores.connect();
                cores.run();
                SHORT.set(Short::default());

                // That end ends with an error that says so, and has sent no message of the
                // handshake. The other end hears nothing more of the channel.
                let (that, other) = match short {
                    End::Client => (&cores.client, &cores.agent),
                    End::Agent => (&cores.agent, &cores.client),
                };
                let case = format!("{protocol:?} at the {short:?}");
                let ended = [Event::Ended(Error::TooFewRandomBytes)];
                assert_eq!(that.events, ended, "{case}");
                assert_eq!(other.events, [], "{case}");
                let handshake = cores.sent.iter().filter(|(end, message)| {
                    *end == short && crate::two_cores::read(message).payload_type == 1
                });
                assert_eq!(handshake.count(), 0, "{case}");
            }
        }
        assert_eq!(
            Error::TooFewRandomBytes.to_string(),
            "the handshake asked for more random bytes than were drawn",
        );
    }

    /// One end of a handshake of libp2p's vectors, with its keys, and what the core's source
    /// would have drawn for it.
    fn vector_end(
        name: &str,
        own: &[u8],
        ephemeral: &[u8],
        drawn: &[u8],
        initiator: bool,
    ) -> HandshakeState {
        let drawn = Drawn::new(
            &mut |bytes: &mut [u8]| bytes.copy_from_slice(drawn),
            drawn.len(),
        );
        let builder = Builder::with_resolver(params(name), Box::new(Resolver(drawn)))
            .local_private_key(own)
            .unwrap()
            .fixed_ephemeral_key_for_testing_only(ephemeral);
        match initiator {
            true => builder.build_initiator().unwrap(),
            false => builder.build_responder().unwrap(),
        }
    }

    #[test]
    fn the_resolver_and_snow_reproduce_libp2ps_vectors_for_xxhfs_with_ml_kem_768() {
        // Where and when they were read: tests/vectors/README.md.
        let file = include_str!("../../tests/vectors/libp2p-xxhfs-mlkem768.json");
        let file: Value = serde_json::from_str(file).unwrap();
        let name = file["protocol"].as_str().unwrap();
        assert_eq!(name, "Noise_XXhfs_25519+MLKEM768_ChaChaPoly_SHA256");
        let vectors = file["vectors"].as_array().unwrap();
        assert_eq!(vectors.len(), 5);
        for vector in vectors {
            let number = vector["vector_index"].as_u64().unwrap();
            let hex = |key: &str| {
                let text = vector[key].as_str().unwrap();
                HEXLOWER.decode(text.as_bytes()).unwrap()
            };
            // The ML-KEM key's seed, as the vectors' script makes it.
            let seed = [0x05 + 0x10 * u8::try_from(number).unwrap(); 64];
            let (own, ephemeral) = (hex("static_i_private"), hex("ephemeral_dh_i_private"));
            let mut initiator = vector_end(name, &own, &ephemeral, &seed, true);
            let (own, ephemeral) = (hex("static_r_private"), hex("ephemeral_dh_r_private"));
            let encapsulation = hex("encap_seed_hex");
            let mut responder = vector_end(name, &own, &ephemeral, &encapsulation, false);

            let (mut message, mut payload) = (vec![0; 65_535], vec![0; 65_535]);
            let count = initiator.write_message(&[], &mut message).unwrap();
            assert_eq!(
                message[..count],
                hex("msg_a"),
                "message A of vector {number}"
            );
            responder
                .read_message(&message[..count], &mut payload)
                .unwrap();
            let count = responder.write_message(&[], &mut message).unwrap();
            assert_eq!(
                message[..count],
                hex("msg_b"),
                "message B of vector {number}"
            );
            initiator
                .read_message(&message[..count], &mut payload)
                .unwrap();
            let count = initiator.write_message(&[], &mut message).unwrap();
            assert_eq!(
                message[..count],
                hex("msg_c"),
                "message C of vector {number}"
            );
            responder
                .read_message(&message[..count], &mut payload)
                .unwrap();
            for end in [&initiator, &responder] {
                assert_eq!(end.get_handshake_hash(), hex("handshake_hash"), "{number}");
            }

            // Each transport key, as what it encrypts under the first nonce.
            let sealed = |key: Vec<u8>| {
                let cipher = ChaCha20Poly1305::new_from_slice(&key).unwrap();
                cipher.encrypt(&Nonce::default(), &b"x"[..]).unwrap()
            };
            let mut initiator = initiator.into_transport_mode().unwrap();
            let mut responder = responder.into_transport_mode().unwrap();
            let count = initiator.write_message(b"x", &mut message).unwrap();
            assert_eq!(message[..count], sealed(hex("cs1_k")), "{number}");
            let count = responder.write_message(b"x", &mut message).unwrap();
            assert_eq!(message[..count], sealed(hex("cs2_k")), "{number}");
        }
    }
}
