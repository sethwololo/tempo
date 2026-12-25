//! What stands in the view heap (docs/notes/native-renderer.md, rule 1).
//!
//! The title's programs index the heap by numbers out of the title's data, so view `n` of the engine's
//! is in slot `n` and nothing else ever is. Slots are written by many threads in no order, and an
//! answer that was right when a thread looked may be old when it writes. So nobody hands a slot what
//! it is to show: a slot is told to look again, and looks itself while nobody else can
//! ([`Views::look`]; the idea is CoinTosser's, `docs/PC_RENDER.md`, "The files' textures").

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use super::ViewSlot;

/// How the heap is shared out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeapPlan {
    /// The engine's views are in the slots below.
    pub engine: u32,
    /// The slots from there on that have one use each for a whole run: a null one, which an index
    /// that is no view's is led to, the frames' memory, and what else there is one of.
    pub fixed: u32,
    /// All slots; the last one is null.
    pub all: u32,
}

impl HeapPlan {
    /// The slot of view `n` of the engine's; `None` for a number no view of its can have.
    pub fn engine_view(&self, n: u32) -> Option<ViewSlot> {
        (n < self.engine).then_some(ViewSlot(n))
    }

    /// What an index past the heap reads.
    pub fn null(&self) -> ViewSlot {
        ViewSlot(self.all - 1)
    }

    /// The first fixed slot, which shows the frames' memory: right behind the null one that ends
    /// the engine's views, where the translated programs look for it.
    pub fn frame_memory(&self) -> ViewSlot {
        ViewSlot(self.engine + 1)
    }

    /// The slots for views of our own that come and go.
    fn own(&self) -> std::ops::Range<u32> {
        self.engine + self.fixed..self.all - 1
    }
}

/// What the engine's slots are to show. `O` names the object of a view, `V` is all else a view is
/// made from. Whether the object is still there is asked when the slot is written.
pub struct Views<O, V> {
    asked: Vec<Option<(O, V)>>,
    /// The slots that ask for each object.
    by_object: HashMap<O, HashSet<ViewSlot>>,
}

impl<O: Copy + Eq + Hash, V> Views<O, V> {
    pub fn new(plan: &HeapPlan) -> Views<O, V> {
        Views {
            asked: (0..plan.engine).map(|_| None).collect(),
            by_object: HashMap::new(),
        }
    }

    /// The engine writes view `slot`; the last word counts, and the slot is to look again. False
    /// for no slot of the engine's.
    pub fn ask(&mut self, slot: ViewSlot, view: Option<(O, V)>) -> bool {
        let Some(place) = self.asked.get_mut(slot.0 as usize) else {
            return false;
        };
        let object = view.as_ref().map(|v| v.0);
        let before = std::mem::replace(place, view).map(|v| v.0);
        if before != object {
            if let Some(before) = before
                && let Some(slots) = self.by_object.get_mut(&before)
            {
                slots.remove(&slot);
                if slots.is_empty() {
                    self.by_object.remove(&before);
                }
            }
            if let Some(object) = object {
                self.by_object.entry(object).or_default().insert(slot);
            }
        }
        true
    }

    /// The slots that ask for `object`: they are to look again when it came, moved or went.
    pub fn of(&self, object: O) -> impl Iterator<Item = ViewSlot> {
        self.by_object.get(&object).into_iter().flatten().copied()
    }

    /// What is to be written into `slot` now: the view asked for last, if `lives` finds its object
    /// there, and else null (`None`).
    pub fn look(&self, slot: ViewSlot, lives: impl Fn(O) -> bool) -> Option<&(O, V)> {
        let view = self.asked.get(slot.0 as usize)?.as_ref()?;
        lives(view.0).then_some(view)
    }
}

/// The slots for views of our own (a target the last pass reads, a list's arrays), which come back
/// when the card is through with them: whoever gives one up waits for that
/// ([`super::Leaving`]).
pub struct OwnSlots {
    next: u32,
    end: u32,
    free: Vec<ViewSlot>,
}

