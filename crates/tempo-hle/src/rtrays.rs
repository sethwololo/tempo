//! The rate of the title's ray-traced reflections (the settings' `rt_reflection_rays`), and its
//! ultra tier of global illumination made whole.
//!
//! Ported from larp-frontier `crates/larp-hle/src/rtultra.rs` (GPL-3.0-or-later; its f2adae8, as it stands at 0859c15),
//! after sov87's larp-rt-ultra 2.0.0 (GPL-3.0-or-later, its map of the retail build): the ultra
//! tier's degenerate vectors made finite, the reflections' upscale switch kept in step, the
//! aliased tiles cleared before the reflections' teardown. Its tuning presets and its other
//! changes to the tiers' values are not taken: the tiers stay the title's.
//!
//! Also this tree's own: when the reflections leave a full-size trace for a half-size one, their
//! first pair of tile arrays gets back its own tiles, which the title left behind (or is emptied,
//! where the title started at full size and never made them), and the least spacing of the screen
//! probes is forgotten at each reset, as larp-frontier's full-res Q3 does
//! (`docs/notes/rt-quality-tiers.md`).
//!
//! `global_illumination_quality = high+`, this tree's own too, is the high tier with the screen
//! probes 16 pixels apart, between the 32 of the title's high and the 8 of its ultra
//! ([`ask_tier`]).
//!
//! What is this tree's own: a tier's row holds three fields that are 1 where the reflections
//! are traced at half the render size each way and 0 in the ultra tier's row, and of those
//! texels the title leaves out up to three of four, by a ceiling its data gives (0.2 for glass)
//! and by the angle a surface is seen at (`docs/notes/rt-quality-tiers.md`). The global
//! illumination is left as the tier the settings choose has it:
//!
//! - `rt_reflection_rays = quarter`, the default, lifts the ceiling and the angle's range: every texel of the
//!   half-size trace has its ray, one to four pixels of the render size.
//! - `rt_reflection_rays = full` does that and makes the three fields 0 in every row: one ray a
//!   pixel, where the render size is one the title's programs can count ([`counted`]), and as
//!   `quarter` above it.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};

use tempo_game::hooks::RtTiers;
use tempo_game::settings::HIGH_PLUS;

/// A tier's row.
const ROW: usize = 0x100;
/// The tiers: low, medium, high, ultra.
const TIERS: usize = 4;
const HIGH: usize = 2;
const ULTRA: usize = 3;
/// In a row: an i32, how many pixels of the render size apart the screen probes are.
const APART: usize = 0x00;
/// In a row: three i32, 1 where the reflections are traced at half size, 0 at full.
const HALF: [usize; 3] = [0x20, 0x24, 0x28];
/// In a row: two ranges `[e0, e1, ..]` of roughness and three of a remap, from which the
/// reflections' constants take `1 / (e1 - e0)`.
const ROUGH: [usize; 2] = [0x60, 0x70];
const REMAP: [usize; 3] = [0x80, 0x90, 0xA0];
/// The spacing of the screen probes in every row but the ultra tier's, and what the title starts
/// [`RtTiers::least_spacing`] at.
const SPACING: i32 = 32;
/// Their spacing at `high+`.
const CLOSER: i32 = 16;
/// The high tier's ranges, finite in `1 / (e1 - e0)`, for the ultra tier's `[1, 1, 1, 1]`.
const SAFE_ROUGH: [f32; 4] = [1.0, 2.0, 1.0, 1.0];
const SAFE_REMAP: [f32; 4] = [0.0, 0.25, 0.0, 0.0];
/// A range that gives every angle all its rays: what is ranged is 0 (seen head-on) to 1 (seen
/// along), and a texel is left out only below `e1`.
const EVERY_ANGLE: [f32; 4] = [-1.0, -0.5, -1.0, -1.0];

