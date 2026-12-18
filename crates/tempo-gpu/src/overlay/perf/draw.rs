//! The performance overlay's picture: a [`Reading`] painted at one of the three levels, with
//! the theme's fonts and colours, on a ground the frame shows through.
//!
//! Sizes are in points, of which the corner panels' scale makes pixels
//! ([`super::super::corner_scale`]) times the player's own; a level that would not fit the
//! output at that scale is drawn smaller. A figure is in the monospaced font, so that its
//! digits keep their places from one refresh to the next; a name is in the proportional one.
//! Bars and lines are laid on whole pixels.

use egui::{Align2, Color32, FontId, Rect, pos2, vec2};
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};

use super::super::{CORNER_INSET, Glass, corner_scale, paint_glass};
use super::{Group, Level, Look, Reading, Vram};

/// Around the content.
const PAD: f32 = 14.0;
/// The compact strip's height, and the baseline of its text.
const STRIP: f32 = 38.0;
const STRIP_BASE: f32 = 25.5;
/// The standard level's width; the detailed one is two columns, each [`COLUMN`] wide inside,
/// [`BETWEEN`] apart with a line between them: the frame at the left, memory at the right.
const STANDARD_W: f32 = 320.0;
const COLUMN: f32 = 316.0;
const BETWEEN: f32 = 28.0;
const DETAILED_W: f32 = 2.0 * (PAD + COLUMN) + BETWEEN;
/// The most a level takes (the compact one's width with frame generation's rate and five
/// digits a figure; the others' heights with every row): the picture is cut to what is drawn.
const COMPACT_MOST: (f32, f32) = (640.0, STRIP);
const STANDARD_MOST_H: f32 = 290.0;
const DETAILED_MOST_H: f32 = 460.0;
/// A row of a name and its figure: its height, and its baseline below its top.
const ROW: f32 = 24.0;
const ROW_BASE: f32 = 17.0;
/// The sizes of the text: a figure and a name in a row, a unit after a figure, a short name
/// in capitals (FPS, GPU), and the rate at the head.
const FIGURE: f32 = 16.0;
const NAME: f32 = 16.0;
const UNIT: f32 = 13.0;
const CAPS: f32 = 13.5;
const HEAD: f32 = 38.0;
/// The graph's height, and the frame time at its top: fixed, so that a bar's height reads the
/// same from one moment to the next. Its lines stand at a frame's time at 60 and at 30 fps.
const GRAPH_H: f32 = 64.0;
const GRAPH_TOP_MS: f32 = 40.0;
const GUIDES: [(f32, &str); 2] = [(1000.0 / 60.0, "60"), (1000.0 / 30.0, "30")];
/// A frame longer than this many medians is a hitch.
const HITCH: f32 = 1.5;
/// Where a row's bar starts after its name, and the room its figure has at the right.
const BAR_FROM: f32 = 50.0;
const BAR_FIGURE: f32 = 118.0;
const BAR_H: f32 = 6.0;
/// The corners' radius.
const ROUND: f32 = 7.0;
/// The overlay's size beside the corner panels' at the same scale: its text is smaller in
/// points than theirs, and is read during play.
const OWN: f32 = 7.0 / 6.0;
/// The widest level, at that size.
pub(super) const WIDEST: u32 = (DETAILED_W.max(COMPACT_MOST.0) * OWN) as u32 + 1;

/// The rate frame generation presents at.
const GENERATED: Color32 = colour::OK;
/// Under a bar and the graph, and a line across them.
const TRACK: Color32 = Color32::from_rgba_premultiplied(22, 22, 22, 22);
const LABEL_GROUND: Color32 = Color32::from_rgba_premultiplied(5, 5, 5, 170);
const GUIDE: Color32 = Color32::from_rgba_premultiplied(56, 56, 56, 56);

/// A group's colour in the card's memory, distinct from the others' on a dark ground.
fn group_colour(group: Group) -> Color32 {
    let [r, g, b] = match group {
        Group::Streamed => [86, 156, 255],
        Group::Textures => [255, 146, 72],
        Group::Mirror => [96, 206, 124],
        Group::Geometry => [184, 124, 255],
        Group::RayTracing => [255, 98, 124],
        Group::FrameGen => [244, 124, 206],
        Group::Other => [150, 154, 164],
        Group::Free => [92, 100, 118],
    };
    Color32::from_rgb(r, g, b)
}

fn group_name(group: Group) -> &'static str {
    match group {
        Group::Streamed => tr("overlay.perf.streamed_textures"),
        Group::Textures => tr("overlay.perf.textures"),
        Group::Mirror => tr("overlay.perf.game_memory_mirror"),
        Group::Geometry => tr("overlay.perf.geometry"),
        Group::RayTracing => tr("overlay.perf.ray_tracing"),
        Group::FrameGen => tr("overlay.perf.frame_generation"),
        Group::Other => tr("common.other"),
        Group::Free => tr("overlay.perf.free"),
    }
}

