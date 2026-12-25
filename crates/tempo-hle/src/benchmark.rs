//! The benchmark's side of the runtime (`tempo benchmark`, `apps/tempo` `benchmark.rs`): the card
//! that stands over the picture while a scene is made ready, the key that ends it, and the run's
//! end. The player's pad and keys reach neither the title nor the menu while it runs
//! (`crate::modules::gameinput`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::{Align2, Rect, pos2, vec2};
use tempo_gpu::overlay;
use tempo_theme::text::{tr, trf};
use tempo_theme::{bold, colour, semibold};

/// Ends the benchmark, with the hand on the keyboard: Escape.
const STOP: u8 = 0x1B;

/// What the card says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// The scene's name in its description, and which one it is of how many.
    pub scene: String,
    pub number: usize,
    pub of: usize,
    /// The pipelines still to be made.
    pub shaders: u64,
}

/// Whether there is a text `id`.
pub fn has_text(id: &str) -> bool {
    tempo_theme::text::known(id)
}

/// Shows `card` over the whole picture from the next frame on.
pub fn show(card: &Card) {
    let card = card.clone();
    overlay::show_dialog(Arc::new(move |width, height| paint(&card, width, height)));
}

/// The picture shows from the next frame on.
pub fn hide() {
    overlay::hide_dialog();
}

/// The card for an output `width` x `height`: the scene's name in the middle, under it how far
/// the benchmark is, and at the foot the key that ends it.
fn paint(card: &Card, width: u32, height: u32) -> overlay::Picture {
    let scale = overlay::dialog_scale(height);
    let [r, g, b, _] = colour::GROUND.to_array();
    overlay::paint(width, height, scale, [r, g, b], |ui| {
        let all = ui.max_rect();
        let painter = ui.painter();
        let middle = all.center();
        let mark = Rect::from_center_size(middle - vec2(0.0, 150.0), vec2(140.0, 140.0));
        tempo_theme::mark(painter, mark);
        let text = |y: f32, text: &str, font, colour| {
            painter.text(
                middle + vec2(0.0, y),
                Align2::CENTER_CENTER,
                text,
                font,
                colour,
            );
        };
        let scene = scene_name(&card.scene);
        text(0.0, &scene, bold(44.0), colour::IVORY);
        let of = trf("benchmark.scene_of", &[&card.number, &card.of]);
        text(48.0, &of, semibold(20.0), colour::DIM);
        // The scenes gone by, this one and those to come.
        let (gap, high) = (6.0, 4.0);
        let each = (360.0 - gap * (card.of as f32 - 1.0)) / card.of as f32;
        for n in 0..card.of {
            let at = pos2(middle.x - 180.0 + n as f32 * (each + gap), middle.y + 84.0);
            let colour = if n < card.number {
                colour::AMBER
            } else {
                colour::LINE
            };
            painter.rect_filled(Rect::from_min_size(at, vec2(each, high)), 2, colour);
        }
        let doing = if card.shaders > 0 {
            trf("benchmark.compiling", &[&card.shaders])
        } else {
            tr("benchmark.loading").to_owned()
        };
        text(
            116.0,
            &doing,
            egui::FontId::proportional(18.0),
            colour::TEXT,
        );
        painter.text(
            pos2(middle.x, all.bottom() - 48.0),
            Align2::CENTER_CENTER,
            tr("benchmark.stop"),
            egui::FontId::proportional(16.0),
            colour::DIM,
        );
    })
}

/// A scene's name in the player's words; one of another file than ours is said by its id.
pub fn scene_name(id: &str) -> String {
    let text = format!("benchmark.scenes.{id}");
    if tempo_theme::text::known(&text) {
        tr(&text).to_owned()
    } else {
        id.to_owned()
    }
}

/// The keys held in a poll of the title's input, in a benchmark's run.
pub(crate) fn input(keys: impl Iterator<Item = u8>) {
    if stops(keys) {
        end("stopped by the player", 1);
    }
}

/// Whether the key that ends the benchmark was pressed: held now, and not in the poll before.
fn stops(mut keys: impl Iterator<Item = u8>) -> bool {
    // (held at the first poll is not a press)
    static HELD: AtomicBool = AtomicBool::new(true);
    let held = keys.any(|k| k == STOP);
    !HELD.swap(held, Ordering::Relaxed) && held
}

/// Ends the run as the console ends a title, with `code`: 0 for a benchmark that has its result.
pub fn end(why: &'static str, code: u32) {
    crate::modules::lifecycle::end_title(why, code, Box::new(|| {}));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_ends_it_once_it_is_pressed_anew() {
        // Held since before the run (it closed something in the launcher): not a press.
        assert!(!stops([STOP].into_iter()));
        assert!(!stops([0x41].into_iter()));
        assert!(stops([0x41, STOP].into_iter()));
        assert!(!stops([STOP].into_iter()), "still held");
    }

    /// The card, to be looked at: `cargo test -p tempo-hle benchmark_card -- --ignored`.
    #[test]
    #[ignore = "writes a picture"]
    fn benchmark_card_sample() {
        let card = Card {
            scene: "neon".to_owned(),
            number: 2,
            of: 7,
            shaders: 0,
        };
        let p = paint(&card, 1920, 1080);
        let mut out = format!("P6\n{} {}\n255\n", p.width, p.height).into_bytes();
        out.extend(p.pixels.iter().flatten());
        let path = std::env::temp_dir().join("tempo-benchmark-card.ppm");
        std::fs::write(&path, out).unwrap();
        println!("{}", path.display());
    }
}
