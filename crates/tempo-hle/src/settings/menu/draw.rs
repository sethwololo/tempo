//! The menu's picture: its pages down the left, the page's options on the right with the control
//! each is changed by (`tempo_theme::controls`), what the option under the cursor does at the
//! foot, and the prompts of the device in use (`crate::look`). Painted from a [`View`] at any
//! size of the output; where each part can be pressed is kept for a click ([`hit`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use egui::{Align2, FontId, Pos2, Rect, Stroke, pos2, vec2};
use tempo_gpu::overlay::{self, Picture};
use tempo_theme::controls::{self, Ends, OVER_GAME, Stands};
use tempo_theme::text::{key, tr};
use tempo_theme::{bold, colour, semibold};

use super::{BACK, CONFIRM, NEXT_PAGE, PREV_PAGE, RESET_ONE, RESET_PAGE};
use crate::look::{self, Button, Device, Hint, Key};

/// The menu's size on an output 1080 points high, in points.
const WIDTH: f32 = 1120.0;
const HEIGHT: f32 = 842.0;
/// The title's band, the foot's, the prompts'.
const HEAD: f32 = 76.0;
const FOOT: f32 = 128.0;
const PROMPTS: f32 = 56.0;
/// The pages' column: its least width, and the most the longest page's name makes of it.
const PAGES: f32 = 230.0;
const PAGES_MOST: f32 = 300.0;
const PAGE: f32 = 38.0;
/// Around the list.
const AROUND: egui::Vec2 = vec2(16.0, 14.0);
/// An option's band, a heading's and the room over it, the room in place of one, the further
/// options' and the room over them.
pub(super) const ROW: f32 = 48.0;
pub(super) const HEADING: f32 = 28.0;
pub(super) const OVER_HEADING: f32 = 20.0;
pub(super) const GAP: f32 = 16.0;
pub(super) const MORE: f32 = 44.0;
pub(super) const OVER_MORE: f32 = 14.0;
/// What is told under an option, in at most [`TOLD_LINES`].
pub(super) const TOLD: f32 = 86.0;
const TOLD_LINES: usize = 3;
/// How far in an option that hangs on another stands.
const CHILD: f32 = 20.0;
const TEXT: f32 = 18.0;
const SMALL: f32 = 16.5;
/// The most lines an option's description takes, with why some of its choices cannot be chosen
/// before it.
const ABOUT_LINES: usize = 4;
/// Around the words of a box or a band.
const BESIDE: f32 = 14.0;

/// The list's height in the last picture, in points: how much of it is seen at once.
static ROOM: AtomicU32 = AtomicU32::new(room_of(HEIGHT) as u32);

const fn room_of(height: f32) -> f32 {
    height - HEAD - FOOT - PROMPTS - 2.0 * AROUND.y
}

/// How much of the list is seen at once, in points.
pub(super) fn list_room() -> f32 {
    ROOM.load(Ordering::Relaxed) as f32
}

/// An option's value as its row shows it.
#[derive(Clone)]
pub(super) enum Value {
    Switch {
        on: bool,
        /// It cannot be turned on.
        lacking: bool,
    },
    /// Words, one chosen: a row of buttons where that is asked for and fits, else a field.
    Words {
        row: bool,
        texts: Vec<String>,
        at: Option<usize>,
        /// Those that cannot be chosen, and the one in use in place of one of them.
        lacking: Vec<bool>,
        instead: Option<usize>,
    },
    Slider {
        stops: usize,
        at: Option<usize>,
        default: Option<usize>,
        text: String,
    },
    /// Fixed by the environment: its value.
    Fixed(String),
    /// What it is at, and what this computer speaks for.
    Advised { now: String, to: String },
}