static BASE: AtomicUsize = AtomicUsize::new(0);
static PLACES: std::sync::OnceLock<&'static RtTiers> = std::sync::OnceLock::new();
/// The upscale switch held 1 before the title ran: it may be kept in step.
static UPSCALE_OK: AtomicBool = AtomicBool::new(false);
/// The least spacing of the probes held [`SPACING`] before the title ran: it may be put back.
static SPACING_OK: AtomicBool = AtomicBool::new(false);
/// The high tier's row held [`SPACING`] before the title ran: `high+` may change it.
static HIGH_OK: AtomicBool = AtomicBool::new(false);
/// `high+` is the choice ([`ask_tier`]).
static HIGH_PLUS_ASKED: AtomicBool = AtomicBool::new(false);
static MADE_FINITE: AtomicU32 = AtomicU32::new(0);
static CLEARED: AtomicU32 = AtomicU32::new(0);
static PUT_BACK: AtomicU32 = AtomicU32::new(0);
/// The first array of each pair of tile arrays (buffers, views) as the half-size trace made it:
/// kept while a full-size trace has the array hold the second's, 0 where not known.
static OWN: [[AtomicU64; 3]; 2] = [const { [const { AtomicU64::new(0) }; 3] }; 2];

/// How many rays trace the reflections (`TEMPO_RT_REFLECTION_RAYS`, the `rt_reflection_rays`
/// row).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rate {
    /// The title's own.
    Title,
    /// Every texel of the title's trace: one ray to four pixels below the ultra tier.
    Quarter,
    /// One ray a pixel at every tier.
    Full,
}

fn asked() -> Rate {
    match tempo_switch::word!("TEMPO_RT_REFLECTION_RAYS", ["title", "quarter", "full"]) {
        Some("title") => Rate::Title,
        Some("full") => Rate::Full,
        _ => Rate::Quarter,
    }
}

/// The rate the title's rows were made for ([`install`]): a [`Rate`].
static RATE: AtomicU32 = AtomicU32::new(Rate::Title as u32);

fn running() -> Rate {
    const QUARTER: u32 = Rate::Quarter as u32;
    const FULL: u32 = Rate::Full as u32;
    match RATE.load(Relaxed) {
        QUARTER => Rate::Quarter,
        FULL => Rate::Full,
        _ => Rate::Title,
    }
}

/// Whether the title's programs can count the texels of a trace this size: they find a ray's
/// three words at `3.0 * (y * width + x)`, an f32, which holds no odd number past 2^24. Over
/// it (3840x2160, 1.5 times it) neighbours share their words and every other column is black.
fn counted(width: i32, height: i32) -> bool {
    3 * i64::from(width) * i64::from(height) <= 1 << 24
}

/// The three fields of `tier`'s row ([`HALF`]) at `rate`, for a render size the title's
/// programs can count or not.
fn half(rate: Rate, tier: usize, counted: bool) -> i32 {
    i32::from(match rate {
        Rate::Title => tier != ULTRA,
        Rate::Quarter => tier != ULTRA || !counted,
        Rate::Full => !counted,
    })
}

/// The rows of the table at `rows` made to trace at `rate` a render size the title's programs
/// can count or not.
///
/// # Safety
/// `rows` is the title's table (or four rows of 0x100 writable bytes, aligned to 16).
unsafe fn set_rate(rows: usize, rate: Rate, counted: bool) {
    if rate == Rate::Title {
        return;
    }
    for t in 0..TIERS {
        let row = rows + t * ROW;
        // SAFETY: the caller's.
        unsafe {
            for at in REMAP {
                write(row + at, EVERY_ANGLE);
            }
            for at in HALF {
                write(row + at, half(rate, t, counted));
            }
        }
    }
}

/// # Safety
/// `at` is a place of `T` in the title's writable data.
unsafe fn read<T: Copy>(at: usize) -> T {
    // SAFETY: the caller's.
    unsafe { (at as *const T).read_volatile() }
}

/// Writes only what differs.
///
/// # Safety
/// As [`read`].
unsafe fn write<T: Copy + PartialEq>(at: usize, v: T) {
    // SAFETY: the caller's.
    unsafe {
        if (at as *const T).read_volatile() != v {
            (at as *mut T).write_volatile(v);
        }
    }
}

/// `1 / (e1 - e0)` would be infinite (the ultra tier's `[1, 1, ..]`).
fn degenerate(v: [f32; 4]) -> bool {
    (v[1] - v[0]).abs() < 1e-4 && v[0] > 0.5
}

