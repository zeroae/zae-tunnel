#[cfg(feature = "risky-raw-split")]
use crate::constants::{CIPHERKEYLEN, MAXHASHLEN};
#[cfg(feature = "hfs")]
use crate::constants::{MAXKEMCTLEN, MAXKEMPUBLEN, MAXKEMSSLEN};
use crate::symmetricstate::SymmetricStateCheckpoint;
#[cfg(feature = "hfs")]
use crate::types::Kem;
use crate::{
    cipherstate::{CipherState, CipherStates},
    constants::{MAXDHLEN, MAXMSGLEN, PSKLEN, TAGLEN},
    error::{Error, InitStage, StateProblem},
    params::{DhToken, HandshakeTokens, MessagePatterns, NoiseParams, Token},
    stateless_transportstate::StatelessTransportState,
    symmetricstate::SymmetricState,
    transportstate::TransportState,
    types::{Checkpoint, Dh, Hash, Random},
    utils::Toggle,
};
#[cfg(not(feature = "std"))]
use alloc::boxed::Box;
use core::{
    convert::{TryFrom, TryInto},
    fmt,
};

/// A state machine encompassing the handshake phase of a Noise session.
///
/// **Note:** you are probably looking for [`Builder`](struct.Builder.html) to
/// get started.
///
/// See: <https://noiseprotocol.org/noise.html#the-handshakestate-object>
pub struct HandshakeState {
    pub(crate) rng: Box<dyn Random>,
    pub(crate) symmetricstate: SymmetricState,
    pub(crate) cipherstates: CipherStates,
    pub(crate) s: Toggle<Box<dyn Dh>>,
    pub(crate) e: Toggle<Box<dyn Dh>>,
    pub(crate) fixed_ephemeral: bool,
    pub(crate) rs: Toggle<[u8; MAXDHLEN]>,
    pub(crate) re: Toggle<[u8; MAXDHLEN]>,
    pub(crate) initiator: bool,
    pub(crate) params: NoiseParams,
    pub(crate) psks: [Option<[u8; PSKLEN]>; 10],
    #[cfg(feature = "hfs")]
    pub(crate) kem: Option<Box<dyn Kem>>,
    #[cfg(feature = "hfs")]
    pub(crate) kem_re: Option<[u8; MAXKEMPUBLEN]>,
    /// The static KEM key pair of a hybrid pattern; `kem` holds its ephemeral one.
    #[cfg(feature = "hybrid")]
    pub(crate) kem_s: Option<Box<dyn Kem>>,
    #[cfg(feature = "hybrid")]
    pub(crate) kem_rs: Option<[u8; MAXKEMPUBLEN]>,
    pub(crate) my_turn: bool,
    pub(crate) message_patterns: MessagePatterns,
    pub(crate) pattern_position: usize,
}

struct HandshakeCheckpoint {
    rs: Toggle<[u8; MAXDHLEN]>,
    re: Toggle<[u8; MAXDHLEN]>,
    #[cfg(feature = "hfs")]
    kem_re: Option<[u8; MAXKEMPUBLEN]>,
    #[cfg(feature = "hybrid")]
    kem_rs: Option<[u8; MAXKEMPUBLEN]>,
    symmetric_state: SymmetricStateCheckpoint,
}

