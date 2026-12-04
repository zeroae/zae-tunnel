//! AWS's message: a header of 120 bytes, all numbers big-endian, and a payload.

use bytes::{BufMut, Bytes, BytesMut};
use sha2::{Digest, Sha256};

use super::id::Id;

/// Where the payload's length is, which is what AWS's header length counts.
const HEADER_LENGTH: u32 = 116;

/// The bytes before the payload.
pub(crate) const HEADER: usize = HEADER_LENGTH as usize + 4;

pub(crate) const ACKNOWLEDGE: &str = "acknowledge";
pub(crate) const AGENT_SESSION_STATE: &str = "agent_session_state";
pub(crate) const AGENT_TASK_COMPLETE: &str = "agent_task_complete";
pub(crate) const CHANNEL_CLOSED: &str = "channel_closed";
pub(crate) const INPUT_STREAM_DATA: &str = "input_stream_data";
pub(crate) const INTERACTIVE_SHELL: &str = "interactive_shell";
pub(crate) const OUTPUT_STREAM_DATA: &str = "output_stream_data";
pub(crate) const PAUSE_PUBLICATION: &str = "pause_publication";
pub(crate) const START_PUBLICATION: &str = "start_publication";

/// The flags of a message that is the first of its stream, and of one that is in
/// no stream.
pub(crate) const FIRST: u64 = 1;
pub(crate) const ALONE: u64 = 3;

/// What a payload is.
pub(crate) mod payload {
    pub(crate) const NONE: u32 = 0;
    pub(crate) const OUTPUT: u32 = 1;
    pub(crate) const HANDSHAKE_REQUEST: u32 = 5;
    pub(crate) const HANDSHAKE_RESPONSE: u32 = 6;
    pub(crate) const HANDSHAKE_COMPLETE: u32 = 7;
    pub(crate) const FLAG: u32 = 10;
}

pub(crate) struct Message<'a> {
    pub(crate) kind: &'static str,
    /// Unix milliseconds.
    pub(crate) date: u64,
    pub(crate) sequence: i64,
    pub(crate) flags: u64,
    pub(crate) id: Id,
    pub(crate) payload_type: u32,
    pub(crate) payload: &'a [u8],
}

impl Message<'_> {
    pub(crate) fn encode(&self) -> Bytes {
        let mut bytes = BytesMut::with_capacity(HEADER + self.payload.len());
        bytes.put_u32(HEADER_LENGTH);
        bytes.put_slice(self.kind.as_bytes());
        bytes.put_bytes(b' ', 32 - self.kind.len());
        bytes.put_u32(1);
        bytes.put_u64(self.date);
        bytes.put_i64(self.sequence);
        bytes.put_u64(self.flags);
        // AWS swaps the halves of an id.
        bytes.put_slice(&self.id.0[8..]);
        bytes.put_slice(&self.id.0[..8]);
        bytes.put_slice(&Sha256::digest(self.payload));
        bytes.put_u32(self.payload_type);
        bytes.put_u32(self.payload.len() as u32);
        bytes.put_slice(self.payload);
        bytes.freeze()
    }
}

/// What is read of a message of AWS's, of a session's channel or of a control channel.
pub struct Received {
    header: Bytes,
    pub payload: Bytes,
}

impl Received {
    /// Reads a message as AWS's agent does, which checks no digest. `None` for
    /// one that has no date, as AWS's client and agent have it, and for one that
    /// is cut short, which they do not check.
    pub fn decode(bytes: Bytes) -> Option<Received> {
        let header_length = u32::from_be_bytes(*bytes.first_chunk()?);
        let start = usize::try_from(header_length).ok()?.checked_add(4)?;
        if header_length < HEADER_LENGTH || bytes.len() < start {
            return None;
        }
        let received = Received {
            payload: bytes.slice(start..),
            header: bytes.slice(..start),
        };
        let date = u64::from_be_bytes(received.field(40));
        let length = u32::from_be_bytes(received.field(116));
        let whole = usize::try_from(length) == Ok(received.payload.len());
        (date != 0 && whole).then_some(received)
    }

    /// The bytes it keeps.
    pub(crate) fn len(&self) -> usize {
        self.header.len() + self.payload.len()
    }

    pub fn kind(&self) -> &str {
        let kind = str::from_utf8(&self.header[4..36]).unwrap_or_default();
        kind.trim_matches(['\0', ' '])
    }

    pub fn sequence(&self) -> i64 {
        i64::from_be_bytes(self.field(48))
    }

    pub fn flags(&self) -> u64 {
        u64::from_be_bytes(self.field(56))
    }

    pub(crate) fn id(&self) -> Id {
        let mut id = [0; 16];
        id[..8].copy_from_slice(&self.header[72..80]);
        id[8..].copy_from_slice(&self.header[64..72]);
        Id(id)
    }

    pub fn payload_type(&self) -> u32 {
        u32::from_be_bytes(self.field(112))
    }

    /// The flag of a payload that is one. `None` for one that is cut short, too.
    pub(crate) fn flag(&self) -> Option<u32> {
        let flag = || Some(u32::from_be_bytes(*self.payload.first_chunk()?));
        (self.payload_type() == payload::FLAG).then(flag)?
    }

    fn field<const N: usize>(&self, at: usize) -> [u8; N] {
        self.header[at..at + N]
            .try_into()
            .expect("a field's length")
    }
}
