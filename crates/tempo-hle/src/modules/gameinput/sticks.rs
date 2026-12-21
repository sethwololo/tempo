//! How far each stick of the player's pad reaches in play (the `right_stick_sensitivity` and
//! `left_stick_sensitivity` options): the push is scaled along its own direction, so a diagonal
//! stays one. The title's menus and its weapon wheel choose by where a full push points, and get
//! the stick as it comes; what the keyboard and the mouse put on the pad is added after this.
//!
//! From vodka's `crates/larp-hle/src/modules/gameinput/sticks.rs` (skuza-oss/vodka,
//! GPL-3.0-or-later, its 75aada9 by skuzadev), without its second curve.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use tempo_game::settings::Stick;

use super::PadState;

/// Each stick's part of its push, in percent.
static LEFT: AtomicU32 = AtomicU32::new(100);
static RIGHT: AtomicU32 = AtomicU32::new(100);

/// `stick` reaches `part` of its push from now on; 1 leaves it as it comes.
pub(crate) fn ask(stick: Stick, part: f64) {
    let percent = match stick {
        Stick::Left => &LEFT,
        Stick::Right => &RIGHT,
    };
    percent.store((part * 100.0).round() as u32, Relaxed);
}

/// A stick at (`x`, `y`) with `percent` of its push. Most pads reach past a distance of 1 on the
/// diagonals: that distance is the full push already.
fn scaled(percent: u32, x: f32, y: f32) -> (f32, f32) {
    let reach = x.hypot(y);
    if percent == 100 || reach == 0.0 || !reach.is_finite() {
        return (x, y);
    }
    let pushed = reach.min(1.0);
    let scale = (pushed * percent as f32 / 100.0).min(1.0) / pushed;
    (x * scale, y * scale)
}

/// The pad as the title gets it, `playing` asked only where a stick is not left as it comes.
pub(super) fn shaped(pad: PadState, playing: impl FnOnce() -> bool) -> PadState {
    with(pad, LEFT.load(Relaxed), RIGHT.load(Relaxed), playing)
}

fn with(mut pad: PadState, left: u32, right: u32, playing: impl FnOnce() -> bool) -> PadState {
    if (left, right) == (100, 100) || !playing() {
        return pad;
    }
    (pad.left_x, pad.left_y) = scaled(left, pad.left_x, pad.left_y);
    (pad.right_x, pad.right_y) = scaled(right, pad.right_x, pad.right_y);
    pad
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: (f32, f32), b: (f32, f32)) {
        assert!(
            (a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-5,
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn a_push_is_scaled_along_its_direction_and_stops_at_the_stick_s_own_reach() {
        near(scaled(50, 1.0, 0.0), (0.5, 0.0));
        near(scaled(150, 0.4, 0.2), (0.6, 0.3));
        near(scaled(150, 0.8, 0.0), (1.0, 0.0));
        // A pad whose diagonals reach past 1 still gets there, and no further.
        near(scaled(150, 0.9, -0.9), (0.9, -0.9));
        near(scaled(50, 0.0, 0.0), (0.0, 0.0));
        for percent in (50..=150).step_by(10) {
            for degrees in (0..360).step_by(15) {
                let (sin, cos) = (degrees as f32).to_radians().sin_cos();
                let most = 1.0 / sin.abs().max(cos.abs());
                let mut last = 0.0;
                for step in 0..=100 {
                    let reach = most * step as f32 / 100.0;
                    let (x, y) = scaled(percent, cos * reach, sin * reach);
                    assert!(x.abs() <= 1.0001 && y.abs() <= 1.0001);
                    assert!((x * sin - y * cos).abs() < 1e-4, "turned at {degrees}");
                    let out = x * cos + y * sin;
                    assert!(out + 1e-5 >= last, "fell back at {degrees}, {reach}");
                    last = out;
                }
            }
        }
    }

    #[test]
    fn a_stick_left_alone_and_the_title_s_menus_get_it_as_it_comes() {
        let pad = PadState {
            buttons: 0x1234,
            left_trigger: 0.3,
            left_y: 1.0,
            right_x: 0.5,
            ..Default::default()
        };
        assert_eq!(with(pad, 50, 80, || false), pad);
        assert_eq!(with(pad, 50, 100, || true), PadState { left_y: 0.5, ..pad });
        assert_eq!(
            with(pad, 100, 50, || true),
            PadState {
                right_x: 0.25,
                ..pad
            }
        );
        // Nothing is looked up for a player who leaves both alone.
        with(pad, 100, 100, || unreachable!());
    }
}
