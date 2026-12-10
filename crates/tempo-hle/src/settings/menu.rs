//! The settings menu over the game: toggled with F10, driven by a pad's
//! d-pad or left stick, A and B and the shoulders, or by the keyboard's
//! arrows, Enter, Escape, Tab and the page keys (`crate::modules::gameinput`
//! gives the buttons held at each of its polls). While it is open, and
//! until everything is let go after it closes, the title is given no pad
//! or keyboard input. Painted with egui on the processor
//! (`tempo_gpu::overlay::paint`) in tempo's look: the pages as tabs, the
//! options as rows of a label and its value, the one the cursor is on
//! raised with an amber edge; shown by `tempo_gpu::overlay`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align2, Color32, FontId, Rect, Stroke, pos2, vec2};
use tempo_game::settings::{Page, Target, When, file};
use tempo_gpu::overlay::{self, Picture};
use tempo_theme::colour;

use super::{Pick, QUEUED, State, state};

/// The menu's actions, as bits of what is held.
pub const UP: u32 = 1;
pub const DOWN: u32 = 2;
pub const LEFT: u32 = 4;
pub const RIGHT: u32 = 8;
pub const CONFIRM: u32 = 0x10;
pub const BACK: u32 = 0x20;
pub const PREV_PAGE: u32 = 0x40;
pub const NEXT_PAGE: u32 = 0x80;
/// Every option of the page shown back to its default (pressed twice: the first press asks).
pub const RESET_PAGE: u32 = 0x400;
/// How long after the first press of [`RESET_PAGE`] the second one resets.
const RESET_WITHIN: Duration = Duration::from_secs(3);
/// Not the menu's: F7 (`TEMPO_FIRST_PERSON_KEY`) switches the `first_person` option, menu open or not.
pub const FIRST_PERSON: u32 = 0x200;
pub const TOGGLE: u32 = 0x100;

const DIRECTIONS: u32 = UP | DOWN | LEFT | RIGHT;
/// A direction held repeats after this, then this often.
const REPEAT_AFTER: Duration = Duration::from_millis(350);
const REPEAT_EVERY: Duration = Duration::from_millis(90);
/// The longest the input held as the menu closes is kept from the title (larpcity 2cf1ff7,
/// #1254): long enough for a slow close, short enough that a stuck key cannot lock it out.
pub(crate) const SWALLOW_MAX: Duration = Duration::from_secs(2);

/// The digital input held as the menu closed (its actions, the pad's buttons, the keys),
/// kept from the title until each is let go or [`SWALLOW_MAX`] has passed. A stick's drift
/// or a key pressed after the close does not keep it (larpcity 2cf1ff7).
#[derive(Clone, Debug)]
pub(crate) struct Swallow {
    actions: u32,
    pad_buttons: u32,
    vks: Vec<u8>,
    deadline: Instant,
}

impl Swallow {
    pub(crate) fn start(actions: u32, pad_buttons: u32, raw_vks: &[u8], now: Instant) -> Self {
        Self {
            actions,
            pad_buttons,
            vks: raw_vks.to_vec(),
            deadline: now + SWALLOW_MAX,
        }
    }

    fn any_held(&self, held: u32, pad_buttons: u32, raw_vks: &[u8]) -> bool {
        held & self.actions != 0
            || pad_buttons & self.pad_buttons != 0
            || self.vks.iter().any(|vk| raw_vks.contains(vk))
    }

    pub(crate) fn active(&self, held: u32, pad_buttons: u32, raw_vks: &[u8], now: Instant) -> bool {
        now < self.deadline && self.any_held(held, pad_buttons, raw_vks)
    }
}

/// Options shown at once; the list scrolls past them.
const VISIBLE: usize = 14;

#[derive(Default)]
pub(super) struct Menu {
    open: bool,
    page: usize,
    /// Per page: the option the cursor is on and the first one shown.
    cursor: [usize; PAGES.len()],
    top: [usize; PAGES.len()],
    /// The page whose reset was asked for, and when: a second press of
    /// [`RESET_PAGE`] within [`RESET_WITHIN`] resets it.
    reset_asked: Option<(usize, Instant)>,
    /// While a value is being chosen: its index in the option's picks
    /// (0 the default).
    edit: Option<usize>,
    /// What was held at the last poll: the actions, the pad's buttons, the keys.
    held: u32,
    last_pad_buttons: u32,
    last_vks: Vec<u8>,
    /// The direction repeating and when it repeats next.
    repeat: Option<(u32, Instant)>,
    /// Closed, and the title gets nothing while what closed it is held (bounded).
    swallow: Option<Swallow>,
    /// A line for the next panel (a refused change).
    note: Option<String>,
}

