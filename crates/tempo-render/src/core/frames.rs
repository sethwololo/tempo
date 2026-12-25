//! When something the card may still use can go (docs/notes/native-renderer.md, rule 3).
//!
//! A count of the engine's frames alone does not say it: a list may be recorded through several of
//! them, and is handed over later still. So every list is known from its beginning, and a frame is
//! over when each list begun in it, or before it, was handed over and the card is through with it.

use std::collections::VecDeque;

/// A frame of the engine's, counted from 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Frame(pub u64);

/// A point in a queue's work: everything submitted up to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ticket(pub u64);

impl Ticket {
    /// What the queues of a lost card have passed: everything, for nothing is done any more.
    pub const LOST: Ticket = Ticket(u64::MAX);
}

/// One of the renderer's queues.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct QueueId(pub u8);

/// A list between its beginning and the card's end of it.
#[derive(Debug, PartialEq, Eq)]
pub struct ListId(u64);

struct Unfinished {
    list: u64,
    began: Frame,
    /// Where it was handed over, once it was.
    handed: Option<(QueueId, Ticket)>,
}

/// The frame that is being made, and the lists the card is not through with.
pub struct Frames {
    now: Frame,
    next_list: u64,
    /// In the order they began.
    lists: VecDeque<Unfinished>,
}

impl Default for Frames {
    fn default() -> Self {
        Frames {
            now: Frame(1),
            next_list: 0,
            lists: VecDeque::new(),
        }
    }
}

impl Frames {
    pub fn now(&self) -> Frame {
        self.now
    }

    /// The engine is through with making a frame; the next one begins.
    pub fn turn(&mut self) -> Frame {
        self.now.0 += 1;
        self.now
    }

    /// A list begins, and may use from here on all there is.
    pub fn begin(&mut self) -> ListId {
        let list = self.next_list;
        self.next_list += 1;
        self.lists.push_back(Unfinished {
            list,
            began: self.now,
            handed: None,
        });
        ListId(list)
    }

    /// The list was handed over to `queue`, which passes `ticket` when it is through with it.
    pub fn handed_over(&mut self, list: ListId, queue: QueueId, ticket: Ticket) {
        if let Some(u) = self.lists.iter_mut().find(|u| u.list == list.0) {
            u.handed = Some((queue, ticket));
        }
    }

    /// The list will never be handed over.
    pub fn dropped(&mut self, list: ListId) {
        self.lists.retain(|u| u.list != list.0);
    }

    /// The newest frame that is over, with all before it: nothing given up in them is used any
    /// more. `passed` says how far a queue is. `Frame(0)` while there is none.
    pub fn over(&mut self, passed: impl Fn(QueueId) -> Ticket) -> Frame {
        self.lists.retain(|u| match u.handed {
            Some((queue, ticket)) => passed(queue) < ticket,
            None => true,
        });
        // (Lists begin in the order of the frames, so the first one left is of the oldest.)
        let held = self.lists.front().map_or(self.now, |u| u.began);
        Frame(held.0 - 1)
    }

    /// Lists begun and not handed over, and the frame the oldest of them began in: for the log,
    /// where memory stays because of a list that does not end.
    pub fn open(&self) -> (usize, Option<Frame>) {
        let mut open = self.lists.iter().filter(|u| u.handed.is_none());
        let first = open.next().map(|u| u.began);
        (usize::from(first.is_some()) + open.count(), first)
    }
}

/// Things that were given up, until the frames that may use them are over.
pub struct Leaving<T> {
    /// By the frame each was given up in, which only rises.
    things: VecDeque<(Frame, T)>,
}

impl<T> Default for Leaving<T> {
    fn default() -> Self {
        Leaving {
            things: VecDeque::new(),
        }
    }
}

impl<T> Leaving<T> {
    /// `thing` was given up in frame `now`: no list begun after `now` uses it.
    pub fn push(&mut self, now: Frame, thing: T) {
        let last = self.things.back().map_or(Frame(0), |t| t.0);
        self.things.push_back((now.max(last), thing));
    }

    /// The next thing whose frames are over.
    pub fn pop(&mut self, over: Frame) -> Option<T> {
        let ready = self.things.front().is_some_and(|t| t.0 <= over);
        ready
            .then(|| self.things.pop_front())
            .flatten()
            .map(|t| t.1)
    }