/// The ultra tier's degenerate vectors and the reset's live copies made finite; how many were.
///
/// # Safety
/// `base` is the image `p` is of.
unsafe fn make_finite(base: usize, p: &RtTiers) -> u32 {
    let ultra = base + p.rows + ULTRA * ROW;
    let places = ROUGH
        .iter()
        .map(|&at| (ultra + at, SAFE_ROUGH))
        .chain(REMAP.iter().map(|&at| (ultra + at, SAFE_REMAP)))
        .chain(p.live_rough.iter().map(|&at| (base + at, SAFE_ROUGH)))
        .chain(p.live_remap.iter().map(|&at| (base + at, SAFE_REMAP)));
    let mut n = 0;
    for (at, safe) in places {
        // SAFETY: the caller's: four f32 of the title's data.
        unsafe {
            if degenerate(read(at)) {
                write(at, safe);
                n += 1;
            }
        }
    }
    n
}

/// The upscale switch in step with the running tier's row: 0 (the trace used as it is) where
/// the row traces at full size, 1 (the half-size trace brought up 2x) where it does not. With
/// 1 over a full-size trace the upscaler reads it as half-size: a grid of dark lines and blue
/// points over every reflection.
///
/// # Safety
/// As [`make_finite`].
unsafe fn upscale_in_step(base: usize, p: &RtTiers) {
    if !UPSCALE_OK.load(Relaxed) {
        return;
    }
    // SAFETY: the caller's.
    unsafe {
        let tier: i32 = read(base + p.tier);
        let Ok(tier) = usize::try_from(tier) else {
            return;
        };
        if tier >= TIERS {
            return;
        }
        let half: i32 = read(base + p.rows + tier * ROW + HALF[0]);
        write(base + p.upscale, u8::from(half != 0));
        tempo_gpu::indirect::reflections_at_full_size(half == 0);
    }
}

/// What a pair of tile arrays holds in one slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    /// Nothing yet.
    Empty,
    /// The first array's own tile.
    Own(u64),
    /// The second array's tile, which a full-size trace has the first hold as well.
    Shared(u64),
}

fn slot(first: u64, second: u64) -> Slot {
    match first {
        0 => Slot::Empty,
        x if x == second => Slot::Shared(x),
        x => Slot::Own(x),
    }
}

/// The first array of each pair given back its own tiles where it holds the second's, or nothing
/// where it never had its own, and its own kept where it holds them; how many slots were given
/// back, and how many made empty.
///
/// A full-size trace has the reset copy the second array's tiles into the first and leaves the
/// first's own where they are, neither freed nor used. A half-size trace has it make the first's
/// again from what the first holds, and given the second's it keeps them: both arrays would
/// then name the same tiles at the half size, a grid of light squares over every reflection.
/// A title that started with a full-size trace (the ultra tier in its settings) has made no
/// tiles of the first's own: found empty, as at a start, the reset makes them.
///
/// # Safety
/// `base` is the image `tiles` ([`RtTiers::tiles`]) are of, with the title's reset or teardown not
/// yet past its entry.
unsafe fn own_tiles(base: usize, tiles: [[usize; 2]; 2]) -> [u32; 2] {
    let mut n = [0; 2];
    for (own, [a, b]) in OWN.iter().zip(tiles) {
        for (k, own) in own.iter().enumerate() {
            let at = base + a + k * 8;
            // SAFETY: the caller's: the build's tile arrays, three u64 each.
            let (first, second): (u64, u64) = unsafe { (read(at), read(base + b + k * 8)) };
            match slot(first, second) {
                Slot::Empty => {}
                Slot::Own(x) => own.store(x, Relaxed),
                Slot::Shared(_) => {
                    let x = own.load(Relaxed);
                    // SAFETY: as above.
                    unsafe { write(at, x) };
                    n[usize::from(x == 0)] += 1;
                }
            }
        }
    }
    n
}

