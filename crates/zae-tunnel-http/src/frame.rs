//! The frames of a WebSocket (RFC 6455, section 5).

use bytes::{BufMut, BytesMut};

use crate::{Error, input::Input};

/// The bit of a frame's first byte that says its message ends with it.
pub(crate) const FINAL: u8 = 0x80;

pub(crate) const CONTINUATION: u8 = 0;
pub(crate) const TEXT: u8 = 1;
pub(crate) const BINARY: u8 = 2;
/// The first opcode of a control frame.
pub(crate) const CLOSE: u8 = 8;
pub(crate) const PING: u8 = 9;
pub(crate) const PONG: u8 = 10;

/// The longest payload of a control frame.
pub(crate) const MAX_CONTROL: usize = 125;

/// What comes before a frame's payload.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Header {
    pub(crate) fin: bool,
    pub(crate) opcode: u8,
    pub(crate) length: u64,
}

/// The header of the next frame, once all of it is here.
pub(crate) fn read_header(input: &mut Input) -> Result<Option<Header>, Error> {
    let &[first, second, ..] = input.peek() else {
        return Ok(None);
    };
    if first & 0x70 != 0 {
        return Err(Error::Malformed("a frame with reserved bits"));
    }
    if second & 0x80 != 0 {
        return Err(Error::Malformed("a masked frame"));
    }
    let fin = first & FINAL != 0;
    let opcode = first & 0x0f;
    if !matches!(opcode, CONTINUATION | TEXT | BINARY | CLOSE | PING | PONG) {
        return Err(Error::Malformed("a frame of an unknown kind"));
    }
    if opcode >= CLOSE && (!fin || second as usize > MAX_CONTROL) {
        return Err(Error::Malformed("a control frame that is too long"));
    }
    let extra = match second {
        126 => 2,
        127 => 8,
        _ => 0,
    };
    let Some(extended) = input.peek().get(2..2 + extra) else {
        return Ok(None);
    };
    let length = match extra {
        0 => u64::from(second),
        _ => extended
            .iter()
            .fold(0, |length, byte| length << 8 | u64::from(*byte)),
    };
    let shortest = match extra {
        0 => 0,
        2 => 126,
        _ => 1 << 16,
    };
    if length < shortest || length >> 63 != 0 {
        return Err(Error::Malformed("a malformed frame's length"));
    }
    input.take_up_to(2 + extra as u64);
    Ok(Some(Header {
        fin,
        opcode,
        length,
    }))
}

/// Adds a whole frame, masked as a client's must be.
pub(crate) fn write(out: &mut BytesMut, first: u8, payload: &[u8], mask: [u8; 4]) {
    out.put_u8(first);
    match payload.len() {
        length @ ..=125 => out.put_u8(0x80 | length as u8),
        length @ ..=0xffff => {
            out.put_u8(0x80 | 126);
            out.put_u16(length as u16);
        }
        length => {
            out.put_u8(0x80 | 127);
            out.put_u64(length as u64);
        }
    }
    out.put_slice(&mask);
    let start = out.len();
    out.put_slice(payload);
    for four in out[start..].chunks_mut(4) {
        for (byte, mask) in four.iter_mut().zip(mask) {
            *byte ^= mask;
        }
    }
}

/// Whether a close may carry this code (RFC 6455, section 7.4, and IANA's
/// registry).
pub(crate) fn is_close_code(code: u16) -> bool {
    matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999)
}

/// The code and the reason of a close.
pub(crate) fn read_close(payload: &[u8]) -> Result<(Option<u16>, String), Error> {
    let [first, second, reason @ ..] = payload else {
        return match payload {
            [] => Ok((None, String::new())),
            _ => Err(Error::Malformed("half a close code")),
        };
    };
    let code = u16::from_be_bytes([*first, *second]);
    if !is_close_code(code) {
        return Err(Error::Malformed("a code that closes no WebSocket"));
    }
    Ok((Some(code), text(reason.to_vec())?))
}

pub(crate) fn text(bytes: Vec<u8>) -> Result<String, Error> {
    String::from_utf8(bytes).map_err(|_| NOT_UTF8)
}

/// The code of the close that tells the peer about an error.
pub(crate) fn close_code(error: &Error) -> u16 {
    match error {
        error if *error == NOT_UTF8 => 1007,
        Error::TooLarge(_) => 1009,
        _ => 1002,
    }
}

const NOT_UTF8: Error = Error::Malformed("text that is not UTF-8");
