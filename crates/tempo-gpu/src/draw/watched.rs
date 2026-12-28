//! The title memory the picks of a view heap are kept by (`super::Picks`), found by what changed there.
//!
//! The pass over the heap's buffer views asks at every frame which of some thousands of ranges a handful of
//! changes meet. The ranges are kept by the size class of their length (the power of two at or under it), each class
//! in order of where they begin: of a class, only the ranges that begin less than twice its size before a change's
//! end can meet it, so a change looks at those of each class and at no others. All of them walked was 0.5 to
//! 0.9 ms of a pass of 0.8 to 1.2 ms.

use std::collections::{BTreeMap, BTreeSet};

/// The slots of a class's ranges, by (start, end).
type Class = BTreeMap<(u64, u64), BTreeSet<u32>>;

/// The slots of each watched range `[start, end)`.
#[derive(Default)]
pub(super) struct Watched {
    /// By the exponent of the length, 0 for an empty range too.
    classes: Vec<Class>,
}

fn class((start, end): (u64, u64)) -> usize {
    end.saturating_sub(start).max(1).ilog2() as usize
}

impl Watched {
    pub(super) fn insert(&mut self, range: (u64, u64), slot: u32) {
        let class = class(range);
        if self.classes.len() <= class {
            self.classes.resize_with(class + 1, Class::new);
        }
        self.classes[class].entry(range).or_default().insert(slot);
    }

    pub(super) fn remove(&mut self, range: (u64, u64), slot: u32) {
        let Some(class) = self.classes.get_mut(class(range)) else {
            return;
        };
        if let Some(slots) = class.get_mut(&range) {
            slots.remove(&slot);
            if slots.is_empty() {
                class.remove(&range);
            }
        }
    }

    /// Adds to `out` the slots whose range one of `changes` (in order, apart: `super::joined`) meets. A slot whose
    /// range two changes meet comes twice.
    pub(super) fn meeting(&self, changes: &[(u64, u64)], out: &mut Vec<u32>) {
        for (class, ranges) in self.classes.iter().enumerate() {
            if ranges.is_empty() {
                continue;
            }
            // Its ranges are shorter than this.
            let most = 1u64.checked_shl(class as u32 + 1).unwrap_or(u64::MAX);
            // Many changes against few ranges: each range looks its change up.
            if changes.len() > ranges.len() {
                let met = ranges.iter().filter(|(r, _)| super::meets(changes, **r));
                out.extend(met.flat_map(|(_, slots)| slots.iter().copied()));
                continue;
            }
            for &(from, to) in changes {
                let near = ranges.range((from.saturating_sub(most), 0)..(to, 0));
                let met = near.filter(|((_, end), _)| *end > from);
                out.extend(met.flat_map(|(_, slots)| slots.iter().copied()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against each range looked at with every change, over ranges of all sizes made by a fixed sequence.
    #[test]
    fn the_same_slots_as_every_range_looked_at() {
        let mut x = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let mut watched = Watched::default();
        let mut ranges = Vec::new();
        for slot in 0..4000u32 {
            let start = next() % (1 << 24);
            let len = next() % (1 << (next() % 22));
            ranges.push(((start, start + len), slot));
            watched.insert((start, start + len), slot);
        }
        // Some go again.
        for (range, slot) in ranges.drain(..700) {
            watched.remove(range, slot);
        }
        for many in [1, 3, 40, 5000] {
            let changes = super::super::joined(
                (0..many)
                    .map(|_| {
                        let start = next() % (1 << 24);
                        (start, start + 1 + next() % (1 << (next() % 18)))
                    })
                    .collect(),
            );
            let mut found = Vec::new();
            watched.meeting(&changes, &mut found);
            found.sort_unstable();
            found.dedup();
            let mut want: Vec<u32> = (ranges.iter())
                .filter(|(range, _)| super::super::meets(&changes, *range))
                .map(|(_, slot)| *slot)
                .collect();
            want.sort_unstable();
            assert_eq!(found, want, "{many} changes");
        }
    }
}
