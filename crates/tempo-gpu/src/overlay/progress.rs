//! The pipelines' progress in the top right corner while they are being
//! made (`crate::pipeline`): the metronome, beating, and beside it
//! "Preparing shaders", a bar that fills as they are made and the count;
//! and that the title gets no input yet while it is kept at its menu
//! (`crate::pipeline::holding_input`). With the easter egg on
//! (`tempo_theme::easter_egg`) its loop stands in the metronome's place,
//! framed by a one-pixel line. Painted with egui at the performance
//! overlay's scale ([`super::corner_scale`], [`super::perf::OWN`]).
//!
//! While tempo's start screen shows, which has a metronome of its own, the progress is said
//! there (`crate::start_screen`) and the corner is left empty, unless the easter egg is on.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, pos2, vec2};
use image::RgbaImage;
use image::imageops::{FilterType, resize};
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};

use super::Picture;

/// Around the content, in points: at the left, at the right, and above and below.
const PAD_LEFT: f32 = 12.0;
const PAD_RIGHT: f32 = 16.0;
const PAD_Y: f32 = 11.0;
/// The metronome's size, and the loop's height, in points.
const NEEDLE: egui::Vec2 = vec2(44.0, 52.0);
/// Between it and the words, in points.
const GAP: f32 = 14.0;
/// The words' column at its least: the bar is as wide as it is.
const LEAST_W: f32 = 230.0;
/// The sizes of the text, in points: the words, the count, and what is said of the input.
const TEXT: f32 = 15.0;
const COUNT: f32 = 14.0;
const INPUT: f32 = 13.0;
/// The bar's height, in points.
const BAR_H: f32 = 6.0;
/// The panel's height, in points, and with what is said of the input under the count.
const HEIGHT: f32 = 2.0 * PAD_Y + 60.0;
const HEIGHT_HELD: f32 = HEIGHT + 19.0;
/// Wide enough for any language's words, in points: the picture is cut to what is drawn.
const MOST_W: f32 = 700.0;
/// How often the metronome is painted anew.
const NEEDLE_EVERY: Duration = Duration::from_millis(50);

/// What moves beside the count, at a moment of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Moving {
    /// The metronome, this many seconds into its beat.
    Needle(f64),
    /// The easter egg's loop, at this frame.
    Clip(usize),
}

/// What is shown `since` the start, and how long until the next.
pub(crate) fn moving(since: Duration) -> (Moving, Duration) {
    if tempo_theme::easter_egg::on() {
        let (frame, next) = tempo_theme::easter_egg::clip().at(since);
        (Moving::Clip(frame), next)
    } else {
        (Moving::Needle(since.as_secs_f64()), NEEDLE_EVERY)
    }
}

/// Shows `made` of `of` from the next present on, with `beside` beside them.
pub(crate) fn show(made: u64, of: u64, beside: Moving) {
    let held = crate::pipeline::holding_input();
    let on_screen = matches!(beside, Moving::Needle(_)).then_some(crate::start_screen::Progress {
        made,
        of,
        held,
    });
    if crate::start_screen::say(on_screen) && on_screen.is_some() {
        super::hide_top_right();
        return;
    }
    super::show_in_top_right(Arc::new(move |width, height| {
        let scale = super::corner_scale(height) * super::perf::OWN;
        paint(made, of, held, beside, scale, width)
    }));
}

/// Shows no progress from the next present on.
pub(crate) fn hide() {
    crate::start_screen::say(None);
    super::hide_top_right();
}