#[derive(Clone)]
pub(super) enum What {
    Heading(&'static str),
    Gap,
    Option {
        /// Its place among what the cursor can stand on.
        item: usize,
        label: &'static str,
        child: bool,
        changed: bool,
        value: Value,
    },
    /// Under an option, what the game runs with in place of what it is at.
    Told {
        item: usize,
        text: String,
    },
    More {
        item: usize,
        open: bool,
        text: String,
    },
    /// Done by a press: all the list speaks for taken, the game closed or started again.
    Do {
        item: usize,
        text: &'static str,
    },
}

/// A band of the list, from the list's top, in points.
#[derive(Clone)]
pub(super) struct Line {
    pub top: f32,
    pub height: f32,
    pub what: What,
}

/// What is said of the option under the cursor.
#[derive(Clone, Default)]
pub(super) struct Foot {
    /// Why some of its choices cannot be chosen.
    pub whys: String,
    pub about: String,
    pub line: String,
    /// The line says why the option cannot be changed.
    pub wrong: bool,
}

/// What the menu shows, taken from the state: painted for each size of the
/// output on the present's side.
#[derive(Clone)]
pub(super) struct View {
    /// Each tab's name and how many of its options are changed.
    pub tabs: Vec<(&'static str, usize)>,
    pub tab: usize,
    /// The tabs that stand apart from those before them.
    pub apart: [Option<usize>; 2],
    pub prompts: Prompts,
    pub lines: Vec<Line>,
    /// What the cursor is on.
    pub at: usize,
    pub scroll: f32,
    /// What the list says with nothing in it.
    pub empty: Option<&'static str>,
    pub foot: Foot,
    /// A choice under the mouse, by its item and its place among the values, and what is said
    /// of it in a box by it.
    pub tip: Option<(usize, usize, String)>,
    pub device: Device,
}

/// What the tab's list is for, which the prompts go by.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Prompts {
    /// Its options are changed.
    Change,
    /// They are taken as the computer speaks for them.
    Take,
    /// It holds one thing, done by a press.
    Confirm,
}

/// What a click on the menu's picture does, by where it lands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Hit {
    Tab(usize),
    /// An item of the list, by its place in it.
    Item(usize),
    /// One of the values of an item's option, by its place among them.
    Stop(usize, usize),
    /// A slider's rail and how many values it has.
    Rail(usize, Rect, usize),
    /// The next value of an item's option, or the one before.
    Step(usize, bool),
    More,
    /// What the computer speaks for of an item.
    Take(usize),
    /// An item that is done by a press ([`What::Do`]).
    Do(usize),
    /// A prompt: the actions it stands for.
    Act(u32),
}

/// What the picture last painted has to press, in points (the same at
/// every scale): filled as it is painted, the last one on top.
static HITS: Mutex<Vec<(Rect, Hit)>> = Mutex::new(Vec::new());

/// What is pressed at `at` of the picture last painted.
pub(super) fn hit(at: Pos2) -> Option<Hit> {
    HITS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .rev()
        .find(|(place, _)| place.contains(at))
        .map(|&(_, hit)| hit)
}

/// The picture of `view` for an output `width` x `height`.
pub(super) fn paint(view: &View, width: u32, height: u32) -> Picture {
    let scale = overlay::dialog_scale(height);
    let points = vec2(
        (width as f32 / scale).min(WIDTH),
        // (an edge of the game stays seen around it)
        (height as f32 / scale - 24.0).min(HEIGHT),
    );
    ROOM.store(room_of(points.y).max(ROW) as u32, Ordering::Relaxed);
    let (w, h) = (
        ((points.x * scale) as u32).clamp(1, width.max(1)),
        ((points.y * scale) as u32).clamp(1, height.max(1)),
    );
    let [r, g, b, _] = colour::GROUND.to_array();
    let mut hits = Vec::new();
    let picture = overlay::paint(w, h, scale, [r, g, b], |ui| {
        hits.clear();
        whole(ui, view, &mut hits);
    });
    *HITS.lock().unwrap_or_else(|e| e.into_inner()) = hits;
    picture
}

/// The prompts, with the actions a click on each stands for.
const HINTS: [(Hint, u32); 4] = [
    (
        Hint {
            pad: &[Button::LeftRight, Button::A],
            keys: &[Key::Left, Key::Right],
            what: key("menu.change"),
        },
        CONFIRM,
    ),
    (
        Hint {
            pad: &[Button::X],
            keys: &[Key::Named("Del")],
            what: key("menu.default"),
        },
        RESET_ONE,
    ),
    (
        Hint {
            pad: &[Button::Y],
            keys: &[Key::Named("R")],
            what: key("menu.reset_page"),
        },
        RESET_PAGE,
    ),
    (
        Hint {
            pad: &[Button::B],
            keys: &[Key::Named("Esc")],
            what: key("menu.close"),
        },
        BACK,
    ),
];

