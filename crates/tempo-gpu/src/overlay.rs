//! Panels the layer draws over the frame it presents: the settings menu
//! (`tempo_hle::settings`, painted there) in the middle, over the frame
//! blurred ([`backdrop`]), the
//! performance overlay ([`perf`]) in a corner of the player's choice, and the
//! pipelines' progress ([`progress`]) in the top right
//! one, each shown and hidden on its own; and a dialog painted elsewhere
//! (`tempo_hle`'s profile picker) in the middle, over them all.
//! Drawn on the host side, at the output size, after the title's frame is
//! copied into the swap chain's buffer.
//!
//! A panel is drawn into pixels on the processor once per
//! change of its content ([`paint`]: egui, with its software renderer and
//! its fonts), into an upload buffer of its own. An opaque one is copied
//! from that buffer into the back buffer by each present while it shows
//! (`CopyTextureRegion`); the performance overlay, which the frame shows
//! through and which changes four times a second, is painted on a thread
//! of its own and blended onto it ([`glass`]). Both on either path a picture
//! reaches the swap chain by (`Host::present`, and frame generation's own
//! presents). With none
//! shown, the present reads one flag and nothing else is done; nothing runs
//! on the recording threads.

mod backdrop;
pub mod chain;
pub(crate) mod feed;
mod glass;
pub mod gpu;
mod names;
pub mod panels;
pub mod perf;
pub(crate) mod progress;

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use egui::{Color32, FontId, Pos2, Rect, vec2};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use tempo_theme::colour as theme;
use windows::Win32::Foundation::RECT;

/// The colour of a span of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Heading,
    Text,
    Dim,
    /// A value as it stands.
    Value,
    /// A value fixed elsewhere (by the environment).
    Fixed,
    /// "Takes effect at once".
    Now,
    /// "Takes effect at the next start".
    Later,
    /// A colour of its own (the chain panel's threads and warnings).
    Rgb([u8; 3]),
}

/// What a row is, which sets its height and its background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Band {
    Plain,
    /// A thin row with a line across.
    Rule,
    /// A bar graph across the row, oldest bar first, the newest against
    /// the right margin: each bar's height (255 the row's) and colour.
    /// Its spans are not drawn.
    Bars(Vec<(u8, Tone)>),
    /// A row of two lines' height whose first span is drawn at twice the
    /// size (each of its characters takes two columns); the other spans
    /// stand on its baseline.
    Head,
    /// A thin bar across the row, `thick` pixels high before scaling, a
    /// pixel below the row's top: a dim track, the parts laid on it from
    /// the left (each's length in 65,535ths of the track, and its colour),
    /// and a light mark across the row's height at `mark` (the same
    /// scale). The row is three pixels higher than the bar. Its spans are
    /// not drawn.
    Meter {
        parts: Vec<(u16, [u8; 3])>,
        mark: Option<u16>,
        thick: u8,
    },
}

/// Text at a column of the panel's grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub column: u16,
    pub text: String,
    pub tone: Tone,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub band: Band,
    pub spans: Vec<Span>,
}

/// A panel: rows of spans on a grid `columns` characters wide (what is
/// past the edge is cut).
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub columns: u16,
    pub rows: Vec<Row>,
}

/// A place a panel is drawn at, each with a panel of its own: the
/// middle of the output (the menu's, [`show`]), a corner of it (the
/// performance overlay's, [`show_in_corner`]), its top right one
/// ([`show_in_top_right`]), and a dialog in the middle over all of them
/// ([`show_dialog`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Middle = 0,
    Corner = 1,
    TopRight = 2,
    Dialog = 3,
}

/// In the order they are drawn: the corners', then the menu over them where they meet, and the
/// dialog last.
const PLACES: [Place; 4] = [Place::Corner, Place::TopRight, Place::Middle, Place::Dialog];

/// Paints a dialog for an output of the size given (width, height).
pub type Paint = std::sync::Arc<dyn Fn(u32, u32) -> Picture + Send + Sync>;

/// The output's corner a panel the frame shows through stands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Paints a panel the frame shows through for an output of the size given
/// (width, height), and says which corner it stands in.
pub(crate) type PaintGlass = std::sync::Arc<dyn Fn(u32, u32) -> (Glass, Corner) + Send + Sync>;

/// What a place shows: a picture painted for the output's size, opaque, or
/// one the frame shows through (the corner's).
#[derive(Clone)]
enum Content {
    Painted(Paint),
    Glass(PaintGlass),
}

/// A place's panel: whether it shows, and the panel with its number (one
/// more at each show, over all places).
struct Slot {
    shown: AtomicBool,
    panel: Mutex<Option<(u64, Content)>>,
}

static SLOTS: [Slot; 4] = [const {
    Slot {
        shown: AtomicBool::new(false),
        panel: Mutex::new(None),
    }
}; 4];
/// Whether any panel shows: the one thing the present reads while none does.
static SHOWN: AtomicBool = AtomicBool::new(false);
/// Held while a place's flag and [`SHOWN`] change together, so that one
/// place hiding does not clear [`SHOWN`] while the other is being shown.
static CHANGING: Mutex<()> = Mutex::new(());
static NUMBER: AtomicU64 = AtomicU64::new(0);

fn put(place: Place, content: Content) {
    let slot = &SLOTS[place as usize];
    let number = NUMBER.fetch_add(1, Ordering::Relaxed) + 1;
    *slot.panel.lock().unwrap_or_else(|e| e.into_inner()) = Some((number, content));
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    slot.shown.store(true, Ordering::Release);
    SHOWN.store(true, Ordering::Release);
}