const PAGES: [Page; Page::ALL.len()] = Page::ALL;

/// The page `step` pages on from `page` (`PAGES.len() - 1` is one back),
/// past those with no option for the menu (all given at the launch).
fn turn(s: &State, page: usize, step: usize) -> usize {
    let mut next = page;
    for _ in 0..PAGES.len() {
        next = (next + step) % PAGES.len();
        if !on_page(s, next).is_empty() {
            return next;
        }
    }
    page
}

/// The options of page `page`, by index into the state's: not one given
/// at the launch alone.
fn on_page(s: &State, page: usize) -> Vec<usize> {
    (0..s.opts.len())
        .filter(|&i| s.opts[i].def.page == PAGES[page] && !s.opts[i].def.at_launch())
        .collect()
}

/// Where `pick` stands in an option's picks: the default first.
fn index(pick: Pick) -> usize {
    pick.map_or(0, |i| i + 1)
}

fn pick(index: usize) -> Pick {
    index.checked_sub(1)
}

/// The menu's share of a poll of the input: `held`, the actions held now,
/// `pad_buttons` the pad's buttons held (no stick or trigger) and `raw_vks`
/// the keys held. True if the title is to get no input from this poll.
pub fn input(held: u32, pad_buttons: u32, raw_vks: &[u8]) -> bool {
    let mut guard = state();
    let Some(s) = guard.as_mut() else {
        return false;
    };
    let pressed = held & !s.menu.held;
    s.menu.held = held;
    s.menu.last_pad_buttons = pad_buttons;
    s.menu.last_vks.clear();
    s.menu.last_vks.extend_from_slice(raw_vks);
    if pressed & FIRST_PERSON != 0
        && let Some(o) = s
            .opts
            .iter()
            .position(|o| o.def.target == Target::FirstPerson)
    {
        // Its choices are off, on.
        change(s, o, Some(usize::from(!crate::firstperson::on())));
        if s.menu.open {
            show(s);
        }
    }
    if pressed & TOGGLE != 0 {
        if s.menu.open {
            close(s);
        } else {
            s.menu.open = true;
            s.menu.swallow = None;
            show(s);
        }
        return true;
    }
    if !s.menu.open {
        return post_close_step(
            &mut s.menu.swallow,
            held,
            pad_buttons,
            raw_vks,
            Instant::now(),
        );
    }
    let now = Instant::now();
    let mut act = pressed;
    match s.menu.repeat {
        _ if pressed & DIRECTIONS != 0 => {
            let d = pressed & DIRECTIONS;
            s.menu.repeat = Some((d & d.wrapping_neg(), now + REPEAT_AFTER));
        }
        Some((d, _)) if held & d == 0 => s.menu.repeat = None,
        Some((d, at)) if now >= at => {
            act |= d;
            s.menu.repeat = Some((d, now + REPEAT_EVERY));
        }
        _ => {}
    }
    if act != 0 {
        act_on(s, act);
        if s.menu.open {
            show(s);
        }
    }
    true
}

/// After the menu closed: whether the title still gets nothing this poll (what closed it is
/// still held, within [`SWALLOW_MAX`]); the swallow ends once not.
fn post_close_step(
    swallow: &mut Option<Swallow>,
    held: u32,
    pad_buttons: u32,
    raw_vks: &[u8],
    now: Instant,
) -> bool {
    let Some(sw) = swallow.as_ref() else {
        return false;
    };
    if sw.active(held, pad_buttons, raw_vks, now) {
        return true;
    }
    if sw.any_held(held, pad_buttons, raw_vks) {
        tracing::warn!(
            "settings menu: what closed it was still held after {} ms; the title gets it again",
            SWALLOW_MAX.as_millis()
        );
    }
    *swallow = None;
    false
}

fn close(s: &mut State) {
    s.menu.open = false;
    s.menu.edit = None;
    s.menu.repeat = None;
    s.menu.note = None;
    s.menu.swallow = Some(Swallow::start(
        s.menu.held,
        s.menu.last_pad_buttons,
        &s.menu.last_vks,
        Instant::now(),
    ));
    overlay::hide();
}