/// The prompts where the options are taken.
const TAKE_HINTS: [(Hint, u32); 2] = [
    (
        Hint {
            pad: &[Button::A],
            keys: &[Key::Named("Enter")],
            what: key("menu.use_it"),
        },
        CONFIRM,
    ),
    HINTS[3],
];

/// The prompts where one thing is done by a press.
const CONFIRM_HINTS: [(Hint, u32); 2] = [
    (
        Hint {
            pad: &[Button::A],
            keys: &[Key::Named("Enter")],
            what: key("menu.confirm"),
        },
        CONFIRM,
    ),
    (
        Hint {
            what: key("menu.cancel"),
            ..HINTS[3].0
        },
        BACK,
    ),
];

fn whole(ui: &mut egui::Ui, view: &View, hits: &mut Vec<(Rect, Hit)>) {
    let all = ui.max_rect();
    let painter = ui.painter();
    let line = Stroke::new(1.0_f32, colour::LINE);
    let head = Rect::from_min_size(all.min, vec2(all.width(), HEAD));
    let prompts = Rect::from_min_max(pos2(all.left(), all.bottom() - PROMPTS), all.max);
    let between = Rect::from_min_max(head.left_bottom(), prompts.right_top());
    let pages = pages_width(painter, view);
    let pages = Rect::from_min_max(between.min, pos2(between.left() + pages, between.bottom()));
    let foot = Rect::from_min_max(pos2(pages.right(), between.bottom() - FOOT), between.max);
    let list = Rect::from_min_max(pages.right_top(), foot.right_top()).shrink2(AROUND);

    // The title.
    let mark = Rect::from_center_size(pos2(head.left() + 40.5, head.center().y), vec2(25.0, 30.0));
    tempo_theme::mark(painter, mark);
    painter.text(
        pos2(mark.right() + 12.0, head.center().y),
        Align2::LEFT_CENTER,
        tr("common.settings"),
        bold(26.0),
        colour::IVORY,
    );
    painter.text(
        pos2(head.right() - 28.0, head.center().y),
        Align2::RIGHT_CENTER,
        tr("menu.each_change_is_saved_at_once"),
        FontId::proportional(16.0),
        colour::DIM,
    );
    painter.hline(head.x_range(), head.bottom(), line);
    painter.hline(prompts.x_range(), prompts.top(), line);
    painter.hline(foot.x_range(), foot.top(), line);
    painter.vline(pages.right(), pages.y_range(), line);

    tabs(painter, pages.shrink2(vec2(12.0, 12.0)), view, hits);
    options(painter, list, view, hits);

    // Why some of the option's choices cannot be chosen, what it does, then its default and when a
    // change takes effect.
    let inner = foot.shrink2(vec2(30.0, 13.0));
    let mut under = inner.top();
    let mut left = ABOUT_LINES;
    for (text, ink) in [
        (&view.foot.whys, colour::AMBER),
        (&view.foot.about, colour::TEXT),
    ] {
        if text.is_empty() || left == 0 {
            continue;
        }
        let font = FontId::proportional(SMALL);
        let words = controls::lines(painter, text, font, ink, inner.width(), left);
        left -= words.rows.len().min(left);
        let at = pos2(inner.left(), under);
        under += words.size().y;
        painter.galley(at, words, ink);
    }
    under += 5.0;
    let ink = if view.foot.wrong {
        colour::ERROR
    } else {
        colour::DIM
    };
    let font = FontId::proportional(SMALL);
    let said = controls::cut(painter, &view.foot.line, font, ink, inner.width());
    painter.galley(pos2(inner.left(), under), said, ink);

    // What the buttons or keys do, each one a click presses.
    let prompted: &[(Hint, u32)] = match (view.prompts, view.empty) {
        (Prompts::Change, _) => &HINTS,
        (Prompts::Take, None) => &TAKE_HINTS,
        (Prompts::Take, Some(_)) => &TAKE_HINTS[1..],
        (Prompts::Confirm, _) => &CONFIRM_HINTS,
    };
    let hints: Vec<Hint> = prompted.iter().map(|(h, _)| *h).collect();
    let left = prompts.left() + 28.0;
    let extents = look::hints(painter, left, prompts.center().y, &hints, view.device);
    for (extent, &(_, act)) in extents.into_iter().zip(prompted) {
        hits.push((extent, Hit::Act(act)));
    }
    if let Some((item, stop, text)) = &view.tip {
        let of = |hit: &Hit| match hit {
            Hit::Stop(i, s) => (i, s) == (item, stop),
            Hit::Step(i, _) => i == item,
            _ => false,
        };
        if let Some((place, _)) = hits.iter().find(|(_, hit)| of(hit)) {
            tip(painter, *place, text, all);
        }
    }
    // The line around, rounded as the overlay's copy cuts the corners.
    painter.rect_stroke(
        all,
        overlay::RADIUS as f32,
        Stroke::new(1.0_f32, colour::LINE_STRONG),
        egui::StrokeKind::Inside,
    );
    ui.allocate_rect(all, egui::Sense::hover());
}