impl OwnSlots {
    pub fn new(plan: &HeapPlan) -> OwnSlots {
        let own = plan.own();
        OwnSlots {
            next: own.start,
            end: own.end,
            free: Vec::new(),
        }
    }

    pub fn take(&mut self) -> Option<ViewSlot> {
        if let Some(slot) = self.free.pop() {
            return Some(slot);
        }
        let slot = self.next;
        (slot < self.end).then(|| {
            self.next += 1;
            ViewSlot(slot)
        })
    }

    pub fn give_back(&mut self, slot: ViewSlot) {
        debug_assert!(!self.free.contains(&slot), "{slot} was given back twice");
        self.free.push(slot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::handle::Slots;
    use crate::core::random::rounds;

    const PLAN: HeapPlan = HeapPlan {
        engine: 12,
        fixed: 3,
        all: 30,
    };

    /// Rule 1: objects and views come and go in any order, and threads write slots late and in any
    /// order; once the slots that were told to look have looked, slot `n` shows view `n` as the
    /// engine wrote it last, or nothing where its object is gone.
    #[test]
    fn view_n_is_in_slot_n_whatever_the_order() {
        rounds(300, |random| {
            let mut objects = Slots::default();
            let mut handles = Vec::new();
            let mut views = Views::new(&PLAN);
            // What the card's heap shows, and the slots that were told to look again.
            let mut heap = vec![None; PLAN.engine as usize];
            let mut told: Vec<ViewSlot> = Vec::new();
            let mut asked = vec![None; PLAN.engine as usize];
            for number in 0..300u32 {
                match random.below(5) {
                    0 => handles.push(objects.insert(number)),
                    1 if !handles.is_empty() => {
                        let object = handles[random.index(handles.len())];
                        objects.remove(object);
                        told.extend(views.of(object));
                    }
                    2 | 3 if !handles.is_empty() => {
                        let n = random.below(u64::from(PLAN.engine)) as u32;
                        let slot = PLAN.engine_view(n).expect("a view of the engine's");
                        assert_eq!(slot, ViewSlot(n));
                        let object = handles[random.index(handles.len())];
                        let view = (!random.once_in(6)).then_some((object, number));
                        assert!(views.ask(slot, view));
                        asked[n as usize] = view;
                        told.push(slot);
                    }
                    _ if !told.is_empty() => {
                        let slot = told.swap_remove(random.index(told.len()));
                        let view = views.look(slot, |o| objects.get(o).is_some());
                        heap[slot.0 as usize] = view.copied();
                    }
                    _ => {}
                }
            }
            for slot in told {
                let view = views.look(slot, |o| objects.get(o).is_some());
                heap[slot.0 as usize] = view.copied();
            }
            for (n, shown) in heap.iter().enumerate() {
                let lives = asked[n].filter(|v| objects.get(v.0).is_some());
                assert_eq!(*shown, lives, "slot {n}");
            }
        });
    }

    #[test]
    fn a_number_that_is_no_view_has_no_slot() {
        let mut views = Views::new(&PLAN);
        assert_eq!(PLAN.engine_view(12), None);
        assert_eq!(PLAN.engine_view(u32::MAX), None);
        assert!(!views.ask(ViewSlot(12), Some((0, ()))));
        assert_eq!(views.look(ViewSlot(12), |_| true), None);
        assert_eq!(PLAN.null(), ViewSlot(29));
    }

    #[test]
    fn our_own_slots_lie_behind_the_engines_and_before_the_null_one() {
        rounds(50, |random| {
            let mut own = OwnSlots::new(&PLAN);
            let mut taken = HashSet::new();
            for _ in 0..200 {
                if random.below(3) > 0 {
                    match own.take() {
                        Some(slot) => {
                            assert!((15..29).contains(&slot.0) && taken.insert(slot));
                        }
                        None => assert_eq!(taken.len(), 14),
                    }
                } else if let Some(&slot) = taken.iter().min_by_key(|s| s.0) {
                    taken.remove(&slot);
                    own.give_back(slot);
                }
            }
        });
    }
}