fn take_away(place: Place) {
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    SLOTS[place as usize].shown.store(false, Ordering::Release);
    if place == Place::Corner {
        copy::forget_glass();
    }
    *PLACED[place as usize]
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
    SHOWN.store(
        SLOTS.iter().any(|s| s.shown.load(Ordering::Acquire)) || panels::any(),
        Ordering::Release,
    );
}

/// The chain's or the GPU's panel was shown or hidden ([`panels`]):
/// whether a panel is to be drawn at all, again.
fn panels_changed() {
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    SHOWN.store(
        SLOTS.iter().any(|s| s.shown.load(Ordering::Acquire)) || panels::any(),
        Ordering::Release,
    );
}

/// Where each place's picture was last copied into the output: its left,
/// top, width and height, and the output's width and height, in pixels.
static PLACED: [Mutex<Option<[u32; 6]>>; 4] = [const { Mutex::new(None) }; 4];

/// The parts of an output of `size` the panels hide, as last drawn.
pub(crate) fn covered(size: [u32; 2]) -> Vec<RECT> {
    let placed = PLACED.iter().filter_map(|placed| {
        let placed = *placed.lock().unwrap_or_else(|e| e.into_inner());
        let [x, y, width, height, ..] = placed.filter(|p| p[4..] == size)?;
        Some(RECT {
            left: x as i32,
            top: y as i32,
            right: (x + width) as i32,
            bottom: (y + height) as i32,
        })
    });
    placed.collect()
}

/// The point of `place`'s picture, in points, under the point of the
/// output at `fx`, `fy` (fractions of its width and height), if it is on
/// the picture.
fn point_in(place: Place, fx: f32, fy: f32) -> Option<Pos2> {
    let [x, y, w, h, width, height] = (*PLACED[place as usize]
        .lock()
        .unwrap_or_else(|e| e.into_inner()))?;
    let scale = dialog_scale(height);
    let (px, py) = (fx * width as f32 - x as f32, fy * height as f32 - y as f32);
    (px >= 0.0 && py >= 0.0 && px < w as f32 && py < h as f32)
        .then(|| Pos2::new(px / scale, py / scale))
}

/// The point of the menu's picture ([`show`]) under the output's point at
/// `fx`, `fy` (fractions of its width and height), in the points it was
/// painted in.
pub fn menu_point(fx: f32, fy: f32) -> Option<Pos2> {
    point_in(Place::Middle, fx, fy)
}

/// [`menu_point`] for the dialog ([`show_dialog`]).
pub fn dialog_point(fx: f32, fy: f32) -> Option<Pos2> {
    point_in(Place::Dialog, fx, fy)
}

/// Whether the menu or a dialog shows: what the picture behind them is
/// blurred for.
pub(crate) fn blurred() -> bool {
    [Place::Middle, Place::Dialog]
        .iter()
        .any(|&p| SLOTS[p as usize].shown.load(Ordering::Acquire))
}

/// Shows what `paint` paints in the middle of the output from the next
/// present on, in place of the one shown there. It is painted once for
/// each size of the output.
pub fn show(paint: Paint) {
    put(Place::Middle, Content::Painted(paint));
}

/// Shows what `paint` paints in the middle, over every other panel, from
/// the next present on, in place of the dialog shown. It is painted once
/// for each size of the output; a picture larger than the output is not
/// drawn.
pub fn show_dialog(paint: Paint) {
    put(Place::Dialog, Content::Painted(paint));
}

/// Shows no dialog from the next present on.
pub fn hide_dialog() {
    take_away(Place::Dialog);
}

/// Shows no panel in the middle from the next present on.
pub fn hide() {
    take_away(Place::Middle);
}

/// Shows what `paint` paints in the corner it names from the next present
/// on, in place of the one shown there.
pub(crate) fn show_in_corner(paint: PaintGlass) {
    put(Place::Corner, Content::Glass(paint));
}

/// Shows no panel in the corner from the next present on.
pub(crate) fn hide_corner() {
    take_away(Place::Corner);
}

/// Shows what `paint` paints in the top right corner, as far in from the
/// edges as the corner's panel, from the next present on, in place of the
/// one shown there.
pub(crate) fn show_in_top_right(paint: Paint) {
    put(Place::TopRight, Content::Painted(paint));
}

/// Shows nothing in the top right corner from the next present on.
pub(crate) fn hide_top_right() {
    take_away(Place::TopRight);
}

/// Whether a panel is to be drawn.
pub(crate) fn shown() -> bool {
    SHOWN.load(Ordering::Acquire)
}

/// A column of the grid before scaling: a character of egui's monospaced
/// font is drawn this wide ([`cell_font`]).
const CELL_W: u32 = 12;
/// A thin row's height before scaling.
const RULE_H: u32 = 12;
/// The panels' corners, before scaling: twice the look's
/// (`tempo_theme::RADIUS`), since a corner of three pixels on a panel over
/// the game loses only its corner pixel.
pub const RADIUS: u32 = 2 * tempo_theme::RADIUS as u32;

/// The scale the menu and a dialog are painted at for an output `height` rows high: one pixel a
/// point for each 1080 rows, in eighths (1440 rows: 1.375), so that they take the same part of
/// the screen at every size, down to where their text would no longer be read.
pub fn dialog_scale(height: u32) -> f32 {
    ((height as f32 / 1080.0 * 8.0).round() / 8.0).clamp(0.75, 4.0)
}

