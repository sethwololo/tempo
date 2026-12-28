//! `TEMPO_NATIVE_CHECK=1`: what ours found for a draw or a dispatch against what the engine's own
//! function binds for the same one.
//!
//! The engine's function runs right behind ours, on the same thread and with every table to be bound
//! again. Its tables are then read as the layer reads them, and each word of ours held against
//! them, and so are the root constants and the root views of a draw. What the engine's function had
//! written down for the list is taken out again, so the card is given what it is given without the
//! check: a frame that looks wrong looks the same with it.
//!
//! The recording thread holds the address of each constant buffer that a program reads through a root
//! view of its own against the one the layer finds from the record (`crate::draw`'s `given.rs`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::{Recipe, TABLES, Tables, record_at};
use crate::defer::{Note, Notes};
use crate::fillwords::{self, NOTED, PLAIN};
use crate::object::This;

/// Whether what ours finds is checked.
#[inline]
pub fn on() -> bool {
    tempo_switch::flag!("TEMPO_NATIVE_CHECK")
}

/// What ours wrote down last, for [`against`].
#[derive(Default)]
pub(super) struct Last {
    /// How many notes there were before it.
    from: usize,
    /// The recipe it was found by, by its address: it stands while the notes hold the title's pipeline.
    recipe: usize,
}

impl Last {
    pub(super) fn of(from: usize, recipe: &Recipe) -> Last {
        Last {
            from,
            recipe: std::ptr::from_ref(recipe) as usize,
        }
    }
}

/// What is held against what: the things compared, then those that differ.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum What {
    /// A word of a table.
    Word,
    /// The record of an entry that the recording thread is to find.
    Record,
    /// A dword of the root constants, or a root view.
    Root,
    /// Where a root constant buffer lies.
    Bound,
}
const NAMES: [&str; 4] = ["words", "records", "roots", "bound views"];
static COUNTS: [[AtomicU64; 2]; NAMES.len()] =
    [const { [const { AtomicU64::new(0) }; 2] }; NAMES.len()];
/// Tables ours found that the engine's function did not bind.
static UNBOUND: AtomicU64 = AtomicU64::new(0);

/// One of `what` was compared: whether it is the `same`. The first that differ are said.
pub(crate) fn compared(what: What, same: bool, say: impl FnOnce() -> String) {
    let [all, other] = &COUNTS[what as usize];
    all.fetch_add(1, Relaxed);
    if !same && other.fetch_add(1, Relaxed) < 12 {
        tracing::warn!("native check: {}", say());
    }
}

/// Runs the engine's `original` for the work of `compute` in `list` whose arguments ours has just
/// written down, with every table to be bound again, and holds the two against each other.
pub fn against(list: usize, compute: bool, original: impl FnOnce()) {
    let before = crate::list::noting(list as This).map(|notes| notes.notes.len());
    original();
    let (Some(before), Some(mut notes)) = (before, crate::list::noting(list as This)) else {
        return;
    };
    let c = usize::from(compute);
    let from = notes.native.now[c].checked.from;
    if notes.notes.len() < before || before < from {
        return;
    }
    tables(&notes, c, before);
    if compute {
        // (Its pipeline, its roots: the engine's function binds them, with ours or without.)
        let mut at = 0;
        notes.notes.retain(|note| {
            at += 1;
            at <= before || !matches!(note, Note::Table { compute: true, .. })
        });
    } else {
        let (ours, engines) = (
            roots(&notes, &notes.notes[from..before]),
            roots(&notes, &notes.notes[before..]),
        );
        for (at, value) in &engines {
            compared(What::Root, ours.get(at) == Some(value), || {
                format!(
                    "root {at:?} is {value:#x?} by the engine, {:#x?} by ours",
                    ours.get(at)
                )
            });
        }
        for (at, value) in ours.iter().filter(|(at, _)| !engines.contains_key(at)) {
            compared(What::Root, false, || {
                format!("root {at:?} is {value:#x?} by ours and not set by the engine")
            });
        }
        notes.notes.truncate(before);
    }
}

