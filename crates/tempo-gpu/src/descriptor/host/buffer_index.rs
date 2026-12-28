//! Which title slots of a view heap hold buffer views, and which of them were written, or
//! went, since they were last taken: a bit a slot, changed and read with no lock.
//!
//! From funk-larp (`crates/larp-gpu/src/descriptor/host/buffer_index.rs`, its b3c49ab by
//! funkyraptorzz; GPL-3.0-or-later), itself ported from Kovak by Diegodevcpp
//! (`engine/renderer/src/descriptor/buffer_index.rs`, its ce270e953; GPL-3.0). Here without
//! the locked sets theirs can go back to: the bits take the place of the heap's ordered set
//! of slots, its set of changed ones, and bandaid's bit a slot beside them.

use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::{AcqRel, Acquire, Release};

/// The buffer slots of a view heap and the changed ones among its slots.
pub(super) struct BufferIndex {
    members: Bits,
    changed: Changed,
}

impl BufferIndex {
    /// For the title slots `0..slots` of a heap.
    pub(super) fn new(slots: u32) -> Self {
        Self {
            members: Bits::new(slots),
            changed: Changed::new(slots),
        }
    }

    /// Slot `index` holds a buffer view now (`present`) or none. Whether that is a change
    /// to tell ([`BufferIndex::mark`]): every buffer view written, and a slot that held one
    /// and no longer does.
    pub(super) fn set(&self, index: u32, present: bool) -> bool {
        self.members
            .set(index, present)
            .is_some_and(|old| present || old)
    }

    /// Whether slot `index` holds a buffer view.
    pub(super) fn contains(&self, index: u32) -> bool {
        self.members.contains(index)
    }

    /// Slot `index` is among those the next [`BufferIndex::take_changed`] gives.
    pub(super) fn mark(&self, index: u32) {
        self.changed.mark(index);
    }

    /// Up to `most` of the slots that hold buffer views, from slot `from` up, in order.
    pub(super) fn slots(&self, from: u32, most: usize) -> Vec<u32> {
        self.members.from(from, most)
    }

    /// How many slots hold buffer views.
    #[cfg(any(test, feature = "diagnostics"))]
    pub(super) fn count(&self) -> usize {
        self.members
            .words
            .iter()
            .map(|w| w.load(Acquire).count_ones() as usize)
            .sum()
    }

    /// Whether slot `index` is among those the next [`BufferIndex::take_changed`] gives.
    #[cfg(any(test, feature = "diagnostics"))]
    pub(super) fn changed(&self, index: u32) -> bool {
        self.changed.bits.contains(index)
    }

    /// Whether [`BufferIndex::take_changed`] may give any slot now (true too where a take running
    /// now has just taken the last ones).
    pub(super) fn any_changed(&self) -> bool {
        self.changed.pending.iter().any(|w| w.load(Acquire) != 0)
    }

    /// The slots marked since the last call, in order.
    pub(super) fn take_changed(&self) -> Vec<u32> {
        self.changed.take()
    }
}

/// A bit a slot.
struct Bits {
    words: Box<[AtomicU64]>,
    slots: u32,
}

impl Bits {
    fn new(slots: u32) -> Self {
        Self {
            words: (0..(slots as usize).div_ceil(64))
                .map(|_| AtomicU64::new(0))
                .collect(),
            slots,
        }
    }

    fn contains(&self, index: u32) -> bool {
        index < self.slots
            && self.words[index as usize / 64].load(Acquire) & (1 << (index % 64)) != 0
    }

    /// The bit as it was; none for a slot past the heap's.
    fn set(&self, index: u32, present: bool) -> Option<bool> {
        if index >= self.slots {
            return None;
        }
        let mask = 1 << (index % 64);
        let word = &self.words[index as usize / 64];
        let old = if present {
            word.fetch_or(mask, AcqRel)
        } else {
            word.fetch_and(!mask, AcqRel)
        };
        Some(old & mask != 0)
    }

    fn from(&self, from: u32, most: usize) -> Vec<u32> {
        let mut out = Vec::new();
        if from >= self.slots || most == 0 {
            return out;
        }
        for i in from as usize / 64..self.words.len() {
            let mut word = self.words[i].load(Acquire);
            if i == from as usize / 64 {
                word &= u64::MAX << (from % 64);
            }
            while word != 0 {
                out.push((i * 64 + word.trailing_zeros() as usize) as u32);
                if out.len() == most {
                    return out;
                }
                word &= word - 1;
            }
        }
        out
    }
}

/// The marked slots: a bit a slot, and above them a bit a word of those that says the word
/// may hold one, so taking them reads little where little is marked.
struct Changed {
    bits: Bits,
    pending: Box<[AtomicU64]>,
}

impl Changed {
    fn new(slots: u32) -> Self {
        let bits = Bits::new(slots);
        let pending = (0..bits.words.len().div_ceil(64))
            .map(|_| AtomicU64::new(0))
            .collect();
        Self { bits, pending }
    }

    fn mark(&self, index: u32) {
        if index >= self.bits.slots {
            return;
        }
        let leaf = index as usize / 64;
        self.bits.words[leaf].fetch_or(1 << (index % 64), Release);
        // After the slot's bit: a take running now either finds the mark or leaves this
        // bit for the next. (A load and a store in the place of the `fetch_or` could
        // write over another thread's.)
        self.pending[leaf / 64].fetch_or(1 << (leaf % 64), Release);
    }