/// At the entry of the reflections' reset, called with the title's settings object: the rows at
/// the rate the render size allows, the vectors finite, the switch in step, the first tile
/// arrays' own tiles given back and the probes' least spacing forgotten, before the reset copies
/// the tier's row.
unsafe extern "C" fn resetting(regs: *mut tempo_loader::callhook::Regs) {
    let (base, Some(p)) = (BASE.load(Relaxed), PLACES.get()) else {
        return;
    };
    let rate = running();
    // SAFETY: the build `install` checked; the title's own thread at its reset, which calls the
    // same two functions with the same object right after.
    unsafe {
        if rate != Rate::Title {
            let [width, height] = p.render_size.map(|f| {
                let f: unsafe extern "C" fn(u64) -> i32 = std::mem::transmute(base + f);
                f((*regs).rcx)
            });
            let counted = counted(width, height);
            set_rate(base + p.rows, rate, counted);
            tracing::info!(
                ?rate,
                width,
                height,
                counted,
                "reflections: reset at this render size (not counted: traced at half of it, the title's programs lose rays past 2^24 / 3 pixels)"
            );
        }
        make_finite(base, p);
        upscale_in_step(base, p);
        // Left at the ultra tier's 8, the probes of a lower tier keep their spacing, about 2.5 ms
        // a frame more at 2560x1440 for as long as the title runs.
        if SPACING_OK.load(Relaxed) {
            write(base + p.least_spacing, SPACING);
        }
        let [given_back, emptied] = own_tiles(base, p.tiles);
        if given_back + emptied > 0 && PUT_BACK.fetch_add(1, Relaxed) < 4 {
            tracing::info!(
                given_back,
                emptied,
                "reflections: their first tile arrays held the second's after a full-size trace; given back their own, or emptied for the reset to make them"
            );
        }
    }
}

/// At the entry of the reflections' teardown, which frees both arrays of each pair: where the
/// first holds the second's tiles (a full-size trace) it is given back its own, so each tile is
/// freed once and none is left behind; where its own are not known, the slot is cleared.
unsafe extern "C" fn tearing_down(_regs: *mut tempo_loader::callhook::Regs) {
    let (base, Some(p)) = (BASE.load(Relaxed), PLACES.get()) else {
        return;
    };
    // SAFETY: the build `install` checked; the title's thread at the teardown's entry.
    let [_, emptied] = unsafe { own_tiles(base, p.tiles) };
    // What the teardown frees is no longer the first arrays' own.
    for own in OWN.iter().flatten() {
        own.store(0, Relaxed);
    }
    if emptied > 0 && CLEARED.fetch_add(1, Relaxed) < 4 {
        tracing::info!(
            emptied,
            "reflections: their teardown would have freed tiles two arrays share twice, and the first's own are not known; cleared in the first"
        );
    }
}

/// The tier the settings ask for, as `global_illumination_quality` has it: `None` for the title's
/// own. `high+` is the high tier in the title's settings, which finds no change between the two:
/// where that is all that changes, its frame reset is asked for here. From any thread; the row is
/// changed at the reset ([`frame_resetting`]).
pub fn ask_tier(value: Option<f64>) {
    let plus = value == Some(HIGH_PLUS);
    let was = HIGH_PLUS_ASKED.swap(plus, Relaxed);
    let (base, Some(p)) = (BASE.load(Relaxed), PLACES.get()) else {
        return;
    };
    // SAFETY: the build `install` checked; its live data.
    let tier: i32 = unsafe { read(base + p.tier) };
    if was != plus && value.map(|v| v as i32) == Some(tier) {
        tempo_gpu::upscale::ask_reset();
    }
}

/// The title's frame reset begins, before anything is made again of the tiers' rows: the high
/// tier's probes at the spacing the settings ask for.
pub fn frame_resetting() {
    let (base, Some(p)) = (BASE.load(Relaxed), PLACES.get()) else {
        return;
    };
    // SAFETY: the build `install` checked; the title's own thread at its frame reset, before what
    // reads the row there.
    unsafe { space_probes(base + p.rows) };
}

/// The high tier's row at `rows` with the probes as far apart as asked.
///
/// # Safety
/// As [`set_rate`].
unsafe fn space_probes(rows: usize) {
    if HIGH_OK.load(Relaxed) {
        let apart = if HIGH_PLUS_ASKED.load(Relaxed) {
            CLOSER
        } else {
            SPACING
        };
        // SAFETY: the caller's.
        unsafe { write(rows + HIGH * ROW + APART, apart) };
    }
}

