//! The multiplexer, on its own: two of ours joined in memory, and ours with
//! libp2p's.

mod hostile;
mod joined;
mod libp2p;

use zae_tunnel_core::yamux::{Event, Multiplexer, Read, StreamId};

/// Everything there is to send.
pub fn sent(multiplexer: &mut Multiplexer) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 1000];
    loop {
        match multiplexer.transmit(&mut buffer) {
            0 => return bytes,
            count => bytes.extend_from_slice(&buffer[..count]),
        }
    }
}

/// Every event there is.
pub fn events(multiplexer: &mut Multiplexer) -> Vec<Event> {
    std::iter::from_fn(|| multiplexer.next_event().unwrap()).collect()
}

/// Everything there is to read of a stream, with whether it ended.
pub fn read_to(multiplexer: &mut Multiplexer, stream: StreamId) -> (Vec<u8>, bool) {
    let mut bytes = Vec::new();
    let mut buffer = [0; 1000];
    loop {
        match multiplexer.read(stream, &mut buffer).unwrap() {
            Read::Bytes(count) => bytes.extend_from_slice(&buffer[..count]),
            Read::Waiting => return (bytes, false),
            Read::Ended => return (bytes, true),
        }
    }
}

/// Everything there is to read of a stream that has not ended.
pub fn read(multiplexer: &mut Multiplexer, stream: StreamId) -> Vec<u8> {
    let (bytes, ended) = read_to(multiplexer, stream);
    assert!(!ended);
    bytes
}

/// A frame, with its payload.
pub fn frame(kind: u8, flags: u16, stream: u32, length: u32, payload: &[u8]) -> Vec<u8> {
    let mut frame = vec![0, kind];
    frame.extend_from_slice(&flags.to_be_bytes());
    frame.extend_from_slice(&stream.to_be_bytes());
    frame.extend_from_slice(&length.to_be_bytes());
    frame.extend_from_slice(payload);
    frame
}
