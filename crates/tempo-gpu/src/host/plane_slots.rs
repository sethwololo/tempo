//! The view slots of the depth-plane pass (`super::record_plane_pass`): a
//! slot goes back only once the list that used it has run. The plain ring
//! before this could come round over a view a list still in flight read.
//!
//! From funk-larp, `crates/larp-gpu/src/host.rs` (`PlaneSlotRing` and
//! `PlaneSlotsLease`, its commit 540a821, which names Legend 31a4125, by
//! fixafail).

use std::collections::VecDeque;

/// The pass's slots: free, and let go by a list with the submission count
/// it waits for (`super::FINISHED`).
pub(super) struct PlaneSlotRing {
    free: VecDeque<u32>,
    pending: VecDeque<(u64, u32)>,
}

impl PlaneSlotRing {
    pub(super) fn new(capacity: u32) -> Self {
        Self {
            free: (0..capacity).collect(),
            pending: VecDeque::new(),
        }
    }

    /// The slots whose submissions have finished are free again.
    fn reclaim(&mut self, finished: u64) {
        while let Some(&(fence, slot)) = self.pending.front() {
            if fence > finished {
                break;
            }
            self.pending.pop_front();
            self.free.push_back(slot);
        }
    }

    /// A free slot, if any, with `finished` submissions run.
    pub(super) fn take(&mut self, finished: u64) -> Option<u32> {
        self.reclaim(finished);
        self.free.pop_front()
    }

    /// `slots` are free once `fence` submissions have finished.
    pub(super) fn release(&mut self, slots: impl IntoIterator<Item = u32>, fence: u64) {
        self.pending
            .extend(slots.into_iter().map(|slot| (fence, slot)));
    }
}

#[cfg(test)]
mod tests {
    use super::PlaneSlotRing;

    #[test]
    fn a_slot_comes_back_only_once_its_submission_has_finished() {
        let mut ring = PlaneSlotRing::new(2);
        assert_eq!(ring.take(0), Some(0));
        assert_eq!(ring.take(0), Some(1));
        // Every slot in flight: none is handed out over a view still read.
        assert_eq!(ring.take(0), None);
        ring.release([0, 1], 5);
        assert_eq!(ring.take(4), None);
        assert_eq!(ring.take(5), Some(0));
        assert_eq!(ring.take(5), Some(1));
        assert_eq!(ring.take(9), None);
    }
}