/// The fonts the overlay writes in.
#[derive(Clone, Copy)]
enum Face {
    Plain,
    Semibold,
    Mono,
}

impl Face {
    fn font(self, size: f32) -> FontId {
        match self {
            Face::Plain => FontId::proportional(size),
            Face::Semibold => tempo_theme::semibold(size),
            Face::Mono => FontId::monospace(size),
        }
    }

    /// The font's ascent as a part of its size (the fonts' own tables: Work Sans 0.930,
    /// Nordwand Mono 1.000): a text's baseline is that far below its top.
    fn ascent(self) -> f32 {
        match self {
            Face::Plain | Face::Semibold => 0.93,
            Face::Mono => 1.0,
        }
    }

    /// How high its capitals and digits stand over the baseline, as a part of its size (the
    /// same tables: 0.66 and 0.71).
    fn capital(self) -> f32 {
        match self {
            Face::Plain | Face::Semibold => 0.66,
            Face::Mono => 0.71,
        }
    }
}

/// A piece of text: its font, size, colour and words.
type Piece<'a> = (Face, f32, Color32, &'a str);

/// A short name in capitals, a unit after a figure, a row's name, and a figure.
fn caps(text: &str) -> Piece<'_> {
    (Face::Semibold, CAPS, colour::DIM, text)
}

fn unit(text: &str) -> Piece<'_> {
    (Face::Plain, UNIT, colour::DIM, text)
}

fn name(text: &str) -> Piece<'_> {
    (Face::Plain, NAME, colour::DIM, text)
}

fn value(text: &str) -> Piece<'_> {
    (Face::Mono, FIGURE, colour::IVORY, text)
}

struct Pen<'a> {
    painter: &'a egui::Painter,
    /// Pixels a point.
    scale: f32,
}

impl Pen<'_> {
    fn snap(&self, v: f32) -> f32 {
        (v * self.scale).round() / self.scale
    }

    /// One pixel, in points.
    fn pixel(&self) -> f32 {
        1.0 / self.scale
    }

    /// `pieces` one after the other from `x`, their baselines at `y`: where they end.
    fn left(&self, mut x: f32, y: f32, pieces: &[Piece]) -> f32 {
        for &(face, size, tint, text) in pieces {
            let at = pos2(x, y - face.ascent() * size);
            x = self
                .painter
                .text(at, Align2::LEFT_TOP, text, face.font(size), tint)
                .right();
        }
        x
    }

    /// `pieces` one after the other, the last ending at `x`, their baselines at `y`: where
    /// they start.
    fn right(&self, mut x: f32, y: f32, pieces: &[Piece]) -> f32 {
        for &(face, size, tint, text) in pieces.iter().rev() {
            let at = pos2(x, y - face.ascent() * size);
            x = self
                .painter
                .text(at, Align2::RIGHT_TOP, text, face.font(size), tint)
                .left();
        }
        x
    }

    /// A short name in capitals from `x`, before a figure `beside` points high whose baseline
    /// is `y`: smaller than the figure, it stands at the middle of the figure's digits, not
    /// on their baseline, where it would look dropped. Where it ends.
    fn label(&self, x: f32, y: f32, text: &str, beside: f32) -> f32 {
        let lift = (Face::Mono.capital() * beside - Face::Semibold.capital() * CAPS) / 2.0;
        self.left(x, y - lift.max(0.0), &[caps(text)])
    }

    /// How wide `pieces` are, one after the other.
    fn width(&self, pieces: &[Piece]) -> f32 {
        pieces
            .iter()
            .map(|&(face, size, tint, text)| {
                self.painter
                    .layout_no_wrap(text.to_owned(), face.font(size), tint)
                    .size()
                    .x
            })
            .sum()
    }

    /// A filled box on whole pixels, a pixel at least each way.
    fn fill(&self, x0: f32, y0: f32, x1: f32, y1: f32, tint: Color32) {
        let (x0, y0) = (self.snap(x0), self.snap(y0));
        let (x1, y1) = (
            self.snap(x1).max(x0 + self.pixel()),
            self.snap(y1).max(y0 + self.pixel()),
        );
        self.painter
            .rect_filled(Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)), 0.0, tint);
    }

    /// A bar from `x0` to `x1` around `middle`: its track, and `parts` (each a share of the
    /// width, 0 to 1, and its colour) one after the other from the left; a mark at `mark` of
    /// the width, a little taller than the bar.
    fn bar(
        &self,
        (x0, x1): (f32, f32),
        middle: f32,
        height: f32,
        parts: &[(f32, Color32)],
        mark: Option<f32>,
    ) {
        let (top, bottom) = (middle - height / 2.0, middle + height / 2.0);
        self.fill(x0, top, x1, bottom, TRACK);
        let mut from = x0;
        for &(share, tint) in parts {
            let share = if share.is_nan() { 0.0 } else { share };
            let to = (from + share.clamp(0.0, 1.0) * (x1 - x0)).min(x1);
            if self.snap(to) > self.snap(from) {
                self.fill(from, top, to, bottom, tint);
            }
            from = to;
        }
        if let Some(mark) = mark {
            let at = self.snap(x0 + mark.clamp(0.0, 1.0) * (x1 - x0)).min(x1) - self.pixel();
            self.fill(
                at,
                top - 2.0,
                at + 2.0 * self.pixel(),
                bottom + 2.0,
                colour::IVORY,
            );
        }
    }
}

