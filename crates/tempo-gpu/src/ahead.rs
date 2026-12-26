//! A pipeline's data asked for ahead of its bind (`TEMPO_PIPES_AHEAD=0` turns it off).
//!
//! A bind reads some forty cache lines of its pipeline (`HostPipeline`, its stages, their
//! translations' and plans' lists, each an allocation of its own), found one through another from
//! the title's pipeline object. A frame binds some two thousand pipelines, each once or twice, so
//! the lines are seldom in the processor's own cache, and the bind stood at them one after
//! another. The notes a translating thread runs (`crate::defer`) say which pipelines come: at each
//! pipeline set, the next [`STEPS`] sets each go one step on, a step reading only what the step
//! before asked for, so that no step waits.

use std::sync::OnceLock;

use crate::defer::{Note, Notes};
use crate::object::This;

/// The steps from the title's pipeline object to the lines of its bind.
const STEPS: usize = 4;

/// Read at each run of notes, so that `TEMPO_AB` can alternate it.
#[inline]
fn on() -> bool {
    tempo_switch::flag!("TEMPO_PIPES_AHEAD", on)
}

/// Asks the processor for the line at `at`: nothing is read, and an address that is no memory is
/// ignored.
#[inline]
pub(crate) fn ask(at: usize) {
    use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
    // SAFETY: a prefetch reads nothing and faults at no address.
    unsafe { _mm_prefetch::<_MM_HINT_T0>(at as *const i8) };
}

/// The lines of one pipeline's bind, found at its first look: their addresses. The pipeline
/// neither moves nor changes once made.
#[derive(Default)]
pub(crate) struct Lines(OnceLock<Box<[usize]>>);

const LINE: usize = 64;

/// The most lines asked for a pipeline.
const MOST: usize = 64;

/// Lines gathered, each once.
#[derive(Default)]
pub(crate) struct Gather(Vec<usize>);

impl Gather {
    /// The lines `bytes` bytes at `at` lie on.
    pub(crate) fn bytes(&mut self, at: usize, bytes: usize) {
        if bytes == 0 {
            return;
        }
        for line in at / LINE..=(at + bytes - 1) / LINE {
            let line = line * LINE;
            if self.0.len() < MOST && !self.0.contains(&line) {
                self.0.push(line);
            }
        }
    }

    /// Those `value` itself lies on.
    pub(crate) fn of<T: ?Sized>(&mut self, value: &T) {
        self.bytes(
            std::ptr::from_ref(value).cast::<u8>() as usize,
            size_of_val(value),
        );
    }
}

impl Lines {
    pub(crate) fn get(&self, gather: impl FnOnce(&mut Gather)) -> &[usize] {
        self.0.get_or_init(|| {
            let mut lines = Gather::default();
            gather(&mut lines);
            lines.0.into_boxed_slice()
        })
    }
}

/// A run of notes' look ahead.
pub(crate) struct Ahead {
    /// The note the next look for a pipeline set begins at (past the notes: none is left, or off).
    next: usize,
    /// The title pipelines of the next sets, nearest first (0: none).
    sets: [usize; STEPS],
    /// The draws' tables were found on the title's thread: a draw reads its pipeline's plan
    /// (`crate::native::plan`), which is asked for with the tables, and little of the pipeline.
    planned: bool,
}

impl Ahead {
    /// At the begin of a run of `n`.
    pub(crate) fn new(n: &Notes) -> Ahead {
        let mut ahead = Ahead {
            next: if on() { 0 } else { usize::MAX },
            sets: [0; STEPS],
            planned: n.native.any(),
        };
        if ahead.next == 0 {
            // (The run's first sets take their steps with less room between them.)
            for _ in 0..STEPS {
                ahead.set(n);
            }
        }
        ahead
    }

    /// A pipeline set is run: the next ones go a step on.
    #[inline]
    pub(crate) fn set(&mut self, n: &Notes) {
        if self.next == usize::MAX {
            return;
        }
        self.sets.rotate_left(1);
        self.sets[STEPS - 1] = 0;
        while let Some(note) = n.notes.get(self.next) {
            self.next += 1;
            if let Note::Pipeline(p) = *note {
                self.sets[STEPS - 1] = p;
                break;
            }
        }
        // (Nearest last: it reads what is there longest.)
        for (step, &p) in self.sets.iter().rev().enumerate() {
            if p != 0 {
                crate::pipeline::ahead(p as This, step, self.planned);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_gathered_once_each() {
        let mut lines = Gather::default();
        lines.bytes(LINE * 10 + 60, 8);
        lines.bytes(LINE * 11, 1);
        lines.bytes(LINE * 20, 0);
        assert_eq!(lines.0, [LINE * 10, LINE * 11]);
        lines.bytes(LINE * 100, LINE * MOST * 2);
        assert_eq!(lines.0.len(), MOST);
    }
}
