//! The frames of yamux (the specification's "Framing").

/// How long a header is.
pub(super) const HEADER: usize = 12;

pub(super) const DATA: u8 = 0;
pub(super) const WINDOW_UPDATE: u8 = 1;
pub(super) const PING: u8 = 2;
pub(super) const GO_AWAY: u8 = 3;

pub(super) const SYN: u16 = 1;
pub(super) const ACK: u16 = 2;
pub(super) const FIN: u16 = 4;
pub(super) const RST: u16 = 8;

/// What comes before a frame's payload.
#[derive(Clone, Copy, Debug)]
pub(super) struct Header {
    pub(super) version: u8,
    pub(super) kind: u8,
    pub(super) flags: u16,
    pub(super) stream: u32,
    /// A data frame's payload's length. Other kinds have no payload, and this is
    /// what they say.
    pub(super) length: u32,
}

impl Header {
    pub(super) fn new(kind: u8, flags: u16, stream: u32, length: u32) -> Header {
        Header {
            version: 0,
            kind,
            flags,
            stream,
            length,
        }
    }

    pub(super) fn read([version, kind, f0, f1, s @ .., l0, l1, l2, l3]: [u8; HEADER]) -> Header {
        Header {
            version,
            kind,
            flags: u16::from_be_bytes([f0, f1]),
            stream: u32::from_be_bytes(s),
            length: u32::from_be_bytes([l0, l1, l2, l3]),
        }
    }

    pub(super) fn bytes(self) -> [u8; HEADER] {
        let mut bytes = [0; HEADER];
        bytes[0] = self.version;
        bytes[1] = self.kind;
        bytes[2..4].copy_from_slice(&self.flags.to_be_bytes());
        bytes[4..8].copy_from_slice(&self.stream.to_be_bytes());
        bytes[8..].copy_from_slice(&self.length.to_be_bytes());
        bytes
    }

    pub(super) fn has(self, flag: u16) -> bool {
        self.flags & flag != 0
    }
}