/// `text` in a box under `place`, inside `all`.
fn tip(painter: &egui::Painter, place: Rect, text: &str, all: Rect) {
    const WIDE: f32 = 420.0;
    let font = FontId::proportional(SMALL);
    let words = painter.layout(text.to_owned(), font, colour::TEXT, WIDE - 2.0 * BESIDE);
    let size = words.size() + vec2(2.0 * BESIDE, 20.0);
    let left = (place.center().x - size.x / 2.0)
        .min(all.right() - 12.0 - size.x)
        .max(all.left() + 12.0);
    let of = Rect::from_min_size(pos2(left, place.bottom() + 8.0), size);
    let line = Stroke::new(1.0_f32, colour::LINE_STRONG);
    painter.rect(of, 4.0, colour::RAISED, line, egui::StrokeKind::Inside);
    painter.galley(of.min + vec2(BESIDE, 10.0), words, colour::TEXT);
}

/// The width that shows every page's name whole, each with room for its count of changes.
fn pages_width(painter: &egui::Painter, view: &View) -> f32 {
    /// Around the column, around a name in it, and a count of two figures with the room by it.
    const BESIDES: f32 = 24.0 + 28.0 + 30.0;
    let name = |&(name, _): &(&str, usize)| {
        let laid = painter.layout_no_wrap(name.to_owned(), semibold(TEXT), colour::IVORY);
        laid.size().x
    };
    let widest = view.tabs.iter().map(name).fold(0.0, f32::max);
    (widest + BESIDES).clamp(PAGES, PAGES_MOST).ceil()
}

/// The tabs down `place`, between the buttons that turn them.
fn tabs(painter: &egui::Painter, place: Rect, view: &View, hits: &mut Vec<(Rect, Hit)>) {
    const TURN: f32 = 34.0;
    let turn = |hits: &mut Vec<(Rect, Hit)>, y: f32, next: bool| {
        let at = pos2(place.left() + 14.0, y + TURN / 2.0);
        let end = match view.device {
            Device::Pad(marks) => {
                let button = if next {
                    Button::RightShoulder
                } else {
                    Button::LeftShoulder
                };
                look::button(painter, at, button, marks)
            }
            Device::Keys => look::key(painter, at, Key::Named(if next { "E" } else { "Q" })),
        };
        hits.push((
            Rect::from_min_max(pos2(at.x, y), pos2(end, y + TURN)),
            Hit::Act(if next { NEXT_PAGE } else { PREV_PAGE }),
        ));
    };
    let mut y = place.top();
    turn(hits, y, false);
    y += TURN + 2.0;
    for (i, &(name, changed)) in view.tabs.iter().enumerate() {
        if view.apart.contains(&Some(i)) {
            painter.hline(
                place.left() + 14.0..=place.right() - 14.0,
                y + 8.0,
                Stroke::new(1.0_f32, colour::LINE),
            );
            y += 17.0;
        }
        let tab = Rect::from_min_size(pos2(place.left(), y), vec2(place.width(), PAGE));
        let shown = view.tab == i;
        if shown {
            painter.rect_filled(tab, 4.0, colour::RAISED);
        }
        let mut room = tab.width() - 28.0;
        if changed > 0 {
            let count = painter.text(
                pos2(tab.right() - 14.0, tab.center().y),
                Align2::RIGHT_CENTER,
                changed.to_string(),
                FontId::monospace(SMALL),
                colour::AMBER,
            );
            room -= count.width() + 10.0;
        }
        let (font, ink) = if shown {
            (semibold(TEXT), colour::IVORY)
        } else {
            (FontId::proportional(TEXT), colour::DIM)
        };
        let name = controls::cut(painter, name, font, ink, room);
        painter.galley(
            pos2(tab.left() + 14.0, tab.center().y - name.size().y / 2.0),
            name,
            ink,
        );
        hits.push((tab, Hit::Tab(i)));
        y += PAGE + 2.0;
    }
    turn(hits, y + 2.0, true);
}