/// `v` with `decimals` decimals in `width` places, or a dash in them where it is not known.
fn figure(v: f32, width: usize, decimals: usize) -> String {
    if v.is_finite() {
        format!("{v:>width$.decimals$}")
    } else {
        format!("{:>width$}", "-")
    }
}

/// A frame time as it is written: with a decimal under 100 ms.
fn time(ms: f32) -> String {
    if !ms.is_finite() {
        "-".to_owned()
    } else if ms < 99.95 {
        format!("{ms:.1}")
    } else {
        format!("{ms:.0}")
    }
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1u32 << 30)
}

/// A size as the groups' rows give it: GB with a decimal from 1 GB on, else MB; the figure
/// and its unit.
fn size(bytes: u64) -> (String, &'static str) {
    if bytes >= 1 << 30 {
        (format!("{:.1}", gb(bytes)), " GB")
    } else {
        (format!("{}", bytes >> 20), " MB")
    }
}

/// The pixels a point the overlay is drawn at on an output of `output` pixels: the corner
/// panels' own times the player's, less where `most` points (the level's most) would not
/// fit inside the corner's inset.
fn scale_for(look: Look, output: (u32, u32), most: (f32, f32)) -> f32 {
    let corner = corner_scale(output.1);
    let inset = 2.0 * CORNER_INSET as f32 * corner;
    let fit = ((output.0 as f32 - inset) / most.0).min((output.1 as f32 - inset) / most.1);
    // (in eighths, as the corner's own scale, so that edges fall the same each time)
    let fit = (fit * 8.0).floor() / 8.0;
    (corner * OWN * look.scale).min(fit).max(0.25)
}

/// The overlay for `reading`, as `look` says, on an output of `output` pixels.
pub(super) fn paint(reading: &Reading, look: Look, output: (u32, u32)) -> Glass {
    let most = match look.level {
        Level::Compact => COMPACT_MOST,
        Level::Standard => (STANDARD_W, STANDARD_MOST_H),
        Level::Detailed => (DETAILED_W, DETAILED_MOST_H),
    };
    let scale = scale_for(look, output, most);
    let pixels = |points: f32| (points * scale).ceil() as u32;
    let ground = Color32::from_rgba_unmultiplied(
        colour::BLACK.r(),
        colour::BLACK.g(),
        colour::BLACK.b(),
        (look.opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
    );
    let mut glass = paint_glass(
        (pixels(most.0).min(output.0), pixels(most.1).min(output.1)),
        scale,
        |ui| {
            let painter = ui.painter();
            // The ground first, under the rest: its size is known once the rest is laid
            // out.
            let under = painter.add(egui::Shape::Noop);
            let pen = Pen { painter, scale };
            let took = match look.level {
                Level::Compact => compact(&pen, reading),
                Level::Standard => standard(&pen, reading),
                Level::Detailed => detailed(&pen, reading),
            };
            painter.set(
                under,
                egui::Shape::rect_filled(Rect::from_min_size(pos2(0.0, 0.0), took), 0.0, ground),
            );
            took
        },
    );
    round(&mut glass, ROUND * scale);
    glass
}

/// Rounds the picture's corners at `radius` pixels: a pixel keeps the part of itself that is
/// inside the quarter circle (the painting has no smooth edges of its own).
fn round(glass: &mut Glass, radius: f32) {
    let (w, h) = (glass.width as usize, glass.height as usize);
    let r = radius.min(w as f32 / 2.0).min(h as f32 / 2.0);
    let n = r.ceil() as usize;
    for y in 0..n {
        for x in 0..n {
            // From the circle's centre to the pixel's middle.
            let (dx, dy) = (r - (x as f32 + 0.5), r - (y as f32 + 0.5));
            let keep = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            if keep >= 1.0 {
                continue;
            }
            for (px, py) in [
                (x, y),
                (w - 1 - x, y),
                (x, h - 1 - y),
                (w - 1 - x, h - 1 - y),
            ] {
                for channel in &mut glass.pixels[py * w + px] {
                    *channel = (f32::from(*channel) * keep).round() as u8;
                }
            }
        }
    }
}

/// The compact level: one strip. The size it takes.
fn compact(pen: &Pen, r: &Reading) -> egui::Vec2 {
    let y = STRIP_BASE;
    fn value(text: &str) -> Piece<'_> {
        (Face::Mono, FIGURE + 1.0, colour::IVORY, text)
    }
    let between = |x: f32| {
        pen.fill(x + 11.0, 11.0, x + 11.0 + pen.pixel(), STRIP - 11.0, GUIDE);
        x + 22.0
    };
    let (rate, ms) = r.rate.unwrap_or((f32::NAN, f32::NAN));
    let rate = figure(rate, 3, 0);
    let mut x = pen.left(
        PAD,
        y,
        &[(Face::Mono, 21.0, colour::AMBER, &rate), caps(" FPS")],
    );
    if let Some(shown) = r.shown {
        let shown = format!(" ({shown:.0})");
        x = pen.left(x, y, &[(Face::Mono, FIGURE + 1.0, GENERATED, &shown)]);
    }
    x = between(x);
    x = pen.left(x, y, &[value(&figure(ms, 5, 1)), unit(" ms")]);
    x = between(x);
    let percent = |v: f32| format!("{}%", figure(v, 3, 0));
    let big = FIGURE + 1.0;
    x = pen.label(x, y, "GPU ", big);
    x = pen.left(x, y, &[value(&percent(r.busy))]);
    x = between(x);
    x = pen.label(x, y, "CPU ", big);
    x = pen.left(x, y, &[value(&percent(r.cpu_share))]);
    if let Some(v) = &r.vram {
        x = between(x);
        let used = format!("{:.1}/{:.1}", gb(v.used), gb(v.budget));
        let tint = if v.used > v.budget {
            colour::ORANGE
        } else {
            colour::IVORY
        };
        x = pen.label(x, y, "VRAM ", big);
        x = pen.left(x, y, &[(Face::Mono, big, tint, &used), unit(" GB")]);
    }
    vec2(x + PAD, STRIP)
}