impl HandshakeState {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        rng: Box<dyn Random>,
        cipherstate: CipherState,
        hasher: Box<dyn Hash>,
        s: Toggle<Box<dyn Dh>>,
        e: Toggle<Box<dyn Dh>>,
        fixed_ephemeral: bool,
        rs: Toggle<[u8; MAXDHLEN]>,
        re: Toggle<[u8; MAXDHLEN]>,
        initiator: bool,
        params: NoiseParams,
        psks: &[Option<[u8; PSKLEN]>; 10],
        prologue: &[u8],
        cipherstates: CipherStates,
    ) -> Result<HandshakeState, Error> {
        if (s.is_on() && e.is_on() && s.pub_len() != e.pub_len())
            || (s.is_on() && rs.is_on() && s.pub_len() > rs.len())
            || (s.is_on() && re.is_on() && s.pub_len() > re.len())
        {
            return Err(InitStage::ValidateKeyLengths.into());
        }

        let tokens = HandshakeTokens::try_from(&params.handshake)?;

        let mut symmetricstate = SymmetricState::new(cipherstate, hasher);

        symmetricstate.initialize(&params.name);
        symmetricstate.mix_hash(prologue);

        let pub_len = s.pub_len();
        if initiator {
            for token in tokens.premsg_pattern_i {
                symmetricstate.mix_hash(
                    match *token {
                        Token::S => &s,
                        Token::E => &e,
                        _ => unreachable!(),
                    }
                    .get()
                    .ok_or(StateProblem::MissingKeyMaterial)?
                    .pubkey(),
                );
            }
            for token in tokens.premsg_pattern_r {
                symmetricstate.mix_hash(
                    &match *token {
                        Token::S => &rs,
                        Token::E => &re,
                        _ => unreachable!(),
                    }
                    .get()
                    .ok_or(StateProblem::MissingKeyMaterial)?[..pub_len],
                );
            }
        } else {
            for token in tokens.premsg_pattern_i {
                symmetricstate.mix_hash(
                    &match *token {
                        Token::S => &rs,
                        Token::E => &re,
                        _ => unreachable!(),
                    }
                    .get()
                    .ok_or(StateProblem::MissingKeyMaterial)?[..pub_len],
                );
            }
            for token in tokens.premsg_pattern_r {
                symmetricstate.mix_hash(
                    match *token {
                        Token::S => &s,
                        Token::E => &e,
                        _ => unreachable!(),
                    }
                    .get()
                    .ok_or(StateProblem::MissingKeyMaterial)?
                    .pubkey(),
                );
            }
        }

        Ok(HandshakeState {
            rng,
            symmetricstate,
            cipherstates,
            s,
            e,
            fixed_ephemeral,
            rs,
            re,
            initiator,
            params,
            psks: *psks,
            #[cfg(feature = "hfs")]
            kem: None,
            #[cfg(feature = "hfs")]
            kem_re: None,
            #[cfg(feature = "hybrid")]
            kem_s: None,
            #[cfg(feature = "hybrid")]
            kem_rs: None,
            my_turn: initiator,
            message_patterns: tokens.msg_patterns,
            pattern_position: 0,
        })
    }

    pub(crate) fn dh_len(&self) -> usize {
        self.s.dh_len()
    }

    pub(crate) fn pub_len(&self) -> usize {
        self.s.pub_len()
    }

    #[cfg(feature = "hfs")]
    pub(crate) fn set_kem(&mut self, kem: Box<dyn Kem>) {
        self.kem = Some(kem);
    }

    /// Take the KEM keys of a hybrid pattern, and mix into the hash the KEM half of the
    /// responder's pre-message `s`, after the DH half that `new` mixed in. The `s` of a
    /// hybrid pattern is only ever the responder's here: `hybridIK` alone is taken.
    #[cfg(feature = "hybrid")]
    pub(crate) fn set_hybrid(
        &mut self,
        kem_e: Box<dyn Kem>,
        kem_s: Box<dyn Kem>,
        rs_kem: Option<&[u8]>,
    ) {
        if self.initiator {
            // Present: the builder checked it.
            if let Some(rs_kem) = rs_kem {
                let mut key = [0; MAXKEMPUBLEN];
                key[..rs_kem.len()].copy_from_slice(rs_kem);
                self.kem_rs = Some(key);
                self.symmetricstate.mix_hash(rs_kem);
            }
        } else {
            self.symmetricstate.mix_hash(kem_s.pubkey());
        }
        self.kem = Some(kem_e);
        self.kem_s = Some(kem_s);
    }

    /// The remote party's static KEM public key, in a hybrid pattern, once known.
    #[cfg(feature = "hybrid")]
    #[must_use]
    pub fn get_remote_static_kem(&self) -> Option<&[u8]> {
        let len = self.kem_s.as_ref()?.pub_len();
        self.kem_rs.as_ref().map(|key| &key[..len])
    }

    /// `ekem` and `skem`, writing. `ekem`'s ciphertext goes in the clear and its secret
    /// into `MixKey`; `skem`'s ciphertext is encrypted once there is a key, and its
    /// secret goes into `MixKeyAndHash`.
    #[cfg(feature = "hybrid")]
    fn write_encapsulation(&mut self, token: Token, message: &mut [u8]) -> Result<usize, Error> {
        let kem = self.kem.as_ref().ok_or(Error::Kem)?;
        let (peer, tag_len) = if token == Token::Skem {
            (&self.kem_rs, if self.symmetricstate.has_key() { TAGLEN } else { 0 })
        } else {
            (&self.kem_re, 0)
        };
        let peer = peer.as_ref().ok_or(StateProblem::MissingKeyMaterial)?;
        let written = kem.ciphertext_len() + tag_len;
        if written > message.len() {
            return Err(Error::Input);
        }

        let mut secret_buf = [0; MAXKEMSSLEN];
        let mut ciphertext_buf = [0; MAXKEMCTLEN];
        let secret = &mut secret_buf[..kem.shared_secret_len()];
        let ciphertext = &mut ciphertext_buf[..kem.ciphertext_len()];
        kem.encapsulate_with_rng(&peer[..kem.pub_len()], &mut *self.rng, secret, ciphertext)?;

        if token == Token::Skem {
            self.symmetricstate.encrypt_and_mix_hash(ciphertext, message)?;
            self.symmetricstate.mix_key_and_hash(secret);
        } else {
            message[..written].copy_from_slice(ciphertext);
            self.symmetricstate.mix_hash(ciphertext);
            self.symmetricstate.mix_key(secret);
        }
        Ok(written)
    }

    /// `ekem` and `skem`, reading. Returns the number of bytes taken from `message`.
    #[cfg(feature = "hybrid")]
    fn read_encapsulation(&mut self, token: Token, message: &[u8]) -> Result<usize, Error> {
        let (kem, tag_len) = if token == Token::Skem {
            (&self.kem_s, if self.symmetricstate.has_key() { TAGLEN } else { 0 })
        } else {
            (&self.kem, 0)
        };
        let kem = kem.as_ref().ok_or(Error::Kem)?;
        let read = kem.ciphertext_len() + tag_len;
        if message.len() < read {
            return Err(Error::Input);
        }

        let mut secret_buf = [0; MAXKEMSSLEN];
        let secret = &mut secret_buf[..kem.shared_secret_len()];
        let mut ciphertext_buf = [0; MAXKEMCTLEN];
        let ciphertext = &mut ciphertext_buf[..kem.ciphertext_len()];
        if token == Token::Skem {
            self.symmetricstate.decrypt_and_mix_hash(&message[..read], ciphertext)?;
            kem.decapsulate(ciphertext, secret)?;
            self.symmetricstate.mix_key_and_hash(secret);
        } else {
            ciphertext.copy_from_slice(&message[..read]);
            self.symmetricstate.mix_hash(ciphertext);
            kem.decapsulate(ciphertext, secret)?;
            self.symmetricstate.mix_key(secret);
        }
        Ok(read)
    }

    fn dh(&self, token: DhToken) -> Result<[u8; MAXDHLEN], Error> {
        let mut dh_out = [0_u8; MAXDHLEN];
        let (dh, key) = match (token, self.is_initiator()) {
            (DhToken::Ee, _) => (&self.e, &self.re),
            (DhToken::Ss, _) => (&self.s, &self.rs),
            (DhToken::Se, true) | (DhToken::Es, false) => (&self.s, &self.re),
            (DhToken::Es, true) | (DhToken::Se, false) => (&self.e, &self.rs),
        };
        if !(dh.is_on() && key.is_on()) {
            return Err(StateProblem::MissingKeyMaterial.into());
        }
        dh.dh(&**key, &mut dh_out)?;
        Ok(dh_out)
    }

    /// This method will return `true` if the *previous* write payload was encrypted.
    ///
    /// See [Payload Security Properties](https://noiseprotocol.org/noise.html#payload-security-properties)
    /// for more information on the specific properties of your chosen handshake pattern.
    ///
    /// # Examples
    ///
    /// ```rust,ignore
    /// let mut session = Builder::new("Noise_NN_25519_AESGCM_SHA256".parse()?)
    ///     .build_initiator()?;
    ///
    /// // write message...
    ///
    /// assert!(session.was_write_payload_encrypted());
    /// ```
    #[must_use]
    pub fn was_write_payload_encrypted(&self) -> bool {
        self.symmetricstate.has_key()
    }

    /// Construct a message from `payload` (and pending handshake tokens if in handshake state),
    /// and write it to the `message` buffer.
    ///
    /// Returns the number of bytes written to `message`.
    ///
    /// # Errors
    ///
    /// Will result in `Error::Input` if the size of the output exceeds the max message
    /// length in the Noise Protocol (65535 bytes).
    pub fn write_message(&mut self, payload: &[u8], message: &mut [u8]) -> Result<usize, Error> {
        let checkpoint = self.checkpoint();
        match self._write_message(payload, message) {
            Ok(res) => {
                self.pattern_position += 1;
                self.my_turn = false;
                Ok(res)
            },
            Err(err) => {
                self.restore(checkpoint);
                Err(err)
            },
        }
    }

    fn _write_message(&mut self, payload: &[u8], message: &mut [u8]) -> Result<usize, Error> {
        if !self.my_turn {
            return Err(StateProblem::NotTurnToWrite.into());
        } else if self.pattern_position >= self.message_patterns.len() {
            return Err(StateProblem::HandshakeAlreadyFinished.into());
        }

        let mut byte_index = 0;
        #[cfg(not(feature = "hybrid"))]
        let tokens = &self.message_patterns[self.pattern_position];
        // A copy, so that a token may be handled by a method that takes `&mut self`.
        #[cfg(feature = "hybrid")]
        let tokens = &self.message_patterns[self.pattern_position].clone();
        for token in tokens {
            match *token {
                Token::E => {
                    if byte_index + self.e.pub_len() > message.len() {
                        return Err(Error::Input);
                    }

                    if !self.fixed_ephemeral {
                        self.e.generate(&mut *self.rng)?;
                    }
                    let pubkey = self.e.pubkey();
                    message[byte_index..byte_index + pubkey.len()].copy_from_slice(pubkey);
                    byte_index += pubkey.len();
                    self.symmetricstate.mix_hash(pubkey);
                    if self.params.handshake.is_psk() {
                        self.symmetricstate.mix_key(pubkey);
                    }
                    self.e.enable();
                },
                Token::S => {
                    if !self.s.is_on() {
                        return Err(StateProblem::MissingKeyMaterial.into());
                    }
                    let tag_len = if self.symmetricstate.has_key() { TAGLEN } else { 0 };
                    if byte_index + self.s.pub_len() + tag_len > message.len() {
                        return Err(Error::Input);
                    }

                    byte_index += self
                        .symmetricstate
                        .encrypt_and_mix_hash(self.s.pubkey(), &mut message[byte_index..])?;
                },
                Token::Psk(n) => match self.psks[usize::from(n)] {
                    Some(psk) => {
                        self.symmetricstate.mix_key_and_hash(&psk);
                    },
                    None => {
                        return Err(StateProblem::MissingPsk.into());
                    },
                },
                Token::Dh(t) => {
                    let dh_out = self.dh(t)?;
                    self.symmetricstate.mix_key(&dh_out[..self.dh_len()]);
                },
                #[cfg(feature = "hfs")]
                Token::E1 => {
                    let kem = self.kem.as_mut().ok_or(Error::Input)?;
                    let tag_len = if self.symmetricstate.has_key() { TAGLEN } else { 0 };
                    if byte_index + kem.pub_len() + tag_len > message.len() {
                        return Err(Error::Input);
                    }

                    kem.generate(&mut *self.rng);
                    byte_index += self
                        .symmetricstate
                        .encrypt_and_mix_hash(kem.pubkey(), &mut message[byte_index..])?;
                },
                #[cfg(feature = "hfs")]
                Token::Ekem1 => {
                    let kem = self.kem.as_mut().unwrap();
                    let mut kem_output_buf = [0; MAXKEMSSLEN];
                    let mut ciphertext_buf = [0; MAXKEMCTLEN];

                    let tag_len = if self.symmetricstate.has_key() { TAGLEN } else { 0 };
                    if byte_index + kem.ciphertext_len() + tag_len > message.len() {
                        return Err(Error::Input);
                    }

                    let kem_output = &mut kem_output_buf[..kem.shared_secret_len()];
                    let ciphertext = &mut ciphertext_buf[..kem.ciphertext_len()];
                    let pubkey = &self.kem_re.as_ref().unwrap()[..kem.pub_len()];
                    if kem.encapsulate(pubkey, kem_output, ciphertext).is_err() {
                        return Err(Error::Kem);
                    }

                    byte_index += self.symmetricstate.encrypt_and_mix_hash(
                        &ciphertext[..kem.ciphertext_len()],
                        &mut message[byte_index..],
                    )?;
                    self.symmetricstate.mix_key(&kem_output[..kem.shared_secret_len()]);
                },
                #[cfg(feature = "hybrid")]
                Token::KemE => {
                    let kem = self.kem.as_mut().ok_or(Error::Kem)?;
                    if byte_index + kem.pub_len() > message.len() {
                        return Err(Error::Input);
                    }
                    kem.try_generate(&mut *self.rng)?;
                    let pubkey = kem.pubkey();
                    message[byte_index..byte_index + pubkey.len()].copy_from_slice(pubkey);
                    byte_index += pubkey.len();
                    self.symmetricstate.mix_hash(pubkey);
                },
                #[cfg(feature = "hybrid")]
                Token::KemS => {
                    let kem = self.kem_s.as_ref().ok_or(StateProblem::MissingKeyMaterial)?;
                    let tag_len = if self.symmetricstate.has_key() { TAGLEN } else { 0 };
                    if byte_index + kem.pub_len() + tag_len > message.len() {
                        return Err(Error::Input);
                    }
                    byte_index += self
                        .symmetricstate
                        .encrypt_and_mix_hash(kem.pubkey(), &mut message[byte_index..])?;
                },
                #[cfg(feature = "hybrid")]
                token @ (Token::Ekem | Token::Skem) => {
                    byte_index += self.write_encapsulation(token, &mut message[byte_index..])?;
                },
            }
        }

        let tag_len = if self.symmetricstate.has_key() { TAGLEN } else { 0 };
        let target_len = byte_index + payload.len() + tag_len;
        if target_len > message.len() || target_len > MAXMSGLEN {
            return Err(Error::Input);
        }
        byte_index +=
            self.symmetricstate.encrypt_and_mix_hash(payload, &mut message[byte_index..])?;
        if self.pattern_position == (self.message_patterns.len() - 1) {
            self.symmetricstate.split(&mut self.cipherstates.0, &mut self.cipherstates.1);
        }
        Ok(byte_index)
    }

    /// Read a noise message from `message` and write the payload to the `payload` buffer.
    ///
    /// Returns the number of bytes written to `payload`.
    ///
    /// # Errors
    ///
    /// Will result in `Error::Decrypt` if the contents couldn't be decrypted and/or the
    /// authentication tag didn't verify.
    ///
    /// Will result in `StateProblem::Exhausted` if the max nonce count overflows.
    pub fn read_message(&mut self, message: &[u8], payload: &mut [u8]) -> Result<usize, Error> {
        let checkpoint = self.checkpoint();
        match self._read_message(message, payload) {
            Ok(res) => {
                self.pattern_position += 1;
                self.my_turn = true;
                Ok(res)
            },
            Err(err) => {
                self.restore(checkpoint);
                Err(err)
            },
        }
    }

    fn _read_message(&mut self, message: &[u8], payload: &mut [u8]) -> Result<usize, Error> {
        if message.len() > MAXMSGLEN {
            return Err(Error::Input);
        } else if self.my_turn {
            return Err(StateProblem::NotTurnToRead.into());
        } else if self.pattern_position >= self.message_patterns.len() {
            return Err(StateProblem::HandshakeAlreadyFinished.into());
        }
        let last = self.pattern_position == (self.message_patterns.len() - 1);

        let pub_len = self.e.pub_len();
        let mut ptr = message;
        #[cfg(not(feature = "hybrid"))]
        let tokens = &self.message_patterns[self.pattern_position];
        #[cfg(feature = "hybrid")]
        let tokens = &self.message_patterns[self.pattern_position].clone();
        for token in tokens {
            match *token {
                Token::E => {
                    if ptr.len() < pub_len {
                        return Err(Error::Input);
                    }
                    self.re[..pub_len].copy_from_slice(&ptr[..pub_len]);
                    ptr = &ptr[pub_len..];
                    self.symmetricstate.mix_hash(&self.re[..pub_len]);
                    if self.params.handshake.is_psk() {
                        self.symmetricstate.mix_key(&self.re[..pub_len]);
                    }
                    self.re.enable();
                },
                Token::S => {
                    let data = if self.symmetricstate.has_key() {
                        if ptr.len() < pub_len + TAGLEN {
                            return Err(Error::Input);
                        }
                        let temp = &ptr[..pub_len + TAGLEN];
                        ptr = &ptr[pub_len + TAGLEN..];
                        temp
                    } else {
                        if ptr.len() < pub_len {
                            return Err(Error::Input);
                        }
                        let temp = &ptr[..pub_len];
                        ptr = &ptr[pub_len..];
                        temp
                    };
                    self.symmetricstate.decrypt_and_mix_hash(data, &mut self.rs[..pub_len])?;
                    self.rs.enable();
                },
                Token::Psk(n) => match self.psks[usize::from(n)] {
                    Some(psk) => {
                        self.symmetricstate.mix_key_and_hash(&psk);
                    },
                    None => {
                        return Err(StateProblem::MissingPsk.into());
                    },
                },
                Token::Dh(t) => {
                    let dh_out = self.dh(t)?;
                    self.symmetricstate.mix_key(&dh_out[..self.dh_len()]);
                },
                #[cfg(feature = "hfs")]
                Token::E1 => {
                    let kem = self.kem.as_ref().ok_or(Error::Kem)?;
                    let read_len =
                        kem.pub_len() + if self.symmetricstate.has_key() { TAGLEN } else { 0 };
                    if ptr.len() < read_len {
                        return Err(Error::Input);
                    }
                    let mut kem_re = [0; MAXKEMPUBLEN];
                    self.symmetricstate
                        .decrypt_and_mix_hash(&ptr[..read_len], &mut kem_re[..kem.pub_len()])?;
                    self.kem_re = Some(kem_re);
                    ptr = &ptr[read_len..];
                },
                #[cfg(feature = "hfs")]
                Token::Ekem1 => {
                    let kem = self.kem.as_ref().unwrap();
                    let read_len = kem.ciphertext_len()
                        + if self.symmetricstate.has_key() { TAGLEN } else { 0 };
                    if ptr.len() < read_len {
                        return Err(Error::Input);
                    }
                    let mut ciphertext_buf = [0; MAXKEMCTLEN];
                    let ciphertext = &mut ciphertext_buf[..kem.ciphertext_len()];
                    self.symmetricstate.decrypt_and_mix_hash(&ptr[..read_len], ciphertext)?;
                    let mut kem_output_buf = [0; MAXKEMSSLEN];
                    let kem_output = &mut kem_output_buf[..kem.shared_secret_len()];
                    kem.decapsulate(ciphertext, kem_output)?;
                    self.symmetricstate.mix_key(&kem_output[..kem.shared_secret_len()]);
                    ptr = &ptr[read_len..];
                },
                #[cfg(feature = "hybrid")]
                token @ (Token::KemE | Token::KemS) => {
                    let kem = self.kem.as_ref().ok_or(Error::Kem)?;
                    let encrypted = token == Token::KemS && self.symmetricstate.has_key();
                    let len = kem.pub_len();
                    let read_len = len + if encrypted { TAGLEN } else { 0 };
                    if ptr.len() < read_len {
                        return Err(Error::Input);
                    }
                    let mut key = [0; MAXKEMPUBLEN];
                    if token == Token::KemE {
                        key[..len].copy_from_slice(&ptr[..len]);
                        self.symmetricstate.mix_hash(&key[..len]);
                        self.kem_re = Some(key);
                    } else {
                        self.symmetricstate
                            .decrypt_and_mix_hash(&ptr[..read_len], &mut key[..len])?;
                        self.kem_rs = Some(key);
                    }
                    ptr = &ptr[read_len..];
                },
                #[cfg(feature = "hybrid")]
                token @ (Token::Ekem | Token::Skem) => {
                    let read_len = self.read_encapsulation(token, ptr)?;
                    ptr = &ptr[read_len..];
                },
            }
        }

        self.symmetricstate.decrypt_and_mix_hash(ptr, payload)?;
        if last {
            self.symmetricstate.split(&mut self.cipherstates.0, &mut self.cipherstates.1);
        }
        let payload_len = ptr.len() - if self.symmetricstate.has_key() { TAGLEN } else { 0 };
        Ok(payload_len)
    }

    /// Set the preshared key at the specified location. It is up to the caller
    /// to correctly set the location based on the specified handshake - Snow
    /// won't stop you from placing a PSK in an unused slot.
    ///
    /// # Errors
    ///
    /// Will result in `Error::Input` if the PSK is not the right length or the location is out of bounds.
    pub fn set_psk(&mut self, location: usize, key: &[u8]) -> Result<(), Error> {
        if key.len() != PSKLEN || self.psks.len() <= location {
            return Err(Error::Input);
        }

        let mut new_psk = [0_u8; PSKLEN];
        new_psk.copy_from_slice(key);
        self.psks[location] = Some(new_psk);

        Ok(())
    }

    /// Get the remote party's static public key, if available.
    ///
    /// Note: will return `None` if either the chosen Noise pattern
    /// doesn't necessitate a remote static key, *or* if the remote
    /// static key is not yet known (as can be the case in the `XX`
    /// pattern, for example).
    #[must_use]
    pub fn get_remote_static(&self) -> Option<&[u8]> {
        self.rs.get().map(|rs| &rs[..self.s.pub_len()])
    }

    /// Get the handshake hash.
    ///
    /// Returns a slice of length `Hasher.hash_len()` (i.e. HASHLEN for the chosen Hash function).
    #[must_use]
    pub fn get_handshake_hash(&self) -> &[u8] {
        self.symmetricstate.handshake_hash()
    }

    /// Check if this session was started with the "initiator" role.
    #[must_use]
    pub fn is_initiator(&self) -> bool {
        self.initiator
    }

    /// Check if the handshake is finished and `into_transport_mode()` can now be called.
    #[must_use]
    pub fn is_handshake_finished(&self) -> bool {
        self.pattern_position == self.message_patterns.len()
    }

    /// Check whether it is our turn to send in the handshake state machine
    #[must_use]
    pub fn is_my_turn(&self) -> bool {
        self.my_turn
    }

    /// Perform the split calculation and return the resulting keys.
    ///
    /// This returns raw key material so it should be used with care. The "risky-raw-split"
    /// feature has to be enabled to use this function.
    #[cfg(feature = "risky-raw-split")]
    pub fn dangerously_get_raw_split(&mut self) -> ([u8; CIPHERKEYLEN], [u8; CIPHERKEYLEN]) {
        let mut output = ([0_u8; MAXHASHLEN], [0_u8; MAXHASHLEN]);
        self.symmetricstate.split_raw(&mut output.0, &mut output.1);
        let mut keys = ([0_u8; CIPHERKEYLEN], [0_u8; CIPHERKEYLEN]);
        keys.0.copy_from_slice(&output.0[..CIPHERKEYLEN]);
        keys.1.copy_from_slice(&output.1[..CIPHERKEYLEN]);
        keys
    }

    /// Convert this `HandshakeState` into a `TransportState` with an internally stored nonce.
    ///
    /// # Errors
    /// A `State(StateProblem)` variant will be returned for various issues in the building of a
    /// usable `TransportState`. See `StateProblem` for further details.
    pub fn into_transport_mode(self) -> Result<TransportState, Error> {
        self.try_into()
    }

    /// Convert this `HandshakeState` into a `StatelessTransportState` without an internally stored nonce.
    ///
    /// # Errors
    /// A `State(StateProblem)` variant will be returned for various issues in the building of a
    /// usable `StatelessTransportState`. See `StateProblem` for further details.
    pub fn into_stateless_transport_mode(self) -> Result<StatelessTransportState, Error> {
        self.try_into()
    }
}

impl fmt::Debug for HandshakeState {
    fn fmt(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt.debug_struct("HandshakeState").finish()
    }
}

impl Checkpoint<HandshakeCheckpoint> for HandshakeState {
    fn checkpoint(&self) -> HandshakeCheckpoint {
        HandshakeCheckpoint {
            rs: self.rs,
            re: self.re,
            #[cfg(feature = "hfs")]
            kem_re: self.kem_re,
            #[cfg(feature = "hybrid")]
            kem_rs: self.kem_rs,
            symmetric_state: self.symmetricstate.checkpoint(),
        }
    }

    fn restore(&mut self, checkpoint: HandshakeCheckpoint) {
        self.rs = checkpoint.rs;
        self.re = checkpoint.re;
        #[cfg(feature = "hfs")]
        {
            self.kem_re = checkpoint.kem_re;
        }
        #[cfg(feature = "hybrid")]
        {
            self.kem_rs = checkpoint.kem_rs;
        }

        self.symmetricstate.restore(checkpoint.symmetric_state);
    }
}