/// The draws' root constants and views that `some` of the notes set: by parameter and dword (of a view,
/// the last two stand for its address and its size).
fn roots(notes: &Notes, some: &[Note]) -> BTreeMap<(u32, u32), u64> {
    let mut roots = BTreeMap::new();
    for note in some {
        match *note {
            Note::Constants {
                compute: false,
                slot,
                offset,
                at,
                count,
            } => {
                let values = &notes.words[at as usize..(at + count) as usize];
                for (k, &value) in values.iter().enumerate() {
                    roots.insert((slot, offset + k as u32), value.into());
                }
            }
            Note::View {
                compute: false,
                slot,
                address,
                size,
            } => {
                roots.insert((slot, u32::MAX - 1), address);
                roots.insert((slot, u32::MAX), size);
            }
            _ => {}
        }
    }
    roots
}

/// Ours of draws (`c` 0) or dispatches against the tables the engine's function bound: the notes
/// from `before` on.
fn tables(notes: &Notes, c: usize, before: usize) {
    let all: &Tables = &notes.native;
    // SAFETY: the recipe is of a pipeline that these notes hold.
    let Some(recipe) = (unsafe { (all.now[c].checked.recipe as *const Recipe).as_ref() }) else {
        return;
    };
    let fed = fillwords::fed();
    for i in 0..TABLES {
        let (fetches, standing) = (recipe.fetches(i), &all.now[c].tables[i]);
        if recipe.tables[i].len == 0 {
            continue;
        }
        let param = u32::from(recipe.tables[i].param);
        let bound = notes.notes[before..].iter().rev().find_map(|n| match *n {
            Note::Table {
                compute,
                slot,
                handle,
                ..
            } if usize::from(compute) == c && slot == param => Some(handle),
            _ => None,
        });
        let Some(table) = bound else {
            UNBOUND.fetch_add(1, Relaxed);
            continue;
        };
        let asked = standing.found.asked.of(&all.asked);
        for (f, &ours) in fetches.iter().zip(&standing.raw) {
            // (The engine writes no record where its layout has none: what lies there is old.)
            if !f.named && standing.of.1 == 0 {
                compared(What::Word, ours == fillwords::NULL, || {
                    format!("entry {} that no line names is {ours:#x} by ours", f.entry)
                });
                continue;
            }
            let record = table + u64::from(f.entry) * 32;
            let plain = |word: u32| match fillwords::is_staged(word) {
                true => word & !(PLAIN | NOTED),
                false => word,
            };
            let (ours, engines) = (
                plain(ours),
                plain(fillwords::shared(record, fed, f.class.into())),
            );
            let ask = asked.iter().find(|a| a.entry == f.entry);
            if let Some(ask) = ask {
                compared(What::Record, ask.record == record_at(record), || {
                    format!(
                        "the record of entry {} (class {}) of table {i} is {:x?} by the engine, {:x?} by ours",
                        f.entry,
                        f.class,
                        record_at(record),
                        ask.record
                    )
                });
            }
            // (One the recording thread finds may have been made since, and one made may have moved.)
            let asks = ask.is_some() && fillwords::asks(ours) || fillwords::asks(engines);
            compared(What::Word, ours == engines || asks, || {
                format!(
                    "entry {} (class {}, line {:#x}) of table {i} is {engines:#x} by the engine, {ours:#x} by \
                     ours; {} record {:x?}, waits at {:#x}",
                    f.entry,
                    f.class,
                    f.line,
                    if c == 0 { "a draw's" } else { "a dispatch's" },
                    record_at(record),
                    f.place.waits,
                )
            });
        }
    }
}

/// Behind the line of the frames' rate, over `frames` frames.
pub(crate) fn report(frames: f64) {
    if !on() {
        return;
    }
    let told: Vec<String> = NAMES
        .iter()
        .zip(&COUNTS)
        .map(|(name, [all, other])| {
            format!(
                "{name} {:.0} a frame, {} differ since the start",
                all.swap(0, Relaxed) as f64 / frames.max(1.0),
                other.load(Relaxed),
            )
        })
        .collect();
    tracing::info!(
        "native check (TEMPO_NATIVE_CHECK=1): {}; {} tables the engine did not bind since the start",
        told.join("; "),
        UNBOUND.load(Relaxed),
    );
}