fn act_on(s: &mut State, act: u32) {
    let page = s.menu.page;
    let list = on_page(s, page);
    let at = s.menu.cursor[page].min(list.len().saturating_sub(1));
    let Some(&o) = list.get(at) else { return };
    s.menu.note = None;
    if act & RESET_PAGE != 0 && s.menu.edit.is_none() {
        let now = Instant::now();
        match s.menu.reset_asked.take() {
            Some((asked, when)) if asked == page && now.duration_since(when) < RESET_WITHIN => {
                reset_page(s, page)
            }
            _ => {
                s.menu.reset_asked = Some((page, now));
                s.menu.note = Some(format!(
                    "Press Y or R again to set every option of {} to its default.",
                    PAGES[page].name()
                ));
            }
        }
        return;
    }
    s.menu.reset_asked = None;
    if let Some(e) = s.menu.edit {
        let n = s.opts[o].def.choices.len() + 1;
        if act & (UP | LEFT) != 0 {
            s.menu.edit = Some((e + n - 1) % n);
        } else if act & (DOWN | RIGHT) != 0 {
            s.menu.edit = Some((e + 1) % n);
        } else if act & CONFIRM != 0 {
            s.menu.edit = None;
            change(s, o, pick(e));
        } else if act & BACK != 0 {
            s.menu.edit = None;
        }
        return;
    }
    if act & UP != 0 {
        s.menu.cursor[page] = (at + list.len() - 1) % list.len();
    } else if act & DOWN != 0 {
        s.menu.cursor[page] = (at + 1) % list.len();
    } else if act & (LEFT | PREV_PAGE) != 0 {
        s.menu.page = turn(s, page, PAGES.len() - 1);
    } else if act & (RIGHT | NEXT_PAGE) != 0 {
        s.menu.page = turn(s, page, 1);
    } else if act & CONFIRM != 0 {
        match s.opts[o].def.env.filter(|_| s.opts[o].env.is_some()) {
            Some(var) => {
                s.menu.note = Some(format!(
                    "Fixed by {var} in the environment: not changed here."
                ))
            }
            None => s.menu.edit = Some(index(s.opts[o].wanted)),
        }
    } else if act & BACK != 0 {
        close(s);
        return;
    }
    // The cursor's row stays in view.
    let page = s.menu.page;
    let at = s.menu.cursor[page];
    let top = &mut s.menu.top[page];
    if at < *top {
        *top = at;
    } else if at >= *top + VISIBLE {
        *top = at + 1 - VISIBLE;
    }
}

/// Every option of page `page` back to its default (one not fixed by the
/// environment), each as a change of its own ([`change`]).
fn reset_page(s: &mut State, page: usize) {
    let list = on_page(s, page);
    let mut reset = 0;
    for o in list {
        if s.opts[o].env.is_some() || s.opts[o].wanted.is_none() {
            continue;
        }
        change(s, o, None);
        reset += 1;
    }
    s.menu.note = Some(match reset {
        0 => format!(
            "{}: every option was at its default already.",
            PAGES[page].name()
        ),
        n => format!(
            "{}: {n} option{} set to its default.",
            PAGES[page].name(),
            if n == 1 { "" } else { "s" }
        ),
    });
}

/// The file's value of option `o` becomes `to`: written to the file at
/// once, and given to the title at once or at the next start.
fn change(s: &mut State, o: usize, to: Pick) {
    let opt = &mut s.opts[o];
    if opt.wanted == to {
        return;
    }
    let (was, def) = (opt.text(opt.wanted), opt.def);
    opt.wanted = to;
    let text = to.map_or("default", |i| def.choices[i].text);
    s.file.set(def.key, text, def.page);
    let saved = match file::write(&s.path, &s.file.text()) {
        Ok(()) => format!("written to {}", s.path.display()),
        Err(e) => format!("not written to {} ({e})", s.path.display()),
    };
    let opt = &mut s.opts[o];
    let when = match opt.when(s.live) {
        w @ (When::Now | When::Reset) if !def.target.in_block() => {
            opt.running = to;
            super::ours(def.target, to.map(|i| def.choices[i].value));
            if w == When::Now {
                "at once, by the layer"
            } else {
                "at the title's frame reset, which the layer asks for"
            }
            .to_owned()
        }
        w @ (When::Now | When::Reset) => {
            opt.queued = Some(to);
            QUEUED.store(true, std::sync::atomic::Ordering::Release);
            if w == When::Now {
                "at once"
            } else {
                "at once, by the title's frame reset"
            }
            .to_owned()
        }
        When::Start(why) => format!("at the next start ({why})"),
    };
    println!(
        "settings       menu: {} {} -> {}, {when}; {saved}",
        def.key,
        was,
        opt.text(to)
    );
}

