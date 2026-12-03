//! Which ids the peer has used.

use std::collections::BTreeMap;

/// The most ranges of ids that the peer may come back to. It opens its streams
/// in the order of their ids, give or take what is open at once.
const GAPS: usize = 1024;

/// The ids the peer has used, so that it uses none twice. An id that the peer
/// passed by counts as used once too many were passed by.
#[derive(Default)]
pub(super) struct Ids {
    /// Every id from here on is free.
    next: u64,
    /// The ranges under `next` that are free, from the first id of each to the
    /// one after its last.
    gaps: BTreeMap<u64, u64>,
}

impl Ids {
    /// Uses an id, if it is free.
    pub(super) fn take(&mut self, id: u32) -> bool {
        let id = u64::from(id);
        let (start, end) = if id >= self.next {
            (self.next, id + 1)
        } else {
            match self.gaps.range(..=id).next_back() {
                Some((&start, &end)) if id < end => (start, end),
                _ => return false,
            }
        };
        self.next = self.next.max(end);
        self.gaps.remove(&start);
        // Ids of the two ends alternate, so a gap of one id has none of the peer's.
        for (start, end) in [(start, id), (id + 1, end)] {
            if end > start + 1 {
                self.gaps.insert(start, end);
            }
        }
        if self.gaps.len() > GAPS {
            self.gaps.pop_first();
        }
        true
    }
}
