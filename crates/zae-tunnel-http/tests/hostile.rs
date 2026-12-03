//! A peer that sends anything: no panic, and never a buffer that is full with
//! nothing to take from it.

mod common;

use common::{opened, random, request};
use zae_tunnel_http::{Event, Exchange, RequestBody, WebSocketEvent};

const RESPONSES: [&[u8]; 4] = [
    b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nset-cookie: a=b; c\r\n\r\n12345",
    b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.0 404 No\r\n\r\nto the end",
    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3;a=b\r\nabc\r\n0\r\na: b\r\n\r\n",
    b"HTTP/1.1 200 OK\ncontent-length: 1, 1\n\n1",
];

const FRAMES: [&[u8]; 4] = [
    b"\x81\x05Hello\x89\x03abc\x88\x04\x03\xe8ok",
    b"\x01\x02\xc3\xb6\x8a\x00\x00\x01h\x80\x00\x82\x7e\x00\x7eaaaaaaaaaaaaaaaaaaaaaaaa",
    b"\x82\x7f\x00\x00\x00\x00\x00\x01\x00\x00aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    b"\x88\x00\x81\x01a",
];

/// Samples with a few bytes changed, added or cut, and a size of the pieces they
/// come in.
fn mutations(samples: [&[u8]; 4]) -> impl Iterator<Item = (Vec<u8>, usize)> {
    let mut random = random();
    let mut pick = move |below: usize| {
        let mut bytes = [0; 4];
        random(&mut bytes);
        u32::from_le_bytes(bytes) as usize % below
    };
    (0..200_000).map(move |index| {
        let mut bytes = samples[index % 4].to_vec();
        for _ in 0..pick(4) {
            let place = pick(bytes.len());
            let byte = [pick(256) as u8, b"\r\n:,;0\x7f\xff"[pick(8)]][pick(2)];
            match pick(4) {
                0 => bytes[place] = byte,
                1 => bytes.insert(place, byte),
                2 => bytes.truncate(place + 1),
                _ => bytes.extend_from_within(place..),
            }
        }
        (bytes, 1 + pick(20))
    })
}

#[test]
fn a_hostile_response_is_taken_or_refused() {
    let (mut ended, mut refused) = (0, 0);
    for (bytes, piece) in mutations(RESPONSES) {
        let mut exchange = Exchange::new(&request("GET", "/"), RequestBody::None).unwrap();
        let mut pieces = bytes.chunks(piece);
        loop {
            match exchange.next_event() {
                Ok(Some(Event::End)) => {
                    ended += 1;
                    break;
                }
                Ok(Some(_)) => {}
                Ok(None) => match pieces.next() {
                    Some(piece) => assert_eq!(exchange.receive(piece), piece.len()),
                    None => exchange.receive_end(),
                },
                Err(_) => {
                    refused += 1;
                    break;
                }
            }
        }
    }
    assert!(ended > 10_000 && refused > 10_000, "{ended}, {refused}");
}

#[test]
fn hostile_frames_are_taken_or_refused() {
    let (mut closed, mut refused) = (0, 0);
    for (bytes, piece) in mutations(FRAMES) {
        let mut socket = opened();
        let mut pieces = bytes.chunks(piece);
        loop {
            match socket.next_event() {
                Ok(Some(WebSocketEvent::Closed { .. })) => {
                    closed += 1;
                    break;
                }
                Ok(Some(_)) => {}
                Ok(None) => match pieces.next() {
                    Some(piece) => assert_eq!(socket.receive(piece), piece.len()),
                    None => socket.receive_end(),
                },
                Err(_) => {
                    refused += 1;
                    break;
                }
            }
        }
    }
    assert!(closed > 10_000 && refused > 10_000, "{closed}, {refused}");
}
