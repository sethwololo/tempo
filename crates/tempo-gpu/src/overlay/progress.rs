//! The pipelines' progress in the top right corner while they are being
//! made (`crate::pipeline`): a ring that fills as they are, and "Preparing
//! shaders" with the count, and that the title gets no input yet while it
//! is kept at its menu (`crate::pipeline::holding_input`); with the easter egg on
//! (`tempo_theme::easter_egg`), its loop to their left, framed by a
//! one-pixel line. Painted with egui at the corners' scale
//! ([`super::corner_scale`]).

use std::sync::{Arc, Mutex};

use egui::{Align2, FontId, Pos2, Rect, Stroke, pos2, vec2};
use image::RgbaImage;
use image::imageops::{FilterType, resize};
use tempo_theme::colour;
use tempo_theme::text::tr;

use super::Picture;

/// Around the content, in points: above and below, and at the sides.
const PAD_Y: f32 = 12.0;
const PAD_X: f32 = 18.0;
/// The ring's diameter and its line, in points.
const RING: f32 = 20.0;
const RING_LINE: f32 = 3.5;
/// The text's size, in points.
const TEXT: f32 = 19.0;
/// The panel's height, in points: the loop does not make it higher.
const HEIGHT: f32 = 2.0 * PAD_Y + RING;
/// Between the loop and the panel's top, bottom and left, in points.
const CLIP_PAD: f32 = 6.0;
/// The loop's height, in points.
const CLIP_H: f32 = HEIGHT - 2.0 * CLIP_PAD;
/// Between the parts, in points.
const GAP: f32 = 12.0;
/// Wide enough for any count, in points: the picture is cut to what is
/// drawn.
const MOST_W: f32 = 900.0;

/// Shows `made` of `of` from the next present on, with the easter egg's
/// frame `frame` if it is on.
pub(crate) fn show(made: u64, of: u64, frame: Option<usize>) {
    let held = crate::pipeline::holding_input();
    super::show_in_top_right(Arc::new(move |width, height| {
        paint(made, of, held, frame, super::corner_scale(height), width)
    }));
}

/// Shows no progress from the next present on.
pub(crate) fn hide() {
    super::hide_top_right();
}

/// `1234567` as `1,234,567`.
fn thousands(n: u64) -> String {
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
/// no input yet, which is said after the count.
fn paint(
    made: u64,
    of: u64,
    held: bool,
    frame: Option<usize>,
    scale: f32,
    output_width: u32,
) -> Picture {
    let clip = frame.map(|n| (n, tempo_theme::easter_egg::clip()));
    let height = HEIGHT;
    let most = ((MOST_W * scale) as u32).min(output_width);
    let mut right = 0.0_f32;
    let mut clip_at: Option<Rect> = None;
    let [r, g, b, _] = colour::BLACK.to_array();
    let picture = super::paint(
        most,
        (height * scale).round() as u32,
        scale,
        [r, g, b],
        |ui| {
            let painter = ui.painter();
            let middle = height / 2.0;
            let mut x = PAD_X;
            if let Some((_, clip)) = clip {
                let rect = Rect::from_min_size(
                    pos2(CLIP_PAD, CLIP_PAD),
                    vec2((CLIP_H * clip.aspect()).round(), CLIP_H),
                );
                // The line just outside the loop, which is laid in after.
                painter.rect_stroke(
                    rect,
                    0.0,
                    Stroke::new(1.0 / scale, colour::LINE_STRONG),
                    egui::StrokeKind::Outside,
                );
                clip_at = Some(rect);
                x = rect.right() + GAP;
            }
            let centre = pos2(x + RING / 2.0, middle);
            let radius = (RING - RING_LINE) / 2.0;
            painter.circle_stroke(centre, radius, Stroke::new(RING_LINE, colour::LINE_STRONG));
            let part = if of == 0 {
                1.0
            } else {
                made as f32 / of as f32
            };
            if part > 0.0 {
                painter.add(egui::Shape::line(
                    arc(centre, radius, part),
                    Stroke::new(RING_LINE, colour::AMBER),
                ));
            }
            x += RING + GAP;
            let words = painter.text(
                pos2(x, middle),
                Align2::LEFT_CENTER,
                format!("{} · ", tr("overlay.progress.preparing_shaders")),
                FontId::proportional(TEXT),
                colour::TEXT,
            );
            let count = painter.text(
                pos2(words.right(), middle),
                Align2::LEFT_CENTER,
                format!("{} / {}", thousands(made), thousands(of)),
                FontId::monospace(TEXT),
                colour::IVORY,
            );
            let last = if held {
                painter.text(
                    pos2(count.right(), middle),
                    Align2::LEFT_CENTER,
                    format!(
                        " · {}",
                        tr("overlay.progress.input_waits_until_they_are_ready")
                    ),
                    FontId::proportional(TEXT),
                    colour::TEXT,
                )
            } else {
                count
            };
            right = last.right() + PAD_X;
            ui.allocate_rect(
                Rect::from_min_size(Pos2::ZERO, vec2(right, height)),
                egui::Sense::hover(),
            );
        },
    );
    let mut picture = cut(picture, ((right * scale).ceil() as u32).min(most));
    if let (Some((n, _)), Some(rect)) = (clip, clip_at) {
        lay_in(&mut picture, n, rect, scale);
    }
    picture
}

/// The points along a ring's arc from the top, clockwise, for `part` of
/// the way round.
fn arc(centre: Pos2, radius: f32, part: f32) -> Vec<Pos2> {
    let steps = (64.0 * part).ceil().max(2.0) as usize;
    (0..=steps)
        .map(|i| {
            let angle = std::f32::consts::TAU * part * i as f32 / steps as f32;
            centre + radius * vec2(angle.sin(), -angle.cos())
        })
        .collect()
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
    fn the_panel_is_cut_to_its_text_and_widens_with_the_loop() {
        let plain = paint(18_502, 60_620, false, None, 1.0, 3840);
        assert_eq!(plain.height, HEIGHT as u32);
        assert!(plain.width > 200 && plain.width < (MOST_W as u32) / 2);
        // The ring's filled part is amber.
        assert!(count(&plain, colour::AMBER) > 10);
        let egg = paint(18_502, 60_620, true, Some(0), 1.0, 3840);
        // The loop fits the count's height.
        assert_eq!(egg.height, plain.height);
        let clip_w = (CLIP_H * tempo_theme::easter_egg::clip().aspect()).round() as u32;
        assert!(egg.width + 1 >= plain.width + clip_w);
        // The loop's line is drawn around it.
        assert!(count(&egg, colour::LINE_STRONG) > 2 * clip_w as usize);
        // A narrow output cuts it.
        assert!(paint(1, 2, true, None, 1.0, 100).width <= 100);
    }
}