/// An option's row as the menu shows it.
#[derive(Clone)]
struct Line {
    label: &'static str,
    value: String,
    tone: Color32,
    selected: bool,
}

/// What the menu shows, taken from the state: painted for each size of the
/// output on the present's side.
#[derive(Clone)]
struct View {
    page: usize,
    /// The pages before and after it that have options, by name.
    before: &'static str,
    after: &'static str,
    /// The rows shown, [`VISIBLE`] at most.
    lines: Vec<Line>,
    /// "3 / 12": the cursor's option and how many.
    position: String,
    about: String,
    effect: (String, Color32),
    /// This run's value, a refused change or a missing hook.
    state: (String, Color32),
    editing: bool,
}

fn when_tone(when: When) -> Color32 {
    match when {
        When::Now | When::Reset => colour::OK,
        When::Start(_) => colour::SAND,
    }
}

/// The view of the menu as it stands.
fn view(s: &State) -> View {
    let page = s.menu.page;
    let list = on_page(s, page);
    let at = s.menu.cursor[page].min(list.len().saturating_sub(1));
    let top = s.menu.top[page];
    let lines = list
        .iter()
        .enumerate()
        .skip(top)
        .take(VISIBLE)
        .map(|(n, &o)| {
            let opt = &s.opts[o];
            let selected = n == at;
            let (value, tone) = match (&opt.env, s.menu.edit.filter(|_| selected)) {
                (Some((text, _)), _) => (text.clone(), colour::ORANGE),
                (None, Some(e)) => (format!("‹ {} ›", opt.text(pick(e))), colour::AMBER),
                (None, None) if selected => (opt.text(opt.wanted), colour::AMBER),
                (None, None) => (opt.text(opt.wanted), colour::TEXT),
            };
            Line {
                label: opt.def.label,
                value,
                tone,
                selected,
            }
        })
        .collect();
    let selected = list.get(at).map(|&o| &s.opts[o]);
    let about = selected.map_or_else(String::new, |o| o.def.about.to_owned());
    let (effect, state) = match selected {
        Some(o) => match (&o.env, o.def.env) {
            (Some((text, _)), Some(var)) => (
                (
                    format!(
                        "Fixed by {var}={text} in the environment; the file's value is not used."
                    ),
                    colour::ORANGE,
                ),
                String::new(),
            ),
            _ => {
                let when = o.when(s.live);
                let running = if o.wanted != o.running && !matches!(when, When::Now | When::Reset) {
                    format!("This run: {}.", o.text(o.running))
                } else {
                    super::ours_status(o.def.target)
                };
                ((file::when(when), when_tone(when)), running)
            }
        },
        None => ((String::new(), colour::DIM), String::new()),
    };
    let state = if s.manager.is_none() && selected.is_some_and(|o| o.def.target.in_block()) {
        (
            "No hooks for this build: the title's settings are not changed.".to_owned(),
            colour::ORANGE,
        )
    } else {
        (s.menu.note.clone().unwrap_or(state), colour::SAND)
    };
    View {
        page,
        before: PAGES[turn(s, page, PAGES.len() - 1)].name(),
        after: PAGES[turn(s, page, 1)].name(),
        lines,
        position: if list.is_empty() {
            String::new()
        } else {
            format!("{} / {}", at + 1, list.len())
        },
        about,
        effect,
        state,
        editing: s.menu.edit.is_some(),
    }
}

/// The menu as it stands, shown from the next present.
fn show(s: &State) {
    let view = view(s);
    overlay::show(Arc::new(move |width, height| paint(&view, width, height)));
}

/// The menu's width, in points.
const WIDTH: f32 = 760.0;
/// Around the content, in points.
const PAD: f32 = 30.0;
/// The tabs' height, in points.
const TAB: f32 = 34.0;
/// An option's row, in points.
const ROW: f32 = 42.0;
/// Text's sizes, in points.
const LABEL: f32 = 19.0;
const SMALL: f32 = 16.0;
/// The cursor's row's amber edge, in points.
const EDGE: f32 = 3.0;
/// The lines of the description and of when a change takes effect.
const ABOUT_H: f32 = 44.0;
const EFFECT_H: f32 = 44.0;
const STATE_H: f32 = 24.0;
const HINTS_H: f32 = 28.0;