/// `1234567` as `1,234,567`.
pub(crate) fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The picture, at `scale` pixels a point, no wider than `output_width`; `held`: the title gets
/// no input yet, which is said under the count.
fn paint(made: u64, of: u64, held: bool, beside: Moving, scale: f32, output_width: u32) -> Picture {
    let height = if held { HEIGHT_HELD } else { HEIGHT };
    let most = ((MOST_W * scale) as u32).min(output_width);
    let size = match beside {
        Moving::Needle(_) => NEEDLE,
        Moving::Clip(_) => vec2(
            (NEEDLE.y * tempo_theme::easter_egg::clip().aspect()).round(),
            NEEDLE.y,
        ),
    };
    let place = Rect::from_min_size(pos2(PAD_LEFT, (height - size.y) / 2.0), size);
    let ground = {
        let [r, g, b, _] = colour::GROUND.to_array();
        [r, g, b]
    };
    let mut right = 0.0_f32;
    let picture = super::paint(most, (height * scale).round() as u32, scale, ground, |ui| {
        let painter = ui.painter();
        if let Moving::Clip(_) = beside {
            // The line just outside the loop, which is laid in after.
            painter.rect_stroke(
                place,
                0.0,
                Stroke::new(1.0 / scale, colour::LINE_STRONG),
                egui::StrokeKind::Outside,
            );
        }
        let x = place.right() + GAP;
        let mut wide = LEAST_W;
        let mut say = |y: f32, font: FontId, ink: Color32, text: &str| {
            let said = painter.text(pos2(x, y), Align2::LEFT_TOP, text, font, ink);
            wide = wide.max(said.width());
        };
        say(
            PAD_Y,
            FontId::proportional(TEXT),
            colour::IVORY,
            tr("overlay.progress.preparing_shaders"),
        );
        say(
            PAD_Y + 41.0,
            FontId::monospace(COUNT),
            colour::TEXT,
            &trf("common.of", &[&thousands(made), &thousands(of)]),
        );
        if held {
            say(
                PAD_Y + 62.0,
                FontId::proportional(INPUT),
                colour::TEXT,
                tr("overlay.progress.the_controls_wait"),
            );
        }
        let part = (made as f32 / of.max(1) as f32).min(1.0);
        let snap = |v: f32| (v * scale).round() / scale;
        let bar = |to: f32, ink: Color32| {
            let y = snap(PAD_Y + 27.0);
            let area = Rect::from_min_max(pos2(snap(x), y), pos2(snap(to), y + snap(BAR_H)));
            painter.rect_filled(area, 0.0, ink);
        };
        bar(x + wide, colour::LINE);
        if part > 0.0 {
            bar(x + part * wide, colour::AMBER);
        }
        right = x + wide + PAD_RIGHT;
        ui.allocate_rect(
            Rect::from_min_size(Pos2::ZERO, vec2(right, height)),
            egui::Sense::hover(),
        );
    });
    let mut picture = cut(picture, ((right * scale).ceil() as u32).min(most));
    match beside {
        Moving::Clip(n) => lay_in(&mut picture, n, place, scale),
        Moving::Needle(time) => lay_needle(&mut picture, time, place, scale, ground),
    }
    picture
}

/// Lays the metronome at `time` of its beat into `picture` over `place` (in points): painted
/// [`FINER`] times as large and brought down, since a painting has no smooth edges of its own
/// and the metronome is all slanted lines.
fn lay_needle(picture: &mut Picture, time: f64, place: Rect, scale: f32, ground: [u8; 3]) {
    const FINER: u32 = 4;
    let x0 = (place.left() * scale).round() as u32;
    let y0 = (place.top() * scale).round() as u32;
    let (w, h) = (
        (place.width() * scale).ceil() as u32,
        (place.height() * scale).ceil() as u32,
    );
    let fine = super::paint(w * FINER, h * FINER, scale * FINER as f32, ground, |ui| {
        let whole = Rect::from_min_size(Pos2::ZERO, place.size());
        tempo_theme::metronome(ui.painter(), whole, time);
    });
    for y in 0..h.min(picture.height.saturating_sub(y0)) {
        for x in 0..w.min(picture.width.saturating_sub(x0)) {
            let mut sum = [0u32; 3];
            for v in 0..FINER {
                let row = (y * FINER + v) * fine.width + x * FINER;
                for p in &fine.pixels[row as usize..(row + FINER) as usize] {
                    for (sum, &c) in sum.iter_mut().zip(p) {
                        *sum += u32::from(c);
                    }
                }
            }
            picture.pixels[((y0 + y) * picture.width + x0 + x) as usize] =
                sum.map(|s| (s / (FINER * FINER)) as u8);
        }
    }
}

/// `picture` cut to its first `width` columns.
fn cut(picture: Picture, width: u32) -> Picture {
    if width >= picture.width {
        return picture;
    }
    let pixels = picture
        .pixels
        .chunks(picture.width as usize)
        .flat_map(|row| row[..width as usize].iter().copied())
        .collect();
    Picture {
        width,
        height: picture.height,
        pixels,
    }
}

/// The loop's frames at the size last laid in, made from its own once per
/// size.
static SIZED: Mutex<Option<((u32, u32), Vec<RgbaImage>)>> = Mutex::new(None);