/// Between the corners' panels and the output's edges, before scaling.
const CORNER_INSET: u32 = 16;

/// The scale the corners' panels are drawn at: the monitor's scale for
/// text (its DPI over 96) times how much the picture is stretched into the
/// window, so that a panel is as large on the screen as the system's
/// setting asks of text. At 96 DPI it is 3/4: the font's lines are 18
/// pixels, a little above the system's own text. In eighths, so that the
/// panel's edges fall the same from one drawing to the next.
pub(crate) fn corner_scale(back_height: u32) -> f32 {
    const AT_96_DPI: f32 = 0.75;
    let (dpi, client_height) = crate::host::shown_dpi().unwrap_or((96, back_height));
    let stretch = if client_height > 0 {
        back_height as f32 / client_height as f32
    } else {
        1.0
    };
    ((dpi as f32 / 96.0 * AT_96_DPI * stretch * 8.0).round() / 8.0).clamp(0.5, 4.0)
}

/// How many pixels of row `row` (from the top) a corner of `radius`
/// pixels leaves out at each side: those whose middle is outside the
/// quarter circle.
fn corner_cut(radius: u32, row: u32) -> u32 {
    if row >= radius {
        return 0;
    }
    let r = radius as f32;
    let dy = r - row as f32 - 0.5;
    (r - (r * r - dy * dy).sqrt() - 0.5).ceil().max(0.0) as u32
}

/// How a panel of rows is drawn: the scale of its pixels, and its
/// spacing before scaling.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    /// Pixels of the picture for one before scaling; need not be whole.
    scale: f32,
    /// Around the rows, and between the panel's sides and its text.
    margin: u32,
    /// A plain row's height.
    row: u32,
}

impl Look {
    /// The corner panel's, at `scale` ([`corner_scale`]).
    fn corner(scale: f32) -> Look {
        Look {
            scale,
            margin: 12,
            row: 22,
        }
    }

    /// A length before scaling, in the picture's pixels.
    fn px(&self, v: u32) -> u32 {
        (v as f32 * self.scale).round() as u32
    }
}

/// The look's colours (`tempo_theme::colour`) as the panels' pixels.
const fn rgb(c: Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

const BACKGROUND: [u8; 3] = rgb(theme::GROUND);
const RULE: [u8; 3] = rgb(theme::LINE);
const MARK: [u8; 3] = rgb(theme::IVORY);

fn tone(tone: Tone) -> [u8; 3] {
    match tone {
        Tone::Heading => rgb(theme::IVORY),
        Tone::Text => rgb(theme::TEXT),
        Tone::Dim => rgb(theme::DIM),
        Tone::Value => rgb(theme::AMBER),
        Tone::Fixed => rgb(theme::ERROR),
        Tone::Now => rgb(theme::OK),
        Tone::Later => rgb(theme::DIM),
        Tone::Rgb(colour) => colour,
    }
}

fn row_height(band: &Band, look: &Look) -> u32 {
    match band {
        Band::Rule => RULE_H,
        Band::Bars(_) | Band::Head => 2 * look.row,
        Band::Meter { thick, .. } => u32::from(*thick) + 3,
        Band::Plain => look.row,
    }
}

/// Where a panel's first row starts before scaling: a margin below the
/// border.
fn top(_panel: &Panel, look: &Look) -> u32 {
    look.margin
}

/// The panel's size in pixels before scaling.
fn size(panel: &Panel, look: &Look) -> (u32, u32) {
    let width = 2 * look.margin + u32::from(panel.columns) * CELL_W;
    let height = 2 * look.margin
        + panel
            .rows
            .iter()
            .map(|r| row_height(&r.band, look))
            .sum::<u32>();
    (width, height)
}

/// A panel drawn: `width` x `height` pixels, RGB, rows top to bottom.
#[derive(Clone)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 3]>,
}

