//! Counters that many threads add to at every draw, view or record, for the
//! reports. Each thread adds in a lane of its own, on lines no other thread
//! writes, with a plain load and store; a report sums the lanes.
//!
//! One word all threads add to costs each of them the line's way from the
//! processor that had it, and a locked add waits for the thread's stores
//! before it even when nobody else has the line. Sampled 2026-12-24 in a
//! standing city scene (6 cores): 1.5 to 2 ms of processor time a frame went
//! into the locked adds of counters like these.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

/// Lanes of a set of counters. The last is shared by the threads that came
/// after the others were given, and is added to with a locked add.
const LANES: usize = 64;
const SHARED: usize = LANES - 1;

/// One thread's counts, on lines of its own (two, against the processor
/// fetching lines in pairs).
#[repr(align(128))]
struct Lane<const N: usize>([AtomicU64; N]);

/// `N` counters ([`Counters::add`]), read at a report ([`Counters::take`]:
/// by one thread at a time; [`Counters::get`]).
pub(crate) struct Counters<const N: usize> {
    lanes: [Lane<N>; LANES],
    /// What the takes so far have given.
    taken: [AtomicU64; N],
}

impl<const N: usize> Counters<N> {
    pub(crate) const fn new() -> Self {
        Self {
            lanes: [const { Lane([const { AtomicU64::new(0) }; N]) }; LANES],
            taken: [const { AtomicU64::new(0) }; N],
        }
    }

    #[inline]
    pub(crate) fn add(&self, i: usize, by: u64) {
        let lane = lane();
        let count = &self.lanes[lane].0[i];
        if lane == SHARED {
            count.fetch_add(by, Relaxed);
        } else {
            // (This thread alone writes it.)
            count.store(count.load(Relaxed).wrapping_add(by), Relaxed);
        }
    }

    /// Counter `i` since the start.
    pub(crate) fn get(&self, i: usize) -> u64 {
        let counts = self.lanes.iter().map(|l| l.0[i].load(Relaxed));
        counts.fold(0, u64::wrapping_add)
    }

    /// Counter `i` since the last take.
    pub(crate) fn take(&self, i: usize) -> u64 {
        let now = self.get(i);
        now.wrapping_sub(self.taken[i].swap(now, Relaxed))
    }
}

/// The calling thread's lane: given at its first add, in turn.
#[inline]
fn lane() -> usize {
    thread_local! {
        static LANE: Cell<usize> = const { Cell::new(usize::MAX) };
    }
    LANE.with(|l| match l.get() {
        usize::MAX => given(l),
        lane => lane,
    })
}

#[cold]
fn given(mine: &Cell<usize>) -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let lane = NEXT.fetch_add(1, Relaxed).min(SHARED);
    mine.set(lane);
    lane
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanes_sum() {
        static C: Counters<2> = Counters::new();
        // (More threads than there are lanes: the last of them share one.)
        std::thread::scope(|s| {
            for _ in 0..LANES + 20 {
                s.spawn(|| {
                    for _ in 0..1000 {
                        C.add(1, 2);
                    }
                });
            }
        });
        let all = (LANES as u64 + 20) * 2000;
        assert_eq!((C.get(0), C.get(1)), (0, all));
        assert_eq!((C.take(1), C.take(1)), (all, 0));
        C.add(1, 5);
        assert_eq!((C.take(1), C.get(1)), (5, all + 5));
    }
}