/// Lays the loop's frame `n` into `picture` over `rect` (in points).
fn lay_in(picture: &mut Picture, n: usize, rect: Rect, scale: f32) {
    let x0 = (rect.left() * scale).round() as u32;
    let y0 = (rect.top() * scale).round() as u32;
    let x1 = ((rect.right() * scale).round() as u32).min(picture.width);
    let y1 = ((rect.bottom() * scale).round() as u32).min(picture.height);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let size = (x1 - x0, y1 - y0);
    let mut sized = SIZED.lock().unwrap_or_else(|e| e.into_inner());
    if sized.as_ref().is_none_or(|(s, _)| *s != size) {
        let frames = tempo_theme::easter_egg::clip()
            .frames
            .iter()
            .map(|(rgba, _)| resize(rgba, size.0, size.1, FilterType::Triangle))
            .collect();
        *sized = Some((size, frames));
    }
    let Some((_, frames)) = sized.as_ref() else {
        return;
    };
    let Some(frame) = frames.get(n) else {
        return;
    };
    for (y, row) in frame.rows().enumerate() {
        let at = (y0 as usize + y) * picture.width as usize + x0 as usize;
        for (x, p) in row.enumerate() {
            let [r, g, b, _] = p.0;
            picture.pixels[at + x] = [r, g, b];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many pixels of `picture` are this colour.
    fn count(picture: &Picture, c: egui::Color32) -> usize {
        let [r, g, b, _] = c.to_array();
        picture.pixels.iter().filter(|&&p| p == [r, g, b]).count()
    }

    #[test]
    fn the_panel_s_ids_are_texts() {
        for text in tempo_theme::text::literals(include_str!("progress.rs")) {
            assert!(tempo_theme::text::known(&text), "lacks {text:?}");
        }
    }

    #[test]
    fn counts_are_grouped_by_thousands() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(18_502), "18,502");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn the_panel_is_cut_to_its_text_and_has_the_metronome_or_the_loop() {
        let before = tempo_theme::text::language();
        tempo_theme::text::set(tempo_theme::text::Language::En);
        let needle = |time| paint(18_502, 60_620, false, Moving::Needle(time), 1.0, 3840);
        let plain = needle(0.5);
        assert_eq!(plain.height, HEIGHT as u32);
        let least = PAD_LEFT + NEEDLE.x + GAP + LEAST_W + PAD_RIGHT;
        assert_eq!(plain.width, least as u32);
        // The bar's filled part is amber: a third of it.
        let bar = LEAST_W * BAR_H * 18_502.0 / 60_620.0;
        let amber = count(&plain, colour::AMBER) as f32;
        assert!(amber > bar - BAR_H && amber < bar + 400.0, "{amber}");
        // The needle beats.
        assert!(needle(1.5).pixels != plain.pixels);
        let egg = paint(18_502, 60_620, true, Moving::Clip(0), 1.0, 3840);
        assert_eq!(egg.height, HEIGHT_HELD as u32);
        assert!(egg.width > plain.width);
        // The loop's line is drawn around it.
        assert!(count(&egg, colour::LINE_STRONG) > 2 * NEEDLE.y as usize);
        // A narrow output cuts it.
        assert!(paint(1, 2, true, Moving::Needle(0.0), 1.0, 100).width <= 100);
        tempo_theme::text::set(before);
    }

    /// The panel in each language, written to `target/overlay-samples` to be looked at:
    /// `cargo test -p tempo-gpu progress_samples -- --ignored`.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn progress_samples() {
        use tempo_theme::text::Language;
        let to =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/overlay-samples");
        std::fs::create_dir_all(&to).expect("the folder");
        let before = tempo_theme::text::language();
        for language in [Language::En, Language::PtBr, Language::De, Language::Ja] {
            tempo_theme::text::set(language);
            // (the painter's fonts are the first language's)
            *super::super::PAINTER.lock().unwrap() = None;
            for (name, held, beside) in [
                ("plain", false, Moving::Needle(0.35)),
                ("held", true, Moving::Needle(1.5)),
                ("loop", true, Moving::Clip(3)),
            ] {
                let p = paint(1_950, 5_012, held, beside, 1.75, 3840);
                let mut file = format!("P6 {} {} 255\n", p.width, p.height).into_bytes();
                file.extend(p.pixels.iter().flatten());
                std::fs::write(
                    to.join(format!("shaders-{name}-{}.ppm", language.code())),
                    file,
                )
                .expect("the picture");
            }
        }
        tempo_theme::text::set(before);
        *super::super::PAINTER.lock().unwrap() = None;
    }
}
