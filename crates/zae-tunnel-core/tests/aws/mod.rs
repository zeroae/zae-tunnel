//! What AWS's own agent and client sent each other (`README.md`).
#![allow(dead_code)]

use std::collections::VecDeque;

use bytes::Bytes;
use zae_tunnel_core::{UnixMillis, session::Frame};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum End {
    Client,
    Agent,
}

/// What one end sent.
#[derive(Clone, Debug)]
pub struct Sent {
    pub by: End,
    pub frame: Frame,
}

impl Sent {
    pub fn binary(&self) -> Option<&Bytes> {
        match &self.frame {
            Frame::Binary(bytes) => Some(bytes),
            Frame::Text(_) => None,
        }
    }

    /// The date of a message (offset 40), where there is one.
    pub fn date(&self) -> Option<UnixMillis> {
        let bytes = self.binary()?;
        UnixMillis::new(u64::from_be_bytes(bytes[40..48].try_into().unwrap()))
    }

    /// What a message carries of the app's: its payload type, at offset 112, is 1.
    pub fn app_bytes(&self) -> Option<&[u8]> {
        let bytes = self.binary()?;
        (bytes[112..116] == [0, 0, 0, 1]).then_some(&bytes[120..])
    }

    /// The flag that a message carries: its payload type is 10.
    pub fn flag(&self) -> Option<u32> {
        let bytes = self.binary()?;
        let flag = || u32::from_be_bytes(bytes[120..124].try_into().unwrap());
        (bytes[112..116] == [0, 0, 0, 10]).then(flag)
    }
}

pub fn exchange(fixture: &str) -> Vec<Sent> {
    let sent = |line: &str| {
        let (end, line) = line.split_once(' ').unwrap();
        let (kind, content) = line.split_once(' ').unwrap();
        Sent {
            by: match end {
                "client" => End::Client,
                _ => End::Agent,
            },
            frame: match kind {
                "text" => Frame::Text(content.into()),
                _ => Frame::Binary(hex(content).into()),
            },
        }
    };
    fixture.lines().map(sent).collect()
}

pub fn hex(digits: &str) -> Vec<u8> {
    let byte = |at| u8::from_str_radix(&digits[at..at + 2], 16).unwrap();
    (0..digits.len()).step_by(2).map(byte).collect()
}

/// The id a text frame gives under a name.
fn id(text: &str, name: &str) -> Vec<u8> {
    let start = text.find(&format!("\"{name}\":\"")).unwrap() + name.len() + 4;
    hex(&text[start..start + 36].replace('-', ""))
}

/// The randomness of one end of an exchange: the ids that AWS's end drew, so that
/// all that a core sends can be compared.
pub fn random(by: End, exchange: &[Sent]) -> impl FnMut(&mut [u8]) + use<> {
    let mut ids = VecDeque::new();
    for sent in exchange.iter().filter(|sent| sent.by == by) {
        match &sent.frame {
            Frame::Text(text) => ids.extend([id(text, "ClientId"), id(text, "RequestId")]),
            // A message's id is at offset 64, its two halves swapped.
            Frame::Binary(bytes) => ids.push_back([&bytes[72..80], &bytes[64..72]].concat()),
        }
    }
    move |bytes: &mut [u8]| bytes.copy_from_slice(&ids.pop_front().unwrap())
}