/// The options in `place`, as far as the list is scrolled.
fn options(painter: &egui::Painter, place: Rect, view: &View, hits: &mut Vec<(Rect, Hit)>) {
    if let Some(empty) = view.empty {
        painter.text(
            place.left_top() + vec2(14.0, 6.0),
            Align2::LEFT_TOP,
            empty,
            FontId::proportional(TEXT),
            colour::TEXT,
        );
        return;
    }
    let clip = place.expand2(vec2(2.0, 2.0));
    let painter = painter.with_clip_rect(clip);
    let whole = view.lines.last().map_or(0.0, |l| l.top + l.height);
    let over = whole - place.height();
    // Room for the bar that says how far the list goes.
    let width = place.width() - if over > 1.0 { 12.0 } else { 0.0 };
    let mut found = Vec::new();
    for line in &view.lines {
        let band = Rect::from_min_size(
            pos2(place.left(), place.top() + line.top - view.scroll),
            vec2(width, line.height),
        );
        if !band.intersects(clip) {
            continue;
        }
        match &line.what {
            What::Heading(title) => {
                painter.text(
                    pos2(band.left() + 14.0, band.center().y - 2.0),
                    Align2::LEFT_CENTER,
                    title,
                    semibold(17.0),
                    colour::IVORY,
                );
            }
            What::Gap => {}
            What::Told { item, text } => {
                let of = band
                    .with_min_x(band.left() + BESIDE)
                    .shrink2(vec2(0.0, 5.0));
                painter.rect_filled(of, 0.0, colour::PANEL);
                painter.rect_filled(of.with_max_x(of.left() + 3.0), 0.0, colour::AMBER);
                let room = of.width() - 3.0 - 2.0 * BESIDE;
                let font = FontId::proportional(SMALL);
                let ink = colour::AMBER;
                let words = controls::lines(&painter, text, font, ink, room, TOLD_LINES);
                let top = of.center().y - words.size().y / 2.0;
                painter.galley(pos2(of.left() + 3.0 + BESIDE, top), words, ink);
                found.push((of, Hit::Item(*item)));
            }
            What::More { item, open, text } => {
                let on = view.at == *item;
                if on {
                    look::selected(&painter, band);
                }
                let d = if *open {
                    vec2(0.0, 1.0)
                } else {
                    vec2(1.0, 0.0)
                };
                let ink = if on { colour::IVORY } else { colour::DIM };
                let middle = band.center().y;
                controls::chevron(&painter, pos2(band.left() + 18.0, middle), d, ink);
                painter.text(
                    pos2(band.left() + 32.0, middle),
                    Align2::LEFT_CENTER,
                    text,
                    FontId::proportional(TEXT),
                    ink,
                );
                found.push((band, Hit::More));
            }
            What::Do { item, text } => {
                let on = view.at == *item;
                if on {
                    look::selected(&painter, band);
                }
                painter.text(
                    pos2(band.left() + 14.0, band.center().y),
                    Align2::LEFT_CENTER,
                    text,
                    semibold(TEXT),
                    colour::AMBER,
                );
                found.push((band, Hit::Do(*item)));
            }
            What::Option {
                item,
                label,
                child,
                changed,
                value,
            } => {
                let inset = if *child { CHILD } else { 0.0 };
                let row = Rect::from_min_max(pos2(band.left() + inset, band.top()), band.max);
                if *child {
                    painter.vline(
                        row.left() - 8.0,
                        row.y_range(),
                        Stroke::new(2.0_f32, colour::LINE_STRONG),
                    );
                }
                let on = view.at == *item;
                if on {
                    look::selected(&painter, row);
                }
                found.push((row, Hit::Item(*item)));
                let ink = if on { colour::IVORY } else { colour::TEXT };
                let label =
                    painter.layout_no_wrap((*label).to_owned(), FontId::proportional(TEXT), ink);
                let room = row.width() - 28.0 - label.size().x - 16.0;
                let right = pos2(row.right() - 14.0, row.center().y);
                let left = control(&painter, right, room, *item, value, *changed, &mut found);
                // A label longer than what its control leaves ends in an ellipsis.
                let label = controls::cut(
                    &painter,
                    label.text(),
                    FontId::proportional(TEXT),
                    ink,
                    left - 16.0 - (row.left() + 14.0),
                );
                painter.galley(
                    pos2(row.left() + 14.0, row.center().y - label.size().y / 2.0),
                    label,
                    ink,
                );
            }
        }
    }
    hits.extend(found.into_iter().map(|(r, hit)| (r.intersect(clip), hit)));
    if over > 1.0 {
        let part = place.height() / whole;
        let bar = Rect::from_min_size(
            pos2(
                place.right() - 4.0,
                place.top() + view.scroll / whole * place.height(),
            ),
            vec2(4.0, part * place.height()),
        );
        painter.rect_filled(bar, 2.0, colour::LINE_STRONG);
    }
}