    fn take(&self) -> Vec<u32> {
        let mut out = Vec::new();
        for (group, summary) in self.pending.iter().enumerate() {
            // (Nothing marked: a load, not an exchange a word.)
            if summary.load(Acquire) == 0 {
                continue;
            }
            let mut leaves = summary.swap(0, AcqRel);
            while leaves != 0 {
                let leaf = group * 64 + leaves.trailing_zeros() as usize;
                let mut word = self.bits.words[leaf].swap(0, AcqRel);
                while word != 0 {
                    out.push((leaf * 64 + word.trailing_zeros() as usize) as u32);
                    word &= word - 1;
                }
                leaves &= leaves - 1;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::{Arc, Barrier};

    use super::BufferIndex;

    /// The sets the bits take the place of: the slots holding buffer views, in order, and
    /// the changed ones.
    #[derive(Default)]
    struct Sets {
        members: BTreeSet<u32>,
        changed: BTreeSet<u32>,
    }

    impl Sets {
        fn note(&mut self, index: u32, present: bool) {
            let was = if present {
                self.members.insert(index);
                true
            } else {
                self.members.remove(&index)
            };
            if was {
                self.changed.insert(index);
            }
        }
    }

    fn note(index_of: &BufferIndex, index: u32, present: bool) {
        if index_of.set(index, present) {
            index_of.mark(index);
        }
    }

    #[test]
    fn the_bits_say_what_the_sets_said() {
        let bits = BufferIndex::new(10_000);
        let mut sets = Sets::default();
        // (A fixed walk over the slots: writes, removals, repeats, slots at word edges.)
        let mut x = 0x2545_f491_4f6c_dd1du64;
        for step in 0..20_000u32 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let index = match step % 7 {
                0 => 63,
                1 => 64,
                2 => 4095,
                3 => 4096,
                _ => (x % 10_000) as u32,
            };
            let present = x >> 40 & 3 != 0;
            note(&bits, index, present);
            sets.note(index, present);
            if step % 997 == 0 {
                let changed: Vec<u32> = std::mem::take(&mut sets.changed).into_iter().collect();
                assert_eq!(bits.take_changed(), changed);
            }
        }
        let members: Vec<u32> = sets.members.iter().copied().collect();
        assert_eq!(bits.slots(0, usize::MAX), members);
        assert_eq!(bits.count(), members.len());
        for &index in &[0, 63, 64, 4095, 4096, 9_999] {
            assert_eq!(bits.contains(index), sets.members.contains(&index));
            assert_eq!(bits.changed(index), sets.changed.contains(&index));
        }
        let from: Vec<u32> = sets.members.range(4096..).take(5).copied().collect();
        assert_eq!(bits.slots(4096, 5), from);
        let changed: Vec<u32> = sets.changed.iter().copied().collect();
        assert!(bits.any_changed());
        assert_eq!(bits.take_changed(), changed);
        assert!(!bits.any_changed());
        assert!(bits.take_changed().is_empty());
    }

    #[test]
    fn a_slot_past_the_heaps_is_not_kept() {
        let bits = BufferIndex::new(100);
        assert!(!bits.set(100, true));
        bits.mark(100);
        assert!(!bits.contains(100));
        assert!(bits.slots(0, usize::MAX).is_empty());
        assert!(bits.slots(100, 4).is_empty());
        assert!(bits.take_changed().is_empty());
        let none = BufferIndex::new(0);
        assert!(!none.set(0, true));
        assert!(none.take_changed().is_empty());
    }

    #[test]
    fn a_removal_tells_only_of_a_slot_that_held_a_buffer_view() {
        let bits = BufferIndex::new(256);
        assert!(!bits.set(7, false));
        assert!(bits.set(7, true));
        assert!(bits.set(7, true), "a buffer view written again is a change");
        assert!(bits.set(7, false));
        assert!(!bits.set(7, false));
    }

    #[test]
    fn marks_from_many_threads_are_all_taken_once() {
        const THREADS: u32 = 8;
        const EACH: u32 = 4096;
        let bits = Arc::new(BufferIndex::new(THREADS * EACH));
        let start = Arc::new(Barrier::new(THREADS as usize + 1));
        let writers: Vec<_> = (0..THREADS)
            .map(|t| {
                let (bits, start) = (bits.clone(), start.clone());
                std::thread::spawn(move || {
                    start.wait();
                    for i in 0..EACH {
                        // (Interleaved: every thread writes into every word.)
                        let index = i * THREADS + t;
                        if bits.set(index, true) {
                            bits.mark(index);
                        }
                    }
                })
            })
            .collect();
        start.wait();
        let mut taken = Vec::new();
        while writers.iter().any(|w| !w.is_finished()) {
            taken.extend(bits.take_changed());
        }
        for w in writers {
            w.join().unwrap();
        }
        taken.extend(bits.take_changed());
        taken.sort_unstable();
        let all: Vec<u32> = (0..THREADS * EACH).collect();
        assert_eq!(taken, all, "every mark taken, none twice");
        assert_eq!(bits.count(), all.len());
    }
}
