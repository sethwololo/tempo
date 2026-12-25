//! The performance overlay's picture: a [`Reading`] painted at one of its levels, with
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
use super::{Filmed, Group, Level, Look, Reading, Vram};

/// Around the content of the standard and the detailed level: at the sides, and above and below.
const PAD: f32 = 15.0;
const PAD_Y: f32 = 11.0;
/// The two levels' width: the detailed one goes on under the standard one's.
const WIDE: f32 = 326.0;
/// The compact strip: around its content at the sides, its height, the baseline of its text,
/// between two figures, and the top and the height of the line of frames under them.
const STRIP_PAD: f32 = 13.0;
const STRIP: f32 = 51.0;
const STRIP_BASE: f32 = 26.0;
const STRIP_GAP: f32 = 18.0;
const TICKS: f32 = 37.0;
const TICKS_H: f32 = 7.0;
/// The most a level takes (the compact one's width with frame generation's rate; the others'
/// heights with every row): the picture is cut to what is drawn.
const COMPACT_MOST: (f32, f32) = (740.0, STRIP);
const STANDARD_MOST_H: f32 = 300.0;
const DETAILED_MOST_H: f32 = 760.0;
const BENCHMARK_MOST_H: f32 = 480.0;
/// The scene's name at the head of the benchmark's level, and the line of how far it is.
const SCENE: f32 = 17.0;
const DONE_H: f32 = 3.0;
/// A row of a name and its figure: its height, and its baseline below its top.
const ROW: f32 = 26.0;
const ROW_BASE: f32 = 18.0;
/// A row of the card's memory by what is in it.
const GROUP: f32 = 24.0;
/// The sizes of the text: a figure and a name, what follows a figure, and the rate, at the head
/// and in the strip.
const TEXT: f32 = 15.0;
const UNIT: f32 = 13.0;
const HEAD: f32 = 40.0;
const STRIP_HEAD: f32 = 23.0;
/// The graph's height, and the frame time at its top: fixed, so that a bar's height reads the
/// same from one moment to the next. Its lines stand at a frame's time at 60 and at 30 fps.
const GRAPH_H: f32 = 58.0;
const GRAPH_TOP_MS: f32 = 52.0;
const GUIDES: [(f32, &str); 2] = [(1000.0 / 60.0, "60"), (1000.0 / 30.0, "30")];
/// A frame longer than this many medians is a hitch.
const HITCH: f32 = 1.5;
/// The strip's line: how far a millisecond is along it, and the least between two frames of the
/// median time, which a high rate widens it for.
const TICK_MS: f32 = 0.42;
const TICK_LEAST: f32 = 4.0;
/// Where a row's bar starts after its name, and the room its figure has at the right.
const BAR_FROM: f32 = 54.0;
const BAR_FIGURE: f32 = 134.0;
const BAR_H: f32 = 5.0;
/// The bar of the card's memory by what is in it, and between two of its parts.
const PARTS_H: f32 = 9.0;
const PARTS_GAP: f32 = 2.0;
/// The corners' radius.
const ROUND: f32 = 4.0;
/// The widest level.
pub(super) const WIDEST: u32 = (WIDE.max(COMPACT_MOST.0) * super::OWN) as u32 + 1;

/// The rate frame generation presents at.
const GENERATED: Color32 = colour::OK;
/// Under a bar and the graph, and a line across them.
const TRACK: Color32 = Color32::from_rgba_premultiplied(36, 36, 36, 36);
const GRAPH_GROUND: Color32 = Color32::from_rgba_premultiplied(18, 18, 18, 18);
const LABEL_GROUND: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 153);
const RULE: Color32 = Color32::from_rgba_premultiplied(41, 41, 41, 41);