/// A row of a name and, at the right, its figure.
fn row(pen: &Pen, (x0, x1): (f32, f32), y: f32, label: &str, figure: &[Piece]) {
    pen.left(x0, y + ROW_BASE, &[name(label)]);
    pen.right(x1, y + ROW_BASE, figure);
}

/// A row of a short name, a bar and a figure with its unit, the three on one middle line.
fn bar_row(
    pen: &Pen,
    (x0, x1): (f32, f32),
    y: f32,
    label: &str,
    (parts, mark): (&[(f32, Color32)], Option<f32>),
    figure: &[Piece],
) {
    pen.label(x0, y + ROW_BASE, label, FIGURE);
    let middle = y + ROW_BASE - Face::Mono.capital() * FIGURE / 2.0;
    pen.bar((x0 + BAR_FROM, x1 - BAR_FIGURE), middle, BAR_H, parts, mark);
    pen.right(x1, y + ROW_BASE, figure);
}

fn percent(v: f32) -> String {
    if v.is_finite() {
        format!("{v:.0}%")
    } else {
        "-".to_owned()
    }
}

/// The frame, from `x.0` to `x.1` under `y`: the title's rate, large, with the rate frame
/// generation presents at after it and a frame's time at the right; the lows; the graph; the
/// card's and the processor's time a frame; and, `detailed`, the rest of what is known of
/// the frame. Where it ends.
fn frames(pen: &Pen, r: &Reading, (x0, x1): (f32, f32), mut y: f32, detailed: bool) -> f32 {
    let (rate, ms) = r.rate.unwrap_or((f32::NAN, f32::NAN));
    let base = y + 28.0;
    let rate = if rate.is_finite() {
        format!("{rate:.0}")
    } else {
        "-".to_owned()
    };
    let after = pen.left(
        x0,
        base,
        &[
            (Face::Mono, HEAD, colour::AMBER, &rate),
            (Face::Semibold, CAPS + 1.0, colour::DIM, " FPS"),
        ],
    );
    if let Some(shown) = r.shown {
        let shown = format!("  ({shown:.0})");
        pen.left(
            after,
            base,
            &[(Face::Mono, FIGURE + 2.0, GENERATED, &shown)],
        );
    }
    pen.right(
        x1,
        base,
        &[
            (Face::Mono, FIGURE + 2.0, colour::IVORY, &time(ms)),
            unit(" ms"),
        ],
    );
    y = base + 12.0;

    // A row of a name and, at the right, a frame time as the rate it makes and itself.
    let rate_and_time = |y: f32, label: &str, ms: Option<f32>, tint: Color32| {
        pen.left(x0, y + ROW_BASE, &[name(label)]);
        match ms {
            Some(ms) => {
                let (rate, ms) = (format!("{:.0}", 1000.0 / ms.max(0.001)), time(ms));
                let ms = format!("{ms:>7}");
                pen.right(
                    x1,
                    y + ROW_BASE,
                    &[
                        (Face::Mono, FIGURE, tint, &rate),
                        unit(" fps"),
                        (Face::Mono, FIGURE, tint, &ms),
                        unit(" ms"),
                    ],
                );
            }
            None => {
                pen.right(x1, y + ROW_BASE, &[(Face::Mono, FIGURE, colour::DIM, "-")]);
            }
        }
    };
    rate_and_time(
        y,
        tr("overlay.perf.1_low"),
        r.lows.map(|l| l[0]),
        colour::IVORY,
    );
    y += ROW;
    if detailed {
        rate_and_time(
            y,
            tr("overlay.perf.0_1_low"),
            r.lows.map(|l| l[1]),
            colour::IVORY,
        );
        y += ROW;
        rate_and_time(
            y,
            tr("overlay.perf.longest_frame"),
            r.lows.map(|l| l[2]),
            colour::TEXT,
        );
        y += ROW;
    }

    y += 6.0;
    graph(pen, r, (x0, x1), y);
    y += GRAPH_H + 8.0;

    // The card's and the processor's time a frame, each bar its part of the frame's: the
    // fuller one is what the frame waits on.
    for (label, part) in [("GPU", r.gpu), ("CPU", r.cpu)] {
        bar_row(
            pen,
            (x0, x1),
            y,
            label,
            (&[(part / ms, colour::AMBER)], None),
            &[value(&time(part)), unit(" ms")],
        );
        y += ROW;
    }
    if detailed {
        row(
            pen,
            (x0, x1),
            y,
            tr("overlay.perf.gpu_load"),
            &[value(&percent(r.busy))],
        );
        y += ROW;
        let idle = time(r.idle);
        let idle = [value(&idle), unit(" ms")];
        row(pen, (x0, x1), y, tr("overlay.perf.gpu_idle"), &idle);
        y += ROW;
        let load = percent(r.cpu_share);
        row(
            pen,
            (x0, x1),
            y,
            tr("overlay.perf.cpu_load"),
            &[value(&load)],
        );
        y += ROW;
        let copied = if r.copied.is_finite() {
            format!("{:.0}", r.copied)
        } else {
            "-".to_owned()
        };
        let copied = [value(&copied), unit(" MB")];
        row(
            pen,
            (x0, x1),
            y,
            tr("overlay.perf.copied_per_frame"),
            &copied,
        );
        y += ROW;
    }
    y
}

