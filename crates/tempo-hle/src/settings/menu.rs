//! The settings menu over the game: opened and closed with F10 or a pad's
//! View and Menu together, driven by a pad's d-pad or left stick, A, B, X,
//! Y and the shoulders, by the keyboard's arrows, Enter, Escape, Delete, R,
//! Q and E and the page keys (`crate::modules::gameinput` gives the buttons
//! held at each of its polls), or by the mouse ([`click`], [`wheel`]).
//! While it is open, and until everything is let go after it closes, the
//! title is given no pad or keyboard input; while it is open the title is
//! told it is constrained, as a console's own interface over it tells it
//! (`crate::modules::lifecycle::constrain`).
//!
//! Painted with egui on the processor (`tempo_gpu::overlay::paint`) in the
//! launcher's look: its tabs (Advanced's pages in a row under them), each
//! option's row with its default under its name and the control its values
//! call for (`tempo_game::settings::Control`), and the prompts of the
//! device in use (`crate::look`); shown by `tempo_gpu::overlay` over the
//! game's picture, blurred.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, pos2, vec2};
use tempo_game::settings::{Control, Page, Setting, Target, When, file, laid_out, shown};
use tempo_gpu::overlay::{self, Picture};
use tempo_theme::colour;
use tempo_theme::text::{key, tr, trf};

use super::{Opt, Pick, QUEUED, State, state};
use crate::look::{self, Button, Device, Hint, Key, Marks};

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
/// The option the cursor is on back to its default.
pub const RESET_ONE: u32 = 0x800;
/// Advanced's pages, before and after the one shown (a pad's triggers).
pub const PREV_SUB: u32 = 0x4000;
pub const NEXT_SUB: u32 = 0x8000;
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

/// Options shown at once, as the last picture had room for ([`rows_for`]);
/// the list scrolls past them.
static ROWS: AtomicUsize = AtomicUsize::new(10);
/// The most rows a picture shows.
const MOST_ROWS: usize = 30;

fn visible() -> usize {
    ROWS.load(Ordering::Relaxed).max(1)
}

/// How many of the options whose headings are `headings`, from the first, fit in the room of
/// `rows` rows. A heading stands over the first option shown and over each one whose heading
/// is not that of the one before, and takes half a row ([`HEADING`]).
fn fits(headings: impl Iterator<Item = &'static str>, rows: usize) -> usize {
    let (mut room, mut over, mut n) = (2 * rows, "", 0);
    for heading in headings {
        let costs = if heading == over { 2 } else { 3 };
        if costs > room {
            break;
        }
        (room, over, n) = (room - costs, heading, n + 1);
    }
    n
}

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
    /// The device the menu was drawn for.
    device: Device,
    /// The advanced page shown last: the one Advanced's tab opens.
    advanced: Option<usize>,
}

const PAGES: [Page; Page::ALL.len()] = Page::ALL;

/// The page the tab before (`forward` false) or after the one shown opens,
/// past pages with no option for the menu: Advanced's tab opens the
/// advanced page shown last.
fn turn_tab(s: &State, page: usize, forward: bool) -> usize {
    let (tabs, _) = tabs_of(s, page);
    let Some(at) = tabs.iter().position(|t| t.2) else {
        return page;
    };
    let n = tabs.len();
    let to = tabs[if forward {
        (at + 1) % n
    } else {
        (at + n - 1) % n
    }]
    .1;
    match s.menu.advanced {
        Some(last) if PAGES[to].advanced() && !on_page(s, last).is_empty() => last,
        _ => to,
    }
}

/// The advanced page before or after the one shown; `page` where it is not
/// an advanced one.
fn turn_sub(s: &State, page: usize, forward: bool) -> usize {
    if !PAGES[page].advanced() {
        return page;
    }
    let (_, subtabs) = tabs_of(s, page);
    let Some(at) = subtabs.iter().position(|t| t.2) else {
        return page;
    };
    let n = subtabs.len();
    subtabs[if forward {
        (at + 1) % n
    } else {
        (at + n - 1) % n
    }]
    .1
}

/// The options of page `page`, by index into the state's; those given at the launch among
/// them, changed for the next start.
///
/// An option of another one's choice is listed only with it (`Setting::listed`): by what is
/// asked for here, or by the environment's value where that holds the option.
fn on_page(s: &State, page: usize) -> Vec<usize> {
    let chosen = |def: &tempo_game::settings::Setting| {
        let Some(o) = s.opts.iter().find(|o| o.def.key == def.key) else {
            return "default";
        };
        let pick = match &o.env {
            Some((_, value)) => def.choices.iter().position(|c| c.value == *value),
            None => o.wanted,
        };
        pick.map_or("default", |i| def.choices[i].text)
    };
    // In the order of the page's headings, as the launcher lists them.
    let order = laid_out(PAGES[page]);
    let place = |i: usize| {
        order
            .iter()
            .position(|(_, def)| def.key == s.opts[i].def.key)
    };
    let mut list: Vec<usize> = (0..s.opts.len())
        .filter(|&i| s.opts[i].def.page == PAGES[page] && s.opts[i].def.listed(&chosen))
        .collect();
    list.sort_by_key(|&i| place(i));
    list
}