/// Before the title runs, in the image at `base` that `p` is of: the ultra tier's vectors made
/// finite, the reset and the teardown hooked, and every row made to trace the reflections at the
/// rate `rt_reflection_rays` asks for.
///
/// # Safety
/// `base` is the title's image of the build `p` is for, mapped and writable where its data
/// is, and no title code runs yet.
pub unsafe fn install(base: usize, p: &'static RtTiers) {
    let rows = base + p.rows;
    // What the rows hold where the rate is told, as this build has them: 1 below ultra, 0 at
    // it. Anything else is another build, or another tool's change: nothing is touched.
    // SAFETY: the caller's.
    let stock = (0..TIERS).all(|t| {
        HALF.iter()
            .all(|&at| unsafe { read::<i32>(rows + t * ROW + at) } == i32::from(t != ULTRA))
    });
    // SAFETY: the caller's.
    let upscale: u8 = unsafe { read(base + p.upscale) };
    if !stock || upscale != 1 {
        tracing::warn!(
            stock,
            upscale,
            "reflections: the ray-tracing tiers do not hold this build's values; left alone (rt_reflection_rays does nothing)"
        );
        return;
    }
    BASE.store(base, Relaxed);
    let _ = PLACES.set(p);
    // SAFETY: the caller's.
    let finite = unsafe { make_finite(base, p) };
    // SAFETY: the title's code as the table has it (`hook_entry` compares the entries), whole
    // instructions with no relative operand; no title thread runs yet.
    let reset =
        unsafe { tempo_loader::callhook::hook_entry(base + p.reset.rva, p.reset.entry, resetting) };
    // SAFETY: as above.
    let teardown = unsafe {
        tempo_loader::callhook::hook_entry(base + p.teardown.rva, p.teardown.entry, tearing_down)
    };
    for (what, r) in [("reset", &reset), ("teardown", &teardown)] {
        if let Err(e) = r {
            tracing::warn!("reflections: their {what} not hooked: {e}");
        }
    }
    let hooked = reset.is_ok() && teardown.is_ok();
    UPSCALE_OK.store(hooked, Relaxed);
    // SAFETY: the caller's.
    let least: i32 = unsafe { read(base + p.least_spacing) };
    SPACING_OK.store(hooked && least == SPACING, Relaxed);
    // SAFETY: the caller's: the rows checked above.
    unsafe {
        let high: i32 = read(rows + HIGH * ROW + APART);
        HIGH_OK.store(hooked && least == SPACING && high == SPACING, Relaxed);
        space_probes(rows);
    }
    let mut rate = if hooked { asked() } else { Rate::Title };
    if rate != Rate::Title {
        for c in &p.ceilings {
            // SAFETY: the title's code as the table has it (`patch_bytes` compares it), one
            // instruction for one of the same length; no title thread runs yet.
            let r = unsafe { tempo_loader::callhook::patch_bytes(base + c.rva, c.old, c.new) };
            if let Err(e) = r {
                tracing::warn!("reflections: a signal's ceiling of rays not lifted: {e}");
                rate = Rate::Title;
            }
        }
    }
    // SAFETY: the caller's: the rows checked above.
    unsafe { set_rate(rows, rate, true) };
    RATE.store(rate as u32, Relaxed);
    tracing::info!(
        finite,
        hooked,
        least,
        asked = ?asked(),
        ?rate,
        "reflections: the rate of their rays (rt_reflection_rays); the ultra tier's vectors that gave NaN are made finite and the upscale switch follows the tier"
    );
}

