//! The words of a table's list found where the title fills the table (`TEMPO_FILL_WORDS=0` turns
//! it off).
//!
//! The title fills a transient table on its own thread, by copying a 32-byte record per entry,
//! and binds it in the same call. Its list (`crate::draw`'s `Built`) is built later, by a
//! translating thread (`crate::defer`), which reads every record again, from another processor's
//! caches, to find the word it stands for. Here the title's thread finds the words right after
//! the fill, while the records lie in its own cache, and writes them down with the bind
//! ([`find`], `crate::defer`'s `Notes::give`), one a slot of the table: a bytes' or constants'
//! place in the heap view, a staged view's slot, the null slot, or [`ASK`] for an entry that is
//! found from its record as before (a view not made yet, constants outside the fed heap).
//!
//! The words of a persistent table are found once for all the lists that read it
//! (`crate::tablefill::shared_words`), by the first that does.
//!
//! What a word names stands when it is used:
//! - a place in the heap view stands for the run (`HostHeap::heap_view`);
//! - a staged slot shows the same view while a list live since before the look is live
//!   (`crate::descriptor::stage`, "The order of lists"): the notes are such a list from their
//!   first given table on, and the state that runs them takes their place in that order over
//!   (`crate::draw`'s `State::adopt`);
//! - a slot is the one its record gives now while no staged view moved (`stage::moved`): the
//!   count is written down before the words, and words written down under another count are not
//!   used.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::descriptor::stage;

/// A place in the heap view, in the bits below [`BYTES`], in units of 16 bytes.
pub(crate) const PLACE: u32 = 1 << 31;
/// With [`PLACE`]: of a buffer view's bytes (else of a constant view's constants).
pub(crate) const BYTES: u32 = 1 << 30;
/// The null slot, and that of a slot of the table the layout does not name.
pub(crate) const NULL: u32 = 1 << 30;
/// The null constant view.
pub(crate) const NULL_CONSTANTS: u32 = 1 << 29;
/// The entry is found from its record; in the bits below, its class in the layout
/// (`crate::tablefill::SRV` and the others, [`class`]).
pub(crate) const ASK: u32 = NULL | NULL_CONSTANTS;
/// With a staged slot (in the bits below): it shows a texture.
pub(crate) const TEXTURE: u32 = 1 << 28;
/// With a staged slot: the layout names it among its unordered access views (else its shader
/// resource views).
pub(crate) const UAV: u32 = 1 << 27;
/// With a staged slot, of [`told`]'s words alone: a graphics list that reads it has only to name it
/// (`stage::Quick::plain`).
pub(crate) const PLAIN: u32 = 1 << 26;
/// The same, and it has to note the slot besides (`stage::Quick::noted`), or the buffer object
/// (`stage::object`).
pub(crate) const NOTED: u32 = 1 << 25;
/// The slot's bits.
pub(crate) const SLOT: u32 = NOTED - 1;

/// Whether `word` says to find the entry from its record.
#[inline(always)]
pub(crate) fn asks(word: u32) -> bool {
    word & (PLACE | ASK) == ASK
}

/// Whether `word` names a staged slot.
#[inline(always)]
pub(crate) fn is_staged(word: u32) -> bool {
    word < NULL_CONSTANTS
}

/// Whether `word` names a buffer view's bytes by their place.
#[inline(always)]
pub(crate) fn names_bytes(word: u32) -> bool {
    word & (PLACE | BYTES) == PLACE | BYTES
}

/// The class in the layout of an entry whose word [`asks`].
pub(crate) fn class(word: u32) -> u32 {
    word & 3
}

/// The word of the staged slot `index`, an entry of `class`; [`ASK`] of what no word tells.
#[inline(always)]
pub(crate) fn staged(index: u32, texture: bool, class: u32) -> u32 {
    if index > SLOT || class == crate::tablefill::CBV {
        return ASK | class;
    }
    index
        | if texture { TEXTURE } else { 0 }
        | if class == crate::tablefill::UAV {
            UAV
        } else {
            0
        }
}

