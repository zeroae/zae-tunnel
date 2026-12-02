//! PROTOTYPE, throwaway. No-I/O encrypted channel: Noise_IK_25519_ChaChaPoly_SHA256 with a grant
//! (compact JWT, EdDSA) as the first message's payload. Bytes in, bytes out.
//! No sockets, no clock, no OS randomness: the host passes 32-byte seeds and `now_secs`.
pub mod grant;
use rand_chacha::{rand_core::{RngCore, SeedableRng}, ChaCha20Rng};
use snow::{resolvers::{BoxedCryptoResolver, CryptoResolver, DefaultResolver}, params::*, types::*, Builder, HandshakeState, TransportState};

pub const PATTERN: &str = "Noise_IK_25519_ChaChaPoly_SHA256";
pub const PROTO_NAME: &str = "noise-ik-25519-chachapoly-sha256";
pub const MAX_PLAIN: usize = 65519; // 65535 - 16-byte tag

/// RNG for snow: a ChaCha20 stream keyed by a host-supplied seed (never the OS).
struct SeedRng(ChaCha20Rng);
impl Random for SeedRng {
    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), snow::Error> { self.0.fill_bytes(dest); Ok(()) }
}
/// snow's DefaultResolver for DH/hash/cipher; our RNG instead of OsRng.
struct Res([u8; 32]);
impl CryptoResolver for Res {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> { Some(Box::new(SeedRng(ChaCha20Rng::from_seed(self.0)))) }
    fn resolve_dh(&self, c: &DHChoice) -> Option<Box<dyn Dh>> { DefaultResolver.resolve_dh(c) }
    fn resolve_hash(&self, c: &HashChoice) -> Option<Box<dyn Hash>> { DefaultResolver.resolve_hash(c) }
    fn resolve_cipher(&self, c: &CipherChoice) -> Option<Box<dyn Cipher>> { DefaultResolver.resolve_cipher(c) }
}
fn builder(seed: [u8; 32]) -> Builder<'static> {
    let r: BoxedCryptoResolver = Box::new(Res(seed));
    Builder::with_resolver(PATTERN.parse().unwrap(), r)
}

/// (private, public) static key pair from a host seed.
pub fn keypair(seed: [u8; 32]) -> Result<([u8; 32], [u8; 32]), String> {
    let k = builder(seed).generate_keypair().map_err(|e| e.to_string())?;
    Ok((k.private.try_into().unwrap(), k.public.try_into().unwrap()))
}

pub struct Channel { hs: Option<HandshakeState>, ts: Option<TransportState>, inbuf: Vec<u8> }

fn frame(msg: &[u8], out: &mut Vec<u8>) { out.extend_from_slice(&(msg.len() as u16).to_be_bytes()); out.extend_from_slice(msg); }
fn e<T: ToString>(x: T) -> String { x.to_string() }

impl Channel {
    /// Client: IK message 1 with `grant` as payload. Returns the channel and the framed message to send.
    pub fn client(seed: [u8; 32], my_private: &[u8; 32], agent_public: &[u8; 32], grant: &[u8]) -> Result<(Self, Vec<u8>), String> {
        let mut hs = builder(seed).local_private_key(my_private).map_err(e)?.remote_public_key(agent_public).map_err(e)?.build_initiator().map_err(e)?;
        let mut buf = vec![0u8; 65535];
        let n = hs.write_message(grant, &mut buf).map_err(e)?;
        let mut out = Vec::new(); frame(&buf[..n], &mut out);
        Ok((Channel { hs: Some(hs), ts: None, inbuf: vec![] }, out))
    }
    /// Client: read message 2; the channel is then in transport mode.
    pub fn client_finish(&mut self, wire: &[u8]) -> Result<(), String> {
        let msg = one_frame(wire)?; let mut p = vec![0u8; 65535];
        let hs = self.hs.as_mut().ok_or("no handshake")?;
        hs.read_message(msg, &mut p).map_err(e)?;
        self.ts = Some(self.hs.take().unwrap().into_transport_mode().map_err(e)?); Ok(())
    }
    /// Agent: read message 1. Returns (client static public key as Noise authenticated it, payload = the grant).
    pub fn agent_read_hello(seed: [u8; 32], my_private: &[u8; 32], wire: &[u8]) -> Result<(Self, [u8; 32], Vec<u8>), String> {
        let msg = one_frame(wire)?;
        let mut hs = builder(seed).local_private_key(my_private).map_err(e)?.build_responder().map_err(e)?;
        let mut p = vec![0u8; 65535];
        let n = hs.read_message(msg, &mut p).map_err(e)?;
        let rs: [u8; 32] = hs.get_remote_static().ok_or("no remote static")?.try_into().map_err(|_| "bad key length")?;
        Ok((Channel { hs: Some(hs), ts: None, inbuf: vec![] }, rs, p[..n].to_vec()))
    }
    /// Agent: grant accepted; write message 2 and enter transport mode. Returns the framed message.
    pub fn agent_accept(&mut self) -> Result<Vec<u8>, String> {
        let hs = self.hs.as_mut().ok_or("no handshake")?; let mut buf = vec![0u8; 65535];
        let n = hs.write_message(&[], &mut buf).map_err(e)?;
        self.ts = Some(self.hs.take().unwrap().into_transport_mode().map_err(e)?);
        let mut out = Vec::new(); frame(&buf[..n], &mut out); Ok(out)
    }
    /// Plaintext stream -> framed messages (u16 BE length + ciphertext), cut at 65,519 bytes.
    pub fn encrypt(&mut self, plain: &[u8]) -> Result<Vec<u8>, String> {
        let ts = self.ts.as_mut().ok_or("not established")?;
        let mut out = Vec::with_capacity(plain.len() + plain.len() / MAX_PLAIN * 18 + 18);
        let mut buf = vec![0u8; 65535];
        for c in plain.chunks(MAX_PLAIN) { let n = ts.write_message(c, &mut buf).map_err(e)?; frame(&buf[..n], &mut out); }
        Ok(out)
    }
    /// Feed received bytes (any split); returns the plaintext of every complete message.
    pub fn decrypt(&mut self, wire: &[u8]) -> Result<Vec<u8>, String> {
        let ts = self.ts.as_mut().ok_or("not established")?;
        self.inbuf.extend_from_slice(wire);
        let (mut out, mut pos, mut buf) = (Vec::new(), 0usize, vec![0u8; 65535]);
        while self.inbuf.len() - pos >= 2 {
            let l = u16::from_be_bytes([self.inbuf[pos], self.inbuf[pos + 1]]) as usize;
            if self.inbuf.len() - pos - 2 < l { break; }
            let n = ts.read_message(&self.inbuf[pos + 2..pos + 2 + l], &mut buf).map_err(e)?;
            out.extend_from_slice(&buf[..n]); pos += 2 + l;
        }
        self.inbuf.drain(..pos); Ok(out)
    }
}
fn one_frame(wire: &[u8]) -> Result<&[u8], String> {
    if wire.len() < 2 { return Err("short".into()); }
    let l = u16::from_be_bytes([wire[0], wire[1]]) as usize;
    if wire.len() != 2 + l { return Err("handshake message is not exactly one frame".into()); }
    Ok(&wire[2..])
}