/// The shaders being compiled, if any, from `x.0` to `x.1` under `y`: how many, and
/// `detailed`, how many now and how many wait. Where it ends.
fn compiling(pen: &Pen, r: &Reading, (x0, x1): (f32, f32), mut y: f32, detailed: bool) -> f32 {
    if r.making + r.queued == 0 {
        return y;
    }
    let count = if detailed {
        trf("overlay.perf.now_queued", &[&r.making, &r.queued])
    } else {
        (r.making + r.queued).to_string()
    };
    let label = [(
        Face::Plain,
        NAME,
        colour::ORANGE,
        tr("overlay.perf.compiling_shaders"),
    )];
    let face = if detailed { Face::Plain } else { Face::Mono };
    let count = [(face, FIGURE, colour::ORANGE, count.as_str())];
    pen.left(x0, y + ROW_BASE, &label);
    // Where a language's words leave the count no room beside them, it goes under.
    if pen.width(&label) + pen.width(&count) + 10.0 > x1 - x0 {
        y += ROW - 3.0;
    }
    pen.right(x1, y + ROW_BASE, &count);
    y + ROW
}

/// The card's memory in use over its budget: orange past it.
fn over(used: u64, budget: u64) -> Color32 {
    if used > budget {
        colour::ORANGE
    } else {
        colour::IVORY
    }
}

/// The standard level: one column. The size it takes.
fn standard(pen: &Pen, r: &Reading) -> egui::Vec2 {
    let x = (PAD, STANDARD_W - PAD);
    let mut y = frames(pen, r, x, PAD, false);
    if let Some(v) = &r.vram {
        // In use of the budget, with a mark at what the layer aims to keep under.
        let whole = v.budget.max(v.used).max(1) as f32;
        let used = format!("{:.1}/{:.1}", gb(v.used), gb(v.budget));
        let fill = if v.used > v.budget {
            colour::ORANGE
        } else {
            colour::SAND
        };
        bar_row(
            pen,
            x,
            y,
            "VRAM",
            (
                &[(v.used as f32 / whole, fill)],
                Some(v.target as f32 / whole),
            ),
            &[
                (Face::Mono, FIGURE, over(v.used, v.budget), &used),
                unit(" GB"),
            ],
        );
        y += ROW;
    }
    y = compiling(pen, r, x, y, false);
    vec2(STANDARD_W, y + PAD - 4.0)
}