/// Whether the title's threads write the words down (read at each use, so that `TEMPO_AB` can
/// alternate it).
#[inline]
pub(crate) fn on() -> bool {
    !cfg!(feature = "diagnostics") && tempo_switch::flag!("TEMPO_FILL_WORDS", on)
}

/// `TEMPO_FILL_WORDS_CHECK=1`: each given word is compared with the word a build finds.
#[inline]
pub(crate) fn check() -> bool {
    tempo_switch::flag!("TEMPO_FILL_WORDS_CHECK")
}

/// The words of the table at `table`, which the calling thread has just filled as `layout` lays
/// it out, put at the end of `out`: the table's size in slots, the count of staged views moved
/// they were found under ([`stage::moved`]), then a word per slot. Their place in `out`, plus one;
/// 0 for a layout not read here. The caller is live in the order of lists (`stage::Live`).
///
/// It runs on the title's thread at every fill, some tens of thousands of entries a frame: past
/// the table and its layout, which that thread's cache holds, an entry reads its view's key
/// alone (`stage::quick`). A view's use is noted where a list takes its slot (`stage::taken_at`).
#[inline]
pub(crate) fn find(out: &mut Vec<u32>, table: u64, layout: u64) -> u32 {
    let Some(layout) = crate::tablefill::Layout::transient(layout) else {
        return 0;
    };
    let at = out.len();
    // (Before any slot is loaded.)
    let moved = stage::moved() as u32;
    out.extend([layout.count, moved]);
    let fed = fed();
    put(out, table, &layout, |at, class| {
        word(crate::descriptor::filled_record(at), fed, class).0
    });
    at as u32 + 1
}

/// The words of the table at `table`, a word per slot, put at the end of `out`: `word` of the
/// record's address and class for each entry `layout` names, [`NULL`] for the other slots. An entry
/// the layout names past the table's size is left out (as `crate::tablefill::entries` does).
#[inline]
pub(crate) fn put(
    out: &mut Vec<u32>,
    table: u64,
    layout: &crate::tablefill::Layout,
    word: impl Fn(u64, u32) -> u32,
) {
    let from = out.len();
    out.resize(from + layout.count as usize, NULL);
    let words = &mut out[from..];
    for (class, entries) in layout.runs() {
        for &entry in entries {
            let k = crate::tablefill::index(entry);
            if let Some(at) = words.get_mut(k as usize) {
                *at = word(table + u64::from(k) * 32, class);
            }
        }
    }
}

/// The words given at place `given` (as [`find`] returned it) of `words`: the low half of the
/// count they were found under, and the words.
pub(crate) fn given(words: &[u32], given: u32) -> Option<(u32, &[u32])> {
    let at = given.checked_sub(1)? as usize;
    let n = *words.get(at)? as usize;
    Some((*words.get(at + 1)?, words.get(at + 2..at + 2 + n)?))
}

/// What the heap view shows, for [`word`]: its start and length.
#[inline]
pub(crate) fn fed() -> (u64, u64) {
    crate::descriptor::host::fed_view().unwrap_or((0, 0))
}

/// The word of an entry of `class` whose record is `record`, and whether another list may take it
/// while no staged view moves: not that of a view of per-frame memory
/// (`crate::descriptor::stage::Quick::carried`).
#[inline(always)]
pub(crate) fn word(record: crate::descriptor::Filled, fed: (u64, u64), class: u32) -> (u32, bool) {
    let (word, any) = told(record, fed, class);
    let told = if is_staged(word) { PLAIN | NOTED } else { 0 };
    (word & !told, any)
}

/// As [`word`], with [`PLAIN`] or [`NOTED`] of a staged view that is: the caller sees to it that the view is told
/// of the use (`stage::word_used`).
#[inline(always)]
pub(crate) fn told(record: crate::descriptor::Filled, fed: (u64, u64), class: u32) -> (u32, bool) {
    use crate::descriptor::Filled;
    let word = match record {
        Filled::Nothing => NULL,
        Filled::Constants(address, size) => constants(fed, address, size, class),
        Filled::View(r) => {
            if let Some((address, len)) = stage::carried_bytes(&r) {
                let word = place(fed, address, len)
                    .filter(|_| class == crate::tablefill::SRV)
                    .map_or(ASK | class, |units| PLACE | BYTES | units);
                return (word, true);
            }
            return stage::quick(&r).map_or((ASK | class, true), |q| (kept(q, class), !q.carried));
        }
    };
    (word, true)
}