/// A group's colour in the card's memory: always its own, whatever else is in use, and told
/// from its neighbours' on the overlay's ground by those who tell colours apart less, too.
fn group_colour(group: Group) -> Color32 {
    let [r, g, b] = match group {
        Group::Streamed => [0x33, 0x8C, 0xED],
        Group::Textures => [0xE7, 0x66, 0x24],
        Group::Mirror => [0x00, 0xA8, 0x88],
        Group::Geometry => [0xD2, 0x8E, 0x05],
        Group::RayTracing => [0xE2, 0x4D, 0x8B],
        Group::FrameGen => [0x0A, 0xAC, 0x23],
        Group::Other => [0x96, 0x8C, 0x84],
        Group::Free => [0x5F, 0x59, 0x4F],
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
    Bold,
    Mono,
}

impl Face {
    fn font(self, size: f32) -> FontId {
        match self {
            Face::Plain => FontId::proportional(size),
            Face::Bold => tempo_theme::bold(size),
            Face::Mono => FontId::monospace(size),
        }
    }

    /// The font's ascent as a part of its size (the fonts' own tables: Work Sans 0.930,
    /// Nordwand Mono 1.000): a text's baseline is that far below its top.
    fn ascent(self) -> f32 {
        match self {
            Face::Plain | Face::Bold => 0.93,
            Face::Mono => 1.0,
        }
    }
}

/// How high Nordwand Mono's digits stand over the baseline, as a part of its size.
const DIGIT: f32 = 0.71;

/// A piece of text: its font, size, colour and words.
type Piece<'a> = (Face, f32, Color32, &'a str);

/// A name, a figure, and what follows a figure: its unit, or what it is a part of.
fn name(text: &str) -> Piece<'_> {
    (Face::Plain, TEXT, colour::TEXT, text)
}

fn value(text: &str) -> Piece<'_> {
    (Face::Mono, TEXT, colour::IVORY, text)
}

fn unit(text: &str) -> Piece<'_> {
    (Face::Mono, UNIT, colour::TEXT, text)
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

    /// The title's rate, `size` points high, from `x` on the baseline `y`: where it ends. Its
    /// font's digits are not all as wide: it has the room of as many of the widest, so that what
    /// follows it keeps its place.
    fn rate(&self, x: f32, y: f32, size: f32, rate: f32) -> f32 {
        fn head(size: f32, text: &str) -> Piece<'_> {
            (Face::Bold, size, colour::AMBER, text)
        }
        let text = whole(rate);
        let end = self.left(x, y, &[head(size, &text)]);
        end.max(x + self.width(&[head(size, &"0".repeat(text.len()))]))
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

    /// A bar from `x0` to `x1` around `middle`, filled for `share` of its width (0 to 1).
    fn bar(&self, (x0, x1): (f32, f32), middle: f32, share: f32, tint: Color32) {
        let (top, bottom) = (middle - BAR_H / 2.0, middle + BAR_H / 2.0);
        self.fill(x0, top, x1, bottom, TRACK);
        if share > 0.0 {
            self.fill(x0, top, x0 + share.min(1.0) * (x1 - x0), bottom, tint);
        }
    }

    /// An upright line from `x0` to `x1`, which need not be on whole pixels: a column it covers
    /// in part has that part of it. Frames a fraction of a pixel nearer than others would else
    /// look a whole one nearer.
    fn tick(&self, x0: f32, x1: f32, (top, bottom): (f32, f32), tint: Color32) {
        let (from, to) = (x0 * self.scale, x1 * self.scale);
        for column in from.floor() as i32..to.ceil() as i32 {
            let at = column as f32;
            let covers = to.min(at + 1.0) - from.max(at);
            if covers > 0.0 {
                let (left, right) = (at / self.scale, (at + 1.0) / self.scale);
                self.fill(left, top, right, bottom, tint.gamma_multiply(covers));
            }
        }
    }

    /// A line across, from `x.0` to `x.1`.
    fn rule(&self, (x0, x1): (f32, f32), y: f32) {
        let y = self.snap(y);
        self.fill(x0, y, x1, y + self.pixel(), RULE);
    }
}

/// A whole figure, or a dash where it is not known.
fn whole(v: f32) -> String {
    if v.is_finite() {
        format!("{v:.0}")
    } else {
        "-".to_owned()
    }
}