/// The heading each option of `list` (a page's, [`on_page`]) stands under, empty on a page
/// without headings.
fn headings(s: &State, page: usize, list: &[usize]) -> Vec<&'static str> {
    let order = laid_out(PAGES[page]);
    let of = |i: usize| order.iter().find(|(_, def)| def.key == s.opts[i].def.key);
    list.iter().map(|&i| of(i).map_or("", |h| h.0)).collect()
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
            look::refresh();
            s.menu.open = true;
            s.menu.swallow = None;
            s.menu.device = look::device();
            show(s);
            crate::modules::lifecycle::constrain(true);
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
    // The prompts follow the device in use.
    let device = look::device();
    if device != s.menu.device {
        s.menu.device = device;
        show(s);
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
    crate::modules::lifecycle::constrain(false);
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
                s.menu.note = Some(trf(
                    "Press it again to set every option of {0} to its default.",
                    &[&tr(PAGES[page].name())],
                ));
            }
        }
        return;
    }
    s.menu.reset_asked = None;
    if act & RESET_ONE != 0 && s.menu.edit.is_none() {
        let opt = &s.opts[o];
        s.menu.note = Some(
            match (opt.def.env.filter(|_| opt.env.is_some()), opt.wanted) {
                (Some(var), _) => trf(
                    "Fixed by {0} in the environment: not changed here.",
                    &[&var],
                ),
                (None, None) => trf("{0} is at its default already.", &[&tr(opt.def.label)]),
                (None, Some(_)) => {
                    let label = opt.def.label;
                    change(s, o, None);
                    trf("{0} is back to its default.", &[&tr(label)])
                }
            },
        );
        return;
    }
    if let Some(e) = s.menu.edit {
        let def = s.opts[o].def;
        let stops = stops(def);
        let at = stops.iter().position(|&p| p == e).unwrap_or(0);
        let last = stops.len() - 1;
        // A slider stops at its ends; buttons and lists go round.
        let ends = matches!(def.control(), Control::Slider(_));
        if act & (UP | LEFT) != 0 {
            let to = match at {
                0 if ends => 0,
                0 => last,
                n => n - 1,
            };
            s.menu.edit = Some(stops[to]);
        } else if act & (DOWN | RIGHT) != 0 {
            let to = match at {
                n if n == last && ends => last,
                n if n == last => 0,
                n => n + 1,
            };
            s.menu.edit = Some(stops[to]);
        } else if act & CONFIRM != 0 {
            s.menu.edit = None;
            // The default's own value chosen at default stays default.
            let to =
                pick(e).filter(|&i| s.opts[o].wanted.is_some() || Some(i) != def.default_choice());
            change(s, o, to);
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
        s.menu.page = turn_tab(s, page, false);
    } else if act & (RIGHT | NEXT_PAGE) != 0 {
        s.menu.page = turn_tab(s, page, true);
    } else if act & PREV_SUB != 0 {
        s.menu.page = turn_sub(s, page, false);
    } else if act & NEXT_SUB != 0 {
        s.menu.page = turn_sub(s, page, true);
    } else if act & CONFIRM != 0 {
        match s.opts[o].def.env.filter(|_| s.opts[o].env.is_some()) {
            Some(var) => {
                s.menu.note = Some(trf(
                    "Fixed by {0} in the environment: not changed here.",
                    &[&var],
                ))
            }
            None => s.menu.edit = Some(edit_start(&s.opts[o])),
        }
    } else if act & BACK != 0 {
        close(s);
        return;
    }
    // The cursor's row stays in view; Advanced's tab remembers its page.
    let page = s.menu.page;
    if PAGES[page].advanced() {
        s.menu.advanced = Some(page);
    }
    let at = s.menu.cursor[page];
    let headings = headings(s, page, &on_page(s, page));
    let top = &mut s.menu.top[page];
    *top = (*top).min(at);
    while at >= *top + fits(headings[*top..].iter().copied(), visible()) {
        *top += 1;
    }
}

/// The picks an option's value steps through while it is chosen, in the
/// order its control shows them (0 the default): a slider's by its
/// numbers, with no default of its own (Delete or X puts it back).
fn stops(def: &Setting) -> Vec<usize> {
    match def.control() {
        Control::Slider(order) => order.iter().map(|&i| i + 1).collect(),
        _ => (0..=def.choices.len()).collect(),
    }
}

/// Where choosing a value of `opt` starts: its value, or on a slider at
/// default the default's number (else its middle).
fn edit_start(opt: &Opt) -> usize {
    let stops = stops(opt.def);
    let at = index(opt.wanted);
    if stops.contains(&at) {
        return at;
    }
    opt.def
        .default_choice()
        .map(|i| i + 1)
        .filter(|e| stops.contains(e))
        .unwrap_or(stops[stops.len() / 2])
}