/// Once a frame (the settings manager's condition): the live copies of the ultra tier's
/// vectors kept finite and the upscale switch in step, which the title writes again.
pub fn frame() {
    let (base, Some(p)) = (BASE.load(Relaxed), PLACES.get()) else {
        return;
    };
    if base == 0 {
        return;
    }
    // SAFETY: the build `install` checked; its live data.
    unsafe {
        let n = make_finite(base, p);
        if n > 0 && MADE_FINITE.fetch_add(1, Relaxed) < 4 {
            tracing::info!(
                n,
                "reflections: a vector of the ultra tier made finite (it would give NaN)"
            );
        }
        upscale_in_step(base, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_safe_ranges_are_finite_and_the_ultra_tiers_own_is_not() {
        assert!(degenerate([1.0; 4]));
        for v in [SAFE_ROUGH, SAFE_REMAP] {
            assert!(!degenerate(v));
            assert!((1.0 / (v[1] - v[0])).is_finite());
        }
        // The medium tier's ranges, as the title has them.
        assert!(!degenerate([0.5, 1.0, 0.5, 0.5]));
        assert!(!degenerate([0.75, 1.0, 0.75, 0.75]));
    }

    #[test]
    fn a_rate_changes_only_what_it_is_made_of() {
        #[repr(align(16))]
        struct Table([u8; TIERS * ROW]);
        let set = |rate, counted| {
            let mut table = Table([7; TIERS * ROW]);
            // SAFETY: four rows of bytes of its own.
            unsafe { set_rate(table.0.as_mut_ptr() as usize, rate, counted) };
            table.0
        };
        let halves = |table: [u8; TIERS * ROW]| {
            [0, 1, 2, 3].map(|t| HALF.map(|at| i32::from(table[t * ROW + at])))
        };
        for counted in [true, false] {
            assert_eq!(set(Rate::Title, counted), [7; TIERS * ROW]);
            for rate in [Rate::Quarter, Rate::Full] {
                let table = set(rate, counted);
                for (k, word) in table.chunks_exact(4).enumerate() {
                    let at = k * 4 % ROW;
                    let ours = HALF.contains(&at) || (0x80..0xB0).contains(&at);
                    assert_eq!(word != [7; 4], ours, "{rate:?} {k}");
                }
            }
            // Never a full-size trace the title's programs lose rays of.
            let ultra = i32::from(!counted);
            assert_eq!(
                halves(set(Rate::Quarter, counted)),
                [[1; 3], [1; 3], [1; 3], [ultra; 3]]
            );
            assert_eq!(halves(set(Rate::Full, counted)), [[ultra; 3]; 4]);
        }
        assert!(counted(2560, 1440) && counted(3152, 1773));
        assert!(!counted(3154, 1774) && !counted(3840, 2160));
        // Every angle, 0 to 1, past the end of the range; and the constants stay finite.
        assert!(EVERY_ANGLE[1] < 0.0 && !degenerate(EVERY_ANGLE));
    }

    #[test]
    fn a_slot_tells_the_first_arrays_own_tile_from_the_seconds() {
        assert_eq!(slot(0, 0), Slot::Empty);
        assert_eq!(slot(0, 5), Slot::Empty);
        assert_eq!(slot(4, 5), Slot::Own(4));
        assert_eq!(slot(5, 5), Slot::Shared(5));
    }

    /// The tiles through the resets of a title that starts at a half-size trace and of one that
    /// starts at a full-size one: at the half size the two arrays never name the same tile.
    #[test]
    fn the_arrays_name_different_tiles_at_the_half_size_wherever_the_title_started() {
        // Two pairs of arrays of three, as `RtTiers::tiles` places them.
        const TILES: [[usize; 2]; 2] = [[0, 64], [32, 96]];
        let mut mem = [0u64; 16];
        let base = mem.as_mut_ptr() as usize;
        let at = |place: usize, k: usize| base + place + k * 8;
        let mut made = 0;
        // SAFETY: inside `mem`, which nothing else reads meanwhile.
        let mut reset = |full: bool| unsafe {
            let changed = own_tiles(base, TILES);
            for [a, b] in TILES {
                for k in 0..3 {
                    for place in [b, a] {
                        // The title's: the second's always made, the first's at the half size.
                        if read::<u64>(at(place, k)) == 0 && (place == b || !full) {
                            made += 1;
                            write(at(place, k), made);
                        }
                    }
                    if full {
                        write(at(a, k), read::<u64>(at(b, k)));
                    }
                    let same = read::<u64>(at(a, k)) == read::<u64>(at(b, k));
                    assert_eq!(same, full);
                }
            }
            changed
        };
        // Started at full size: no tiles of the first's own to give back, then its own.
        assert_eq!(reset(true), [0, 0]);
        assert_eq!(reset(true), [0, 6]);
        assert_eq!(reset(false), [0, 6]);
        assert_eq!(reset(true), [0, 0]);
        assert_eq!(reset(false), [6, 0]);
        assert_eq!(reset(false), [0, 0]);
    }

    #[test]
    fn a_write_changes_only_what_differs_and_reads_back() {
        let mut mem = [0u128; 4];
        let base = mem.as_mut_ptr() as usize;
        // SAFETY: inside `mem`.
        unsafe {
            write(base + 16, [1.0f32; 4]);
            assert_eq!(read::<[f32; 4]>(base + 16), [1.0; 4]);
            write(base + 16, SAFE_ROUGH);
            assert_eq!(read::<[f32; 4]>(base + 16), SAFE_ROUGH);
        }
    }
}
