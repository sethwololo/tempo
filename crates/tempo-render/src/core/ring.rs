//! The memory of the frames: constants, tables and what else is written for one list
//! (docs/notes/native-renderer.md, rule 5).
//!
//! One stretch of memory both processors see is dealt out in a ring, a [`Page`] at a time, so a
//! recorder comes to the ring (which all of them share) once for some hundred draws. Each take
//! belongs to the frame its list began in and is given back when that frame is over.

use std::collections::VecDeque;

use super::Frame;

/// Every take of the ring begins on this many bytes, and is a multiple of it: what D3D12 asks of
/// constants (`D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT`).
pub const GRAIN: u64 = 256;

struct Taken {
    frame: Frame,
    bytes: u64,
}

/// Which bytes of the frames' memory are in use.
pub struct Ring {
    bytes: u64,
    /// Where the next take begins.
    head: u64,
    used: u64,
    /// Oldest first; takes of one frame that follow each other are one.
    taken: VecDeque<Taken>,
    most: u64,
}

impl Ring {
    pub fn new(bytes: u64) -> Ring {
        Ring {
            bytes: bytes / GRAIN * GRAIN,
            head: 0,
            used: 0,
            taken: VecDeque::new(),
            most: 0,
        }
    }

    /// Where `bytes` in one piece may be written, for a list that began in `frame`; `None` where so
    /// many are not free.
    pub fn take(&mut self, bytes: u64, frame: Frame) -> Option<u64> {
        let bytes = bytes.max(1).checked_next_multiple_of(GRAIN)?;
        if self.used == 0 {
            self.head = 0;
        }
        // (No piece goes over the end: what is left there is passed over.)
        let left = self.bytes - self.head;
        let passed_over = if left < bytes { left } else { 0 };
        let needed = bytes.checked_add(passed_over)?;
        if needed > self.bytes - self.used {
            return None;
        }
        let at = if passed_over > 0 { 0 } else { self.head };
        self.head = (at + bytes) % self.bytes;
        self.used += needed;
        self.most = self.most.max(self.used);
        match self.taken.back_mut() {
            Some(last) if last.frame == frame => last.bytes += needed,
            _ => self.taken.push_back(Taken {
                frame,
                bytes: needed,
            }),
        }
        Some(at)
    }

    /// Frees what was taken for the frames up to `over`, as far as nothing older is still in use.
    pub fn give_back(&mut self, over: Frame) {
        while let Some(oldest) = self.taken.front()
            && oldest.frame <= over
        {
            self.used -= oldest.bytes;
            self.taken.pop_front();
        }
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// The most that was in use at once.
    pub fn most(&self) -> u64 {
        self.most
    }
}

/// A piece of the ring that one recorder deals out from its beginning on, asking nobody. (No copy
/// can be made of it: two would deal out the same bytes.)
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Page {
    at: u64,
    end: u64,
}

impl Page {
    pub fn new(at: u64, bytes: u64) -> Page {
        Page {
            at,
            end: at + bytes,
        }
    }

    /// Where `bytes` in one piece may be written, beginning on a multiple of `align` (a power of
    /// two); `None` where the page has no such place left.
    pub fn take(&mut self, bytes: u64, align: u64) -> Option<u64> {
        debug_assert!(align.is_power_of_two());
        let at = self.at.next_multiple_of(align);
        let end = at.checked_add(bytes)?;
        if end > self.end {
            return None;
        }
        self.at = end;
        Some(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::random::rounds;

    /// Rule 5: what is handed out begins on 256 bytes, lies inside the ring and over nothing that is
    /// in use; and nothing stays behind.
    #[test]
    fn the_ring_hands_out_nothing_that_is_in_use() {
        rounds(200, |random| {
            let bytes = (1 + random.below(40)) * GRAIN;
            let mut ring = Ring::new(bytes + random.below(GRAIN));
            assert_eq!(ring.bytes(), bytes);
            // What is in use: from, to, frame.
            let mut used: Vec<(u64, u64, Frame)> = Vec::new();
            let (mut now, mut over) = (1, 0);
            for _ in 0..400 {
                match random.below(8) {
                    0 => now += 1,
                    1 => {
                        over += random.below(now - over);
                        ring.give_back(Frame(over));
                        used.retain(|u| u.2.0 > over);
                    }
                    _ => {
                        let asked = random.below(bytes / 2);
                        // (a list may have begun in an older frame than the last take's)
                        let frame = Frame(now - random.below(now - over).min(2));
                        let Some(at) = ring.take(asked, frame) else {
                            let all: u64 = used.iter().map(|u| u.1 - u.0).sum();
                            assert!(all > 0, "an empty ring gives {asked} of {bytes}");
                            continue;
                        };
                        let end = at + asked.max(1);
                        assert!(at.is_multiple_of(GRAIN) && end <= bytes);
                        for u in &used {
                            assert!(end <= u.0 || u.1 <= at, "{at}..{end} over {u:?}");
                        }
                        used.push((at, end, frame));
                    }
                }
            }
            ring.give_back(Frame(now));
            assert_eq!(ring.take(bytes, Frame(now + 1)), Some(0));
            assert_eq!(ring.most(), bytes);
        });
    }

    #[test]
    fn more_than_the_ring_has_is_refused() {
        let mut ring = Ring::new(4 * GRAIN);
        assert_eq!(ring.take(u64::MAX, Frame(1)), None);
        assert_eq!(ring.take(5 * GRAIN, Frame(1)), None);
        assert_eq!(ring.take(4 * GRAIN, Frame(1)), Some(0));
        assert_eq!(ring.take(1, Frame(1)), None);
    }

    #[test]
    fn a_page_deals_out_places_behind_each_other() {
        rounds(100, |random| {
            let begin = random.below(100) * GRAIN;
            let mut page = Page::new(begin, 4096);
            let mut last = begin;
            for _ in 0..100 {
                let (bytes, align) = (random.below(700), 1 << random.below(9));
                let Some(at) = page.take(bytes, align) else {
                    assert!(last.next_multiple_of(align) + bytes > begin + 4096);
                    continue;
                };
                assert!(at >= last && at.is_multiple_of(align));
                last = at + bytes;
                assert!(last <= begin + 4096);
            }
            assert_eq!(page.take(u64::MAX, 1), None);
        });
    }
}