/// Every option of page `page` back to its default (one not fixed by the
/// environment), each as a change of its own ([`change`]).
fn reset_page(s: &mut State, page: usize) {
    // (those not listed now too: one left on under another option's choice goes back with it)
    let list: Vec<usize> = (0..s.opts.len())
        .filter(|&i| s.opts[i].def.page == PAGES[page])
        .collect();
    let mut reset = 0;
    for o in list {
        if s.opts[o].env.is_some() || s.opts[o].wanted.is_none() {
            continue;
        }
        change(s, o, None);
        reset += 1;
    }
    s.menu.note = Some(match reset {
        0 => trf(
            "{0}: every option was at its default already.",
            &[&tr(PAGES[page].name())],
        ),
        n => trf(
            "{0}: options set to their default: {1}.",
            &[&tr(PAGES[page].name()), &n],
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

/// What a click on the menu's picture does, by where it lands.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    /// A tab: the page it opens.
    Page(usize),
    /// An option's row, by its place in the page's list.
    Row(usize),
    /// One of a row's buttons (by the row's place): the pick it sets (0
    /// the default).
    Pick(usize, usize),
    /// A slider's rail (by the row's place), from one x to the other.
    Track(usize, f32, f32),
    /// A prompt: the actions it stands for.
    Act(u32),
}

/// What the picture last painted has to click, in points (the same at
/// every scale): filled as it is painted, the last one on top.
static HITS: Mutex<Vec<(Rect, Hit)>> = Mutex::new(Vec::new());

/// An option's value as its row shows it (`tempo_game::settings::Control`).
#[derive(Clone)]
enum Value {
    /// Buttons, Default first: each one's text and pick; the one the value
    /// is, and the one a value being chosen stands on.
    Segments {
        items: Vec<(String, usize)>,
        lit: usize,
        aimed: Option<usize>,
    },
    /// A slider: how many stops, the one the value (or the one being
    /// chosen) stands at (none for a default that is not one of them),
    /// whether it is a value of the file's, its text.
    Slider {
        stops: usize,
        at: Option<usize>,
        chosen: bool,
        text: String,
        choosing: bool,
    },
    /// A list, its value in a box; arrows at its ends while one is chosen.
    Text { text: String, choosing: bool },
    /// Fixed by the environment: its value.
    Fixed(String),
}

/// An option's row as the menu shows it.
#[derive(Clone)]
struct Line {
    /// Its place in the page's list.
    at: usize,
    /// The heading it stands under, empty on a page without headings.
    heading: &'static str,
    label: &'static str,
    /// What the default is, under the label.
    default: String,
    value: Value,
    selected: bool,
}

/// What the menu shows, taken from the state: painted for each size of the
/// output on the present's side.
#[derive(Clone)]
struct View {
    /// The tabs: each one's name, the page it opens, whether it is shown.
    tabs: Vec<(&'static str, usize, bool)>,
    /// Advanced's pages, under the tabs, when one of them is shown.
    subtabs: Vec<(&'static str, usize, bool)>,
    page_about: &'static str,
    /// The rows from the first shown, [`MOST_ROWS`] at most: the picture
    /// shows as many as it has room for.
    lines: Vec<Line>,
    /// "3 / 12": the cursor's option and how many.
    position: String,
    about: String,
    effect: (String, Color32),
    /// This run's value, a refused change or a missing hook.
    state: (String, Color32),
    editing: bool,
    device: Device,
}

fn when_tone(when: When) -> Color32 {
    match when {
        When::Now | When::Reset => colour::OK,
        When::Start(_) => colour::SAND,
    }
}

/// The tabs, as the launcher's: the main pages that have options, then
/// Advanced (its first page that has options), whose pages are a row of
/// their own while one of them is shown.
#[expect(clippy::type_complexity)]
fn tabs_of(
    s: &State,
    page: usize,
) -> (
    Vec<(&'static str, usize, bool)>,
    Vec<(&'static str, usize, bool)>,
) {
    let with = |advanced: bool| -> Vec<(&'static str, usize, bool)> {
        (0..PAGES.len())
            .filter(|&p| PAGES[p].advanced() == advanced && !on_page(s, p).is_empty())
            .map(|p| (tr(PAGES[p].name()), p, p == page))
            .collect()
    };
    let mut tabs = with(false);
    let advanced = with(true);
    let in_advanced = PAGES[page].advanced();
    if let Some(&(_, first, _)) = advanced.first() {
        tabs.push((tr("Advanced"), first, in_advanced));
    }
    (tabs, if in_advanced { advanced } else { Vec::new() })
}

/// A pick's text as the controls show it: a choice's name, or what the
/// default is.
fn pick_text(opt: &Opt, pick: Pick) -> String {
    match pick {
        Some(i) => choice(opt.def.choices[i].text),
        None => default_said(opt),
    }
}

/// A choice's text as the controls show it, in the language in use: a name as it is written,
/// a word in the language.
fn choice(text: &str) -> String {
    tr(&shown(text)).to_owned()
}

/// What `opt`'s default is, as its row says it: `Default: <value>`, the value this run has for
/// it where the title's own is read, or `Default` alone where none is known.
fn default_said(opt: &Opt) -> String {
    match opt.text(None).strip_prefix("default: ") {
        Some(value) => trf("Default: {0}", &[&choice(value)]),
        None => tr("Default").to_owned(),
    }
}

/// When a change takes effect, as the menu says it (the file's comments say why:
/// `file::when`).
fn when_said(when: When) -> &'static str {
    match when {
        When::Now => tr("Takes effect at once."),
        When::Reset => tr("Takes effect at once: the game makes its renderer's resources again."),
        When::Start(_) => tr("Takes effect at the next start."),
    }
}

/// The value of `opt` as its row shows it, `edit` the pick being chosen.
fn value_of(opt: &Opt, edit: Option<usize>) -> Value {
    if let Some((text, _)) = &opt.env {
        return Value::Fixed(text.clone());
    }
    let def = opt.def;
    let now = index(opt.wanted);
    let choosing = edit.is_some();
    let showing = edit.unwrap_or(now);
    match def.control() {
        Control::Segments => Value::Segments {
            items: std::iter::once((tr("Default").to_owned(), 0))
                .chain(
                    def.choices
                        .iter()
                        .enumerate()
                        .map(|(i, c)| (choice(c.text), i + 1)),
                )
                .collect(),
            lit: now,
            aimed: edit,
        },
        Control::Slider(order) => {
            let stops: Vec<usize> = order.iter().map(|&i| i + 1).collect();
            let at = stops.iter().position(|&p| p == showing).or_else(|| {
                def.default_choice()
                    .and_then(|d| stops.iter().position(|&p| p == d + 1))
            });
            Value::Slider {
                stops: stops.len(),
                at,
                chosen: showing != 0,
                text: pick_text(opt, pick(showing)),
                choosing,
            }
        }
        Control::List => Value::Text {
            text: pick_text(opt, pick(showing)),
            choosing,
        },
    }
}

/// The view of the menu as it stands.
fn view(s: &State) -> View {
    let page = s.menu.page;
    let list = on_page(s, page);
    let at = s.menu.cursor[page].min(list.len().saturating_sub(1));
    let top = s.menu.top[page];
    let headings = headings(s, page, &list);
    let lines = list
        .iter()
        .enumerate()
        .skip(top)
        .take(MOST_ROWS)
        .map(|(n, &o)| {
            let opt = &s.opts[o];
            let selected = n == at;
            Line {
                at: n,
                heading: tr(headings[n]),
                label: tr(opt.def.label),
                default: default_said(opt),
                value: value_of(opt, s.menu.edit.filter(|_| selected)),
                selected,
            }
        })
        .collect();
    let selected = list.get(at).map(|&o| &s.opts[o]);
    let about = selected.map_or_else(String::new, |o| tr(o.def.about).to_owned());
    let (effect, state) = match selected {
        Some(o) => match (&o.env, o.def.env) {
            (Some((text, _)), Some(var)) => (
                (
                    trf(
                        "Fixed by {0} in the environment; the file's value is not used.",
                        &[&format!("{var}={text}")],
                    ),
                    colour::ORANGE,
                ),
                String::new(),
            ),
            _ => {
                let when = o.when(s.live);
                let running = if o.wanted != o.running && !matches!(when, When::Now | When::Reset) {
                    trf("This run: {0}.", &[&pick_text(o, o.running)])
                } else {
                    super::ours_status(o.def.target)
                };
                ((when_said(when).to_owned(), when_tone(when)), running)
            }
        },
        None => ((String::new(), colour::DIM), String::new()),
    };
    let state = if s.manager.is_none() && selected.is_some_and(|o| o.def.target.in_block()) {
        (
            tr("No hooks for this build: the game's settings are not changed.").to_owned(),
            colour::ORANGE,
        )
    } else {
        (s.menu.note.clone().unwrap_or(state), colour::SAND)
    };
    let (tabs, subtabs) = tabs_of(s, page);
    View {
        tabs,
        subtabs,
        page_about: tr(PAGES[page].about()),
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
        device: s.menu.device,
    }
}

/// The menu as it stands, shown from the next present.
fn show(s: &State) {
    let view = view(s);
    overlay::show(Arc::new(move |width, height| paint(&view, width, height)));
}

/// A click on the output at `fx`, `fy` (fractions of its width and
/// height): true if it lands on the menu (or the menu is open: a click
/// beside it does nothing to the title either).
pub fn click(fx: f32, fy: f32) -> bool {
    let mut guard = state();
    let Some(s) = guard.as_mut() else {
        return false;
    };
    if !s.menu.open {
        return false;
    }
    let Some(at) = overlay::menu_point(fx, fy) else {
        return true;
    };
    let hit = HITS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .rev()
        .find(|(r, _)| r.contains(at))
        .map(|&(_, h)| h);
    let Some(hit) = hit else { return true };
    let page = s.menu.page;
    match hit {
        Hit::Page(p) => {
            s.menu.page = p;
            if PAGES[p].advanced() {
                s.menu.advanced = Some(p);
            }
            s.menu.edit = None;
            s.menu.note = None;
        }
        Hit::Row(n) if s.menu.cursor[page] == n && s.menu.edit.is_none() => act_on(s, CONFIRM),
        Hit::Row(n) => {
            s.menu.cursor[page] = n;
            s.menu.edit = None;
            s.menu.note = None;
        }
        Hit::Pick(n, e) => {
            s.menu.cursor[page] = n;
            set_from_click(s, e);
        }
        Hit::Track(n, x0, x1) => {
            s.menu.cursor[page] = n;
            let list = on_page(s, page);
            if let Some(&o) = list.get(n) {
                let stops = stops(s.opts[o].def);
                let t = ((at.x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0);
                let k = (t * (stops.len() - 1) as f32).round() as usize;
                set_from_click(s, stops[k]);
            }
        }
        Hit::Act(act) => act_on(s, act),
    }
    if s.menu.open {
        show(s);
    }
    true
}

/// A click on a value of the cursor's option: it is set, as if chosen and
/// confirmed.
fn set_from_click(s: &mut State, e: usize) {
    let page = s.menu.page;
    let list = on_page(s, page);
    let Some(&o) = list.get(s.menu.cursor[page]) else {
        return;
    };
    if s.opts[o].env.is_some() {
        s.menu.edit = None;
        act_on(s, CONFIRM);
        return;
    }
    s.menu.edit = Some(e);
    act_on(s, CONFIRM);
}

/// The mouse's wheel turned over the output (`delta` up is positive): the
/// cursor moves, or the value being chosen. True if the menu is open.
pub fn wheel(delta: i32) -> bool {
    let mut guard = state();
    let Some(s) = guard.as_mut() else {
        return false;
    };
    if !s.menu.open {
        return false;
    }
    if delta != 0 {
        act_on(s, if delta > 0 { UP } else { DOWN });
        show(s);
    }
    true
}

/// The menu's width, in points.
const WIDTH: f32 = 1040.0;
/// Around the content, in points.
const PAD: f32 = 28.0;
/// The title and the line under it.
const HEAD_H: f32 = 58.0;
/// The row of Advanced's pages (kept when not shown, so the menu does not
/// change height) and the page's line.
const SUBTABS_H: f32 = 40.0;
const PAGE_ABOUT_H: f32 = 26.0;
/// An option's row, in points.
const ROW: f32 = 52.0;
/// A heading over the options of one kind: half a row ([`fits`] counts it so).
const HEADING: f32 = ROW / 2.0;
/// Text's sizes, in points.
const LABEL: f32 = 18.0;
const SMALL: f32 = 15.0;
/// The lines of the description (three at most, [`ABOUT_ROWS`]) and of when a change takes
/// effect.
const ABOUT_H: f32 = 62.0;
const ABOUT_ROWS: usize = 3;
const EFFECT_H: f32 = 24.0;
const STATE_H: f32 = 24.0;
const HINTS_H: f32 = 32.0;

/// The menu's height around its rows, in points.
const FRAME_H: f32 = 2.0 * PAD
    + HEAD_H
    + look::TAB
    + 10.0
    + SUBTABS_H
    + PAGE_ABOUT_H
    + 14.0
    + ABOUT_H
    + EFFECT_H
    + STATE_H
    + 10.0
    + HINTS_H;

/// The menu's share of the output's height.
const TALL: f32 = 0.78;

/// The menu's height with `rows` rows, in points.
fn height(rows: usize) -> f32 {
    FRAME_H + rows as f32 * ROW
}

/// The rows the menu has room for on an output `points` high: about
/// [`TALL`] of it.
fn rows_for(points: f32) -> usize {
    (((points * TALL - FRAME_H) / ROW).floor().max(4.0) as usize).min(MOST_ROWS)
}

/// The picture of `view` for an output `width` x `height`: in points of one
/// pixel each for each 1080 rows of the output.
fn paint(view: &View, width: u32, height: u32) -> Picture {
    let scale = overlay::dialog_scale(height);
    let rows = rows_for(height as f32 / scale);
    ROWS.store(rows, Ordering::Relaxed);
    let (w, h) = (
        ((WIDTH * scale) as u32).min(width).max(1),
        ((self::height(rows) * scale) as u32).min(height).max(1),
    );
    let [r, g, b, _] = colour::BODY.to_array();
    let mut hits = Vec::new();
    let picture = overlay::paint(w, h, scale, [r, g, b], |ui| hits = ui_of(ui, view, rows));
    *HITS.lock().unwrap_or_else(|e| e.into_inner()) = hits;
    picture
}

/// The prompts for browsing the options and for choosing a value, with the
/// actions a click on each stands for.
const BROWSE: [(Hint, u32); 5] = [
    (
        Hint {
            pad: &[Button::UpDown],
            keys: &[Key::Up, Key::Down],
            what: key("move"),
        },
        0,
    ),
    (
        Hint {
            pad: &[Button::A],
            keys: &[Key::Named("Enter")],
            what: key("change"),
        },
        CONFIRM,
    ),
    (
        Hint {
            pad: &[Button::X],
            keys: &[Key::Named("Del")],
            what: key("default"),
        },
        RESET_ONE,
    ),
    (
        Hint {
            pad: &[Button::Y],
            keys: &[Key::Named("R")],
            what: key("reset page"),
        },
        RESET_PAGE,
    ),
    (
        Hint {
            pad: &[Button::B],
            keys: &[Key::Named("Esc")],
            what: key("close"),
        },
        BACK,
    ),
];
const CHOOSE: [(Hint, u32); 3] = [
    (
        Hint {
            pad: &[Button::LeftRight],
            keys: &[Key::Left, Key::Right],
            what: key("choose"),
        },
        0,
    ),
    (
        Hint {
            pad: &[Button::A],
            keys: &[Key::Named("Enter")],
            what: key("set"),
        },
        CONFIRM,
    ),
    (
        Hint {
            pad: &[Button::B],
            keys: &[Key::Named("Esc")],
            what: key("cancel"),
        },
        BACK,
    ),
];

/// A shoulder's prompt (the pad's) or its key's, its left side's middle
/// at `at`; where it ends.
fn shoulder(painter: &egui::Painter, at: Pos2, device: Device, right: bool) -> f32 {
    match device {
        Device::Pad(marks) => look::button(
            painter,
            at,
            if right {
                Button::RightShoulder
            } else {
                Button::LeftShoulder
            },
            marks,
        ),
        Device::Keys => look::key(painter, at, Key::Named(if right { "E" } else { "Q" })),
    }
}

/// The width of a shoulder's prompt, painted nowhere.
fn shoulder_width(painter: &egui::Painter, device: Device, right: bool) -> f32 {
    let away = painter.with_clip_rect(Rect::NOTHING);
    shoulder(&away, pos2(0.0, 0.0), device, right)
}

/// A trigger's prompt (the pad's) or its key's, its left side's middle at
/// `at`; where it ends.
fn trigger(painter: &egui::Painter, at: Pos2, device: Device, right: bool) -> f32 {
    match device {
        Device::Pad(marks) => look::button(
            painter,
            at,
            if right {
                Button::RightTrigger
            } else {
                Button::LeftTrigger
            },
            marks,
        ),
        Device::Keys => look::key(painter, at, Key::Named(if right { "C" } else { "Z" })),
    }
}

fn ui_of(ui: &mut egui::Ui, view: &View, rows: usize) -> Vec<(Rect, Hit)> {
    let whole = ui.max_rect();
    let painter = ui.painter();
    let mut hits = Vec::new();
    let radius = tempo_theme::RADIUS as f32;
    // The line around, rounded as the overlay's copy cuts the corners.
    painter.rect_stroke(
        whole,
        overlay::RADIUS as f32,
        Stroke::new(1.0_f32, colour::LINE),
        egui::StrokeKind::Inside,
    );
    let inner = whole.shrink(PAD);
    // The title, how the menu opens on this device, and where the cursor is.
    painter.text(
        inner.left_top(),
        Align2::LEFT_TOP,
        tr("Settings"),
        tempo_theme::bold(26.0),
        colour::IVORY,
    );
    let opens = match view.device {
        Device::Keys => tr("F10 opens and closes it. A change is saved as it is made."),
        Device::Pad(Marks::Xbox) => {
            tr("View and Menu together open and close it. A change is saved as it is made.")
        }
        Device::Pad(Marks::PlayStation) => {
            tr("Create and Options together open and close it. A change is saved as it is made.")
        }
    };
    painter.text(
        inner.left_top() + vec2(0.0, 36.0),
        Align2::LEFT_TOP,
        opens,
        FontId::proportional(14.0),
        colour::DIM,
    );
    painter.text(
        inner.right_top() + vec2(0.0, 8.0),
        Align2::RIGHT_TOP,
        &view.position,
        FontId::monospace(SMALL),
        colour::DIM,
    );
    // The tabs, the shoulders that turn them at their ends.
    let mut y = inner.top() + HEAD_H;
    let middle = y + look::TAB / 2.0;
    let left = shoulder(painter, pos2(inner.left(), middle), view.device, false);
    let right_w = shoulder_width(painter, view.device, true);
    let right_at = inner.right() - right_w;
    shoulder(painter, pos2(right_at, middle), view.device, true);
    hits.push((
        Rect::from_min_max(pos2(inner.left(), y), pos2(left, y + look::TAB)),
        Hit::Act(PREV_PAGE),
    ));
    hits.push((
        Rect::from_min_max(pos2(right_at, y), pos2(inner.right(), y + look::TAB)),
        Hit::Act(NEXT_PAGE),
    ));
    let names: Vec<(&str, bool)> = view.tabs.iter().map(|&(n, _, s)| (n, s)).collect();
    let row = Rect::from_min_max(pos2(left + 12.0, y), pos2(right_at - 12.0, y + look::TAB));
    for (tab, &(_, page, _)) in look::tabs(painter, row, &names).into_iter().zip(&view.tabs) {
        hits.push((tab, Hit::Page(page)));
    }
    y += look::TAB + 10.0;
    // Advanced's pages, as buttons, the triggers that turn them at the
    // row's ends.
    if !view.subtabs.is_empty() {
        let middle = y + look::SEGMENT / 2.0;
        let left = trigger(painter, pos2(inner.left(), middle), view.device, false);
        let away = painter.with_clip_rect(Rect::NOTHING);
        let right_w = trigger(&away, pos2(0.0, 0.0), view.device, true);
        let right_at = inner.right() - right_w;
        trigger(painter, pos2(right_at, middle), view.device, true);
        hits.push((
            Rect::from_min_max(pos2(inner.left(), y), pos2(left, y + look::SEGMENT)),
            Hit::Act(PREV_SUB),
        ));
        hits.push((
            Rect::from_min_max(pos2(right_at, y), pos2(inner.right(), y + look::SEGMENT)),
            Hit::Act(NEXT_SUB),
        ));
        let mut x = left + 12.0;
        for &(name, page, shown) in &view.subtabs {
            let end = look::segment(
                painter,
                pos2(x, y + look::SEGMENT / 2.0),
                name,
                shown,
                false,
            );
            hits.push((
                Rect::from_min_max(pos2(x, y), pos2(end, y + look::SEGMENT)),
                Hit::Page(page),
            ));
            x = end + 6.0;
        }
    }
    let subtab_line = if view.subtabs.is_empty() {
        y
    } else {
        y + SUBTABS_H
    };
    painter.text(
        pos2(inner.left(), subtab_line),
        Align2::LEFT_TOP,
        view.page_about,
        FontId::proportional(SMALL),
        colour::DIM,
    );
    y += SUBTABS_H + PAGE_ABOUT_H;
    // The options: the label, its default under it, the value's control.
    let value_x = inner.left() + inner.width() * 0.44;
    let shown = fits(view.lines.iter().map(|line| line.heading), rows);
    let (mut over, mut under) = ("", 0);
    for line in view.lines.iter().take(shown) {
        // The stripes start anew under a heading.
        if line.heading != over {
            painter.text(
                pos2(inner.left() + 16.0, y + HEADING / 2.0 - 1.0),
                Align2::LEFT_CENTER,
                line.heading.to_uppercase(),
                tempo_theme::semibold(12.0),
                colour::SAND,
            );
            y += HEADING;
            (over, under) = (line.heading, 0);
        }
        under += 1;
        let row = Rect::from_min_size(pos2(inner.left(), y), vec2(inner.width(), ROW - 4.0));
        hits.push((row, Hit::Row(line.at)));
        if line.selected {
            look::selected(painter, row, view.device);
        } else if under % 2 == 0 {
            painter.rect_filled(row, radius, colour::SURFACE);
        }
        let cy = row.center().y;
        painter.text(
            pos2(row.left() + 16.0, cy - 9.0),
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
            pos2(row.left() + 16.0, cy + 12.0),
            Align2::LEFT_CENTER,
            &line.default,
            FontId::proportional(13.0),
            colour::DIM,
        );
        let end = row.right() - 16.0;
        value(painter, &mut hits, line, pos2(value_x, cy), end);
        y += ROW;
    }
    y = inner.top()
        + HEAD_H
        + look::TAB
        + 10.0
        + SUBTABS_H
        + PAGE_ABOUT_H
        + rows as f32 * ROW
        + 4.0;
    painter.hline(
        inner.left()..=inner.right(),
        y,
        Stroke::new(1.0_f32, colour::LINE),
    );
    y += 10.0;
    // The option's description, when its change takes effect, and how it
    // stands in this run.
    // A description longer than its lines ends in an ellipsis, not cut through a line.
    let text = |y: f32, h: f32, text: &str, tone: Color32| {
        let mut job = egui::text::LayoutJob::simple(
            text.to_owned(),
            FontId::proportional(SMALL),
            tone,
            inner.width(),
        );
        job.wrap.max_rows = ABOUT_ROWS;
        job.wrap.overflow_character = Some('\u{2026}');
        let galley = painter.layout_job(job);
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
    // What the buttons or keys do, each one a click presses.
    let prompts: &[(Hint, u32)] = if view.editing { &CHOOSE } else { &BROWSE };
    let hints: Vec<Hint> = prompts
        .iter()
        .map(|(h, _)| Hint {
            pad: h.pad,
            keys: h.keys,
            what: h.what,
        })
        .collect();
    let extents = look::hints(
        painter,
        inner.left(),
        inner.bottom() - HINTS_H / 2.0,
        &hints,
        view.device,
    );
    for (extent, &(_, act)) in extents.into_iter().zip(prompts) {
        if act != 0 {
            hits.push((extent, Hit::Act(act)));
        }
    }
    ui.allocate_rect(whole, egui::Sense::hover());
    hits
}

/// A row's value from `at` (its left side's middle) to `end`.
fn value(painter: &egui::Painter, hits: &mut Vec<(Rect, Hit)>, line: &Line, at: Pos2, end: f32) {
    let radius = tempo_theme::RADIUS as f32;
    match &line.value {
        Value::Segments { items, lit, aimed } => {
            let mut x = at.x;
            for (text, pick) in items {
                let right = look::segment(
                    painter,
                    pos2(x, at.y),
                    text,
                    lit == pick,
                    *aimed == Some(*pick),
                );
                hits.push((
                    Rect::from_min_max(
                        pos2(x, at.y - look::SEGMENT / 2.0),
                        pos2(right, at.y + look::SEGMENT / 2.0),
                    ),
                    Hit::Pick(line.at, *pick),
                ));
                x = right + 6.0;
            }
        }
        Value::Slider {
            stops,
            at: stop,
            chosen,
            text,
            choosing,
        } => {
            // The rail ends before the value's text, however long it is.
            let text_w = painter
                .layout_no_wrap(text.clone(), FontId::monospace(16.0), colour::TEXT)
                .size()
                .x;
            let x1 = (end - 190.0).min(end - text_w - 20.0);
            let rail = Rect::from_min_max(pos2(at.x + 8.0, at.y - 2.0), pos2(x1, at.y + 2.0));
            painter.rect_filled(rail, 2.0, colour::LINE_STRONG);
            let lit = if *chosen || *choosing {
                colour::AMBER
            } else {
                colour::DIM
            };
            let steps = stops.saturating_sub(1).max(1) as f32;
            for k in 0..*stops {
                let x = rail.left() + rail.width() * k as f32 / steps;
                painter.circle_filled(pos2(x, at.y), 2.0, colour::LINE_STRONG);
            }
            if let Some(k) = stop {
                let x = rail.left() + rail.width() * *k as f32 / steps;
                painter.rect_filled(
                    Rect::from_min_max(rail.min, pos2(x, rail.bottom())),
                    2.0,
                    lit,
                );
                painter.circle_filled(pos2(x, at.y), 8.0, lit);
                if *choosing {
                    painter.circle_stroke(pos2(x, at.y), 11.0, Stroke::new(2.0_f32, colour::AMBER));
                }
            }
            hits.push((
                Rect::from_min_max(
                    pos2(rail.left() - 10.0, at.y - 14.0),
                    pos2(x1 + 10.0, at.y + 14.0),
                ),
                Hit::Track(line.at, rail.left(), rail.right()),
            ));
            painter.text(
                pos2(end, at.y),
                Align2::RIGHT_CENTER,
                text,
                FontId::monospace(16.0),
                if *chosen || *choosing {
                    colour::AMBER
                } else {
                    colour::TEXT
                },
            );
        }
        Value::Text { text, choosing } => {
            let field = Rect::from_min_max(pos2(at.x, at.y - 15.0), pos2(end, at.y + 15.0));
            painter.rect_filled(field, radius, colour::BLACK);
            painter.rect_stroke(
                field,
                radius,
                if *choosing {
                    Stroke::new(2.0_f32, colour::AMBER)
                } else {
                    Stroke::new(1.0_f32, colour::LINE_STRONG)
                },
                egui::StrokeKind::Inside,
            );
            let inset = if *choosing { 32.0 } else { 12.0 };
            painter
                .with_clip_rect(field.shrink2(vec2(inset, 0.0)))
                .text(
                    pos2(field.left() + inset, at.y),
                    Align2::LEFT_CENTER,
                    text,
                    FontId::proportional(16.0),
                    if *choosing {
                        colour::AMBER
                    } else {
                        colour::TEXT
                    },
                );
            if *choosing {
                for (x, d, act) in [
                    (field.left() + 16.0, vec2(-1.0, 0.0), LEFT),
                    (field.right() - 16.0, vec2(1.0, 0.0), RIGHT),
                ] {
                    look::arrow(painter, pos2(x, at.y), d, 6.0, colour::AMBER);
                    hits.push((
                        Rect::from_center_size(pos2(x, at.y), vec2(30.0, 30.0)),
                        Hit::Act(act),
                    ));
                }
            } else {
                painter.text(
                    pos2(field.right() - 12.0, at.y),
                    Align2::RIGHT_CENTER,
                    "\u{2195}",
                    FontId::proportional(14.0),
                    colour::DIM,
                );
            }
        }
        Value::Fixed(text) => {
            painter.text(
                at,
                Align2::LEFT_CENTER,
                text,
                FontId::monospace(16.0),
                colour::ORANGE,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_heading_takes_half_a_row_of_the_room() {
        let page = ["Screen", "Screen", "Screen", "HDR", "HDR", "Ultrawide"];
        let from = |top: usize, rows| fits(page[top..].iter().copied(), rows);
        // Four rows: a heading and three options, and half a row left for no other.
        assert_eq!(from(0, 4), 3);
        // Five: the second heading and one option under it.
        assert_eq!(from(0, 5), 4);
        assert_eq!(from(3, 4), 3);
        // A page without headings shows a row for each.
        assert_eq!(fits([""; 9].into_iter(), 4), 4);
        assert_eq!(fits(["Screen"].into_iter(), 4), 1);
    }

    #[test]
    fn every_text_shown_over_the_game_is_in_the_tables() {
        let sources = [
            include_str!("menu.rs"),
            include_str!("../picker.rs"),
            include_str!("../look.rs"),
        ];
        let mut lacking: Vec<String> = sources
            .iter()
            .flat_map(|s| tempo_theme::text::literals(s))
            .filter(|t| !tempo_theme::text::known(t))
            .map(|t| format!("lacks {t:?}"))
            .collect();
        lacking.sort();
        lacking.dedup();
        assert!(
            lacking.is_empty(),
            "the tables of tempo_theme::text:\n{}",
            lacking.join("\n")
        );
    }

    fn view(device: Device, editing: bool) -> View {
        let line = |at, label, value, selected| Line {
            at,
            heading: if at == 0 { "Screen" } else { "HDR" },
            label,
            default: "Default: 60".to_owned(),
            value,
            selected,
        };
        View {
            tabs: vec![
                ("Display", 0, true),
                ("Upscaling", 1, false),
                ("Advanced", 5, false),
            ],
            subtabs: Vec::new(),
            page_about: "The output: its size, rate, window, HDR and HUD.",
            lines: vec![
                line(
                    0,
                    "Frame-rate cap",
                    Value::Slider {
                        stops: 6,
                        at: Some(2),
                        chosen: true,
                        text: "60".to_owned(),
                        choosing: editing,
                    },
                    true,
                ),
                line(
                    1,
                    "HDR",
                    Value::Segments {
                        items: vec![
                            ("Default".to_owned(), 0),
                            ("Off".to_owned(), 1),
                            ("On".to_owned(), 2),
                        ],
                        lit: 0,
                        aimed: None,
                    },
                    false,
                ),
                line(
                    2,
                    "Upscaler",
                    Value::Text {
                        text: "DLSS".to_owned(),
                        choosing: false,
                    },
                    false,
                ),
                line(3, "Resolution", Value::Fixed("2560x1440".to_owned()), false),
            ],
            position: "1 / 12".to_owned(),
            about: "The most frames a second the title is let make.".to_owned(),
            effect: ("Takes effect at once.".to_owned(), colour::OK),
            state: (String::new(), colour::SAND),
            editing,
            device,
        }
    }

    #[test]
    fn the_menu_is_painted_at_the_output_s_scale_and_fits_it() {
        for device in [
            Device::Keys,
            Device::Pad(Marks::Xbox),
            Device::Pad(Marks::PlayStation),
        ] {
            for editing in [false, true] {
                let v = view(device, editing);
                let one = paint(&v, 1920, 1080);
                let two = paint(&v, 3840, 2160);
                assert_eq!((two.width, two.height), (2 * one.width, 2 * one.height));
                assert!(one.height <= 1080);
                // The cursor's row is raised, its value amber, its tab ivory.
                for c in [colour::RAISED, colour::AMBER, colour::IVORY] {
                    let [r, g, b, _] = c.to_array();
                    assert!(one.pixels.contains(&[r, g, b]), "{c:?}");
                }
                let small = paint(&v, 640, 480);
                assert!(small.width <= 640 && small.height <= 480);
            }
        }
    }

    #[test]
    fn every_tab_row_and_prompt_can_be_clicked() {
        paint(&view(Device::Keys, false), 1920, 1080);
        let hits = HITS.lock().unwrap().clone();
        let has = |h: Hit| hits.iter().any(|&(_, x)| x == h);
        for page in [0, 1, 5] {
            assert!(has(Hit::Page(page)), "tab {page}");
        }
        for row in 0..4 {
            assert!(has(Hit::Row(row)), "row {row}");
        }
        for act in [PREV_PAGE, NEXT_PAGE, CONFIRM, RESET_ONE, RESET_PAGE, BACK] {
            assert!(has(Hit::Act(act)), "{act:#x}");
        }
        assert!(has(Hit::Pick(1, 2)));
        assert!(hits.iter().any(|&(_, x)| matches!(x, Hit::Track(0, ..))));
        // Every hit is inside the picture.
        let whole = Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, height(rows_for(1080.0))));
        for (r, h) in &hits {
            assert!(whole.contains_rect(*r), "{h:?} at {r:?}");
        }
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