/// A panel the frame shows through, drawn: `width` x `height` pixels of
/// premultiplied RGBA (display values), rows top to bottom.
#[derive(Clone)]
pub struct Glass {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

/// egui's state and the software renderer's (its font atlas), kept between
/// paintings: every picture the overlay shows is painted with them.
static PAINTER: Mutex<Option<(egui::Context, EguiSoftwareRender)>> = Mutex::new(None);

/// Paints what `ui` lays out into a picture `width` x `height` pixels, at
/// `scale` pixels a point, on `background`. Shapes are not feathered: the
/// panels' edges fall on whole pixels, and stay sharp.
pub fn paint(
    width: u32,
    height: u32,
    scale: f32,
    background: [u8; 3],
    ui: impl FnMut(&mut egui::Ui),
) -> Picture {
    let [r, g, b] = background;
    let (width, height, buffer) = paint_on(width, height, scale, [r, g, b, 255], ui);
    Picture {
        width,
        height,
        pixels: buffer.iter().map(|&[r, g, b, _]| [r, g, b]).collect(),
    }
}

/// Paints a panel the frame shows through, at `scale` pixels a point, on a
/// clear ground no larger than `most` pixels: `ui` draws it from the top
/// left and returns the size it took, in points, which the picture is cut
/// to. What it draws with an alpha, the frame shows through.
pub(crate) fn paint_glass(
    most: (u32, u32),
    scale: f32,
    mut ui: impl FnMut(&mut egui::Ui) -> egui::Vec2,
) -> Glass {
    let mut took = egui::Vec2::ZERO;
    let (width, _, buffer) = paint_on(most.0, most.1, scale, [0; 4], |u| took = ui(u));
    let cut = |points: f32, most: u32| ((points * scale).ceil().max(1.0) as u32).min(most.max(1));
    let (w, h) = (cut(took.x, most.0), cut(took.y, most.1));
    let rows = buffer.chunks_exact(width as usize).take(h as usize);
    Glass {
        width: w,
        height: h,
        pixels: rows
            .flat_map(|row| row[..w as usize].iter().copied())
            .collect(),
    }
}

/// [`paint`] on a ground of any alpha: the size painted and its pixels, RGBA
/// with the colours premultiplied.
fn paint_on(
    width: u32,
    height: u32,
    scale: f32,
    ground: [u8; 4],
    ui: impl FnMut(&mut egui::Ui),
) -> (u32, u32, Vec<[u8; 4]>) {
    let (width, height) = (width.max(1), height.max(1));
    let mut painter = PAINTER.lock().unwrap_or_else(|e| e.into_inner());
    let (ctx, render) = painter.get_or_insert_with(|| {
        let ctx = egui::Context::default();
        ctx.set_fonts(tempo_theme::fonts());
        ctx.tessellation_options_mut(|o| o.feathering = false);
        (ctx, EguiSoftwareRender::new(ColorFieldOrder::Rgba))
    });
    // The scale goes in with the input, so that this pass draws at it
    // (`Context::set_pixels_per_point` takes effect a pass later, and a
    // pass at a new scale would draw nothing).
    let mut input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            vec2(width as f32 / scale, height as f32 / scale),
        )),
        ..Default::default()
    };
    input
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(scale);
    let out = ctx.run_ui(input, ui);
    let primitives = ctx.tessellate(out.shapes, out.pixels_per_point);
    let mut buffer = vec![ground; (width * height) as usize];
    render.render(
        &mut BufferMutRef::new(&mut buffer, width as usize, height as usize),
        &primitives,
        &out.textures_delta,
        out.pixels_per_point,
    );
    (width, height, buffer)
}

fn colour([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// The size of egui's monospaced font whose characters are a cell wide
/// ([`CELL_W`]), so that a span's text keeps to the grid's columns.
fn cell_font(ui: &egui::Ui) -> f32 {
    const PROBE: f32 = 100.0;
    let advance = ui.fonts_mut(|f| f.glyph_width(&FontId::monospace(PROBE), '0'));
    CELL_W as f32 * PROBE / advance.max(1.0)
}

/// Where a laid-out line's baseline is, below its top.
pub(crate) fn baseline(galley: &egui::Galley) -> f32 {
    galley
        .rows
        .first()
        .and_then(|r| r.glyphs.first().map(|g| r.pos.y + g.pos.y))
        .unwrap_or(galley.size().y)
}

/// Draws `panel` as `look` has it: its places before scaling are egui's
/// points, painted at the look's scale. Bands' edges are snapped to whole
/// pixels; text is egui's monospaced font at a cell's width, cut at the
/// panel's last column.
fn raster(panel: &Panel, look: Look) -> Picture {
    let (w, h) = size(panel, &look);
    paint(look.px(w), look.px(h), look.scale, BACKGROUND, |ui| {
        draw(ui, panel, &look)
    })
}

fn draw(ui: &mut egui::Ui, panel: &Panel, look: &Look) {
    let (w, h) = size(panel, look);
    let font = cell_font(ui);
    let painter = ui.painter().clone();
    // A length before scaling, at the pixel nearest it.
    let snap = |v: u32| (v as f32 * look.scale).round() / look.scale;
    let one = 1.0 / look.scale * (look.scale.round().max(1.0));
    let fill = |x0: f32, y0: f32, x1: f32, y1: f32, c: [u8; 3]| {
        if x0 < x1 && y0 < y1 {
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1)),
                0.0,
                colour(c),
            );
        }
    };
    let (width, height) = (snap(w), snap(h));
    let text_area = Rect::from_min_max(
        Pos2::new(snap(look.margin), 0.0),
        Pos2::new(
            snap(look.margin + u32::from(panel.columns) * CELL_W),
            height,
        ),
    );
    let text = painter.with_clip_rect(text_area);
    let mut y = look.margin;
    for row in &panel.rows {
        let rh = row_height(&row.band, look);
        let (y0, y1) = (snap(y), snap(y + rh));
        match &row.band {
            Band::Rule => {
                let line = snap(y + rh / 2);
                fill(
                    snap(look.margin),
                    line,
                    width - snap(look.margin),
                    line + one,
                    RULE,
                );
            }
            Band::Bars(bars) => {
                // A baseline, and the bars standing on it in slots of three
                // (two of bar, one of gap) before scaling.
                let (left, right) = (look.margin, w - look.margin);
                let base = y + rh - 1;
                fill(snap(left), snap(base), snap(right), y1, RULE);
                let shown = bars.len().min(((right - left) / 3) as usize);
                let mut x = right - shown as u32 * 3;
                for &(tall, tone_of) in &bars[bars.len() - shown..] {
                    let bar = (u32::from(tall) * (rh - 2) / 255).max(u32::from(tall > 0));
                    fill(
                        snap(x),
                        snap(base - bar),
                        snap(x + 2),
                        snap(base),
                        tone(tone_of),
                    );
                    x += 3;
                }
            }
            Band::Meter { parts, mark, thick } => {
                let (left, right) = (snap(look.margin), snap(w - look.margin));
                let (top, bottom) = (snap(y + 1), snap(y + 1 + u32::from(*thick)));
                let bottom = bottom.max(top + one);
                fill(left, top, right, bottom, RULE);
                let along = |at: u64| left + (at as f32 * (right - left) / f32::from(u16::MAX));
                let mut at = 0u64;
                for &(len, c) in parts {
                    let next = (at + u64::from(len)).min(u64::from(u16::MAX));
                    fill(along(at), top, along(next), bottom, c);
                    at = next;
                }
                if let Some(mark) = mark {
                    let x = ((along(u64::from(*mark)) * look.scale).round() / look.scale)
                        .min(right - one);
                    fill(x, y0, x + one, y1, MARK);
                }
            }
            Band::Plain | Band::Head => {}
        }
        if !matches!(row.band, Band::Bars(_) | Band::Meter { .. }) {
            // Text sits in the middle of its row. In a head row the first
            // span is twice the size, and the others stand on its baseline.
            let head = row.band == Band::Head;
            let mut stand: Option<f32> = None;
            for (n, span) in row.spans.iter().enumerate() {
                let size = if head && n == 0 { 2.0 * font } else { font };
                let galley = painter.layout_no_wrap(
                    span.text.clone(),
                    FontId::monospace(size),
                    colour(tone(span.tone)),
                );
                let top = match stand {
                    Some(line) => line - baseline(&galley),
                    None => y as f32 + (rh as f32 - galley.size().y) / 2.0,
                };
                if head && n == 0 {
                    stand = Some(top + baseline(&galley));
                }
                let left = (look.margin + u32::from(span.column) * CELL_W) as f32;
                text.galley(Pos2::new(left, top), galley, Color32::WHITE);
            }
        }
        y += rh;
    }
    ui.allocate_rect(
        Rect::from_min_size(Pos2::ZERO, vec2(width, height)),
        egui::Sense::hover(),
    );
}