/// The detailed level: the frame in a column at the left, memory and what is being made in
/// one at the right, a line between them. The size it takes.
fn detailed(pen: &Pen, r: &Reading) -> egui::Vec2 {
    let left = (PAD, PAD + COLUMN);
    let right = (left.1 + BETWEEN, left.1 + BETWEEN + COLUMN);
    let a = frames(pen, r, left, PAD, true);
    let mut b = PAD;
    if let Some(v) = &r.vram {
        b = memory(pen, v, right, b);
        if let Some((used, budget)) = v.shared {
            let (figure, of) = size(used);
            let shared = [(Face::Mono, FIGURE, over(used, budget), &*figure), unit(of)];
            row(
                pen,
                right,
                b,
                tr("overlay.perf.shared_memory_in_use"),
                &shared,
            );
            b += ROW;
        }
    }
    let ram = format!("{:.1}", gb(r.ram));
    row(pen, right, b, "RAM", &[value(&ram), unit(" GB")]);
    b += ROW;
    row(
        pen,
        right,
        b,
        tr("overlay.perf.pipelines"),
        &[value(&r.pipelines.to_string())],
    );
    b += ROW;
    b = compiling(pen, r, right, b, true);
    let bottom = a.max(b);
    let line = left.1 + BETWEEN / 2.0;
    pen.fill(line, PAD, line + pen.pixel(), bottom - 4.0, GUIDE);
    vec2(DETAILED_W, bottom + PAD - 4.0)
}

/// The last frames' times from `x.0` to `x.1` under `top`, the newest at the right: a bar
/// each, as high as its time on the graph's fixed scale, a hitch and a frame past the
/// scale's top in colours of their own; lines at [`GUIDES`].
fn graph(pen: &Pen, r: &Reading, (x0, x1): (f32, f32), top: f32) {
    let bottom = top + GRAPH_H;
    pen.fill(x0, top, x1, bottom, TRACK);
    let (x0, x1) = (pen.snap(x0), pen.snap(x1));
    // A bar is two points wide, on whole pixels, and the frames shown are those there is
    // room for.
    let wide = (2.0 * pen.scale).round().max(1.0) / pen.scale;
    let room = ((x1 - x0) / wide + 0.01).floor() as usize;
    let shown = &r.times[r.times.len().saturating_sub(room)..];
    let mut x = x1 - shown.len() as f32 * wide;
    for &ms in shown {
        let tint = if ms > GRAPH_TOP_MS {
            colour::ERROR
        } else if ms > HITCH * r.median {
            colour::ORANGE
        } else {
            colour::SAND
        };
        let high = (ms / GRAPH_TOP_MS).clamp(0.0, 1.0) * GRAPH_H;
        pen.fill(x, bottom - high, x + wide, bottom, tint);
        x += wide;
    }
    for (ms, label) in GUIDES {
        let at = pen.snap(bottom - ms / GRAPH_TOP_MS * GRAPH_H);
        pen.fill(x0, at, x1, at + pen.pixel(), GUIDE);
        // The line's rate above its left end, on a ground of its own: the bars reach it.
        let label =
            pen.painter
                .layout_no_wrap(label.to_owned(), FontId::monospace(11.5), colour::TEXT);
        let size = label.size();
        let (left, top) = (x0 + pen.pixel(), at - size.y);
        pen.fill(left, top, left + size.x + 4.0, at, LABEL_GROUND);
        pen.painter
            .galley(pos2(left + 2.0, top), label, colour::TEXT);
    }
}

