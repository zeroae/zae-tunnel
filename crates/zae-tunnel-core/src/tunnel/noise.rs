//! `Noise_IK_25519_ChaChaPoly_SHA256` (ADR 0003), and how its messages are cut
//! out of the bytes a session carries: each has its length before it, as two
//! bytes, the first the more significant (the Noise specification, section 13).

use std::{cell::Cell, fmt};

use bytes::{Buf, BytesMut};
use snow::{
    Builder, HandshakeState, TransportState,
    params::{CipherChoice, DHChoice, HashChoice},
    resolvers::{CryptoResolver, DefaultResolver},
    types::{Cipher, Dh, Hash, Random},
};
use zae_tunnel_grant::PublicKey;

const PATTERN: &str = "Noise_IK_25519_ChaChaPoly_SHA256";

/// What a message of the channel takes up beside what it encrypts.
pub(super) const OVERHEAD: usize = LENGTH + TAG;

/// What a message holds beside its payload: a tag, and before that in a
/// handshake's first the two keys, one encrypted.
const TAG: usize = 16;
const KEYS: usize = 32 + 32 + TAG;

const LENGTH: usize = 2;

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

/// The random bytes of a handshake: those of the one key it makes.
pub(super) struct Ephemeral([u8; 32]);

impl Ephemeral {
    pub(super) fn random(random: &mut impl FnMut(&mut [u8])) -> Ephemeral {
        Ephemeral(draw(random))
    }
}

fn draw(random: &mut impl FnMut(&mut [u8])) -> [u8; 32] {
    let mut bytes = [0; 32];
    random(&mut bytes);
    bytes
}

/// What snow is given in place of its own source of randomness: the bytes once,
/// and after that none.
struct Once(Option<[u8; 32]>);

impl Random for Once {
    fn try_fill_bytes(&mut self, to: &mut [u8]) -> Result<(), snow::Error> {
        let bytes = self.0.take().filter(|bytes| bytes.len() == to.len());
        to.copy_from_slice(&bytes.ok_or(snow::Error::Rng)?);
        Ok(())
    }
}

struct Resolver(Cell<Option<[u8; 32]>>);

impl CryptoResolver for Resolver {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        Some(Box::new(Once(self.0.take())))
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
pub(super) struct Handshake(Box<HandshakeState>);

impl Handshake {
    /// The client's, with a tunnel whose key it knows.
    pub(super) fn client(key: &SecretKey, ephemeral: Ephemeral, tunnel: &PublicKey) -> Handshake {
        let state = builder(ephemeral)
            .local_private_key(&key.0)
            .and_then(|builder| builder.remote_public_key(&tunnel.0))
            .and_then(Builder::build_initiator);
        Handshake(Box::new(state.expect("it has the keys it needs")))
    }

    pub(super) fn agent(key: &SecretKey, ephemeral: Ephemeral) -> Handshake {
        let state = builder(ephemeral)
            .local_private_key(&key.0)
            .and_then(Builder::build_responder);
        Handshake(Box::new(state.expect("it has the key it needs")))
    }

    /// The next message, with its length before it.
    pub(super) fn write(&mut self, payload: &[u8]) -> Result<Vec<u8>, snow::Error> {
        let most = KEYS + payload.len() + TAG;
        framed(most, |message| self.0.write_message(payload, message))
    }

    /// The payload of the next message.
    pub(super) fn read(&mut self, message: &[u8]) -> Result<Vec<u8>, snow::Error> {
        let mut payload = vec![0; message.len()];
        let count = self.0.read_message(message, &mut payload)?;
        payload.truncate(count);
        Ok(payload)
    }

    /// The key of the other end.
    pub(super) fn peer(&self) -> Option<PublicKey> {
        let key = self.0.get_remote_static()?;
        key.try_into().ok().map(PublicKey)
    }

    pub(super) fn complete(self) -> Result<Channel, snow::Error> {
        Ok(Channel(Box::new(self.0.into_transport_mode()?)))
    }
}

fn builder(ephemeral: Ephemeral) -> Builder<'static> {
    let resolver = Resolver(Cell::new(Some(ephemeral.0)));
    let pattern = PATTERN.parse().expect("snow knows the pattern");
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