fn percent(v: f32) -> String {
    if v.is_finite() {
        format!("{v:.0}%")
    } else {
        "-".to_owned()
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

fn over(used: u64, budget: u64) -> bool {
    used > budget && budget > 0
}

/// The ink of a figure, or of a bar, of what is in use: orange past its budget.
fn use_ink(used: u64, budget: u64) -> Color32 {
    if over(used, budget) {
        colour::ERROR
    } else {
        colour::IVORY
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
    (corner * super::OWN * look.scale).min(fit).max(0.25)
}

/// The overlay for `reading`, as `look` says, on an output of `output` pixels.
pub(super) fn paint(reading: &Reading, look: Look, output: (u32, u32)) -> Glass {
    let most = match look.level {
        Level::Compact => COMPACT_MOST,
        Level::Standard => (WIDE, STANDARD_MOST_H),
        Level::Detailed => (WIDE, DETAILED_MOST_H),
        Level::Benchmark => (WIDE, BENCHMARK_MOST_H),
    };
    let scale = scale_for(look, output, most);
    let pixels = |points: f32| (points * scale).ceil() as u32;
    let ground = Color32::from_rgba_unmultiplied(
        colour::GROUND.r(),
        colour::GROUND.g(),
        colour::GROUND.b(),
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
                level => column(&pen, reading, level),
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

/// The compact level: one strip of figures, and under them the last frames, as a line of ticks
/// ([`ticks`]). The size it takes.
fn compact(pen: &Pen, r: &Reading) -> egui::Vec2 {
    let y = STRIP_BASE;
    let (rate, ms) = r.rate.unwrap_or((f32::NAN, f32::NAN));
    let mut x = pen.rate(STRIP_PAD, y, STRIP_HEAD, rate);
    if let Some(shown) = r.shown {
        let shown = trf("overlay.perf.on_screen", &[&whole(shown)]);
        x = pen.left(
            x + STRIP_GAP / 2.0,
            y,
            &[(Face::Plain, TEXT, GENERATED, &shown)],
        );
    }
    // A figure has the room of as many characters as it is likely to have, so that what follows
    // it stays where it is while it changes.
    let digit = pen.width(&[value("0")]);
    let mut put = |label: &str, figure: &str, room: usize, ink: Color32| {
        x += STRIP_GAP;
        if !label.is_empty() {
            x = pen.left(x, y, &[(Face::Plain, TEXT - 1.0, colour::TEXT, label)]) + 7.0;
        }
        let end = pen.left(x, y, &[(Face::Mono, TEXT, ink, figure)]);
        x = end.max(x + room as f32 * digit);
    };
    put("", &format!("{} ms", time(ms)), 7, colour::IVORY);
    put("GPU", &percent(r.busy), 4, colour::IVORY);
    put("CPU", &percent(r.cpu_share), 3, colour::IVORY);
    if let Some(v) = &r.vram {
        let used = format!("{:.1}/{:.1} GB", gb(v.used), gb(v.budget));
        put("VRAM", &used, 12, use_ink(v.used, v.budget));
    }
    put("RAM", &format!("{:.1} GB", gb(r.ram)), 7, colour::IVORY);
    ticks(pen, r, (STRIP_PAD, x));
    vec2(x + STRIP_PAD, STRIP)
}

/// The last frames along the strip, the newest at the right: a tick each, as far from the one
/// before as the frame took, and a hitch's gap crossed by a line. At an even pace they are as
/// even as a beat.
fn ticks(pen: &Pen, r: &Reading, (x0, x1): (f32, f32)) {
    let each = if r.median > 0.0 {
        TICK_MS.max(TICK_LEAST / r.median)
    } else {
        TICK_MS
    };
    let high = (TICKS, TICKS + TICKS_H);
    let mut x = x1 - 2.0;
    for &ms in r.times.iter().rev() {
        if x < x0 {
            break;
        }
        pen.tick(x, x + 2.0, high, colour::AMBER);
        let before = x - ms * each;
        if ms > HITCH * r.median {
            let top = pen.snap(TICKS + TICKS_H / 2.0 - 1.0);
            let from = (before + 3.0).max(x0);
            if x - 1.0 > from {
                pen.fill(from, top, x - 1.0, top + 2.0, colour::ERROR);
            }
        }
        x = before;
    }
}

/// A row of a name and, at the right, its figure.
fn row(pen: &Pen, (x0, x1): (f32, f32), y: f32, label: &str, figure: &[Piece]) -> f32 {
    pen.left(x0, y + ROW_BASE, &[name(label)]);
    pen.right(x1, y + ROW_BASE, figure);
    y + ROW
}

/// A row of a short name, a bar filled for `share` of it and a figure, the three on one middle
/// line.
fn bar_row(
    pen: &Pen,
    (x0, x1): (f32, f32),
    y: f32,
    label: &str,
    (share, ink): (f32, Color32),
    figure: &[Piece],
) -> f32 {
    let middle = y + ROW_BASE - DIGIT * TEXT / 2.0;
    pen.bar((x0 + BAR_FROM, x1 - BAR_FIGURE), middle, share, ink);
    row(pen, (x0, x1), y, label, figure)
}

/// The head of the benchmark's level: the scene's name, which one it is of how many, and a line
/// filled as far as it is. Where it ends.
fn scene(pen: &Pen, s: &Filmed, (x0, x1): (f32, f32)) -> f32 {
    let base = PAD_Y + 15.0;
    pen.left(x0, base, &[(Face::Bold, SCENE, colour::IVORY, &s.name)]);
    let which = format!("{}/{}", s.number, s.of);
    pen.right(x1, base, &[unit(&which)]);
    let top = base + 10.0;
    pen.fill(x0, top, x1, top + DONE_H, TRACK);
    if s.done > 0.0 {
        pen.fill(
            x0,
            top,
            x0 + s.done * (x1 - x0),
            top + DONE_H,
            colour::AMBER,
        );
    }
    top + DONE_H
}

/// The standard level; the detailed one, which goes on where it ends; and the benchmark's, under
/// its scene: the title's rate, large, with the rate frame generation presents at (or a frame's time) at the right; the
/// graph; the lows; the card's and the processor's time a frame and how busy each is; and
/// memory. The size it takes.
fn column(pen: &Pen, r: &Reading, level: Level) -> egui::Vec2 {
    let x = (PAD, WIDE - PAD);
    let detailed = level == Level::Detailed;
    let filmed = r.filmed.as_ref().filter(|_| level == Level::Benchmark);
    let (rate, ms) = r.rate.unwrap_or((f32::NAN, f32::NAN));
    let base = filmed.map_or(PAD_Y, |s| scene(pen, s, x) + 7.0) + 33.0;
    let after = pen.rate(x.0, base, HEAD, rate);
    pen.left(after + 7.0, base, &[name("fps")]);
    match r.shown {
        Some(shown) => {
            let shown = trf("overlay.perf.on_screen", &[&whole(shown)]);
            pen.right(x.1, base, &[(Face::Plain, TEXT, GENERATED, &shown)]);
        }
        None => {
            pen.right(x.1, base, &[value(&time(ms)), unit(" ms")]);
        }
    }
    let mut y = base + 11.0;
    graph(pen, r, x, y);
    y += GRAPH_H + 3.0;

    // The slowest hundredth and thousandth of the frames as the rate they make, which is what
    // the rate at the head is read against; the longest one as its time.
    let low = |i: usize| match r.lows {
        Some(l) => whole(1000.0 / l[i].max(0.001)),
        None => "-".to_owned(),
    };
    let two = |pen: &Pen, y: f32, label: &str, figure: &str, of: &str| {
        row(pen, x, y, label, &[value(figure), unit(of)])
    };
    if let Some(s) = filmed {
        y = two(pen, y, tr("benchmark.average"), &whole(s.average), " fps");
    }
    y = two(pen, y, tr("overlay.perf.1_low"), &low(0), " fps");
    if detailed || filmed.is_some() {
        y = two(pen, y, tr("overlay.perf.0_1_low"), &low(1), " fps");
        let longest = r.lows.map_or("-".to_owned(), |l| time(l[2]));
        y = two(pen, y, tr("overlay.perf.longest_frame"), &longest, " ms");
        pen.rule(x, y + 4.0);
        y += 8.0;
    }

    // A figure's percent has the room of three digits, so that the time before it keeps its
    // place.
    for (label, part, busy) in [("GPU", r.gpu, r.busy), ("CPU", r.cpu, r.cpu_share)] {
        y = bar_row(
            pen,
            x,
            y,
            label,
            (busy / 100.0, colour::IVORY),
            &[
                value(&time(part)),
                value(" ms"),
                unit(&format!("{:>5}", percent(busy))),
            ],
        );
        if let Some(s) = filmed.filter(|s| label == "GPU" && s.clock > 0) {
            y = two(
                pen,
                y,
                tr("benchmark.card_clock"),
                &s.clock.to_string(),
                " MHz",
            );
        }
    }
    if let Some(v) = r.vram.as_ref().filter(|_| !detailed) {
        let ink = use_ink(v.used, v.budget);
        let share = v.used as f32 / v.budget.max(v.used).max(1) as f32;
        y = bar_row(
            pen,
            x,
            y,
            "VRAM",
            (share, ink),
            &memory_used(v.used, v.budget).pieces(ink),
        );
    }
    let share = r.ram as f32 / r.ram_of.max(r.ram).max(1) as f32;
    let ram = memory_used(r.ram, r.ram_of);
    y = bar_row(
        pen,
        x,
        y,
        "RAM",
        (share, colour::IVORY),
        &ram.pieces(colour::IVORY),
    );
    if detailed {
        y = two(pen, y, tr("overlay.perf.gpu_idle"), &time(r.idle), " ms");
        y = two(
            pen,
            y,
            tr("overlay.perf.copied_per_frame"),
            &whole(r.copied),
            " MB",
        );
        y = row(
            pen,
            x,
            y,
            tr("overlay.perf.pipelines"),
            &[value(&r.pipelines.to_string())],
        );
    }
    if r.making + r.queued > 0 {
        let count = (r.making + r.queued).to_string();
        y = row(
            pen,
            x,
            y,
            tr("overlay.perf.compiling_shaders"),
            &[value(&count)],
        );
    }
    if let Some(v) = r.vram.as_ref().filter(|_| detailed) {
        pen.rule(x, y + 4.0);
        y = memory(pen, v, x, y + 8.0);
    }
    vec2(WIDE, y + PAD_Y - 3.0)
}

/// What is in use, and of how much (nothing where that is not known): the figure, and what
/// follows it.
struct Used(String, String);

fn memory_used(used: u64, of: u64) -> Used {
    let of = match of {
        0 => " GB".to_owned(),
        // (as the PC's memory is)
        of if of % (1 << 30) == 0 => format!(" /{} GB", of >> 30),
        of => format!(" /{:.1} GB", gb(of)),
    };
    Used(format!("{:.1}", gb(used)), of)
}

impl Used {
    fn pieces(&self, ink: Color32) -> [Piece<'_>; 2] {
        [(Face::Mono, TEXT, ink, &self.0), unit(&self.1)]
    }
}

/// The last frames' times from `x.0` to `x.1` under `top`, the newest at the right: a bar
/// each, as high as its time on the graph's fixed scale, a hitch in orange; lines at
/// [`GUIDES`].
fn graph(pen: &Pen, r: &Reading, (x0, x1): (f32, f32), top: f32) {
    let bottom = top + GRAPH_H;
    pen.fill(x0, top, x1, bottom, GRAPH_GROUND);
    let (x0, x1) = (pen.snap(x0), pen.snap(x1));
    // A bar and the gap after it, on whole pixels; the frames shown are those there is room for.
    let pitch = (3.0 * pen.scale).round().max(2.0) / pen.scale;
    let bar = pitch - pen.snap(1.0).max(pen.pixel());
    let room = ((x1 - x0) / pitch + 0.01).floor() as usize;
    let shown = &r.times[r.times.len().saturating_sub(room)..];
    let mut x = x1 - shown.len() as f32 * pitch;
    for &ms in shown {
        let tint = if ms > HITCH * r.median {
            colour::ERROR
        } else {
            colour::DIM
        };
        let high = (ms / GRAPH_TOP_MS).clamp(0.0, 1.0) * GRAPH_H;
        pen.fill(x, bottom - high, x + bar, bottom, tint);
        x += pitch;
    }
    for (ms, label) in GUIDES {
        let at = pen.snap(bottom - ms / GRAPH_TOP_MS * GRAPH_H);
        pen.fill(x0, at, x1, at + pen.pixel(), LABEL_GROUND);
        // The line's rate above its left end, on a ground of its own: the bars reach it.
        let ink = colour::IVORY;
        let label = pen
            .painter
            .layout_no_wrap(label.to_owned(), FontId::monospace(11.5), ink);
        let size = label.size();
        let top = at - size.y;
        pen.fill(x0, top, x0 + size.x + 4.0, at, LABEL_GROUND);
        pen.painter.galley(pos2(x0 + 2.0, top), label, ink);
    }
}

/// The card's memory at the detailed level, from `x.0` to `x.1` under `y`: what is in use of the
/// budget Windows gives; a bar of what it is, whose whole is that budget (or what is in use,
/// past it); a row for each of its parts, in an order that is always the same; the limit the
/// layer keeps under; and the PC's memory the card uses besides. Where it ends.
fn memory(pen: &Pen, v: &Vram, x: (f32, f32), mut y: f32) -> f32 {
    let (x0, x1) = x;
    let used = memory_used(v.used, v.budget);
    y = row(pen, x, y, "VRAM", &used.pieces(use_ink(v.used, v.budget)));
    y += 1.0;
    let held: u64 = v.groups.iter().map(|g| g.1).sum();
    let whole = v.budget.max(v.used).max(held).max(1) as f32;
    let mut from = x0;
    let gap = pen.snap(PARTS_GAP).max(pen.pixel());
    for &(group, bytes) in &v.groups {
        let to = from + bytes as f32 / whole * (x1 - x0);
        if to - from > gap {
            pen.fill(from, y, to - gap, y + PARTS_H, group_colour(group));
        }
        from = to;
    }
    if x1 - from > gap {
        pen.fill(from, y, x1, y + PARTS_H, TRACK);
    }
    y += PARTS_H + 5.0;
    for &(group, bytes) in &v.groups {
        let base = y + 16.0;
        pen.fill(x0, base - 10.0, x0 + 10.0, base, group_colour(group));
        pen.left(
            x0 + 19.0,
            base,
            &[(Face::Plain, TEXT - 1.0, colour::TEXT, group_name(group))],
        );
        let figure = format!("{:.1}", gb(bytes));
        pen.right(
            x1,
            base,
            &[(Face::Mono, TEXT - 1.0, colour::IVORY, &figure)],
        );
        y += GROUP;
    }
    let gb_row = |y: f32, label: &str, bytes: u64, ink: Color32| {
        let used = memory_used(bytes, 0);
        row(pen, x, y, label, &used.pieces(ink))
    };
    y = gb_row(y, tr("overlay.perf.tempos_limit"), v.target, colour::IVORY);
    if let Some((used, budget)) = v.shared {
        let ink = use_ink(used, budget);
        y = gb_row(y, tr("overlay.perf.shared"), used, ink);
    }
    y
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
            ram_of: 32 << 30,
            vram: Some(Vram {
                used: 10_300 << 20,
                target: 12_400 << 20,
                budget: 15_200 << 20,
                shared: Some((700 << 20, 16 << 30)),
                groups: vec![
                    (Group::Streamed, 4_200 << 20),
                    (Group::Textures, 1_300 << 20),
                    (Group::Mirror, 2_100 << 20),
                    (Group::Geometry, 900 << 20),
                    (Group::RayTracing, 600 << 20),
                    (Group::FrameGen, 200 << 20),
                    (Group::Other, 300 << 20),
                    (Group::Free, 700 << 20),
                ],
            }),
            pipelines: 18_422,
            making: 8,
            queued: 131,
            filmed: Some(Filmed {
                name: tr("benchmark.scenes.drive").to_owned(),
                number: 8,
                of: 8,
                done: 0.62,
                average: 57.3,
                clock: 2775,
            }),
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

    const LEVELS: [Level; 4] = [
        Level::Compact,
        Level::Standard,
        Level::Detailed,
        Level::Benchmark,
    ];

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
        let [compact, standard, detailed, benchmark] = sizes;
        assert!(
            compact.0 < COMPACT_MOST.0 && compact.1 <= STRIP + 1.0,
            "{compact:?}"
        );
        assert!(
            standard.0 <= WIDE + 1.0 && standard.1 < STANDARD_MOST_H,
            "{standard:?}"
        );
        // One column, as wide as the standard level's, further down.
        assert!(
            detailed.0 == standard.0 && detailed.1 < DETAILED_MOST_H,
            "{detailed:?}"
        );
        assert!(detailed.1 > 2.0 * standard.1 && standard.1 > compact.1);
        assert!(
            benchmark.0 == standard.0 && benchmark.1 < BENCHMARK_MOST_H,
            "{benchmark:?}"
        );
    }

    #[test]
    fn the_strip_is_as_wide_for_a_reading_as_for_the_next() {
        let wide =
            |reading: &Reading| paint(reading, look(Level::Compact, 0.75), (2560, 1440)).width;
        let before = wide(&sample());
        let after = wide(&Reading {
            rate: Some((61.2, 16.3)),
            busy: 100.0,
            cpu_share: 9.0,
            ram: 9_800 << 20,
            ..sample()
        });
        assert_eq!(before, after);
    }

    #[test]
    fn the_strip_has_a_tick_a_frame_and_a_line_across_a_hitch() {
        let count = |reading: &Reading, tint: Color32| {
            let glass = paint(reading, look(Level::Compact, 1.0), (2560, 1440));
            let scale = scale_for(look(Level::Compact, 1.0), (2560, 1440), COMPACT_MOST);
            let row = ((TICKS + TICKS_H / 2.0) * scale) as u32;
            let at = |x: u32| glass.pixels[(row * glass.width + x) as usize];
            (0..glass.width)
                .filter(|&x| at(x)[..3] == tint.to_array()[..3])
                .count()
        };
        let even = Reading {
            times: vec![16.7; 200],
            median: 16.7,
            ..sample()
        };
        let mut late = even.clone();
        late.times[190] = 60.0;
        assert_eq!(count(&even, colour::ERROR), 0);
        assert!(count(&even, colour::AMBER) > 40);
        assert!(count(&late, colour::ERROR) > 10);
        // A hitch takes the room of the frames there was no time for.
        assert!(count(&late, colour::AMBER) < count(&even, colour::AMBER));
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
            for (got, whole) in [r, g, b].into_iter().zip(colour::GROUND.to_array()) {
                assert!(got.abs_diff(whole / 2) <= 1, "{level:?}: {r} {g} {b}");
            }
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
                (&sample(), Level::Benchmark),
            ] {
                let glass = paint(reading, look(level, 0.75), output);
                // The benchmark's beside the others.
                let (x, top) = match level {
                    Level::Benchmark => (24 + (WIDE * 1.5) as u32 * output.1 / 1080, 90),
                    _ => (24, y),
                };
                for (i, &[r, g, b, a]) in glass.pixels.iter().enumerate() {
                    let (px, py) = (x + i as u32 % glass.width, top + i as u32 / glass.width);
                    if px >= output.0 || py >= output.1 {
                        continue;
                    }
                    let under = frame.get_pixel_mut(px, py);
                    let over = |c: u8, u: u8| c + (u16::from(u) * u16::from(255 - a) / 255) as u8;
                    *under =
                        image::Rgba([over(r, under[0]), over(g, under[1]), over(b, under[2]), 255]);
                }
                if level != Level::Benchmark {
                    y += glass.height + 24;
                }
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