/// Item `item`'s control, its right side's middle at `right`, in `room` points; where its left
/// side is.
fn control(
    painter: &egui::Painter,
    right: Pos2,
    room: f32,
    item: usize,
    value: &Value,
    changed: bool,
    hits: &mut Vec<(Rect, Hit)>,
) -> f32 {
    let size = OVER_GAME;
    match value {
        Value::Switch { on, lacking } => {
            let place = match lacking {
                true => controls::switch_lacking(painter, right, *on, changed),
                false => controls::switch(painter, right, *on, changed),
            };
            hits.push((place.expand(6.0), Hit::Step(item, !*on)));
            place.left()
        }
        Value::Slider {
            stops,
            at,
            default,
            text,
        } => {
            let marks = (*stops, *at, *default);
            let place = controls::slider(painter, size, right, marks, text, changed);
            hits.push((place, Hit::Rail(item, place, *stops)));
            place.left()
        }
        Value::Words {
            row: true,
            texts,
            at,
            lacking,
            instead,
        } if controls::segments_width(painter, size, texts) <= room => {
            let stands = Stands {
                on: *at,
                changed,
                lacking,
                instead: *instead,
            };
            let places = controls::segments(painter, size, right, texts, stands, None);
            let left = places.first().map_or(right.x, |r| r.left());
            hits.extend(
                places
                    .into_iter()
                    .enumerate()
                    .map(|(i, place)| (place, Hit::Stop(item, i))),
            );
            left
        }
        Value::Words { texts, at, .. } => {
            let last = texts.len().saturating_sub(1);
            let ends = Ends::Steps(at.is_some_and(|i| i > 0), at.is_some_and(|i| i < last));
            let words = texts.iter().map(String::as_str);
            let width = controls::field_width(painter, size, words, ends);
            let text = at.and_then(|i| texts.get(i)).map_or("", String::as_str);
            let place = controls::field(painter, size, right, width, text, changed, ends);
            let half = |left: bool| {
                let middle = place.center().x;
                if left {
                    Rect::from_min_max(place.min, pos2(middle, place.bottom()))
                } else {
                    Rect::from_min_max(pos2(middle, place.top()), place.max)
                }
            };
            hits.push((half(true), Hit::Step(item, false)));
            hits.push((half(false), Hit::Step(item, true)));
            place.left()
        }
        Value::Advised { now, to } => {
            let ends = Ends::None;
            let width = controls::field_width(painter, size, [to.as_str()], ends);
            let place = controls::field(painter, size, right, width, to, true, ends);
            hits.push((place, Hit::Take(item)));
            let middle = place.center().y;
            let arrow = pos2(place.left() - 16.0, middle);
            controls::chevron(painter, arrow, vec2(1.0, 0.0), colour::DIM);
            let font = FontId::proportional(SMALL);
            let at = pos2(arrow.x - 14.0, middle);
            let now = painter.text(at, Align2::RIGHT_CENTER, now, font, colour::DIM);
            now.left()
        }
        Value::Fixed(text) => painter
            .text(
                right,
                Align2::RIGHT_CENTER,
                text,
                FontId::monospace(SMALL),
                colour::ERROR,
            )
            .left(),
    }
}

