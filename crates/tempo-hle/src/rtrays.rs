//! The rate of the title's ray-traced reflections (the settings' `rt_reflection_rays`), and its
//! ultra tier of global illumination made whole.
//!
//! Ported from larp-frontier `crates/larp-hle/src/rtultra.rs` (GPL-3.0-or-later; its f2adae8, as it stands at 0859c15),
//! after sov87's larp-rt-ultra 2.0.0 (GPL-3.0-or-later, its map of the retail build): the ultra
//! tier's degenerate vectors made finite, the reflections' upscale switch kept in step, the
//! aliased tiles cleared before the reflections' teardown. Its tuning presets and its other
//! changes to the tiers' values are not taken: the tiers stay the title's.
//!
//! What is this tree's own: a tier's row holds three fields that are 1 where the reflections
//! are traced at half the render size each way and 0 in the ultra tier's row, and they are what
//! the rate follows at any tier (`docs/notes/rt-quality-tiers.md`). `rt_reflection_rays = full`
//! (`TEMPO_RT_REFLECTION_RAYS=full`) makes them 0 in every row before the title runs: one ray a
//! pixel of the render size at the tier the settings choose, the global illumination left as
//! that tier has it.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};

use tempo_game::hooks::RtTiers;

/// A tier's row.
const ROW: usize = 0x100;
/// The tiers: low, medium, high, ultra.
const TIERS: usize = 4;
const ULTRA: usize = 3;
/// In a row: three i32, 1 where the reflections are traced at half size, 0 at full.
const HALF: [usize; 3] = [0x20, 0x24, 0x28];
/// In a row: two ranges `[e0, e1, ..]` of roughness and three of a remap, from which the
/// reflections' constants take `1 / (e1 - e0)`.
const ROUGH: [usize; 2] = [0x60, 0x70];
const REMAP: [usize; 3] = [0x80, 0x90, 0xA0];
/// The high tier's ranges, finite in `1 / (e1 - e0)`, for the ultra tier's `[1, 1, 1, 1]`.
const SAFE_ROUGH: [f32; 4] = [1.0, 2.0, 1.0, 1.0];
const SAFE_REMAP: [f32; 4] = [0.0, 0.25, 0.0, 0.0];

static BASE: AtomicUsize = AtomicUsize::new(0);
static PLACES: std::sync::OnceLock<&'static RtTiers> = std::sync::OnceLock::new();
/// The upscale switch held 1 before the title ran: it may be kept in step.
static UPSCALE_OK: AtomicBool = AtomicBool::new(false);
static MADE_FINITE: AtomicU32 = AtomicU32::new(0);
static CLEARED: AtomicU32 = AtomicU32::new(0);

/// `TEMPO_RT_REFLECTION_RAYS=full` (the `rt_reflection_rays` row).
fn full_asked() -> bool {
    tempo_switch::word!("TEMPO_RT_REFLECTION_RAYS", ["full"]).is_some()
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
    }
}

/// At the entry of the reflections' reset (its callers pass nothing this reads): the vectors
/// finite and the switch in step before the reset copies the tier's row.
unsafe extern "C" fn resetting(_regs: *mut tempo_loader::callhook::Regs) {
    let (base, Some(p)) = (BASE.load(Relaxed), PLACES.get()) else {
        return;
    };
    // SAFETY: the build `install` checked; the title's own thread at its reset.
    unsafe {
        make_finite(base, p);
        upscale_in_step(base, p);
    }
}

/// At the entry of the reflections' teardown: with a full-size trace two of its tile arrays
/// hold the same buffers and views, and it frees both. The first array's slots that the
/// second also holds are cleared, so each is freed once.
unsafe extern "C" fn tearing_down(_regs: *mut tempo_loader::callhook::Regs) {
    let (base, Some(p)) = (BASE.load(Relaxed), PLACES.get()) else {
        return;
    };
    let mut cleared = 0;
    for [a, b] in p.tiles {
        for k in 0..3 {
            // SAFETY: the build's tile arrays, three u64 each.
            unsafe {
                let x: u64 = read(base + a + k * 8);
                if x != 0 && x == read::<u64>(base + b + k * 8) {
                    write(base + a + k * 8, 0u64);
                    cleared += 1;
                }
            }
        }
    }
    if cleared > 0 && CLEARED.fetch_add(1, Relaxed) < 4 {
        tracing::info!(
            cleared,
            "reflections: their teardown would have freed tiles two arrays share twice; cleared in the first"
        );
    }
}

/// Before the title runs, in the image at `base` that `p` is of: the ultra tier's vectors made
/// finite, the reset and the teardown hooked, and with `rt_reflection_rays = full` every row
/// made to trace the reflections at full size.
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
    let full = full_asked() && hooked;
    if full {
        for t in 0..TIERS {
            for at in HALF {
                // SAFETY: the caller's: the rows checked above.
                unsafe { write(rows + t * ROW + at, 0i32) };
            }
        }
    }
    tracing::info!(
        finite,
        hooked,
        "reflections: {} (rt_reflection_rays); the ultra tier's vectors that gave NaN are made finite and the upscale switch follows the tier",
        if full {
            "one ray a pixel of the render size at every tier"
        } else if full_asked() {
            "full rate asked for and left off (the hooks are not there): one ray to four pixels below the ultra tier"
        } else {
            "one ray to four pixels below the ultra tier, the title's own"
        }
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
