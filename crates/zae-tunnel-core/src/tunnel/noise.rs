//! The encryption protocols of the tunnel layer (ADR 0011), and how their messages
//! are cut out of the bytes a session carries: each has its length before it, as two
//! bytes, the first the more significant (the Noise specification, section 13).

use std::{cell::Cell, fmt};

use bytes::{Buf, BytesMut};
use snow::{
    Builder, HandshakeState, TransportState,
    params::{CipherChoice, DHChoice, HashChoice},
    resolvers::{CryptoResolver, DefaultResolver},
    types::{Cipher, Dh, Hash, Random},
};
use zae_tunnel_grant::{Protocol, PublicKey};

/// What a message of the channel takes up beside what it encrypts.
pub(super) const OVERHEAD: usize = LENGTH + TAG;

const TAG: usize = 16;
/// An X25519 key, either half.
const KEY: usize = 32;

const LENGTH: usize = 2;

/// An encryption protocol, as the core builds a handshake of it: the name snow is given,
/// and what each end draws and writes.
pub(super) struct Encryption {
    /// Its name, which is hashed into its handshake.
    name: &'static str,
    /// How many random bytes a handshake draws at the client, and at the agent.
    pub(super) client_draws: usize,
    pub(super) agent_draws: usize,
    /// What the client's message, and the agent's answer, hold beside their payload.
    first: usize,
    answer: usize,
}

/// `-> e, es, s, ss` and `<- e, ee, se`: each end draws its ephemeral key alone. The
/// client's message holds that key, its own encrypted and the payload's tag; the agent's
/// answer its ephemeral key and the payload's tag.
pub(super) const NOISE_IK: Encryption = Encryption {
    name: "Noise_IK_25519_ChaChaPoly_SHA256",
    client_draws: KEY,
    agent_draws: KEY,
    first: KEY + KEY + TAG + TAG,
    answer: KEY + TAG,
};

impl Encryption {
    /// The one a grant's protocol names, if the core speaks it.
    pub(super) fn of(protocol: &Protocol) -> Option<&'static Encryption> {
        match protocol {
            Protocol::NoiseIk => Some(&NOISE_IK),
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
/// is given in place of a source of its own: it takes them in order, as many at a time
/// as it asks for. Asked for more than are left, it fails, and never panics.
pub(super) struct Drawn {
    bytes: Vec<u8>,
    taken: usize,
}

impl Drawn {
    pub(super) fn new(random: &mut impl FnMut(&mut [u8]), count: usize) -> Drawn {
        // A test of this crate's own can have a core draw too little, on its own thread.
        // Nothing else can: that is compiled into those tests alone.
        #[cfg(test)]
        let count = count.saturating_sub(tests::SHORT.get());
        let mut bytes = vec![0; count];
        random(&mut bytes);
        Drawn { bytes, taken: 0 }
    }
}

impl Random for Drawn {
    fn try_fill_bytes(&mut self, to: &mut [u8]) -> Result<(), snow::Error> {
        let left = &self.bytes[self.taken..];
        to.copy_from_slice(left.get(..to.len()).ok_or(snow::Error::Rng)?);
        self.taken += to.len();
        Ok(())
    }
}

struct Resolver(Cell<Option<Drawn>>);

impl CryptoResolver for Resolver {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        Some(Box::new(self.0.take()?))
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
}

/// A handshake that is not complete.
pub(super) struct Handshake {
    state: Box<HandshakeState>,
    /// What the message this end writes holds beside its payload.
    beside: usize,
}

impl Handshake {
    /// The client's, with a tunnel whose key it knows.
    pub(super) fn client(
        encryption: &Encryption,
        key: &SecretKey,
        drawn: Drawn,
        tunnel: &PublicKey,
    ) -> Handshake {
        let state = builder(encryption, drawn)
            .local_private_key(&key.0)
            .and_then(|builder| builder.remote_public_key(&tunnel.0))
            .and_then(Builder::build_initiator);
        Handshake {
            state: Box::new(state.expect("it has the keys it needs")),
            beside: encryption.first,
        }
    }

    pub(super) fn agent(encryption: &Encryption, key: &SecretKey, drawn: Drawn) -> Handshake {
        let state = builder(encryption, drawn)
            .local_private_key(&key.0)
            .and_then(Builder::build_responder);
        Handshake {
            state: Box::new(state.expect("it has the key it needs")),
            beside: encryption.answer,
        }
    }

    /// The next message, with its length before it. Snow's [`snow::Error::Rng`] says
    /// that the handshake asked for more random bytes than were drawn for it.
    pub(super) fn write(&mut self, payload: &[u8]) -> Result<Vec<u8>, snow::Error> {
        let most = self.beside + payload.len();
        framed(most, |message| self.state.write_message(payload, message))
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
    let resolver = Resolver(Cell::new(Some(drawn)));
    let pattern = encryption.name.parse().expect("snow knows the pattern");
    Builder::with_resolver(pattern, Box::new(resolver))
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

    use snow::types::Random;

    use super::Drawn;
    use crate::{
        tunnel::{Error, Event, Settings},
        two_cores::{
            End, random,
            tunnel::{Core, TwoTunnels, agent_role, client_role},
        },
    };

    thread_local! {
        /// How many bytes fewer than a handshake asks for a core draws, on this test's
        /// thread.
        pub(super) static SHORT: Cell<usize> = const { Cell::new(0) };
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
        for short in [End::Client, End::Agent] {
            let core = |end, role, seed| {
                SHORT.set(usize::from(end == short));
                let core = Core::new(role, Settings::default(), random(seed));
                SHORT.set(0);
                core
            };
            let mut cores = TwoTunnels::of(
                core(End::Client, client_role(), 1),
                core(End::Agent, agent_role(), 2),
            );
            cores.grant();
            cores.connect();
            cores.run();

            // That end ends with an error that says so, and has sent no message of the
            // handshake. The other end hears nothing more of the channel.
            let (that, other) = match short {
                End::Client => (&cores.client, &cores.agent),
                End::Agent => (&cores.agent, &cores.client),
            };
            assert_eq!(
                that.events,
                [Event::Ended(Error::TooFewRandomBytes)],
                "{short:?}"
            );
            assert_eq!(other.events, [], "{short:?}");
            let handshake = cores.sent.iter().filter(|(end, message)| {
                *end == short && crate::two_cores::read(message).payload_type == 1
            });
            assert_eq!(handshake.count(), 0, "{short:?}");
        }
        assert_eq!(
            Error::TooFewRandomBytes.to_string(),
            "the handshake asked for more random bytes than were drawn",
        );
    }
}
