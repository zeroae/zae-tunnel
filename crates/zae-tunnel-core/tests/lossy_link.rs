//! Large transfers both ways over a link that loses, repeats and reorders, on a
//! clock that only the test moves.

mod two_cores;

use std::{collections::BTreeMap, num::NonZeroU16};

use bytes::Bytes;
use sha2::{Digest, Sha256};
use two_cores::{End, Random, TwoCores, random};
use zae_tunnel_core::session::{Event, Input, Settings};

const ENDS: [End; 2] = [End::Client, End::Agent];

/// What happens to a transfer, beside the messages that come in another order.
#[derive(Clone, Copy)]
struct Link {
    /// Of 100 messages, how many are lost and how many come twice.
    lost: u64,
    twice: u64,
    /// Whether connections are cut, ends stop to read, and publication pauses.
    cuts: bool,
}

struct Transfer {
    cores: TwoCores,
    random: Random,
    link: Link,
    /// What is on its way, by the time it arrives.
    way: BTreeMap<(u64, u64), (End, Bytes)>,
    count: u64,
}

impl Transfer {
    /// A number below a limit.
    fn below(&mut self, limit: u64) -> u64 {
        let mut bytes = [0; 8];
        (self.random)(&mut bytes);
        u64::from_be_bytes(bytes) % limit
    }

    /// Puts what the cores sent on its way.
    fn send(&mut self) {
        for (from, to) in [(End::Client, End::Agent), (End::Agent, End::Client)] {
            for message in std::mem::take(&mut self.cores.core(from).outgoing) {
                let dice = self.below(100);
                let copies = match dice {
                    dice if dice < self.link.lost => 0,
                    dice if dice < self.link.lost + self.link.twice => 2,
                    _ => 1,
                };
                for _ in 0..copies {
                    let arrives = self.cores.now + 5 + self.below(35);
                    self.count += 1;
                    self.way
                        .insert((arrives, self.count), (to, message.clone()));
                }
            }
        }
    }

    /// Lets time pass until something arrives or a core wants to be called.
    fn step(&mut self) {
        let calls = ENDS.map(|end| self.cores.core(end).next_call);
        let arrival = self.way.keys().next().map(|(time, _)| *time);
        let next = calls.into_iter().chain([arrival]).flatten().min();
        // Nothing is asked for where an end is told to pause, or does not read.
        let next = next.unwrap_or(self.cores.now + 100);
        self.cores
            .wait(next.saturating_sub(self.cores.now).min(100));
        while let Some(entry) = self.way.first_entry()
            && entry.key().0 <= self.cores.now
        {
            let (to, message) = entry.remove();
            let now = self.cores.now;
            self.cores.core(to).handle(now, Input::Message(message));
        }
    }

    fn trouble(&mut self, like: &Bytes) {
        let end = ENDS[self.below(2) as usize];
        let dice = self.below(1_000);
        let now = self.cores.now;
        match dice {
            0 => {
                self.way.clear();
                let core = self.cores.core(end);
                core.outgoing.clear();
                core.handle(now, Input::Connected { token: "token" });
            }
            1..=5 => {
                let reading = Input::Reading(dice > 2);
                self.cores.core(end).handle(now, reading);
            }
            6..=9 => {
                let kind = match dice {
                    6 => "pause_publication",
                    _ => "start_publication",
                };
                let mut message = like[..120].to_vec();
                message[4..36].copy_from_slice(format!("{kind:32}").as_bytes());
                message[112..].fill(0);
                let message = Input::Message(message.into());
                self.cores.core(end).handle(now, message);
            }
            _ => {}
        }
    }
}

fn checksum(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn bytes(length: usize, seed: u64) -> Vec<u8> {
    let mut bytes = vec![0; length];
    random(seed)(&mut bytes);
    bytes
}

/// Moves bytes both ways, and gives the milliseconds that it took.
fn transfer(message_size: u16, length: usize, seed: u64, link: Link) -> u64 {
    let mut cores = TwoCores::open(Settings {
        message_size: NonZeroU16::new(message_size).unwrap(),
        ..Settings::default()
    });
    cores.write(End::Client, b"like any");
    let like = cores.client.outgoing[0].clone();
    cores.run();
    cores.agent.bytes.clear();
    let began = cores.now;
    let mut transfer = Transfer {
        cores,
        random: random(seed),
        link,
        way: BTreeMap::new(),
        count: 0,
    };
    let wrote = [seed + 1, seed + 2].map(|seed| bytes(length, seed));
    let mut left = wrote.each_ref().map(|bytes| &bytes[..]);

    let mut full = [false; 2];
    for _ in 0..1_000_000 {
        for (at, end) in ENDS.into_iter().enumerate() {
            // After a write that was cut short, the event says when to go on.
            let events = std::mem::take(&mut transfer.cores.core(end).events);
            full[at] &= !events.contains(&Event::Writable);
            if !full[at] && !left[at].is_empty() {
                let taken = transfer.cores.write(end, left[at]);
                full[at] = taken < left[at].len();
                left[at] = &left[at][taken..];
            }
        }
        transfer.send();
        // What an end holds is bounded, so what it says in one go is.
        assert!(transfer.way.len() < 30_000);
        if link.cuts {
            transfer.trouble(&like);
        }
        transfer.step();
        let cores = &mut transfer.cores;
        let whole = cores.agent.bytes.len() == length && cores.client.bytes.len() == length;
        if whole && left == [b"", b""] {
            break;
        }
    }

    let cores = transfer.cores;
    assert_eq!(checksum(&cores.agent.bytes), checksum(&wrote[0]));
    assert_eq!(checksum(&cores.client.bytes), checksum(&wrote[1]));
    cores.now - began
}

#[test]
fn a_large_transfer_is_intact_over_a_link_that_loses_repeats_and_reorders() {
    let link = Link {
        lost: 5,
        twice: 5,
        cuts: false,
    };
    let took = transfer(16 * 1024, 32 << 20, 11, link);
    // 1 MiB on its way each 40 ms, of which some has to be sent again.
    assert!(took < 32 * 200, "{took} ms");
    transfer(1024, 8 << 20, 12, link);
}

#[test]
fn a_transfer_is_intact_where_most_of_what_is_sent_is_lost() {
    let link = Link {
        lost: 60,
        twice: 10,
        cuts: false,
    };
    transfer(1024, 1 << 20, 21, link);
    transfer(16 * 1024, 2 << 20, 22, link);
}

#[test]
fn a_transfer_is_intact_through_cuts_and_pauses_and_ends_that_do_not_read() {
    let link = Link {
        lost: 5,
        twice: 5,
        cuts: true,
    };
    for seed in 31..36 {
        transfer(4096, 4 << 20, seed, link);
    }
}