/// The card's memory at the detailed level, from `x.0` to `x.1` under `y`: what is in use,
/// large, on the baseline the frame's rate has in its column; a bar of the groups one after
/// the other, largest first, on a scale whose whole is the largest of what is in use, the
/// limit and the budget, with a mark at the limit; the limit the layer keeps under and the
/// budget Windows gives, each named; and a row for each group. Where it ends.
fn memory(pen: &Pen, v: &Vram, (x0, x1): (f32, f32), mut y: f32) -> f32 {
    let base = y + 28.0;
    let used = format!("{:.1}", gb(v.used));
    pen.label(x0, base, "VRAM", HEAD - 12.0);
    pen.right(
        x1,
        base,
        &[
            (Face::Mono, HEAD - 12.0, over(v.used, v.budget), &used),
            (Face::Semibold, CAPS + 1.0, colour::DIM, " GB"),
        ],
    );
    y = base + 18.0;
    let held: u64 = v.groups.iter().map(|g| g.1).sum();
    let whole = v.budget.max(v.used).max(held).max(1) as f32;
    let parts: Vec<(f32, Color32)> = v
        .groups
        .iter()
        .map(|&(g, bytes)| (bytes as f32 / whole, group_colour(g)))
        .collect();
    pen.bar((x0, x1), y, 8.0, &parts, Some(v.target as f32 / whole));
    y += 10.0;
    // The bar's two measures, each by its sign on the bar: the mark, and the bar's whole.
    for (label, bytes, limit) in [
        (tr("overlay.perf.tempos_limit"), v.target, true),
        (tr("overlay.perf.windows_budget"), v.budget, false),
    ] {
        let base = y + ROW_BASE;
        if limit {
            pen.fill(x0 + 3.0, base - 11.0, x0 + 5.0, base + 1.0, colour::IVORY);
        } else {
            pen.fill(x0, base - 8.0, x0 + 9.0, base - 2.0, GUIDE);
        }
        pen.left(x0 + 16.0, base, &[name(label)]);
        let figure = format!("{:.1}", gb(bytes));
        pen.right(x1, base, &[value(&figure), unit(" GB")]);
        y += ROW;
    }
    y += 2.0;
    for &(group, bytes) in &v.groups {
        let base = y + 15.0;
        pen.fill(x0, base - 9.0, x0 + 9.0, base, group_colour(group));
        pen.left(
            x0 + 16.0,
            base,
            &[(Face::Plain, 15.0, colour::TEXT, group_name(group))],
        );
        let (figure, unit) = size(bytes);
        pen.right(
            x1,
            base,
            &[
                (Face::Mono, 15.0, colour::IVORY, &figure),
                (Face::Plain, UNIT, colour::DIM, unit),
            ],
        );
        y += 21.0;
    }
    y + 3.0
}

#[cfg(test)]
mod tests {
    use super::super::super::Corner;
    use super::*;

    /// A reading as a run in the city gives it.
    fn sample() -> Reading {
        let times: Vec<f32> = (0..360)
            .map(|i| match i {
                300 => 46.0,
                120 | 250 => 31.0,
                i => 16.0 + (i % 7) as f32 * 0.4,
            })
            .collect();
        Reading {
            rate: Some((58.4, 17.1)),
            shown: None,
            median: 17.2,
            times,
            lows: Some([24.9, 41.0, 46.0]),
            busy: 96.0,
            copied: 12.0,
            gpu: 16.2,
            cpu: 9.4,
            idle: 0.9,
            cpu_share: 23.0,
            ram: 11 << 30,
            vram: Some(Vram {
                used: 10_300 << 20,
                target: 12_400 << 20,
                budget: 15_200 << 20,
                shared: Some((700 << 20, 16 << 30)),
                groups: vec![
                    (Group::Streamed, 4_200 << 20),
                    (Group::Mirror, 2_100 << 20),
                    (Group::Textures, 1_300 << 20),
                    (Group::Geometry, 900 << 20),
                    (Group::Free, 700 << 20),
                    (Group::RayTracing, 600 << 20),
                    (Group::Other, 300 << 20),
                    (Group::FrameGen, 200 << 20),
                ],
            }),
            pipelines: 18_422,
            making: 8,
            queued: 131,
        }
    }

    fn look(level: Level, opacity: f32) -> Look {
        Look {
            level,
            corner: Corner::TopLeft,
            scale: 1.0,
            opacity,
        }
    }

    const LEVELS: [Level; 3] = [Level::Compact, Level::Standard, Level::Detailed];

    #[test]
    fn the_overlay_s_ids_are_texts() {
        for text in tempo_theme::text::literals(include_str!("draw.rs")) {
            assert!(tempo_theme::text::known(&text), "lacks {text:?}");
        }
    }

    #[test]
    fn each_level_is_cut_to_what_it_draws_and_fits_its_most() {
        let output = (2560, 1440);
        let sizes = LEVELS.map(|level| {
            let look = look(level, 0.75);
            let glass = paint(&sample(), look, output);
            assert_eq!(glass.pixels.len(), (glass.width * glass.height) as usize);
            let scale = scale_for(look, output, (1.0, 1.0));
            (glass.width as f32 / scale, glass.height as f32 / scale)
        });
        let [compact, standard, detailed] = sizes;
        assert!(
            compact.0 < COMPACT_MOST.0 && compact.1 <= STRIP + 1.0,
            "{compact:?}"
        );
        assert!(
            standard.0 <= STANDARD_W + 1.0 && standard.1 < STANDARD_MOST_H,
            "{standard:?}"
        );
        assert!(
            detailed.0 <= DETAILED_W + 1.0 && detailed.1 < DETAILED_MOST_H,
            "{detailed:?}"
        );
        assert!(detailed.1 > standard.1 && standard.1 > compact.1);
        assert!(detailed.0 > 2.0 * standard.0, "two columns: {detailed:?}");
    }