/// Each part of the picture last painted (of `view`, at 1080 rows) can be pressed, and every
/// place to press is in it.
#[cfg(test)]
pub(super) fn check_hits(view: &View) {
    let hits = HITS.lock().unwrap().clone();
    let has = |hit: Hit| hits.iter().any(|&(_, h)| h == hit);
    for tab in 0..view.tabs.len() {
        assert!(has(Hit::Tab(tab)), "tab {tab}");
    }
    let acts = if view.prompts == Prompts::Change {
        &[PREV_PAGE, NEXT_PAGE, CONFIRM, RESET_ONE, RESET_PAGE, BACK][..]
    } else {
        &[PREV_PAGE, NEXT_PAGE, CONFIRM, BACK][..]
    };
    for &act in acts {
        assert!(has(Hit::Act(act)), "{act:#x}");
    }
    let whole = Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, HEIGHT));
    for (place, hit) in &hits {
        assert!(whole.contains_rect(*place), "{hit:?} at {place:?}");
    }
    let bottom = view.scroll + list_room();
    for line in &view.lines {
        if let What::Option { item, value, .. } = &line.what
            && line.top >= view.scroll
            && line.top + line.height <= bottom
        {
            assert!(has(Hit::Item(*item)), "item {item}");
            let changes = hits.iter().any(|(_, h)| match h {
                Hit::Stop(i, _) | Hit::Rail(i, ..) | Hit::Step(i, _) | Hit::Take(i) => i == item,
                _ => false,
            });
            assert!(changes || matches!(value, Value::Fixed(_)), "item {item}");
        }
    }
}

#[cfg(test)]
mod tests {
    use tempo_theme::text::Language;

    use super::*;

    /// What is told under an option is read whole, in every language, beside the widest column of
    /// pages.
    #[test]
    fn what_is_told_under_an_option_fits_its_band() {
        // Each with the names it is said of (`tempo_game::settings::Here`).
        const TOLD_OF: [(&str, [&str; 2]); 5] = [
            ("lack.runs_with", ["DLSS", "XeSS"]),
            ("lack.runs_with_its_own", ["DLSS", ""]),
            ("lack.runs_without", ["Ray Reconstruction", ""]),
            ("lack.runs_without_frames", ["DLSS", ""]),
            ("lack.runs_without_frames", ["DLSS / FSR", ""]),
        ];
        let ctx = egui::Context::default();
        ctx.set_fonts(tempo_theme::fonts());
        let mut seen = 0;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let room = WIDTH - PAGES_MOST - 2.0 * AROUND.x - 12.0 - 3.0 - 3.0 * BESIDE;
            for language in Language::ALL {
                let text = |id: &str, [first, second]: [&str; 2]| {
                    let text = language.text(id).unwrap();
                    text.replace("{0}", first).replace("{1}", second)
                };
                for (id, names) in TOLD_OF {
                    for why in ["lack.files", "lack.card", "lack.card_frames"] {
                        let said = format!("{} {}", text(id, names), text(why, names));
                        let font = FontId::proportional(SMALL);
                        let ink = colour::AMBER;
                        let words =
                            controls::lines(ui.painter(), &said, font, ink, room, TOLD_LINES);
                        assert!(!words.elided, "{language:?}: {said}");
                        assert!(words.size().y <= TOLD - 16.0, "{language:?}: {said}");
                        seen += 1;
                    }
                }
            }
        });
        assert!(seen > 0);
    }
}