fn height() -> f32 {
    2.0 * PAD
        + TAB
        + 16.0
        + VISIBLE as f32 * ROW
        + 14.0
        + ABOUT_H
        + EFFECT_H
        + STATE_H
        + 14.0
        + HINTS_H
}

/// The picture of `view` for an output `width` x `height`: in points of one
/// pixel each for each 1080 rows of the output.
fn paint(view: &View, width: u32, height: u32) -> Picture {
    let scale = overlay::dialog_scale(height);
    let (w, h) = (
        ((WIDTH * scale) as u32).min(width).max(1),
        ((self::height() * scale) as u32).min(height).max(1),
    );
    let [r, g, b, _] = colour::BLACK.to_array();
    overlay::paint(w, h, scale, [r, g, b], |ui| ui_of(ui, view))
}

fn ui_of(ui: &mut egui::Ui, view: &View) {
    let whole = ui.max_rect();
    let painter = ui.painter();
    let radius = tempo_theme::RADIUS as f32;
    // The line around, rounded as the overlay's copy cuts the corners.
    painter.rect_stroke(
        whole,
        overlay::RADIUS as f32,
        Stroke::new(1.0_f32, colour::LINE),
        egui::StrokeKind::Inside,
    );
    let inner = whole.shrink(PAD);
    // The pages as tabs, the one shown filled in ivory.
    // Thirteen pages do not fit across: the one shown, between the names
    // of the ones before and after it (the shoulders turn to them).
    let mut x = inner.left();
    let names = [
        format!("\u{2039} {}", view.before),
        PAGES[view.page].name().to_owned(),
        format!("{} \u{203A}", view.after),
    ];
    for (n, name) in names.into_iter().enumerate() {
        let shown = n == 1;
        let text = painter.layout_no_wrap(
            name,
            tempo_theme::semibold(17.0),
            if shown { colour::BLACK } else { colour::DIM },
        );
        let tab = Rect::from_min_size(pos2(x, inner.top()), vec2(text.size().x + 32.0, TAB));
        if shown {
            painter.rect_filled(tab, radius, colour::IVORY);
        } else {
            painter.rect_stroke(
                tab,
                radius,
                Stroke::new(1.0_f32, colour::LINE_STRONG),
                egui::StrokeKind::Inside,
            );
        }
        painter.galley(tab.center() - text.size() / 2.0, text, Color32::WHITE);
        x = tab.right() + 8.0;
    }
    painter.text(
        pos2(inner.right(), inner.top() + TAB / 2.0),
        Align2::RIGHT_CENTER,
        &view.position,
        FontId::monospace(SMALL),
        colour::DIM,
    );
    // The options.
    let mut y = inner.top() + TAB + 16.0;
    for line in &view.lines {
        let row = Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), ROW - 4.0));
        if line.selected {
            painter.rect_filled(row, radius, colour::RAISED);
            painter.rect_filled(
                Rect::from_min_size(row.min, vec2(EDGE, row.height())),
                egui::CornerRadius {
                    nw: tempo_theme::RADIUS,
                    sw: tempo_theme::RADIUS,
                    ne: 0,
                    se: 0,
                },
                colour::AMBER,
            );
        }
        painter.text(
            row.left_center() + vec2(17.0, 0.0),
            Align2::LEFT_CENTER,
            line.label,
            FontId::proportional(LABEL),
            if line.selected {
                colour::IVORY
            } else {
                colour::TEXT
            },
        );
        painter.text(
            row.right_center() - vec2(17.0, 0.0),
            Align2::RIGHT_CENTER,
            &line.value,
            FontId::monospace(LABEL),
            line.tone,
        );
        y += ROW;
    }
    y = inner.top() + TAB + 16.0 + VISIBLE as f32 * ROW + 4.0;
    painter.hline(
        inner.left()..=inner.right(),
        y,
        Stroke::new(1.0_f32, colour::LINE),
    );
    y += 10.0;
    // The option's description, when its change takes effect, and how it
    // stands in this run.
    let text = |y: f32, h: f32, text: &str, tone: Color32| {
        let galley = painter.layout(
            text.to_owned(),
            FontId::proportional(SMALL),
            tone,
            inner.width(),
        );
        let clip = Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), h));
        painter
            .with_clip_rect(clip)
            .galley(clip.min, galley, Color32::WHITE);
    };
    text(y, ABOUT_H, &view.about, colour::TEXT);
    y += ABOUT_H;
    text(y, EFFECT_H, &view.effect.0, view.effect.1);
    y += EFFECT_H;
    text(y, STATE_H, &view.state.0, view.state.1);
    // What the buttons do, each key in a box.
    let hints: &[(&str, &str)] = if view.editing {
        &[("◀ ▶", "choose"), ("A", "set"), ("B", "cancel")]
    } else {
        &[
            ("▲ ▼", "move"),
            ("LB RB", "page"),
            ("A", "change"),
            ("B", "close"),
            ("F10", "hide"),
        ]
    };
    let middle = inner.bottom() - HINTS_H / 2.0;
    let mut x = inner.left();
    for (key, what) in hints {
        let key = painter.layout_no_wrap(
            (*key).to_owned(),
            tempo_theme::semibold(14.0),
            colour::IVORY,
        );
        let chip = Rect::from_min_size(pos2(x, middle - 12.0), vec2(key.size().x + 14.0, 24.0));
        painter.rect_stroke(
            chip,
            radius,
            Stroke::new(1.0_f32, colour::LINE_STRONG),
            egui::StrokeKind::Inside,
        );
        painter.galley(chip.center() - key.size() / 2.0, key, Color32::WHITE);
        let label = painter.text(
            pos2(chip.right() + 7.0, middle),
            Align2::LEFT_CENTER,
            *what,
            FontId::proportional(SMALL),
            colour::DIM,
        );
        x = label.right() + 20.0;
    }
    ui.allocate_rect(whole, egui::Sense::hover());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> View {
        let line = |label, value: &str, tone, selected| Line {
            label,
            value: value.to_owned(),
            tone,
            selected,
        };
        View {
            page: 0,
            before: "Other",
            after: "Upscaling",
            lines: vec![
                line("Frame-rate cap", "‹ 60 ›", colour::AMBER, true),
                line("Upscaler", "DLSS", colour::TEXT, false),
                line("Resolution", "2560x1440", colour::ORANGE, false),
            ],
            position: "1 / 12".to_owned(),
            about: "The most frames a second the title is let make.".to_owned(),
            effect: ("Takes effect at once.".to_owned(), colour::OK),
            state: (String::new(), colour::SAND),
            editing: true,
        }
    }

    #[test]
    fn the_menu_is_painted_at_the_output_s_scale_and_fits_it() {
        let one = paint(&view(), 1920, 1080);
        let two = paint(&view(), 3840, 2160);
        assert_eq!((two.width, two.height), (2 * one.width, 2 * one.height));
        assert!(one.height <= 1080);
        // The cursor's row is raised, its value amber, its tab ivory.
        for c in [colour::RAISED, colour::AMBER, colour::IVORY] {
            let [r, g, b, _] = c.to_array();
            assert!(one.pixels.contains(&[r, g, b]), "{c:?}");
        }
        let small = paint(&view(), 640, 480);
        assert!(small.width <= 640 && small.height <= 480);
    }
}