    #[test]
    fn the_ground_is_as_opaque_as_asked_and_the_corners_are_clear() {
        for level in LEVELS {
            let glass = paint(&sample(), look(level, 0.5), (1920, 1080));
            let at = |x: u32, y: u32| glass.pixels[(y * glass.width + x) as usize];
            assert_eq!(at(0, 0)[3], 0, "{level:?}");
            assert_eq!(at(glass.width - 1, glass.height - 1)[3], 0, "{level:?}");
            // Between the edge and the content, the ground alone: premultiplied.
            let [r, g, b, a] = at(3, glass.height / 2);
            assert!((127..=128).contains(&a), "{level:?}: {a}");
            assert!(r <= 4 && g <= 4 && b <= 4, "{level:?}: {r} {g} {b}");
            // No pixel's colour is over its alpha.
            assert!(
                glass
                    .pixels
                    .iter()
                    .all(|&[r, g, b, a]| r <= a && g <= a && b <= a),
                "{level:?}"
            );
            let opaque = paint(&sample(), look(level, 1.0), (1920, 1080));
            assert_eq!(
                opaque.pixels[(3 + opaque.width * (opaque.height / 2)) as usize][3],
                255
            );
        }
    }

    #[test]
    fn a_level_that_does_not_fit_the_output_is_drawn_smaller() {
        let big = Look {
            scale: 2.0,
            ..look(Level::Detailed, 0.75)
        };
        let glass = paint(&sample(), big, (1280, 720));
        assert!(glass.height <= 720 - 2 * CORNER_INSET, "{}", glass.height);
        let empty = paint(&Reading::default(), look(Level::Detailed, 0.75), (640, 360));
        assert!(empty.height <= 360 && empty.width <= 640);
    }

    /// The three levels in each language over a picture, written to `target/overlay-samples`
    /// to be looked at: `cargo test -p tempo-gpu overlay_samples -- --ignored`.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn overlay_samples() {
        use tempo_theme::text::Language;
        let to =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/overlay-samples");
        std::fs::create_dir_all(&to).expect("the folder");
        let with_generation = Reading {
            shown: Some(116.0),
            ..sample()
        };
        let before = tempo_theme::text::language();
        for (language, output) in [
            (Language::En, (1920u32, 1080u32)),
            (Language::PtBr, (1280, 720)),
            (Language::De, (2560, 1440)),
            (Language::Ru, (3840, 2160)),
            (Language::Ja, (1920, 1080)),
        ] {
            tempo_theme::text::set(language);
            // The painter's fonts are the first language's: the names in another script
            // need the fonts made again, as the layer does at its start.
            *super::super::super::PAINTER.lock().unwrap() = None;
            let mut y = 24u32;
            let mut frame = image::RgbaImage::from_fn(output.0, output.1, |x, y| {
                let v = ((x / 64 + y / 64) % 2) as u8;
                image::Rgba([40 + 120 * v, 90 + 60 * v, 150 - 70 * v, 255])
            });
            for (reading, level) in [
                (&with_generation, Level::Compact),
                (&sample(), Level::Standard),
                (&with_generation, Level::Detailed),
            ] {
                let glass = paint(reading, look(level, 0.75), output);
                for (i, &[r, g, b, a]) in glass.pixels.iter().enumerate() {
                    let (px, py) = (24 + i as u32 % glass.width, y + i as u32 / glass.width);
                    if px >= output.0 || py >= output.1 {
                        continue;
                    }
                    let under = frame.get_pixel_mut(px, py);
                    let over = |c: u8, u: u8| c + (u16::from(u) * u16::from(255 - a) / 255) as u8;
                    *under =
                        image::Rgba([over(r, under[0]), over(g, under[1]), over(b, under[2]), 255]);
                }
                y += glass.height + 24;
            }
            // (a PPM: the workspace's `image` writes no format one can look at)
            let (w, h) = (output.0.min(1100), y.min(output.1));
            let mut file = format!("P6 {w} {h} 255\n").into_bytes();
            for py in 0..h {
                for px in 0..w {
                    file.extend_from_slice(&frame.get_pixel(px, py).0[..3]);
                }
            }
            std::fs::write(
                to.join(format!("{}-{}.ppm", language.code(), output.1)),
                file,
            )
            .expect("the picture");
        }
        tempo_theme::text::set(before);
        *super::super::super::PAINTER.lock().unwrap() = None;
        // What a painting takes, at the scale of a 4K output on a display at 150%: the
        // present that follows a refresh waits for it.
        for level in LEVELS {
            let look = Look {
                scale: 1.5,
                ..look(level, 0.75)
            };
            let mut took: Vec<f64> = (0..40)
                .map(|_| {
                    let at = std::time::Instant::now();
                    std::hint::black_box(paint(&with_generation, look, (3840, 2160)));
                    at.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            took.sort_by(f64::total_cmp);
            println!(
                "{level:?}: {:.2} ms a painting (median of 40), {:.2} the longest",
                took[20], took[39]
            );
        }
    }
}
