//! Copies of the title's memory for the card, where the card has its own (docs/notes/
//! native-renderer.md, rules 6 and 7).
//!
//! On the console both processors have one memory: the engine writes a cache line back and the card
//! sees it. Here "written back" means "copied", and a copy takes time in which the bytes can be
//! written again, or their memory be used for another frame.

use std::collections::VecDeque;

use super::Frame;

/// Bytes from `start` up to `end`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Stretch {
    pub start: u64,
    pub end: u64,
}

impl Stretch {
    pub fn new(start: u64, bytes: u64) -> Stretch {
        Stretch {
            start,
            end: start + bytes,
        }
    }

    pub fn bytes(self) -> u64 {
        self.end - self.start
    }

    /// The bytes both have; `None` where they have none.
    pub fn shared(self, other: Stretch) -> Option<Stretch> {
        let both = Stretch {
            start: self.start.max(other.start),
            end: self.end.min(other.end),
        };
        (both.start < both.end).then_some(both)
    }
}

/// A copy that is going on.
#[derive(Debug, PartialEq, Eq)]
pub struct Copying(u64);

struct Running {
    copy: u64,
    bytes: Stretch,
    /// What was said to be written while this copy went on, so that it may have read the bytes
    /// from before, and write them last.
    again: Vec<Stretch>,
}

/// Copies whose stretches may lie over each other, on any number of threads: the newest bytes win.
///
/// A thread that wrote bytes says so with [`Self::begin`], copies them, and ends with
/// [`Self::finish`], which names what it has to copy once more. Why that is enough: of a byte, look at
/// the last time it was said to be written. Whoever copies it from there on reads its last value;
/// and whoever began before and is still at it hears of it, and copies it again.
#[derive(Default)]
pub struct Copies {
    next: u64,
    running: Vec<Running>,
}

impl Copies {
    /// `bytes` were written, and are copied from here on.
    pub fn begin(&mut self, bytes: Stretch) -> Copying {
        for other in &mut self.running {
            if let Some(both) = other.bytes.shared(bytes) {
                other.again.push(both);
            }
        }
        let copy = self.next;
        self.next += 1;
        self.running.push(Running {
            copy,
            bytes,
            again: Vec::new(),
        });
        Copying(copy)
    }

    /// The bytes were copied. What was written meanwhile goes into `again`, and the copy goes on
    /// with it; with nothing there it is over.
    pub fn finish(&mut self, copy: Copying, again: &mut Vec<Stretch>) -> Option<Copying> {
        again.clear();
        let n = self.running.iter().position(|r| r.copy == copy.0)?;
        again.append(&mut self.running[n].again);
        if again.is_empty() {
            self.running.swap_remove(n);
            return None;
        }
        Some(copy)
    }
}

/// What a frame's memory still has to be copied of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameCopy {
    pub frame: Frame,
    pub bytes: Stretch,
}

/// The copies of the frames' memory. The engine writes a frame into one of a few heaps and says when
/// it is done with it; what is to be copied is noted then, not looked up when a thread comes to it,
/// for the heaps have turned by that time. A heap may be written for a new frame only when nothing
/// is left to be copied out of it.
#[derive(Default)]
pub struct FrameCopies {
    noted: VecDeque<FrameCopy>,
    running: Vec<FrameCopy>,
    /// The newest frame whose copies are all noted.
    whole: Frame,
}

impl FrameCopies {
    /// `frame` is written; `stretches` of it are to be copied.
    pub fn note(&mut self, frame: Frame, stretches: impl IntoIterator<Item = Stretch>) {
        let copies = stretches
            .into_iter()
            .map(|bytes| FrameCopy { frame, bytes });
        self.noted.extend(copies);
        self.whole = self.whole.max(frame);
    }

    /// The oldest copy nobody makes yet. Who takes it says [`Self::done`].
    pub fn next_oldest(&mut self) -> Option<FrameCopy> {
        let copy = self.noted.pop_front()?;
        self.running.push(copy);
        Some(copy)
    }

    /// A copy nobody makes yet out of `heap`, which is to be written anew: who waits for that makes
    /// it itself.
    pub fn next_out_of(&mut self, heap: Stretch) -> Option<FrameCopy> {
        let n = self
            .noted
            .iter()
            .position(|c| c.bytes.shared(heap).is_some())?;
        let copy = self.noted.remove(n)?;
        self.running.push(copy);
        Some(copy)
    }

    pub fn done(&mut self, copy: FrameCopy) {
        if let Some(n) = self.running.iter().position(|c| *c == copy) {
            self.running.swap_remove(n);
        }
    }

    /// Whether `heap` can be written for a new frame: nothing is left to be copied out of it.
    pub fn may_turn(&self, heap: Stretch) -> bool {
        let mut left = self.noted.iter().chain(&self.running);
        !left.any(|c| c.bytes.shared(heap).is_some())
    }

