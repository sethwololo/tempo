//! Which console the title runs on. Titles pick settings (resolution,
//! memory budgets) by it, so the user chooses; Series X unless told. A PC
//! and a devkit are what the title's device type can also say
//! (docs/notes/hle-registry.md), experimental.

use std::sync::atomic::{AtomicU8, Ordering};

const GIB: usize = 1 << 30;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Console {
    #[default]
    SeriesX,
    SeriesS,
    /// The title's device type `Pc`.
    Pc,
    /// The title's device type `XboxScarlettDevkit`.
    Devkit,
}

impl Console {
    /// Title memory in bytes: (GPU-optimal, standard). Series X in the
    /// advanced configuration; Series S has one range, counted as standard
    /// (7,776 MiB, the published console-mode figure).
    // shortcut: later system updates gave Series S titles more (amount not
    // published here); the title sizes nothing from this figure
    // (it goes by the device type), so update it if a title does.
    // shortcut: a PC and a devkit are given Series X's figures.
    pub const fn title_memory(self) -> (usize, usize) {
        match self {
            Console::SeriesX | Console::Pc | Console::Devkit => (10 * GIB, 7 * GIB / 2),
            Console::SeriesS => (0, 7_776 << 20),
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Console::SeriesX => "Xbox Series X",
            Console::SeriesS => "Xbox Series S",
            Console::Pc => "PC",
            Console::Devkit => "Xbox Series devkit",
        }
    }
}

/// The console, as its place in [`ALL`].
static CURRENT: AtomicU8 = AtomicU8::new(0);
const ALL: [Console; 4] = [
    Console::SeriesX,
    Console::SeriesS,
    Console::Pc,
    Console::Devkit,
];

/// Set before the title starts.
pub fn set(console: Console) {
    let at = ALL.iter().position(|&c| c == console).unwrap_or(0);
    CURRENT.store(at as u8, Ordering::Relaxed);
}

pub fn current() -> Console {
    ALL[usize::from(CURRENT.load(Ordering::Relaxed)) % ALL.len()]
}