#[inline(always)]
fn constants(fed: (u64, u64), address: u64, size: u32, class: u32) -> u32 {
    if address == 0 || size == 0 {
        NULL_CONSTANTS
    } else {
        place(fed, address, size).map_or(ASK | class, |units| PLACE | units)
    }
}

/// [`told`]'s word of a view that has a staged slot.
#[inline(always)]
fn kept(q: stage::Quick, class: u32) -> u32 {
    let word = staged(q.index, q.texture, class);
    let mut told = if q.plain { PLAIN } else { 0 };
    told |= if q.noted { NOTED } else { 0 };
    if class != crate::tablefill::SRV || !is_staged(word) {
        told = 0;
    }
    word | told
}

/// [`told`]'s word of the record at `handle`, which another thread may write now: by the record's
/// first 16 bytes, one load, where those say all of it.
#[inline(always)]
pub(crate) fn shared(handle: u64, fed: (u64, u64), class: u32) -> u32 {
    use crate::descriptor::{Head, head};
    match head(handle) {
        Head::Nothing => NULL,
        Head::Constants(address, size) => constants(fed, address, size, class),
        Head::View(i, generation) => {
            stage::of_entry(i, generation).map_or(ASK | class, |q| kept(q, class))
        }
        Head::More => told(crate::descriptor::shared_record(handle), fed, class).0,
    }
}

/// The title address the given word `word`, a [`PLACE`], names.
pub(crate) fn address(word: u32) -> u64 {
    crate::descriptor::host::fed_view().map_or(0, |(start, _)| start)
        + u64::from(word & (BYTES - 1)) * 16
}

/// Where `size` bytes at `address` lie in the heap view, which shows the title range `fed` (its
/// start and length), if they do.
#[inline(always)]
fn place((start, len): (u64, u64), address: u64, size: u32) -> Option<u32> {
    let at = address.wrapping_sub(start);
    (at < len && u64::from(size) <= len - at && at.is_multiple_of(16))
        .then_some((at / 16) as u32)
        .filter(|&units| units < BYTES)
}

/// What became of the given words, since the last report.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum N {
    /// Tables built with given words, and their entries.
    Tables,
    Entries,
    /// Of those entries: carried from the list before, answered by the word alone, by the word
    /// at the list's first use of its slot (the view taken by the slot), and found from the
    /// record because the word asks for it.
    Carried,
    Answered,
    First,
    Asked,
    /// Tables whose words were not used: found under another count of moved views, or another
    /// shape than the layout's.
    Moved,
    Shape,
    /// The check's: words compared, those a build finds another, and those it finds another after
    /// a staged view moved since the word was used (either names the same view).
    Compared,
    Different,
    MovedSince,
    /// Persistent tables whose words were found anew (`crate::tablefill::shared_words`).
    Shared,
}
const COUNTS: usize = N::Shared as usize + 1;
static TOTAL: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

pub(crate) fn add(n: N, by: u64) {
    if by != 0 {
        TOTAL[n as usize].fetch_add(by, Relaxed);
    }
}