    pub fn len(&self) -> usize {
        self.things.len()
    }

    pub fn is_empty(&self) -> bool {
        self.things.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::random::{Random, rounds};

    /// A list of the test's: what it may use is all that lived at some time while it was open.
    struct List {
        id: Option<ListId>,
        uses: Vec<u32>,
        ticket: Option<(QueueId, Ticket)>,
    }

    /// Two queues the card works through at its own pace.
    #[derive(Default)]
    struct Card {
        given: [u64; 2],
        passed: [u64; 2],
    }

    impl Card {
        fn step(&mut self, random: &mut Random) {
            let q = random.index(2);
            self.passed[q] += random.below(self.given[q] - self.passed[q] + 1);
        }

        fn passed(&self, queue: QueueId) -> Ticket {
            Ticket(self.passed[usize::from(queue.0)])
        }

        fn is_through(&self, list: &List) -> bool {
            list.ticket.is_some_and(|(q, t)| self.passed(q) >= t)
        }
    }

    /// Rule 3: a thing goes only when no list that could use it is left, however long a list is
    /// open and in whatever order the queues work; and in the end everything goes.
    #[test]
    fn nothing_goes_before_the_card_is_through_with_the_last_list_that_could_use_it() {
        rounds(200, |random| {
            let (mut frames, mut leaving) = (Frames::default(), Leaving::default());
            let mut card = Card::default();
            let mut lists: Vec<List> = Vec::new();
            let (mut living, mut made): (Vec<u32>, u32) = (Vec::new(), 0);
            for _ in 0..400 {
                match random.below(7) {
                    0 => {
                        made += 1;
                        living.push(made);
                        // (a list that is open can use what is made meanwhile)
                        for list in lists.iter_mut().filter(|l| l.ticket.is_none()) {
                            list.uses.push(made);
                        }
                    }
                    1 if !living.is_empty() => {
                        let thing = living.swap_remove(random.index(living.len()));
                        leaving.push(frames.now(), thing);
                    }
                    2 => lists.push(List {
                        id: Some(frames.begin()),
                        uses: living.clone(),
                        ticket: None,
                    }),
                    3 | 4 => {
                        let mut open: Vec<_> =
                            lists.iter_mut().filter(|l| l.ticket.is_none()).collect();
                        if open.is_empty() {
                            continue;
                        }
                        let n = random.index(open.len());
                        let list = &mut open[n];
                        let id = list.id.take().expect("an open list");
                        if random.once_in(8) {
                            frames.dropped(id);
                            // (no queue will ever run it)
                            list.ticket = Some((QueueId(0), Ticket(0)));
                        } else {
                            let q = random.index(2);
                            card.given[q] += 1;
                            let at = (QueueId(q as u8), Ticket(card.given[q]));
                            frames.handed_over(id, at.0, at.1);
                            list.ticket = Some(at);
                        }
                    }
                    5 => {
                        frames.turn();
                    }
                    _ => card.step(random),
                }
                let over = frames.over(|q| card.passed(q));
                assert!(over < frames.now());
                while let Some(thing) = leaving.pop(over) {
                    let used = lists
                        .iter()
                        .any(|l| !card.is_through(l) && l.uses.contains(&thing));
                    assert!(!used, "{thing} went while a list could use it");
                }
            }
            for id in lists.iter_mut().filter_map(|l| l.id.take()) {
                frames.dropped(id);
            }
            card.passed = card.given;
            frames.turn();
            let over = frames.over(|q| card.passed(q));
            while leaving.pop(over).is_some() {}
            assert!(leaving.is_empty());
            assert_eq!(frames.open(), (0, None));
        });
    }

    #[test]
    fn a_list_that_does_not_end_is_named() {
        let mut frames = Frames::default();
        frames.turn();
        let slow = frames.begin();
        frames.turn();
        let quick = frames.begin();
        frames.handed_over(quick, QueueId(0), Ticket(1));
        frames.turn();
        assert_eq!(frames.over(|_| Ticket(1)), Frame(1));
        assert_eq!(frames.open(), (1, Some(Frame(2))));
        frames.handed_over(slow, QueueId(0), Ticket(2));
        assert_eq!(frames.over(|_| Ticket(2)), Frame(3));
    }
}
