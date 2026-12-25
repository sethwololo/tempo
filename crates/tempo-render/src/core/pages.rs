//! The memory of the frames: constants, tables and what else is written for one list
//! (docs/notes/native-renderer.md, rule 5).
//!
//! One stretch of memory both processors see is dealt out in pages, so a recorder comes to it (all
//! of them share it) once for some hundred draws. A page is written for one list alone, and comes
//! back when that list was handed over and the frame it happened in is over: until then other lists
//! of the frame may read what is in it. In whatever order that is: a list that never ends keeps the
//! pages it writes, and no hole in the memory keeps others from the rest.

/// What D3D12 asks of constants (`D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT`).
pub const GRAIN: u64 = 256;

/// What a list takes at a time: enough for some hundred draws.
pub const PAGE: u64 = 64 << 10;

/// Pages that lie behind each other, taken and given back as one. (No copy can be made of it: it
/// would be given back twice.)
#[derive(Debug, PartialEq, Eq)]
pub struct Run {
    first: usize,
    count: usize,
}

impl Run {
    pub fn at(&self) -> u64 {
        self.first as u64 * PAGE
    }

    pub fn bytes(&self) -> u64 {
        self.count as u64 * PAGE
    }
}

/// Which pages of the frames' memory are in use.
pub struct Pages {
    taken: Vec<bool>,
    /// Where the next search begins, behind the last run: the memory is gone through in a circle, so
    /// a search finds what came back longest ago, and finds it at once.
    next: usize,
    used: usize,
    most: usize,
}

impl Pages {
    pub fn new(bytes: u64) -> Pages {
        Pages {
            taken: vec![false; (bytes / PAGE) as usize],
            next: 0,
            used: 0,
            most: 0,
        }
    }

    /// Pages for `bytes` in one piece; `None` where so many are not free behind each other.
    pub fn take(&mut self, bytes: u64) -> Option<Run> {
        let count = usize::try_from(bytes.div_ceil(PAGE)).ok()?.max(1);
        if count > self.taken.len() - self.used {
            return None;
        }
        let first = self
            .free(count, self.next..self.taken.len())
            .or_else(|| self.free(count, 0..self.taken.len()))?;
        self.taken[first..first + count].fill(true);
        self.next = first + count;
        self.used += count;
        self.most = self.most.max(self.used);
        Some(Run { first, count })
    }

    /// The first `count` free pages behind each other among those in `range`.
    fn free(&self, count: usize, range: std::ops::Range<usize>) -> Option<usize> {
        let mut first = range.start;
        for page in range {
            if self.taken[page] {
                first = page + 1;
            } else if page + 1 - first == count {
                return Some(first);
            }
        }
        None
    }

    pub fn give_back(&mut self, run: Run) {
        let pages = &mut self.taken[run.first..run.first + run.count];
        debug_assert!(pages.iter().all(|&taken| taken));
        pages.fill(false);
        self.used -= run.count;
    }

    pub fn bytes(&self) -> u64 {
        self.taken.len() as u64 * PAGE
    }

    /// The most that was in use at once.
    pub fn most(&self) -> u64 {
        self.most as u64 * PAGE
    }
}

/// The memory of one list, dealt out from the beginning of its last page on without asking anybody.
#[derive(Debug, Default)]
pub struct ListMemory {
    at: u64,
    end: u64,
    runs: Vec<Run>,
}

impl ListMemory {
    /// Where `bytes` in one piece may be written, beginning on a multiple of `align` (a power of
    /// two); `None` where the list's page has no such place left.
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

    /// The list goes on in this run; what was left of its last page stays unused.
    pub fn go_on_in(&mut self, run: Run) {
        (self.at, self.end) = (run.at(), run.at() + run.bytes());
        self.runs.push(run);
    }

    /// The list keeps this run beside the page it goes on in, for one piece that fills it.
    pub fn keep(&mut self, run: Run) {
        self.runs.push(run);
    }

    /// Nothing is written for the list any more: all that it had.
    pub fn give_back(self) -> impl Iterator<Item = Run> {
        self.runs.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::random::rounds;

    /// Rule 5: what is handed out begins where it was asked to, lies inside the memory and over
    /// nothing that is in use, in whatever order lists end; and all of it comes back.
    #[test]
    fn the_frames_memory_hands_out_nothing_that_is_in_use() {
        rounds(200, |random| {
            let count = 1 + random.below(40);
            let mut pages = Pages::new(count * PAGE + random.below(PAGE));
            assert_eq!(pages.bytes(), count * PAGE);
            // Lists, each with the pieces it was given: from, to.
            let mut lists: Vec<(ListMemory, Vec<(u64, u64)>)> = Vec::new();
            for _ in 0..400 {
                match random.below(12) {
                    0 | 1 => lists.push(Default::default()),
                    2 | 3 if !lists.is_empty() => {
                        let n = random.index(lists.len());
                        let (memory, _) = lists.swap_remove(n);
                        memory.give_back().for_each(|run| pages.give_back(run));
                    }
                    _ if !lists.is_empty() => {
                        let n = random.index(lists.len());
                        let align = [4, 16, GRAIN][random.index(3)];
                        let most = [300, PAGE, 3 * PAGE][random.index(3)];
                        let bytes = 1 + random.below(most);
                        let memory = &mut lists[n].0;
                        let at = memory.take(bytes, align).or_else(|| {
                            memory.go_on_in(pages.take(bytes)?);
                            memory.take(bytes, align)
                        });
                        let Some(at) = at else { continue };
                        let end = at + bytes;
                        assert!(at.is_multiple_of(align) && end <= pages.bytes());
                        let over = |&(from, to): &(u64, u64)| at < to && from < end;
                        assert!(!lists.iter().any(|l| l.1.iter().any(over)));
                        lists[n].1.push((at, end));
                    }
                    _ => {}
                }
            }
            for (memory, _) in lists {
                memory.give_back().for_each(|run| pages.give_back(run));
            }
            let all = pages.take(count * PAGE).expect("nothing stays behind");
            assert_eq!((all.at(), all.bytes()), (0, count * PAGE));
        });
    }

    /// A list that never ends keeps its own pages, and the others go on with the rest.
    #[test]
    fn a_list_that_does_not_end_keeps_only_its_own() {
        let mut pages = Pages::new(4 * PAGE);
        let kept = pages.take(1).expect("a page");
        for _ in 0..100 {
            let mut others: Vec<_> = (0..3).map(|_| pages.take(PAGE).expect("room")).collect();
            assert_eq!(pages.take(1), None);
            assert!(!others.contains(&kept));
            others.drain(..).for_each(|run| pages.give_back(run));
        }
        assert_eq!(pages.most(), 4 * PAGE);
    }
}