/// Behind the report of the card's time (`TEMPO_CARD_TIMES`), over `frames` frames.
pub(crate) fn report(frames: f64) {
    let v: [f64; COUNTS] =
        std::array::from_fn(|i| TOTAL[i].swap(0, Relaxed) as f64 / frames.max(1.0));
    if v.iter().all(|&n| n == 0.0) {
        return;
    }
    let at = |n: N| v[n as usize];
    tracing::info!(
        "words given at the title's fills (TEMPO_FILL_WORDS), per frame: {:.0} tables built with them, {:.0} entries: \
         {:.0} as in the list before, {:.0} by the word alone, {:.0} by the word at the list's first use of its slot, \
         {:.0} from the record as the word asks; tables whose words were not used: {:.1} (a staged view moved), \
         {:.1} (another shape); persistent tables' words found anew: {:.1}; check: {:.0} compared, {:.3} different, {:.3} \
         after a view moved",
        at(N::Tables),
        at(N::Entries),
        at(N::Carried),
        at(N::Answered),
        at(N::First),
        at(N::Asked),
        at(N::Moved),
        at(N::Shape),
        at(N::Shared),
        at(N::Compared),
        at(N::Different),
        at(N::MovedSince),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_words_are_found_at_their_place() {
        // Two root constants, then the words of a table of two entries, then another constant.
        let words = [7, 8, 2, 41, NULL, PLACE | BYTES | 5, 9];
        assert_eq!(given(&words, 3), Some((41, &words[4..6])));
        assert_eq!(given(&words, 0), None);
        assert_eq!(given(&words, 7), None);
        assert_eq!(given(&words, 9), None);
    }

    #[test]
    fn a_word_is_found_per_slot_of_the_table() {
        // A table of three slots with nothing in them; its layout names slots 2 (a shader
        // resource view's) and 0 (a constant view's).
        let table = [[0u64; 4]; 3];
        let layout = |slots: [u32; 2]| {
            let mut words = [0u32; 8];
            words[2] = 3 | 1 << 24;
            words[3] = 1 << 24;
            words[6] = slots[0] << 16;
            words[7] = slots[1] << 16;
            words
        };
        let mut out = vec![5];
        let good = layout([2, 0]);
        let at = find(&mut out, table.as_ptr() as u64, good.as_ptr() as u64);
        assert_eq!(at, 2);
        assert_eq!(given(&out, at).map(|g| g.1), Some(&[NULL; 3][..]));
        // One past the table's size is left out.
        let odd = layout([2, 3]);
        let at = find(&mut out, table.as_ptr() as u64, odd.as_ptr() as u64);
        assert_eq!(given(&out, at).map(|g| g.1.len()), Some(3));
        // No layout, no words, and what was there stands.
        let len = out.len();
        assert_eq!(find(&mut out, table.as_ptr() as u64, 0), 0);
        assert_eq!(out.len(), len);
    }

    #[test]
    fn a_place_is_inside_the_heap_view() {
        let fed = (0x1000, 0x200);
        assert_eq!(place(fed, 0x1010, 0x1F0), Some(1));
        assert_eq!(place(fed, 0x1010, 0x1F1), None);
        assert_eq!(place(fed, 0x1018, 8), None);
        assert_eq!(place(fed, 0xFF0, 16), None);
        assert_eq!(place(fed, 0x1200, 0), None);
        // (No heap view yet.)
        assert_eq!(place((0, 0), 0x1000, 16), None);
    }

    #[test]
    fn the_kinds_of_word_are_told_apart() {
        use crate::tablefill::{CBV, SRV, UAV as UNORDERED};
        let kinds = |word: u32| {
            [
                word & PLACE != 0,
                word == NULL,
                word == NULL_CONSTANTS,
                asks(word),
                is_staged(word),
            ]
        };
        let only = |i: usize| std::array::from_fn(|k| k == i);
        assert_eq!(kinds(PLACE), only(0));
        assert_eq!(kinds(PLACE | BYTES | (BYTES - 1)), only(0));
        assert_eq!(kinds(NULL), only(1));
        assert_eq!(kinds(NULL_CONSTANTS), only(2));
        for class in [SRV, UNORDERED, CBV] {
            assert_eq!(kinds(ASK | class), only(3));
            assert_eq!(super::class(ASK | class), class);
        }
        for slot in [0, 1, SLOT] {
            for texture in [false, true] {
                for class in [SRV, UNORDERED] {
                    let word = staged(slot, texture, class);
                    assert_eq!(kinds(word), only(4));
                    assert_eq!(word & SLOT, slot);
                    assert_eq!(word & TEXTURE != 0, texture);
                    assert_eq!(word & UAV != 0, class == UNORDERED);
                }
            }
        }
        assert_eq!(staged(SLOT + 1, false, SRV), ASK | SRV);
        assert_eq!(staged(3, false, CBV), ASK | CBV);
        assert!(names_bytes(PLACE | BYTES | 7) && !names_bytes(PLACE | 7) && !names_bytes(NULL));
    }
}
