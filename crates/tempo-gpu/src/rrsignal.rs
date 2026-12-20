//! Which of the title's ray-traced signals have their own denoiser held
//! back while DLSS Ray Reconstruction denoises (`crate::dlss::rr_denoising`).
//!
//! Ray Reconstruction is given the finished picture, not the signals: what
//! the layer chooses is how much of the title's filter each signal goes
//! through on its way there. The opaque reflections' resolve runs as its
//! variant whenever Ray Reconstruction denoises
//! (`docs/notes/rt-reflection-denoiser.md`). The others are asked for one by
//! one, and off unless asked: the reflections in glass (a variant of their
//! temporal resolve, its history capped), and the local lights' shadow mask
//! (its denoiser, which works in place, not dispatched).
//! What the programs are and what was seen of each:
//! `docs/notes/rt-signals.md`.

use std::sync::Once;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

pub use tempo_shader::emit::RrSignal;

static GLASS: AtomicBool = AtomicBool::new(false);
static LOCAL_SHADOWS: AtomicBool = AtomicBool::new(false);
/// Since the last report: dispatches left out.
static LEFT_OUT: AtomicU64 = AtomicU64::new(0);

fn flag(signal: RrSignal) -> Option<&'static AtomicBool> {
    match signal {
        RrSignal::Opaque => None,
        RrSignal::Glass => Some(&GLASS),
        RrSignal::LocalShadows => Some(&LOCAL_SHADOWS),
    }
}

/// `TEMPO_RR_SIGNALS` (an experiment's switch): the signals asked for at the
/// start, by commas, of `glass` and `shadows`.
fn from_switch() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(asked) = tempo_switch::text!("TEMPO_RR_SIGNALS") else {
            return;
        };
        for word in asked.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            let signal = match word {
                "glass" => RrSignal::Glass,
                "shadows" => RrSignal::LocalShadows,
                other => {
                    tracing::warn!("TEMPO_RR_SIGNALS: {other} is neither glass nor shadows");
                    continue;
                }
            };
            ask(signal, true);
        }
    });
}

/// Asks for a signal's denoiser to be held back while Ray Reconstruction
/// denoises, or not. The opaque reflections' is not asked for apart.
pub fn ask(signal: RrSignal, on: bool) {
    if let Some(flag) = flag(signal)
        && flag.swap(on, Relaxed) != on
    {
        tracing::info!(
            "Ray Reconstruction: the title's denoiser of {} is {} while it denoises",
            name(signal),
            if on { "held back" } else { "left as it is" }
        );
    }
}

fn name(signal: RrSignal) -> &'static str {
    match signal {
        RrSignal::Opaque => "the opaque reflections",
        RrSignal::Glass => "the reflections in glass",
        RrSignal::LocalShadows => "the local lights' shadows",
    }
}

/// Whether a signal's denoiser is held back in the frames Ray Reconstruction
/// denoises.
pub(crate) fn asked(signal: RrSignal) -> bool {
    from_switch();
    flag(signal).is_none_or(|f| f.load(Relaxed))
}

/// A dispatch of `signal`'s denoiser was left out: counted, and said the
/// first time.
pub(crate) fn left_out(signal: RrSignal) {
    static SAID: AtomicBool = AtomicBool::new(false);
    LEFT_OUT.fetch_add(1, Relaxed);
    if !SAID.swap(true, Relaxed) {
        tracing::info!(
            "Ray Reconstruction: a dispatch of the denoiser of {} left out (the first; counted from here)",
            name(signal)
        );
    }
}

/// The dispatches left out since the last call (the upscaler's report line).
#[cfg(feature = "diagnostics")]
pub(crate) fn take_left_out() -> u64 {
    LEFT_OUT.swap(0, Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_opaque_reflections_are_not_asked_for_apart() {
        assert!(asked(RrSignal::Opaque));
        ask(RrSignal::Opaque, false);
        assert!(asked(RrSignal::Opaque));
    }
}