/// How a back buffer's texel is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Texel {
    Rgba8,
    Bgra8,
    Rgb10a2,
    /// Four half floats; the colours are made linear.
    Rgba16f,
}

impl Texel {
    pub(crate) fn bytes(self) -> usize {
        if self == Texel::Rgba16f { 8 } else { 4 }
    }
}

/// An f32 in [0, 1] as an IEEE half (normal values and zero only).
fn half(v: f32) -> u16 {
    if v <= 0.0 {
        return 0;
    }
    let bits = v.to_bits();
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    if exp <= 0 {
        return 0;
    }
    ((exp as u16) << 10) | ((bits >> 13) & 0x3FF) as u16
}

/// Writes `picture` into `to`, rows `pitch` bytes apart, as `texel`s.
/// The colours are display values: stored as they are in the eight- and
/// ten-bit formats (which the title's frame fills with display values),
/// made linear for the float one.
///
/// # Safety
/// `to` must be writable for `pitch * picture.height` bytes, and `pitch`
/// at least `picture.width * texel.bytes()`.
pub(crate) unsafe fn encode(picture: &Picture, texel: Texel, to: *mut u8, pitch: usize) {
    // bandaid: a ten-bit back buffer in HDR10 holds PQ: the panel at paper
    // white, not at 10,000 nits (each colour's word kept, the panels have a
    // few dozen).
    let pq = (texel == Texel::Rgb10a2 && crate::hdr::hdr_active()).then(crate::hdr::paper_white);
    let mut pq_cache: std::collections::HashMap<[u8; 3], u32> = std::collections::HashMap::new();
    let linear = |v: u8| {
        let c = f32::from(v) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    for y in 0..picture.height as usize {
        let row = &picture.pixels[y * picture.width as usize..(y + 1) * picture.width as usize];
        // SAFETY: inside the caller's rows.
        let out = unsafe { to.add(y * pitch) };
        for (x, &[r, g, b]) in row.iter().enumerate() {
            // SAFETY: as above; `x` is below the width.
            unsafe {
                match texel {
                    Texel::Rgba8 => out
                        .add(4 * x)
                        .cast::<[u8; 4]>()
                        .write_unaligned([r, g, b, 255]),
                    Texel::Bgra8 => out
                        .add(4 * x)
                        .cast::<[u8; 4]>()
                        .write_unaligned([b, g, r, 255]),
                    Texel::Rgb10a2 => {
                        let ten = |v: u8| u32::from(v) * 1023 / 255;
                        let v = match pq {
                            Some(white) => *pq_cache
                                .entry([r, g, b])
                                .or_insert_with(|| crate::hdr::pq_word([r, g, b], white)),
                            None => ten(r) | ten(g) << 10 | ten(b) << 20 | 3 << 30,
                        };
                        out.add(4 * x).cast::<u32>().write_unaligned(v);
                    }
                    Texel::Rgba16f => {
                        let v = [half(linear(r)), half(linear(g)), half(linear(b)), half(1.0)];
                        out.add(8 * x).cast::<[u16; 4]>().write_unaligned(v);
                    }
                }
            }
        }
    }
}

/// The panel to draw at `place`, with its number, unless it is the one
/// numbered `drawn`. Painted by the caller outside the place's lock, which
/// [`show`] takes.
fn changed(place: Place, drawn: u64) -> Option<(u64, Content)> {
    let content = SLOTS[place as usize]
        .panel
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let (number, content) = content.as_ref()?;
    (*number != drawn).then(|| (*number, content.clone()))
}

pub(crate) use copy::record;

/// The copy of the drawn panel into the back buffer (D3D12).
mod copy {
    use std::sync::Mutex;

    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    use super::{
        CORNER_INSET, Content, Corner, Look, PLACES, Place, RADIUS, SLOTS, Texel, changed,
        corner_cut, corner_scale, dialog_scale, encode,
    };

    /// A place's drawn panel: an upload buffer laid out as a texture of the
    /// back buffer's format, for one output, and the number of the panel in
    /// it. A changed panel is drawn into a new buffer; the one before lives
    /// on with the lists that copy from it.
    struct Drawn {
        output: (u32, u32, i32),
        buffer: Option<(ID3D12Resource, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)>,
        number: u64,
        /// How far the picture stands in from the output's edges (the
        /// corner's panel).
        inset: u32,
        /// Its corners' radius in pixels: what the copy leaves out there.
        radius: u32,
    }

    static DRAWN: [Mutex<Option<Drawn>>; 4] = [const { Mutex::new(None) }; 4];

    /// The corner's panel as last drawn, for one output: the number of the
    /// panel last given to the painter and of the first given, and the last
    /// one painted, its words in an upload buffer with its size and corner;
    /// no buffer before the first is painted, or where it could not be made.
    struct DrawnGlass {
        output: (u32, u32, i32),
        asked: u64,
        least: Option<u64>,
        buffer: Option<(ID3D12Resource, (u32, u32), Corner)>,
    }

    static GLASS: Mutex<Option<DrawnGlass>> = Mutex::new(None);

    /// The corner's panel is hidden: what was drawn of it is not shown when
    /// it shows again.
    pub(super) fn forget_glass() {
        *GLASS.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// The painting of the corner's panel, on a thread of its own: a
    /// painting takes up to a millisecond, four times a second, which a
    /// present would otherwise wait for. The present asks for the panel that
    /// changed and draws the last one painted.
    mod painter {
        use std::sync::{Condvar, Mutex, OnceLock};

        use super::super::{Corner, Glass, PaintGlass};

        /// A panel to paint: its number, what paints it, and the output's
        /// size.
        pub(super) struct Job {
            pub(super) number: u64,
            pub(super) paint: PaintGlass,
            pub(super) output: (u32, u32),
        }

        /// A panel painted.
        pub(super) struct Painted {
            pub(super) number: u64,
            pub(super) output: (u32, u32),
            pub(super) glass: Glass,
            pub(super) corner: Corner,
        }

        /// The panel waiting to be painted (a later one takes its place),
        /// and the last one painted, until the present takes it.
        static NEXT: (Mutex<Option<Job>>, Condvar) = (Mutex::new(None), Condvar::new());
        static DONE: Mutex<Option<Painted>> = Mutex::new(None);

        /// Asks for `job` to be painted, in place of one still waiting.
        pub(super) fn ask(job: Job) {
            static THREAD: OnceLock<bool> = OnceLock::new();
            let running = *THREAD.get_or_init(|| {
                std::thread::Builder::new()
                    .name("tempo overlay".into())
                    .spawn(run)
                    .map_err(|e| tracing::warn!("no thread for the performance overlay ({e})"))
                    .is_ok()
            });
            if running {
                *NEXT.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(job);
                NEXT.1.notify_one();
            }
        }

        /// The last panel painted, once.
        pub(super) fn take() -> Option<Painted> {
            DONE.lock().unwrap_or_else(|e| e.into_inner()).take()
        }

        fn run() {
            loop {
                let job = {
                    let mut next = NEXT.0.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        match next.take() {
                            Some(job) => break job,
                            None => next = NEXT.1.wait(next).unwrap_or_else(|e| e.into_inner()),
                        }
                    }
                };
                let (glass, corner) = (job.paint)(job.output.0, job.output.1);
                *DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Painted {
                    number: job.number,
                    output: job.output,
                    glass,
                    corner,
                });
            }
        }
    }

    pub(super) fn texel(format: DXGI_FORMAT) -> Option<Texel> {
        Some(match format {
            DXGI_FORMAT_R8G8B8A8_UNORM => Texel::Rgba8,
            DXGI_FORMAT_B8G8R8A8_UNORM => Texel::Bgra8,
            DXGI_FORMAT_R10G10B10A2_UNORM => Texel::Rgb10a2,
            DXGI_FORMAT_R16G16B16A16_FLOAT => Texel::Rgba16f,
            _ => return None,
        })
    }

    /// Records into `list` the copies of the panels shown into `back` (in
    /// the copy-destination state, `width` x `height` of `format`), drawing
    /// a panel first if it changed. Returns the buffers copied from, which
    /// the caller keeps until the list has run; `None` if nothing was
    /// recorded.
    pub(crate) fn record(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        format: DXGI_FORMAT,
        width: u32,
        height: u32,
    ) -> Option<Vec<ID3D12Resource>> {
        let texel = texel(format)?;
        // The game's picture blurred behind the menu and the picker.
        let blurred = if super::blurred() {
            super::backdrop::record(host, list, back, format, width, height)
        } else {
            Vec::new()
        };
        let mut buffers: Vec<ID3D12Resource> = PLACES
            .iter()
            .filter(|&&place| {
                SLOTS[place as usize]
                    .shown
                    .load(std::sync::atomic::Ordering::Acquire)
            })
            .filter_map(|&place| record_one(host, list, back, format, texel, width, height, place))
            .collect();
        buffers.extend(super::panels::record(list, back, format, width, height));
        buffers.extend(blurred);
        (!buffers.is_empty()).then_some(buffers)
    }

    /// [`record`] for the panel at `place`.
    #[allow(clippy::too_many_arguments)]
    fn record_one(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        format: DXGI_FORMAT,
        texel: Texel,
        width: u32,
        height: u32,
        place: Place,
    ) -> Option<ID3D12Resource> {
        let corner = Look::corner(corner_scale(height));
        if place == Place::Corner {
            return record_glass(host, list, back, format, width, height, corner);
        }
        let mut drawn = DRAWN[place as usize]
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let output = (width, height, format.0);
        if drawn.as_ref().is_some_and(|d| d.output != output) {
            *drawn = None;
        }
        let d = drawn.get_or_insert_with(|| Drawn {
            output,
            buffer: None,
            number: 0,
            inset: 0,
            radius: 0,
        });
        if let Some((number, Content::Painted(paint))) = changed(place, d.number) {
            let picture = paint(width, height);
            let pitch = (picture.width as u64 * texel.bytes() as u64)
                .next_multiple_of(u64::from(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT));
            let (resource, data) = host.upload_buffer(
                crate::hostmem::Pool::Upload,
                pitch * u64::from(picture.height),
            )?;
            let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: 0,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    Format: format,
                    Width: picture.width,
                    Height: picture.height,
                    Depth: 1,
                    RowPitch: pitch as u32,
                },
            };
            // SAFETY: the new buffer, mapped, is `pitch` bytes a row for the
            // picture's rows, and nothing reads it yet.
            unsafe { encode(&picture, texel, data, pitch as usize) };
            d.buffer = Some((resource, footprint));
            d.number = number;
            (d.inset, d.radius) = match place {
                Place::Corner | Place::TopRight => (corner.px(CORNER_INSET), corner.px(RADIUS)),
                Place::Middle | Place::Dialog => (0, (dialog_scale(height) * RADIUS as f32) as u32),
            };
        }
        let (buffer, footprint) = d.buffer.as_ref()?;
        let f = footprint.Footprint;
        let (inset, radius) = (d.inset, d.radius.min(f.Width / 2).min(f.Height / 2));
        if f.Width + inset > width || f.Height + inset > height {
            return None;
        }
        let (x, y) = match place {
            Place::Middle | Place::Dialog => ((width - f.Width) / 2, (height - f.Height) / 2),
            Place::Corner => (inset, inset),
            Place::TopRight => (width - f.Width - inset, inset),
        };
        *super::PLACED[place as usize]
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some([x, y, f.Width, f.Height, width, height]);
        let from = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(buffer) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: *footprint,
            },
        };
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as above.
            pResource: unsafe { std::mem::transmute_copy(back) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: 0,
            },
        };
        // The rows of the corners one by one, short of the pixels outside
        // the rounding (the frame shows there), and the rows between them
        // whole.
        let copy = |left: u32, top: u32, bottom: u32| {
            let part = D3D12_BOX {
                left,
                top,
                front: 0,
                right: f.Width - left,
                bottom,
                back: 1,
            };
            // SAFETY: an open list; the back buffer is a copy destination
            // and holds the footprint at (x, y), the box inside it; the
            // caller keeps the buffer until the list has run.
            unsafe { list.CopyTextureRegion(&to, x + left, y + top, 0, &from, Some(&part)) };
        };
        for row in 0..radius {
            let cut = corner_cut(radius, row);
            copy(cut, row, row + 1);
            copy(cut, f.Height - 1 - row, f.Height - row);
        }
        copy(0, radius, f.Height - radius);
        Some(buffer.clone())
    }

    /// [`record`] for the corner's panel, which the frame shows through:
    /// asked of the painter if it changed, and the last one painted blended
    /// onto the back buffer in its corner, as far in from the edges as the
    /// other corner's panel; under that one where both stand in the top
    /// right.
    fn record_glass(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        format: DXGI_FORMAT,
        width: u32,
        height: u32,
        look: Look,
    ) -> Option<ID3D12Resource> {
        let mut drawn = GLASS.lock().unwrap_or_else(|e| e.into_inner());
        let output = (width, height, format.0);
        if drawn.as_ref().is_some_and(|d| d.output != output) {
            *drawn = None;
        }
        let d = drawn.get_or_insert_with(|| DrawnGlass {
            output,
            asked: 0,
            least: None,
            buffer: None,
        });
        if let Some((number, Content::Glass(paint))) = changed(Place::Corner, d.asked) {
            d.asked = number;
            d.least.get_or_insert(number);
            painter::ask(painter::Job {
                number,
                paint,
                output: (width, height),
            });
        }
        // One painted for another output, or asked for before the panel was last hidden,
        // is not this one's.
        if let Some(p) = painter::take()
            && p.output == (width, height)
            && d.least.is_some_and(|least| p.number >= least)
        {
            let bytes = p.glass.pixels.len() * 4;
            d.buffer = host
                .upload_buffer(crate::hostmem::Pool::Upload, bytes as u64)
                .map(|(resource, data)| {
                    // SAFETY: the new buffer, mapped, is `bytes` long, and
                    // nothing reads it yet; the pixels are that many bytes.
                    unsafe {
                        std::ptr::copy_nonoverlapping(p.glass.pixels.as_ptr().cast(), data, bytes)
                    };
                    (resource, (p.glass.width, p.glass.height), p.corner)
                });
        }
        let (buffer, (w, h), corner) = d.buffer.as_ref()?;
        let inset = look.px(CORNER_INSET);
        let top_right = (*super::PLACED[Place::TopRight as usize]
            .lock()
            .unwrap_or_else(|e| e.into_inner()))
        .filter(|_| *corner == Corner::TopRight);
        // (the other panel's top and height, and half an inset between them)
        let top = top_right.map_or(inset, |[_, y, _, high, ..]| y + high + inset / 2);
        if w + 2 * inset > width || top + h + inset > height {
            return None;
        }
        let at = match corner {
            Corner::TopLeft => (inset, top),
            Corner::TopRight => (width - w - inset, top),
            Corner::BottomLeft => (inset, height - h - inset),
            Corner::BottomRight => (width - w - inset, height - h - inset),
        };
        *super::PLACED[Place::Corner as usize]
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some([at.0, at.1, *w, *h, width, height]);
        super::glass::record(host, list, back, format, buffer, (*w, *h), at).then(|| buffer.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(column: u16, text: &str, tone: Tone) -> Span {
        Span {
            column,
            text: text.to_owned(),
            tone,
        }
    }

    /// A panel of every band, as the performance panel makes.
    fn sample() -> Panel {
        let plain = |spans| Row {
            band: Band::Plain,
            spans,
        };
        Panel {
            columns: 40,
            rows: vec![
                plain(vec![span(0, "Settings — Configurações", Tone::Heading)]),
                Row {
                    band: Band::Head,
                    spans: vec![
                        span(0, "144", Tone::Heading),
                        span(7, "fps", Tone::Dim),
                        span(33, "6.9 ms", Tone::Value),
                    ],
                },
                Row {
                    band: Band::Bars(
                        (0..120)
                            .map(|i| {
                                (
                                    (i * 2) as u8,
                                    if i % 17 == 0 {
                                        Tone::Fixed
                                    } else {
                                        Tone::Value
                                    },
                                )
                            })
                            .collect(),
                    ),
                    spans: vec![],
                },
                plain(vec![
                    span(0, "Upscaler", Tone::Text),
                    span(28, "DLSS", Tone::Value),
                ]),
                plain(vec![
                    span(0, "Frame generation", Tone::Text),
                    span(28, "2x", Tone::Now),
                ]),
                Row {
                    band: Band::Rule,
                    spans: vec![],
                },
                plain(vec![
                    span(0, "Resolution", Tone::Dim),
                    span(28, "2560x1440", Tone::Fixed),
                    span(38, "cut here", Tone::Later),
                ]),
                Row {
                    band: Band::Meter {
                        parts: vec![(20000, [86, 156, 255]), (12000, [255, 146, 72])],
                        mark: Some(50000),
                        thick: 4,
                    },
                    spans: vec![],
                },
            ],
        }
    }

    fn differs(p: &Picture, x0: u32, y0: u32, x1: u32, y1: u32) -> usize {
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .filter(|&(x, y)| p.pixels[(y * p.width + x) as usize] != BACKGROUND)
            .count()
    }

    #[test]
    fn a_corner_leaves_out_the_pixels_outside_its_quarter_circle() {
        let cuts = |r: u32| (0..r).map(|row| corner_cut(r, row)).collect::<Vec<_>>();
        assert_eq!(cuts(3), [1, 0, 0]);
        assert_eq!(cuts(6), [4, 2, 1, 1, 0, 0]);
        for r in 1..40 {
            let c = cuts(r);
            assert!(c.windows(2).all(|w| w[0] >= w[1]), "{r}: {c:?}");
            // every pixel left out has its middle outside the circle,
            // every one kept inside it
            for (row, &cut) in c.iter().enumerate() {
                let dy = r as f32 - row as f32 - 0.5;
                let out = |col: u32| (r as f32 - col as f32 - 0.5).hypot(dy) > r as f32;
                assert!(cut == 0 || out(cut - 1), "{r} {row}");
                assert!(!out(cut), "{r} {row}");
            }
        }
        assert_eq!(corner_cut(3, 3), 0);
        assert_eq!(corner_cut(0, 0), 0);
    }

    #[test]
    fn a_panel_is_drawn_at_its_size_with_its_text_in_its_columns() {
        let panel = sample();
        for look in [Look::corner(1.0), Look::corner(2.0), Look::corner(0.75)] {
            let p = raster(&panel, look);
            let (w, h) = size(&panel, &look);
            assert_eq!((p.width, p.height), (look.px(w), look.px(h)));
            // Text inside the columns, nothing in the right margin but the
            // bands that cross it.
            let right = look.px(look.margin + u32::from(panel.columns) * CELL_W);
            assert!(differs(&p, look.px(look.margin), 0, right, p.height) > 0);
            // The row whose last span runs past the last column.
            let above: u32 = panel.rows[..6]
                .iter()
                .map(|r| row_height(&r.band, &look))
                .sum();
            let top = look.px(look.margin + above);
            let bottom = top + look.px(look.row);
            assert!(differs(&p, look.px(look.margin), top, right, bottom) > 0);
            assert_eq!(
                differs(&p, right + 1, top, p.width - look.px(look.margin), bottom),
                0,
                "{look:?}"
            );
        }
    }
}