    /// The newest frame whose memory is on the card, with all before it: lists of a later one wait.
    pub fn copied(&self) -> Frame {
        let left = self.noted.iter().chain(&self.running);
        left.map(|c| Frame(c.frame.0 - 1))
            .min()
            .unwrap_or(self.whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::random::rounds;

    /// A thread that copies: the bytes it still has to read, what it read and has not written yet.
    struct Thread {
        copy: Copying,
        left: Vec<u64>,
        read: Option<(u64, u32)>,
    }

    fn bytes_of(stretches: &[Stretch]) -> Vec<u64> {
        stretches.iter().flat_map(|s| s.start..s.end).collect()
    }

    /// Rule 6: threads write, say so and copy, a byte at a time and each at its own pace; when all
    /// are done the card has the last value of each byte.
    #[test]
    fn of_copies_over_each_other_the_newest_bytes_win() {
        const BYTES: usize = 24;
        rounds(400, |random| {
            let mut copies = Copies::default();
            let (mut title, mut card) = ([0u32; BYTES], [0u32; BYTES]);
            let mut threads: Vec<Thread> = Vec::new();
            let (mut stamp, mut again) = (0, Vec::new());
            for step in 0.. {
                let writes_on = step < 300;
                if !writes_on && threads.is_empty() {
                    break;
                }
                if writes_on && threads.len() < 4 && random.once_in(4) {
                    let start = random.below(BYTES as u64);
                    let bytes = Stretch::new(start, 1 + random.below(BYTES as u64 - start));
                    stamp += 1;
                    for at in bytes.start..bytes.end {
                        title[at as usize] = stamp;
                    }
                    threads.push(Thread {
                        copy: copies.begin(bytes),
                        left: bytes_of(&[bytes]),
                        read: None,
                    });
                } else if !threads.is_empty() {
                    let n = random.index(threads.len());
                    let thread = &mut threads[n];
                    if let Some((at, value)) = thread.read.take() {
                        card[at as usize] = value;
                    } else if let Some(at) = thread.left.pop() {
                        thread.read = Some((at, title[at as usize]));
                    } else {
                        let Thread { copy, .. } = threads.swap_remove(n);
                        if let Some(copy) = copies.finish(copy, &mut again) {
                            threads.push(Thread {
                                copy,
                                left: bytes_of(&again),
                                read: None,
                            });
                        }
                    }
                }
            }
            assert_eq!(card, title);
            assert!(copies.running.is_empty());
        });
    }

    /// A thread that copies for a frame: how far it is, and what it read and has not written yet.
    struct Hand {
        copy: FrameCopy,
        at: u64,
        read: Option<u64>,
        /// It gets on once in so many turns: some threads are kept from it for long.
        pace: u64,
    }

    /// Rule 7: the engine writes frames into three heaps in turn while threads copy at their own
    /// pace; a frame the card draws finds its own bytes, never another frame's. As on the console,
    /// the engine waits until the card is through with the frame that was in a heap before; but a
    /// frame the card does nothing for (a loading screen's) is over at once, copied or not.
    #[test]
    fn a_heap_does_not_turn_over_a_copy_that_goes_on() {
        const HEAPS: u64 = 3;
        const WORDS: u64 = 8;
        rounds(300, |random| {
            let mut copies = FrameCopies::default();
            let (mut title, mut card) = (vec![0u64; 24], vec![0u64; 24]);
            let mut hands: Vec<Hand> = Vec::new();
            let paces = [1, 1, 30];
            let hand = |copy: FrameCopy, pace| Hand {
                copy,
                at: copy.bytes.start,
                read: None,
                pace,
            };
            // The frame to be written next, and the last one the card is through with; whether it
            // has work in each.
            let (mut frame, mut through) = (1, 0);
            let mut works = vec![false];
            while through < 60 {
                let heap = Stretch::new(frame % HEAPS * WORDS, WORDS);
                match random.below(4) {
                    0 if through + HEAPS >= frame => {
                        if copies.may_turn(heap) {
                            for at in heap.start..heap.end {
                                title[at as usize] = frame;
                            }
                            let middle = 1 + random.below(WORDS - 1);
                            let halves = [
                                Stretch::new(heap.start, middle),
                                Stretch::new(heap.start + middle, WORDS - middle),
                            ];
                            copies.note(Frame(frame), halves);
                            works.push(random.once_in(2));
                            frame += 1;
                        } else {
                            let pace = paces[random.index(3)];
                            hands.extend(copies.next_out_of(heap).map(|c| hand(c, pace)));
                        }
                    }
                    1 if hands.len() < 3 => {
                        let pace = paces[random.index(3)];
                        hands.extend(copies.next_oldest().map(|c| hand(c, pace)));
                    }
                    2 if !hands.is_empty() => {
                        let n = random.index(hands.len());
                        let hand = &mut hands[n];
                        if !random.once_in(hand.pace) {
                            continue;
                        }
                        if let Some(word) = hand.read.take() {
                            card[hand.at as usize] = word;
                            hand.at += 1;
                        } else if hand.at < hand.copy.bytes.end {
                            hand.read = Some(title[hand.at as usize]);
                        } else {
                            copies.done(hands.swap_remove(n).copy);
                        }
                    }
                    3 if through + 1 < frame => {
                        let next = through + 1;
                        if !works[next as usize] {
                            through = next;
                        } else if copies.copied() >= Frame(next) {
                            let heap = next % HEAPS * WORDS;
                            let found = &card[heap as usize..][..WORDS as usize];
                            assert!(found.iter().all(|&f| f == next), "{next}: {found:?}");
                            through = next;
                        }
                    }
                    _ => {}
                }
            }
        });
    }
}