#[cfg(test)]
mod swallow_tests {
    use super::*;

    /// larpcity 2cf1ff7 (#1254): what closed the menu is swallowed until let go, at most
    /// `SWALLOW_MAX`; other keys and a stick's drift do not hold the title's input.
    #[test]
    fn closing_input_is_swallowed_until_let_go_and_no_longer() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut sw = Some(Swallow::start(TOGGLE, 0, &[0x79], t0));
        assert!(post_close_step(&mut sw, TOGGLE, 0, &[0x79], ms(50)));
        // Let go: the title has its input; W held since does not bring the swallow back.
        assert!(!post_close_step(&mut sw, 0, 0, b"W", ms(80)));
        assert!(sw.is_none());
        assert!(!post_close_step(&mut sw, 0, 0, &[0x79], ms(90)));
        // A key held through the close but not what closed it: not swallowed.
        let mut sw = Some(Swallow::start(BACK, 0x20, &[0x1B], t0));
        assert!(!post_close_step(&mut sw, 0, 0, b"W", ms(20)));
        // A pad's B (bit 0x20 here) held: swallowed; a stuck key: no longer after SWALLOW_MAX.
        let mut sw = Some(Swallow::start(BACK, 0x20, &[], t0));
        assert!(post_close_step(&mut sw, BACK, 0x20, &[], ms(20)));
        assert!(!post_close_step(&mut sw, BACK, 0x20, &[], t0 + SWALLOW_MAX));
        assert!(sw.is_none());
    }
}
