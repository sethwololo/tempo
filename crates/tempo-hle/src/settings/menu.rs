//! The settings menu over the game: opened and closed with F10 or a pad's
//! View and Menu together, driven by a pad's d-pad or left stick, A, B, X,
//! Y and the shoulders, by the keyboard's arrows, Enter, Escape, Delete, R,
//! Q and E and the page keys (`crate::modules::gameinput` gives the buttons
//! held at each of its polls), or by the mouse ([`click`], [`wheel`], [`hover`]).
//! While it is open, and until everything is let go after it closes, the
//! title is given no pad or keyboard input; while it is open the title is
//! told it is constrained, as a console's own interface over it tells it
//! (`crate::modules::lifecycle::constrain`).
//!
//! It shows the pages of `tempo_game::settings` (which options are there goes by the others'
//! choices, `settings::Now`) and two more: what this computer speaks for beside what is chosen
//! (`settings::advice`), and every option away from its default; and two that hold no options:
//! the game started again, with those of them that waited for it, and the game closed. Left and
//! right change the option the cursor is on; what is chosen is written to the file at once,
//! and given to the title at once or at its next start, except that a change the title makes
//! its renderer's resources again for waits until the player stops changing it
//! ([`SETTLES`]).
//!
//! An upscaler, a generator of frames or Ray Reconstruction that cannot run here is shown and
//! cannot be chosen (`settings::Here`): left and right pass over it, and the foot says why while
//! the cursor is on its row, as does a box by it under the mouse. Where it was chosen all the
//! same, a band under the row says what the game runs with.
//!
//! This file is what the menu does; `draw` paints it, with egui on the processor
//! (`tempo_gpu::overlay::paint`), in the launcher's look, for `tempo_gpu::overlay` to show
//! over the game's picture, blurred.

mod draw;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tempo_game::settings::advice::{Advice, Machine, Played, advice};
use tempo_game::settings::{
    Console, Control, Here, Now, Page, Placed, SETTINGS, Setting, Target, When, file,
    from_the_display, shown_in, size_of,
};
use tempo_gpu::overlay;
use tempo_theme::text::{tr, tr_or, trf};

use super::{Opt, Pick, QUEUED, State, state, wider_than_16_9};
use crate::look::{self, Device};
use draw::{Foot, Hit, Line, Prompts, Value, View};

/// The menu's actions, as bits of what is held.
pub const UP: u32 = 1;
pub const DOWN: u32 = 2;
/// The value before and the one after of the option the cursor is on.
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
/// How long after the first press of [`RESET_PAGE`] the second one resets.
const RESET_WITHIN: Duration = Duration::from_secs(3);
/// Not the menu's: F7 (`TEMPO_FIRST_PERSON_KEY`) switches the `first_person` option, menu open or not.
pub const FIRST_PERSON: u32 = 0x200;
pub const TOGGLE: u32 = 0x100;

const DIRECTIONS: u32 = UP | DOWN | LEFT | RIGHT;
/// A direction held repeats after this, then this often.
const REPEAT_AFTER: Duration = Duration::from_millis(350);
const REPEAT_EVERY: Duration = Duration::from_millis(90);
/// How long a change that costs the title a frame reset waits for another of the same option:
/// going past three values on the way to a fourth resets it once.
const SETTLES: Duration = Duration::from_millis(500);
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

/// What the menu's list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Page(Page),
    /// The options this computer speaks for another choice of, whatever their page.
    ThisPc,
    /// Every option away from its default, whatever its page.
    Changed,
    /// The game closed and started again. No options: what it does, and [`Item::Leave`], so that
    /// turning to it by the way or a click on its name does nothing yet.
    Restart,
    /// The game closed, in the same way.
    Close,
}

/// The tabs, in the order the shoulders turn them.
const TABS: [Tab; Page::ALL.len() + 4] = {
    let mut tabs = [Tab::Close; Page::ALL.len() + 4];
    let mut i = 0;
    while i < Page::ALL.len() {
        tabs[i] = Tab::Page(Page::ALL[i]);
        i += 1;
    }
    tabs[i] = Tab::ThisPc;
    tabs[i + 1] = Tab::Changed;
    tabs[i + 2] = Tab::Restart;
    tabs
};

/// What the cursor can stand on.
#[derive(Clone, Copy)]
enum Item {
    Option(&'static Placed),
    /// Shows the page's further options, or puts them away.
    More,
    /// Takes every choice this computer speaks for.
    All,
    /// Closes the game, or starts it again: which, by the tab.
    Leave,
}

impl Item {
    /// What stays of it as the list around it changes: the option's key.
    fn key(self) -> &'static str {
        match self {
            Item::Option(p) => p.setting.key,
            Item::More => "",
            Item::All => "all",
            Item::Leave => "leave",
        }
    }
}

/// Where the cursor is in a tab's list.
#[derive(Clone, Copy, Default)]
struct Cursor {
    /// The item it is on, and its place in the list for when that is gone.
    key: Option<&'static str>,
    at: usize,
    /// How far the list is scrolled, in points.
    scroll: f32,
}

/// A change waiting for the player to be done with it ([`SETTLES`]).
#[derive(Clone, Copy)]
struct Waiting {
    /// By its place in the state's options.
    option: usize,
    to: Pick,
    until: Instant,
}

#[derive(Default)]
pub(super) struct Menu {
    open: bool,
    tab: usize,
    cursors: [Cursor; TABS.len()],
    /// Whether each page shows its further options.
    more: [bool; Page::ALL.len()],
    waiting: Option<Waiting>,
    /// The tab whose reset was asked for, and when: a second press of
    /// [`RESET_PAGE`] within [`RESET_WITHIN`] resets it.
    reset_asked: Option<(usize, Instant)>,
    /// What was held at the last poll: the actions, the pad's buttons, the keys.
    held: u32,
    last_pad_buttons: u32,
    last_vks: Vec<u8>,
    /// The direction repeating and when it repeats next.
    repeat: Option<(u32, Instant)>,
    /// Closed, and the title gets nothing while what closed it is held (bounded).
    swallow: Option<Swallow>,
    /// A line for the next panel, in the place of when a change takes effect.
    note: Option<String>,
    /// The game is to close, and with `true` to start again: nothing else is done any more.
    leaving: Option<bool>,
    /// The device the menu was drawn for.
    device: Device,
    /// A PlayStation controller was connected as the menu opened.
    playstation_pad: bool,
    /// What can run here of the upscalers and what goes with them, as the menu opened.
    here: Here,
    /// The choice under the mouse that cannot be chosen: its item and its place among the stops.
    hovered: Option<(usize, usize)>,
    /// The computer, and the last minute played, as the menu opened.
    machine: Machine,
    played: Option<Played>,
}

/// Where the option of `key` is in the state's options, which are in the table's order.
fn place_of(key: &str) -> Option<usize> {
    SETTINGS.iter().position(|s| s.key == key)
}

/// The choice of option `o` as the menu shows it: the environment's where it holds the
/// option, the one waiting, the file's.
fn chosen(s: &State, o: usize) -> Pick {
    let opt = &s.opts[o];
    match (&opt.env, s.menu.waiting) {
        (Some((_, value)), _) => opt.def.choices.iter().position(|c| c.value == *value),
        (None, Some(w)) if w.option == o => w.to,
        _ => opt.wanted,
    }
}

/// How things stand, for what is listed and what counts as changed.
fn with_now<R>(s: &State, f: impl FnOnce(&Now) -> R) -> R {
    let of = |def: &Setting| {
        place_of(def.key)
            .and_then(|o| chosen(s, o))
            .map_or("default", |i| def.choices[i].text)
    };
    let wide = |o: usize| match (&s.opts[o].env, chosen(s, o).or(s.opts[o].running)) {
        (Some((_, value)), _) => wider_than_16_9(size_of(*value)),
        (None, Some(i)) => wider_than_16_9(size_of(s.opts[o].def.choices[i].value)),
        (None, None) => false,
    };
    f(&Now {
        chosen: &of,
        console: console(),
        ultrawide: place_of("resolution").is_some_and(wide),
        playstation_pad: s.menu.playstation_pad,
        here: s.menu.here,
    })
}

/// The choice option `o` is at with `pick`, by its text in the file; nothing for a default that is
/// no choice of it.
fn text_of(s: &State, o: usize, pick: Pick) -> &'static str {
    let def = s.opts[o].def;
    pick.or(def.default_choice(console()))
        .map_or("", |i| def.choices[i].text)
}

/// Why option `o` cannot be at `pick`, for the player; nothing where it can.
fn why(s: &State, o: usize, pick: Pick) -> Option<String> {
    let why = s.menu.here.why(s.opts[o].def.key, text_of(s, o, pick))?;
    Some(why.text(trf))
}

/// That what option `o` is at is not what the game runs with, and why; nothing where it is.
fn told_apart(s: &State, o: usize) -> Option<String> {
    let (pick, key) = (chosen(s, o), s.opts[o].def.key);
    let told = s.menu.here.told_apart(key, text_of(s, o, pick))?;
    Some(format!("{} {}", told.text(trf), why(s, o, pick)?))
}

/// What can run here of the upscalers and what goes with them, as this run found it at its start.
fn here() -> Here {
    use tempo_gpu::framegen::{self, Generator};
    use tempo_gpu::upscale::Upscaler;
    Here {
        dlss: Upscaler::Dlss.lack(),
        ray_reconstruction: Upscaler::RayReconstruction.lack(),
        dlss_frames: framegen::lack(Generator::Dlss),
        fsr: Upscaler::Fsr.lack(),
        fsr_frames: framegen::lack(Generator::Fsr),
        xess: Upscaler::Xess.lack(),
        xess_frames: framegen::xess_lack(),
        nvidia: tempo_gpu::vendor::vendor() == tempo_gpu::vendor::NVIDIA,
    }
}

/// The console this run is, which the title's own values go by.
fn console() -> Console {
    match std::env::var("TEMPO_CONSOLE") {
        Ok(v) if v.trim().eq_ignore_ascii_case("series-s") => Console::SeriesS,
        _ => Console::SeriesX,
    }
}

/// The computer, for what it speaks for.
fn machine() -> Machine {
    use tempo_gpu::upscale::Upscaler::{Dlss, Fsr, Xess};
    static CARD: std::sync::OnceLock<Machine> = std::sync::OnceLock::new();
    let card = CARD.get_or_init(|| {
        let adapter = tempo_gpu::check::default_adapter();
        let upscalers = [("dlss", Dlss), ("fsr", Fsr), ("xess", Xess)];
        Machine {
            card: adapter.as_ref().map_or(String::new(), |a| a.name.clone()),
            vendor: adapter.as_ref().map_or(0, |a| a.vendor),
            memory: adapter.as_ref().map_or(0, |a| a.memory),
            fast_cores: tempo_gpu::cpus::Topology::detect().fast_cores,
            upscalers: upscalers
                .into_iter()
                .filter(|u| u.1.there())
                .map(|u| u.0)
                .collect(),
            ..Machine::default()
        }
    });
    Machine {
        windows_hdr: tempo_gpu::hdr::windows_hdr(),
        ..card.clone()
    }
}

/// What this computer speaks for beside what is chosen, but of an option the environment holds.
fn advised(s: &State) -> Vec<Advice> {
    let output = place_of("resolution").and_then(|o| s.opts[o].output(chosen(s, o)));
    let machine = Machine {
        output: output.unwrap_or_default(),
        ..s.menu.machine.clone()
    };
    let mut all = with_now(s, |now| advice(now, &machine, s.menu.played));
    all.retain(|a| place_of(a.placed.setting.key).is_some_and(|o| s.opts[o].env.is_none()));
    all
}

/// What the cursor can stand on in tab `tab`, from the top.
fn items(s: &State, tab: usize) -> Vec<Item> {
    if TABS[tab] == Tab::ThisPc {
        let advised = advised(s);
        let all = (advised.len() > 1).then_some(Item::All);
        let options = advised.iter().map(|a| Item::Option(a.placed));
        return options.chain(all).collect();
    }
    if matches!(TABS[tab], Tab::Restart | Tab::Close) {
        return vec![Item::Leave];
    }
    with_now(s, |now| match TABS[tab] {
        Tab::Page(page) => {
            let rows = now.page(page, s.menu.more[page as usize]);
            let more = (now.further(page) > 0).then_some(Item::More);
            rows.into_iter().map(Item::Option).chain(more).collect()
        }
        Tab::Changed => now.all_changed().into_iter().map(Item::Option).collect(),
        Tab::ThisPc | Tab::Restart | Tab::Close => unreachable!("above"),
    })
}

/// Where the cursor is in `items`: on the item it was on, or where that was.
fn cursor(s: &State, tab: usize, items: &[Item]) -> usize {
    let c = &s.menu.cursors[tab];
    c.key
        .and_then(|key| items.iter().position(|i| i.key() == key))
        .unwrap_or(c.at.min(items.len().saturating_sub(1)))
}

/// The option the cursor is on, by its place in the state's options.
fn under_cursor(s: &State) -> Option<usize> {
    let items = items(s, s.menu.tab);
    match items.get(cursor(s, s.menu.tab, &items))? {
        Item::Option(p) => place_of(p.setting.key),
        Item::More | Item::All | Item::Leave => None,
    }
}

/// The names of the options changed that this run does not follow until the game starts again.
fn waiting_for_a_start(s: &State) -> Vec<&'static str> {
    let waits = |o: &&Opt| {
        o.def.place().is_some()
            && o.env.is_none()
            && o.wanted != o.running
            && o.when(o.wanted, s.live) == When::Start
    };
    let opts = s.opts.iter().filter(waits);
    opts.map(|o| o.def.label_in(tr_or)).collect()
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
        && let Some(o) = place_of("first_person")
    {
        let to = usize::from(!crate::firstperson::on());
        change(s, o, s.opts[o].def.kept(Some(to), console()));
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
            s.menu.playstation_pad = crate::modules::gameinput::playstation_pad_present();
            s.menu.here = here();
            s.menu.machine = machine();
            s.menu.played =
                tempo_gpu::overlay::perf::played().map(|(fps, card_ms)| Played { fps, card_ms });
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
    let now = Instant::now();
    if s.menu.waiting.is_some_and(|w| now >= w.until) {
        settle(s);
        show(s);
    }
    // The prompts follow the device in use.
    let device = look::device();
    if device != s.menu.device {
        s.menu.device = device;
        show(s);
    }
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
        leave_if_asked(s);
    }
    true
}

/// Closes the game, or starts it again, once the menu was told to and shows it.
fn leave_if_asked(s: &State) {
    if let Some(again) = s.menu.leaving {
        crate::modules::lifecycle::leave(again);
    }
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
    settle(s);
    s.menu.open = false;
    // (the next press of A as it opens is not to be the one that closes the game)
    if matches!(TABS[s.menu.tab], Tab::Restart | Tab::Close) {
        s.menu.tab = 0;
    }
    s.menu.repeat = None;
    s.menu.note = None;
    s.menu.hovered = None;
    s.menu.reset_asked = None;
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
    if s.menu.leaving.is_some() {
        return;
    }
    s.menu.note = None;
    s.menu.hovered = None;
    if act & RESET_PAGE != 0 {
        if matches!(TABS[s.menu.tab], Tab::Page(_) | Tab::Changed) {
            ask_reset(s);
        }
        return;
    }
    s.menu.reset_asked = None;
    if act & BACK != 0 {
        close(s);
        return;
    }
    if act & (PREV_PAGE | NEXT_PAGE) != 0 {
        let n = TABS.len();
        let by = if act & NEXT_PAGE != 0 { 1 } else { n - 1 };
        turn_to(s, (s.menu.tab + by) % n);
        return;
    }
    let tab = s.menu.tab;
    let items = items(s, tab);
    let at = cursor(s, tab, &items);
    if act & (UP | DOWN) != 0 && !items.is_empty() {
        let n = items.len();
        let by = if act & DOWN != 0 { 1 } else { n - 1 };
        settle(s);
        stand_on(s, &items, (at + by) % n);
        return;
    }
    match items.get(at) {
        Some(Item::More) if act & CONFIRM != 0 => show_more(s),
        Some(Item::All) if act & CONFIRM != 0 => take_all(s),
        Some(Item::Leave) if act & CONFIRM != 0 => {
            settle(s);
            let again = TABS[tab] == Tab::Restart;
            s.menu.leaving = Some(again);
            s.menu.note = Some(if again {
                tr("menu.restarting_the_game").to_owned()
            } else {
                tr("menu.closing_the_game").to_owned()
            });
        }
        Some(Item::Option(p)) if TABS[tab] == Tab::ThisPc => {
            if act & (RIGHT | CONFIRM) != 0 {
                take(s, p.setting.key);
            }
        }
        Some(Item::Option(p)) => {
            let Some(o) = place_of(p.setting.key) else {
                return;
            };
            if act & RESET_ONE != 0 {
                reset_one(s, o);
            } else if act & (LEFT | RIGHT | CONFIRM) != 0 {
                // Left and right stop at the ends; A goes round.
                step(s, o, act & LEFT == 0, act & CONFIRM != 0);
            }
        }
        _ => {}
    }
    // The option may stand elsewhere now, those around it having come or gone.
    let items = self::items(s, tab);
    let at = cursor(s, tab, &items);
    stand_on(s, &items, at);
}

/// Shows tab `to`, the cursor where it was left there.
fn turn_to(s: &mut State, to: usize) {
    settle(s);
    s.menu.tab = to;
    let items = items(s, to);
    let at = cursor(s, to, &items);
    stand_on(s, &items, at);
}

/// Shows the page's further options, or puts them away.
fn show_more(s: &mut State) {
    if let Tab::Page(page) = TABS[s.menu.tab] {
        s.menu.more[page as usize] ^= true;
    }
}

/// The option of `key` at what this computer speaks for.
fn take(s: &mut State, key: &str) {
    let of = |a: &Advice| a.placed.setting.key == key;
    let (Some(a), Some(o)) = (advised(s).into_iter().find(of), place_of(key)) else {
        return;
    };
    set(s, o, Some(a.to));
    if s.menu.note.is_none() {
        let label = a.placed.setting.label_in(tr_or);
        let to = pick_text(&s.opts[o], Some(a.to));
        s.menu.note = Some(trf("advice.is_at", &[&label, &to]));
    }
}

/// Every option at what this computer speaks for.
fn take_all(s: &mut State) {
    for a in advised(s) {
        take(s, a.placed.setting.key);
    }
    settle(s);
    s.menu.note = Some(tr("advice.all_taken").to_owned());
}

/// Puts the cursor on item `at` of the tab shown and scrolls the list so that it is seen, its
/// heading too where it is the first under one, and what is told under it.
fn stand_on(s: &mut State, items: &[Item], at: usize) {
    let tab = s.menu.tab;
    let bands = bands(s, tab, items);
    let whole = bands.last().map_or(0.0, |b| b.top + b.height);
    let seen = bands
        .iter()
        .position(|b| b.what == What::Item(at))
        .map(|i| {
            let over = i.checked_sub(1).map(|h| &bands[h]);
            let top = match over {
                Some(h) if matches!(h.what, What::Heading(_)) => h.top,
                _ => bands[i].top,
            };
            let told = bands.get(i + 1).filter(|b| b.what == What::Told(at));
            let last = told.unwrap_or(&bands[i]);
            (top, last.top + last.height)
        });
    let room = draw::list_room();
    let c = &mut s.menu.cursors[tab];
    c.key = items.get(at).map(|i| i.key());
    c.at = at;
    if let Some((top, bottom)) = seen {
        c.scroll = c.scroll.min(top).max(bottom - room);
    }
    c.scroll = c.scroll.clamp(0.0, (whole - room).max(0.0));
}

/// A band of the list, from its top, in points.
struct Band {
    top: f32,
    height: f32,
    what: What,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum What {
    Heading(&'static str),
    /// Room in place of a heading that says what the option under it says.
    Gap,
    /// By its place among the items.
    Item(usize),
    /// Under an item, what the game runs with in place of what it is at.
    Told(usize),
}

/// The bands of tab `tab`'s list. The options stand under their headings, or under their
/// pages' names in the list of those changed; a heading named as its first option is left out.
fn bands(s: &State, tab: usize, items: &[Item]) -> Vec<Band> {
    let mut bands: Vec<Band> = Vec::with_capacity(items.len() + 8);
    let mut y = 0.0;
    let mut put = |height: f32, before: f32, what| {
        if y > 0.0 {
            y += before;
        }
        bands.push(Band {
            top: y,
            height,
            what,
        });
        y += height;
    };
    let mut over = "";
    for (i, item) in items.iter().enumerate() {
        match item {
            Item::Option(p) => {
                let (id, title) = match TABS[tab] {
                    Tab::Page(_) => (p.section.id, p.section.title_in(tr_or)),
                    _ => (p.section.page.section(), p.section.page.name_in(tr_or)),
                };
                if id != over {
                    over = id;
                    if title != p.setting.label_in(tr_or) {
                        put(draw::HEADING, draw::OVER_HEADING, What::Heading(title));
                    } else if i > 0 {
                        put(draw::GAP, 0.0, What::Gap);
                    }
                }
                put(draw::ROW, 0.0, What::Item(i));
                if TABS[tab] != Tab::ThisPc
                    && place_of(p.setting.key).is_some_and(|o| told_apart(s, o).is_some())
                {
                    put(draw::TOLD, 0.0, What::Told(i));
                }
            }
            Item::More | Item::All | Item::Leave => put(draw::MORE, draw::OVER_MORE, What::Item(i)),
        }
    }
    bands
}

/// The choices of option `o` as its control goes through them, a slider's by their numbers;
/// first none of them, for one whose default is the display's and is no choice.
fn stops(def: &Setting) -> Vec<Pick> {
    let order: Vec<Pick> = match def.control() {
        Control::Slider(order) => order.into_iter().map(Some).collect(),
        Control::Switch(off, on) => vec![Some(off), Some(on)],
        Control::Segments | Control::List => (0..def.choices.len()).map(Some).collect(),
    };
    if from_the_display(def) && !matches!(def.control(), Control::Slider(_)) {
        std::iter::once(None).chain(order).collect()
    } else {
        order
    }
}

/// Which of `stops` option `o` stands at with `pick`: its default's for none, and for a number
/// the title took from the display the nearest one.
fn stop_of(opt: &Opt, stops: &[Pick], pick: Pick) -> Option<usize> {
    let pick = pick.or(opt.def.default_choice(console()));
    if let Some(at) = stops.iter().position(|&p| p == pick) {
        return Some(at);
    }
    let title = opt.title?;
    let far = |p: &Pick| p.map_or(f64::MAX, |i| (opt.def.choices[i].value - title).abs());
    (0..stops.len()).min_by(|&a, &b| far(&stops[a]).total_cmp(&far(&stops[b])))
}

/// The next value of option `o`, or the one before, one that cannot be chosen passed over; past an
/// end, the other one where it goes `round` (a switch always does).
fn step(s: &mut State, o: usize, forward: bool, round: bool) {
    let def = s.opts[o].def;
    let stops = stops(def);
    let n = stops.len();
    let Some(at) = stop_of(&s.opts[o], &stops, chosen(s, o)) else {
        return;
    };
    let round = round || n == 2;
    let after = |at: usize| match (forward, at) {
        (true, at) if at + 1 < n => Some(at + 1),
        (true, _) if round => Some(0),
        (false, at) if at > 0 => Some(at - 1),
        (false, _) if round => Some(n - 1),
        _ => None,
    };
    let Some(next) = after(at) else { return };
    let mut ahead = std::iter::successors(Some(next), |&to| after(to)).take(n);
    let can = ahead.find(|&to| to == at || why(s, o, stops[to]).is_none());
    // (with nothing to go to, the one that cannot be says so)
    set(s, o, stops[can.filter(|&to| to != at).unwrap_or(next)]);
}

/// Option `o` is to be at `to`: refused where the environment holds it or that cannot run here
/// (its default is always taken), after a moment where the title resets its frame for it, else at
/// once.
fn set(s: &mut State, o: usize, to: Pick) {
    let opt = &s.opts[o];
    if let Some(var) = opt.def.env.filter(|_| opt.env.is_some()) {
        s.menu.note = Some(trf("menu.fixed_by_in_the_environment_not", &[&var]));
        return;
    }
    if to.is_some() && why(s, o, to).is_some() {
        let refused = match opt.def.control() {
            Control::Switch(..) => opt.def.label_in(tr_or).to_owned(),
            _ => pick_text(opt, to),
        };
        s.menu.note = Some(trf("lack.not_chosen", &[&refused]));
        return;
    }
    let to = opt.def.kept(to, console());
    if s.menu.waiting.is_some_and(|w| w.option != o) {
        settle(s);
    }
    if s.opts[o].when(to, s.live) == When::Reset {
        s.menu.waiting = Some(Waiting {
            option: o,
            to,
            until: Instant::now() + SETTLES,
        });
    } else {
        change(s, o, to);
    }
}

/// Makes the change that waits, if one does.
fn settle(s: &mut State) {
    if let Some(w) = s.menu.waiting.take() {
        change(s, w.option, w.to);
    }
}

/// Option `o` back to its default, and what that did as the menu's note.
fn reset_one(s: &mut State, o: usize) {
    let def = s.opts[o].def;
    let label = def.label_in(tr_or);
    let was = chosen(s, o);
    set(s, o, None);
    if s.menu.note.is_none() {
        s.menu.note = Some(match was {
            Some(_) => trf("menu.is_back_to_its_default", &[&label]),
            None => trf("menu.is_at_its_default_already", &[&label]),
        });
    }
}

/// The name of tab `tab`.
fn tab_name(tab: usize) -> &'static str {
    match TABS[tab] {
        Tab::Page(page) => page.name_in(tr_or),
        Tab::ThisPc => tr("common.for_this_pc"),
        Tab::Changed => tr("common.changed"),
        Tab::Restart => tr("menu.restart_the_game"),
        Tab::Close => tr("menu.close_the_game"),
    }
}

/// The first press asks whether to put the tab's options back to their defaults, the second
/// one does.
fn ask_reset(s: &mut State) {
    settle(s);
    let (tab, now) = (s.menu.tab, Instant::now());
    match s.menu.reset_asked.take() {
        Some((asked, when)) if asked == tab && now.duration_since(when) < RESET_WITHIN => {
            reset_tab(s, tab);
        }
        _ => {
            s.menu.reset_asked = Some((tab, now));
            s.menu.note = Some(trf("menu.press_it_again_to_set_every", &[&tab_name(tab)]));
        }
    }
}

/// Every option of tab `tab` back to its default (one not fixed by the
/// environment), each as a change of its own ([`change`]).
fn reset_tab(s: &mut State, tab: usize) {
    let mut reset = 0;
    for o in 0..s.opts.len() {
        // (those not listed now too: one left on under another option's choice goes back with
        // it)
        let here = s.opts[o].def.place().is_some_and(|p| match TABS[tab] {
            Tab::Page(page) => p.section.page == page,
            Tab::Changed => true,
            Tab::ThisPc | Tab::Restart | Tab::Close => false,
        });
        if here && s.opts[o].env.is_none() && s.opts[o].wanted.is_some() {
            change(s, o, None);
            reset += 1;
        }
    }
    s.menu.note = Some(match reset {
        0 => trf("menu.every_option_was_at_its_default", &[&tab_name(tab)]),
        n => trf("menu.options_set_to_their_default", &[&tab_name(tab), &n]),
    });
    let items = items(s, tab);
    let at = cursor(s, tab, &items);
    stand_on(s, &items, at);
}

/// The file's value of option `o` becomes `to`: written to the file at
/// once, and given to the title at once or at the next start.
fn change(s: &mut State, o: usize, to: Pick) {
    let opt = &mut s.opts[o];
    let Some(place) = opt.def.place().filter(|_| opt.wanted != to) else {
        return;
    };
    let (was, def) = (opt.text(opt.wanted), opt.def);
    opt.wanted = to;
    // (what was played before it says nothing of what comes)
    tempo_gpu::overlay::perf::play_anew();
    let text = to.map_or("default", |i| def.choices[i].text);
    s.file.set(def.key, text, place.section.page);
    let saved = match file::write(&s.path, &s.file.text()) {
        Ok(()) => format!("written to {}", s.path.display()),
        Err(e) => format!("not written to {} ({e})", s.path.display()),
    };
    let opt = &mut s.opts[o];
    let when = match opt.when(to, s.live) {
        w @ (When::Now | When::Reset) if !def.target.in_block() => {
            opt.running = to;
            super::ours(def, to.map(|i| def.choices[i].value));
            if w == When::Now {
                "at once, by the layer"
            } else {
                "at the title's frame reset, which the layer asks for"
            }
        }
        w @ (When::Now | When::Reset) => {
            // (an output left at its default is the display's own size, not the title's)
            let given = match def.target {
                Target::OutputSize { .. } => opt.output(to).and_then(|(w, h)| {
                    let size = tempo_game::settings::size(w, h);
                    def.choices.iter().position(|c| c.value == size)
                }),
                _ => to,
            };
            opt.queued = Some(given);
            QUEUED.store(true, Ordering::Release);
            super::ours(def, to.map(|i| def.choices[i].value));
            if w == When::Now {
                "at once"
            } else {
                "at once, by the title's frame reset"
            }
        }
        When::Start => "at the next start",
    };
    println!(
        "settings       menu: {} {} -> {}, {when}; {saved}",
        def.key,
        was,
        opt.text(to)
    );
}

/// A choice's text as the controls show it, in the language in use: a name as it is written,
/// a word in the language.
fn choice(text: &str) -> String {
    shown_in(text, tr_or)
}

/// What option `opt` is at with `pick`, as its control shows it.
fn pick_text(opt: &Opt, pick: Pick) -> String {
    let def = opt.def;
    match (pick.or(def.default_choice(console())), opt.title) {
        (Some(i), _) => choice(def.choices[i].text),
        // (the display's own size, whichever the title's is)
        (None, _) if matches!(def.target, Target::OutputSize { .. }) => {
            choice(def.default_value(console()).unwrap_or_default())
        }
        (None, Some(title)) => opt.number(title),
        (None, None) => tr("choices.auto").to_owned(),
    }
}

/// The value of option `o` as its row shows it.
fn value_of(s: &State, o: usize) -> Value {
    let opt = &s.opts[o];
    if let Some((text, _)) = &opt.env {
        return Value::Fixed(text.clone());
    }
    let def = opt.def;
    let stops = stops(def);
    let now = chosen(s, o);
    let at = stop_of(opt, &stops, now);
    let texts = || stops.iter().map(|&p| pick_text(opt, p)).collect::<Vec<_>>();
    let lacking: Vec<bool> = stops.iter().map(|&p| why(s, o, p).is_some()).collect();
    let runs = with_now(s, |now| now.runs(def));
    let instead = stops
        .iter()
        .position(|&p| Some(text_of(s, o, p)) == runs)
        .filter(|&i| Some(i) != at);
    match def.control() {
        Control::Switch(..) => Value::Switch {
            on: at == Some(1),
            lacking: lacking[1],
        },
        Control::Slider(_) => Value::Slider {
            stops: stops.len(),
            at,
            default: def
                .default_choice(console())
                .and_then(|d| stops.iter().position(|&p| p == Some(d))),
            text: pick_text(opt, now),
        },
        Control::Segments => Value::Words {
            row: true,
            texts: texts(),
            at,
            lacking,
            instead,
        },
        Control::List => Value::Words {
            row: false,
            texts: texts(),
            at,
            lacking,
            instead,
        },
    }
}

/// What the foot says of option `o`: what it does, and its default, when a change takes
/// effect and how it stands in this run.
fn foot_of(s: &State, o: usize) -> Foot {
    let opt = &s.opts[o];
    let about = opt.def.about_in(tr_or).to_owned();
    let whys = s.menu.here.whys(opt.def, text_of(s, o, chosen(s, o)));
    let whys: Vec<String> = whys.iter().map(|why| why.text(trf)).collect();
    let hooked = s.manager.is_some() || !opt.def.target.in_block();
    let (line, wrong) = match (&opt.env, opt.def.env) {
        (Some((text, _)), Some(var)) => (
            trf(
                "menu.fixed_by_in_the_environment_the",
                &[&format!("{var}={text}")],
            ),
            true,
        ),
        _ if !hooked => (tr("menu.no_hooks_for_this_build_the").to_owned(), true),
        _ => {
            let when = opt.when(opt.wanted, s.live);
            let mut said = vec![
                trf("menu.its_default", &[&pick_text(opt, None)]),
                match when {
                    When::Now | When::Reset => tr("menu.takes_effect_at_once"),
                    When::Start => tr("menu.takes_effect_at_the_next_start"),
                }
                .to_owned(),
            ];
            said.push(if when == When::Start && opt.wanted != opt.running {
                trf("menu.this_run", &[&pick_text(opt, opt.running)])
            } else {
                super::ours_status(opt.def)
            });
            said.retain(|line| !line.is_empty());
            (said.join(" "), false)
        }
    };
    Foot {
        whys: whys.join(" "),
        about,
        line,
        wrong,
    }
}

/// The view of the menu as it stands.
fn view(s: &State) -> View {
    let tab = s.menu.tab;
    let items = items(s, tab);
    let at = cursor(s, tab, &items);
    let advised = if TABS[tab] == Tab::ThisPc {
        advised(s)
    } else {
        Vec::new()
    };
    let changed =
        |key: &str| place_of(key).is_some_and(|o| with_now(s, |now| now.changed(s.opts[o].def)));
    let told = |i: usize| match items[i] {
        Item::Option(p) => place_of(p.setting.key).and_then(|o| told_apart(s, o)),
        _ => None,
    };
    let lines = bands(s, tab, &items)
        .into_iter()
        .map(|b| Line {
            top: b.top,
            height: b.height,
            what: match b.what {
                What::Heading(title) => draw::What::Heading(title),
                What::Gap => draw::What::Gap,
                What::Told(i) => draw::What::Told {
                    item: i,
                    text: told(i).unwrap_or_default(),
                },
                What::Item(i) => match items[i] {
                    Item::More => {
                        let Tab::Page(page) = TABS[tab] else {
                            unreachable!("only a page has further options")
                        };
                        draw::What::More {
                            item: i,
                            open: s.menu.more[page as usize],
                            text: if s.menu.more[page as usize] {
                                tr("common.fewer_options").to_owned()
                            } else {
                                trf(
                                    "common.more_options",
                                    &[&with_now(s, |now| now.further(page))],
                                )
                            },
                        }
                    }
                    Item::All => draw::What::Do {
                        item: i,
                        text: tr("advice.use_all"),
                    },
                    Item::Leave => draw::What::Do {
                        item: i,
                        text: if TABS[tab] == Tab::Restart {
                            tr("menu.restart_now")
                        } else {
                            tr("menu.close_now")
                        },
                    },
                    Item::Option(p) => draw::What::Option {
                        item: i,
                        label: p.setting.label_in(tr_or),
                        child: p.child && matches!(TABS[tab], Tab::Page(_)),
                        changed: changed(p.setting.key),
                        value: place_of(p.setting.key).map_or(Value::Fixed(String::new()), |o| {
                            match advised.get(i) {
                                Some(a) => Value::Advised {
                                    now: pick_text(&s.opts[o], chosen(s, o)),
                                    to: pick_text(&s.opts[o], Some(a.to)),
                                },
                                None => value_of(s, o),
                            }
                        }),
                    },
                },
            },
        })
        .collect();
    let mut foot = under_cursor(s).map_or_else(Foot::default, |o| foot_of(s, o));
    if let Some(a) = advised.get(at) {
        let figures: Vec<&dyn std::fmt::Display> = a
            .figures
            .iter()
            .map(|f| f as &dyn std::fmt::Display)
            .collect();
        foot.about = trf(a.why, &figures);
    }
    let waiting = waiting_for_a_start(s);
    match TABS[tab] {
        Tab::Restart => {
            tr("menu.the_game_closes_and_opens_again").clone_into(&mut foot.about);
            if !waiting.is_empty() {
                foot.line = trf("menu.options_that_change_with_it", &[&waiting.join(", ")]);
            }
        }
        Tab::Close => tr("menu.the_game_closes").clone_into(&mut foot.about),
        Tab::Page(_) | Tab::ThisPc | Tab::Changed => {}
    }
    if let Some(note) = &s.menu.note {
        foot.line.clone_from(note);
        foot.wrong = false;
    }
    let counts = with_now(s, |now| {
        TABS.map(|tab| match tab {
            Tab::Page(page) => now.changed_on(page),
            Tab::Changed => now.all_changed().len(),
            Tab::Restart => waiting.len(),
            Tab::ThisPc | Tab::Close => 0,
        })
    });
    let counts = |t: usize| match TABS[t] {
        Tab::ThisPc => self::advised(s).len(),
        _ => counts[t],
    };
    View {
        tabs: (0..TABS.len()).map(|t| (tab_name(t), counts(t))).collect(),
        tab,
        apart: [Tab::ThisPc, Tab::Restart].map(|apart| TABS.iter().position(|&t| t == apart)),
        prompts: match TABS[tab] {
            Tab::Page(_) | Tab::Changed => Prompts::Change,
            Tab::ThisPc => Prompts::Take,
            Tab::Restart | Tab::Close => Prompts::Confirm,
        },
        lines,
        at,
        scroll: s.menu.cursors[tab].scroll,
        empty: items.is_empty().then(|| match TABS[tab] {
            Tab::ThisPc => tr("common.nothing_to_suggest"),
            _ => tr("common.every_option_is_at_its_default"),
        }),
        foot,
        tip: s.menu.hovered.and_then(|(item, stop)| {
            let why = lacking_at(s, &items, item, stop)?;
            Some((item, stop, why))
        }),
        device: s.menu.device,
    }
}

/// Why stop `stop` of item `item` cannot be chosen; nothing where it can, or where there is no such
/// item.
fn lacking_at(s: &State, items: &[Item], item: usize, stop: usize) -> Option<String> {
    let Item::Option(p) = items.get(item)? else {
        return None;
    };
    let stop = *stops(p.setting).get(stop)?;
    why(s, place_of(p.setting.key)?, stop)
}

/// The menu as it stands, shown from the next present.
fn show(s: &State) {
    let view = view(s);
    overlay::show(Arc::new(move |width, height| {
        draw::paint(&view, width, height)
    }));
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
    if s.menu.leaving.is_some() {
        return true;
    }
    let Some((at, hit)) = overlay::menu_point(fx, fy).and_then(|p| Some((p, draw::hit(p)?))) else {
        return true;
    };
    s.menu.note = None;
    // The option an item is, the cursor moved onto it.
    let onto = |s: &mut State, item: usize| {
        let items = items(s, s.menu.tab);
        stand_on(s, &items, item);
        under_cursor(s)
    };
    match hit {
        Hit::Act(act) => act_on(s, act),
        Hit::Tab(tab) => turn_to(s, tab),
        Hit::More => {
            settle(s);
            show_more(s);
        }
        Hit::Do(item) => {
            onto(s, item);
            act_on(s, CONFIRM);
        }
        Hit::Take(item) => {
            let items = items(s, s.menu.tab);
            if let Some(Item::Option(p)) = items.get(item) {
                take(s, p.setting.key);
            }
        }
        Hit::Item(item) => {
            settle(s);
            onto(s, item);
        }
        Hit::Stop(item, stop) => {
            if let Some(o) = onto(s, item) {
                let stops = stops(s.opts[o].def);
                set(s, o, stops.get(stop).copied().flatten());
            }
        }
        Hit::Rail(item, place, n) => {
            if let Some(o) = onto(s, item) {
                let stops = stops(s.opts[o].def);
                let stop = tempo_theme::controls::stop_at(place, n, at.x);
                set(s, o, stops.get(stop).copied().flatten());
            }
        }
        Hit::Step(item, forward) => {
            if let Some(o) = onto(s, item) {
                step(s, o, forward, false);
            }
        }
    }
    if s.menu.open {
        // (the list may be shorter or longer now)
        let items = items(s, s.menu.tab);
        let at = cursor(s, s.menu.tab, &items);
        stand_on(s, &items, at);
        show(s);
    }
    leave_if_asked(s);
    true
}

/// The mouse moved over the output, to `fx`, `fy` (fractions of its width and height): over a
/// choice that cannot be chosen, the menu says why.
pub fn hover(fx: f32, fy: f32) {
    let mut guard = state();
    let Some(s) = guard.as_mut().filter(|s| s.menu.open) else {
        return;
    };
    let over = overlay::menu_point(fx, fy).and_then(draw::hit);
    let hovered = over.and_then(|hit| lacking_under(s, hit));
    if s.menu.hovered != hovered {
        s.menu.hovered = hovered;
        show(s);
    }
}

/// The choice `hit` is a press on, where it cannot be chosen: its item and its place among the
/// stops.
fn lacking_under(s: &State, hit: Hit) -> Option<(usize, usize)> {
    let items = items(s, s.menu.tab);
    let (item, stop) = match hit {
        Hit::Stop(item, stop) => (item, stop),
        // A switch's: that it cannot be turned on.
        Hit::Step(item, _) => match items.get(item)? {
            Item::Option(p) if matches!(p.setting.control(), Control::Switch(..)) => (item, 1),
            _ => return None,
        },
        _ => return None,
    };
    lacking_at(s, &items, item, stop).map(|_| (item, stop))
}

/// The mouse's wheel turned over the output (`delta` up is positive): the
/// cursor moves. True if the menu is open.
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

#[cfg(test)]
mod tests {
    use super::*;
    use tempo_core::vendor::Lack;

    /// A state with nothing chosen, that writes its file in the tests' folder.
    fn blank(name: &str) -> State {
        let path =
            std::env::temp_dir().join(format!("tempo-menu-{name}-{}.ini", std::process::id()));
        State {
            path,
            file: file::File::parse(&file::default_text()),
            opts: SETTINGS
                .iter()
                .map(|def| Opt {
                    def,
                    wanted: None,
                    running: None,
                    queued: None,
                    title: None,
                    begun: None,
                    env: None,
                })
                .collect(),
            menu: Menu {
                open: true,
                ..Menu::default()
            },
            manager: None,
            live: true,
            applied: false,
        }
    }

    fn keys(s: &State) -> Vec<&'static str> {
        items(s, s.menu.tab).iter().map(|i| i.key()).collect()
    }

    fn page(s: &mut State, page: Page) {
        turn_to(s, TABS.iter().position(|&t| t == Tab::Page(page)).unwrap());
    }

    fn stand(s: &mut State, key: &str) {
        let items = items(s, s.menu.tab);
        let at = items.iter().position(|i| i.key() == key).unwrap();
        stand_on(s, &items, at);
    }

    fn wanted(s: &State, key: &str) -> Option<&'static str> {
        let o = place_of(key).unwrap();
        chosen(s, o).map(|i| s.opts[o].def.choices[i].text)
    }

    #[test]
    fn left_and_right_change_the_option_and_stop_at_the_ends() {
        let mut s = blank("steps");
        page(&mut s, Page::Picture);
        stand(&mut s, "exposure");
        act_on(&mut s, RIGHT);
        assert_eq!(wanted(&s, "exposure"), Some("+0.25"));
        act_on(&mut s, LEFT);
        assert_eq!(
            wanted(&s, "exposure"),
            None,
            "its default is kept as default"
        );
        for _ in 0..20 {
            act_on(&mut s, LEFT);
        }
        assert_eq!(wanted(&s, "exposure"), Some("-2.0"));
        // A goes round.
        stand(&mut s, "depth_of_field");
        act_on(&mut s, CONFIRM);
        assert_eq!(wanted(&s, "depth_of_field"), Some("off"));
        act_on(&mut s, CONFIRM);
        assert_eq!(wanted(&s, "depth_of_field"), None);
        act_on(&mut s, RESET_ONE);
        assert!(s.menu.note.is_some());
        let _ = std::fs::remove_file(&s.path);
    }

    #[test]
    fn lamp_shadows_wait_for_the_next_start_only_in_a_run_that_began_without_them() {
        for (begun, queued) in [(0.0, None), (2.0, Some(Some(1)))] {
            let mut s = blank(&format!("lamps-{begun}"));
            let o = place_of("rt_local_shadows").unwrap();
            s.opts[o].begun = Some(begun);
            change(&mut s, o, Some(1));
            assert_eq!(wanted(&s, "rt_local_shadows"), Some("medium"));
            assert_eq!(s.opts[o].queued, queued);
            let _ = std::fs::remove_file(&s.path);
        }
    }

    #[test]
    fn the_options_of_an_upscaler_come_with_it_and_the_cursor_stays_on_its_row() {
        let mut s = blank("upscaler");
        // (the pipeline's own state says whether a reset is there; the choice shows either way)
        page(&mut s, Page::Display);
        assert!(keys(&s).contains(&"scaling_mode"));
        assert!(!keys(&s).contains(&"upscaler_mode"));
        stand(&mut s, "upscaler");
        act_on(&mut s, RIGHT);
        assert_eq!(wanted(&s, "upscaler"), Some("dlss"));
        assert!(keys(&s).contains(&"upscaler_mode"));
        assert!(!keys(&s).contains(&"scaling_mode"));
        assert_eq!(s.menu.cursors[s.menu.tab].key, Some("upscaler"));
        settle(&mut s);
        assert_eq!(wanted(&s, "upscaler"), Some("dlss"));
        // The list of what was changed has it, and putting it back takes it away.
        let changed = TABS.iter().position(|&t| t == Tab::Changed).unwrap();
        turn_to(&mut s, changed);
        assert_eq!(keys(&s), ["upscaler"]);
        act_on(&mut s, RESET_ONE);
        settle(&mut s);
        assert!(keys(&s).is_empty());
        let _ = std::fs::remove_file(&s.path);
    }

    /// A run that found Streamline's folder without the files DLSS needs.
    fn without_dlss() -> Here {
        let missing = Some(Lack::Files);
        Here {
            dlss: missing,
            ray_reconstruction: missing,
            dlss_frames: missing,
            nvidia: true,
            ..Here::default()
        }
    }

    /// Puts the options of `set` at their choices, as the file has them.
    fn saved(s: &mut State, set: &[(&str, &str)]) {
        for (key, text) in set {
            let o = place_of(key).unwrap_or_else(|| panic!("{key}"));
            s.opts[o].wanted = file::pick(s.opts[o].def, text).expect(text);
        }
    }

    #[test]
    fn a_choice_that_cannot_run_is_passed_over_and_refused_with_why() {
        let mut s = blank("lacking");
        s.menu.here = without_dlss();
        page(&mut s, Page::Display);
        stand(&mut s, "upscaler");
        assert!(view(&s).foot.whys.contains("DLSS"));
        act_on(&mut s, RIGHT);
        assert_eq!(wanted(&s, "upscaler"), Some("fsr"), "past DLSS");
        act_on(&mut s, LEFT);
        assert_eq!(wanted(&s, "upscaler"), None);
        let o = place_of("upscaler").unwrap();
        let dlss = s.opts[o].def.choices.iter().position(|c| c.text == "dlss");
        set(&mut s, o, dlss);
        assert_eq!(wanted(&s, "upscaler"), None, "pressed with the mouse");
        assert!(s.menu.note.take().is_some_and(|n| n.contains("DLSS")));
        // The mouse over it has it say why, and over another nothing.
        let items = items(&s, s.menu.tab);
        let item = items.iter().position(|i| i.key() == "upscaler").unwrap();
        assert_eq!(lacking_under(&s, Hit::Stop(item, 1)), Some((item, 1)));
        assert_eq!(lacking_under(&s, Hit::Stop(item, 2)), None);
        s.menu.hovered = Some((item, 1));
        let tip = view(&s).tip.unwrap();
        assert_eq!((tip.0, tip.1, tip.2.contains("DLSS")), (item, 1, true));
        // With nowhere to go the row stays, and says so.
        let missing = Some(Lack::Files);
        s.menu.here = Here {
            fsr: missing,
            xess: missing,
            ..without_dlss()
        };
        act_on(&mut s, RIGHT);
        assert_eq!(wanted(&s, "upscaler"), None);
        assert!(s.menu.note.is_some());
        act_on(&mut s, CONFIRM);
        assert_eq!(wanted(&s, "upscaler"), None);
        let _ = std::fs::remove_file(&s.path);
    }

    #[test]
    fn a_saved_choice_that_cannot_run_stays_and_is_told_apart_from_what_runs() {
        let mut s = blank("told-apart");
        saved(
            &mut s,
            &[("upscaler", "dlss"), ("ray_reconstruction", "on")],
        );
        page(&mut s, Page::Display);
        assert!(keys(&s).contains(&"rr_model"));
        let told = |s: &State| {
            let lines = view(s).lines;
            let told = lines.iter().filter_map(|l| match &l.what {
                draw::What::Told { text, .. } => Some(text.clone()),
                _ => None,
            });
            told.collect::<Vec<_>>()
        };
        assert!(told(&s).is_empty());
        s.menu.here = without_dlss();
        // What only DLSS has goes with it; what FSR has too stays.
        for gone in ["sr_model", "ray_reconstruction", "rr_model", "rr_glass"] {
            assert!(!keys(&s).contains(&gone), "{gone}");
        }
        assert!(keys(&s).contains(&"upscaler_mode"));
        let said = told(&s);
        assert!(said.len() == 1 && said[0].contains("DLSS") && said[0].contains("FSR"));
        let o = place_of("upscaler").unwrap();
        let Value::Words { at, instead, .. } = value_of(&s, o) else {
            panic!("a row of buttons");
        };
        assert_eq!((at, instead), (Some(1), Some(2)));
        assert_eq!(wanted(&s, "upscaler"), Some("dlss"));
        // The row and what is told under it are both seen while the cursor is on it.
        stand(&mut s, "upscaler");
        let of = bands(&s, s.menu.tab, &items(&s, s.menu.tab));
        let band = of.iter().find(|b| matches!(b.what, What::Told(_))).unwrap();
        let seen = s.menu.cursors[s.menu.tab].scroll + draw::list_room();
        assert!(band.top + band.height <= seen);
        // Once the files are there it runs again.
        s.menu.here = Here::default();
        assert!(told(&s).is_empty() && keys(&s).contains(&"rr_model"));
    }

    #[test]
    fn a_switch_that_cannot_run_can_still_be_turned_off() {
        let mut s = blank("lacking-switch");
        saved(
            &mut s,
            &[("upscaler", "dlss"), ("ray_reconstruction", "on")],
        );
        s.menu.here = Here {
            ray_reconstruction: Some(Lack::Card),
            ..Here::default()
        };
        page(&mut s, Page::Display);
        assert!(keys(&s).contains(&"sr_model") && !keys(&s).contains(&"rr_model"));
        stand(&mut s, "ray_reconstruction");
        act_on(&mut s, RIGHT);
        settle(&mut s);
        assert_eq!(wanted(&s, "ray_reconstruction"), None);
        act_on(&mut s, RIGHT);
        settle(&mut s);
        assert_eq!(wanted(&s, "ray_reconstruction"), None);
        assert!(s.menu.note.is_some());
        let _ = std::fs::remove_file(&s.path);
    }

    /// The pages say what runs by a rule of their own (`settings::Here`): it is the layer's.
    #[test]
    fn what_the_menu_says_runs_is_what_the_layer_picks() {
        use tempo_gpu::framegen::{self, Generator};
        use tempo_gpu::upscale::{self, Upscaler};
        const LACKS: [Option<Lack>; 2] = [None, Some(Lack::Files)];
        for (dlss, fsr, xess) in
            [0, 1, 2, 3, 4, 5, 6, 7].map(|n| (LACKS[n & 1], LACKS[n >> 1 & 1], LACKS[n >> 2]))
        {
            for nvidia in [false, true] {
                let here = Here {
                    dlss,
                    ray_reconstruction: dlss,
                    dlss_frames: dlss,
                    fsr,
                    fsr_frames: fsr,
                    xess,
                    xess_frames: xess,
                    nvidia,
                };
                let upscalers = [
                    ("the game's", Upscaler::Own),
                    ("dlss", Upscaler::Dlss),
                    ("fsr", Upscaler::Fsr),
                    ("xess", Upscaler::Xess),
                ];
                let ready = |u: Upscaler| {
                    let of = upscalers.iter().find(|(_, o)| *o == u).unwrap();
                    here.lack("upscaler", of.0).is_none()
                };
                for (text, upscaler) in upscalers {
                    let picked = upscale::pick(upscaler, ready);
                    let runs = upscalers.iter().find(|(_, u)| *u == picked).unwrap().0;
                    assert_eq!(here.runs("upscaler", text), Some(runs), "{here:?}: {text}");
                }
                let can = |g| match g {
                    Generator::Dlss => dlss.is_none(),
                    Generator::Fsr => fsr.is_none(),
                    Generator::Mvfg => true,
                };
                for (text, asked) in [
                    ("auto", 0),
                    ("dlss", 1),
                    ("fsr", 2),
                    ("mvfg", 3),
                    ("xess", 5),
                ] {
                    // (Intel's is a swap chain of its own, where it is there)
                    if text == "xess" && xess.is_none() {
                        continue;
                    }
                    let picked = framegen::pick(asked, nvidia, can);
                    let name = picked.name().to_lowercase();
                    let runs = match here.runs("frame_generator", text) {
                        Some("auto") if dlss.is_none() => Some("dlss"),
                        Some("auto") => Some("fsr"),
                        runs => runs,
                    };
                    let picks = can(picked).then_some(name.as_str());
                    assert_eq!(runs, picks, "{here:?}: {text}");
                }
            }
        }
    }

    /// A computer that speaks for an upscaler, HDR and a higher limit.
    fn fast() -> Machine {
        Machine {
            card: "NVIDIA GeForce RTX 4090".to_owned(),
            vendor: 0x10DE,
            memory: 24 << 30,
            fast_cores: 8,
            windows_hdr: true,
            upscalers: vec!["dlss", "fsr"],
            ..Machine::default()
        }
    }

    #[test]
    fn what_this_computer_speaks_for_is_taken_one_by_one_or_whole() {
        let mut s = blank("this-pc");
        let tab = TABS.iter().position(|&t| t == Tab::ThisPc).unwrap();
        turn_to(&mut s, tab);
        assert!(keys(&s).is_empty(), "nothing is known of the computer");
        s.menu.machine = fast();
        turn_to(&mut s, tab);
        assert_eq!(keys(&s), ["upscaler", "frame_rate", "hdr", "all"]);
        stand(&mut s, "upscaler");
        // Left, and the keys that put options back, do nothing here.
        act_on(&mut s, LEFT);
        act_on(&mut s, RESET_ONE);
        act_on(&mut s, RESET_PAGE);
        act_on(&mut s, RESET_PAGE);
        assert_eq!(wanted(&s, "upscaler"), None);
        assert_eq!(view(&s).foot.about.matches("DLSS").count(), 1);
        act_on(&mut s, CONFIRM);
        assert_eq!(wanted(&s, "upscaler"), Some("dlss"));
        assert_eq!(keys(&s), ["frame_rate", "hdr", "all"]);
        // One held by the environment is not spoken of.
        let hdr = place_of("hdr").unwrap();
        s.opts[hdr].env = Some(("0".to_owned(), 0.0));
        assert_eq!(keys(&s), ["frame_rate"]);
        s.opts[hdr].env = None;
        stand(&mut s, "all");
        act_on(&mut s, CONFIRM);
        assert_eq!(wanted(&s, "hdr"), Some("on"));
        assert_eq!(wanted(&s, "frame_rate"), Some("60"));
        assert!(keys(&s).is_empty());
        assert!(s.menu.note.is_some());
        let _ = std::fs::remove_file(&s.path);
    }

    #[test]
    fn the_game_is_closed_or_started_again_by_a_press_on_the_tab_that_says_so() {
        for (tab, again) in [(Tab::Restart, true), (Tab::Close, false)] {
            let mut s = blank("leave");
            let at = TABS.iter().position(|&t| t == tab).unwrap();
            // Going there and the keys that change options do nothing.
            while s.menu.tab != at {
                act_on(&mut s, PREV_PAGE);
            }
            for act in [LEFT, RIGHT, UP, DOWN, RESET_ONE, RESET_PAGE, RESET_PAGE] {
                act_on(&mut s, act);
            }
            assert_eq!((s.menu.leaving, s.menu.tab), (None, at));
            act_on(&mut s, CONFIRM);
            assert_eq!(s.menu.leaving, Some(again));
            assert_eq!(Some(view(&s).foot.line), s.menu.note);
            // Nothing else is done after it.
            act_on(&mut s, NEXT_PAGE);
            assert_eq!(s.menu.tab, at);
        }
    }

    #[test]
    fn the_restart_names_the_options_that_wait_for_it() {
        let mut s = blank("waiting");
        let restart = TABS.iter().position(|&t| t == Tab::Restart).unwrap();
        turn_to(&mut s, restart);
        assert_eq!(
            (view(&s).tabs[restart].1, view(&s).foot.line.as_str()),
            (0, "")
        );
        let o = place_of("rt_local_shadows").unwrap();
        s.opts[o].begun = Some(0.0);
        change(&mut s, o, Some(1));
        let seen = view(&s);
        assert_eq!(seen.tabs[restart].1, 1);
        assert!(seen.foot.line.contains(s.opts[o].def.label_in(tr_or)));
        let _ = std::fs::remove_file(&s.path);
    }

    #[test]
    fn a_page_s_reset_asks_first() {
        let mut s = blank("reset");
        page(&mut s, Page::Controls);
        stand(&mut s, "mouse_invert");
        act_on(&mut s, CONFIRM);
        assert_eq!(wanted(&s, "mouse_invert"), Some("on"));
        act_on(&mut s, RESET_PAGE);
        assert_eq!(wanted(&s, "mouse_invert"), Some("on"));
        act_on(&mut s, RESET_PAGE);
        assert_eq!(wanted(&s, "mouse_invert"), None);
        let _ = std::fs::remove_file(&s.path);
    }

    #[test]
    fn the_further_options_open_and_the_list_scrolls_with_the_cursor() {
        let mut s = blank("more");
        page(&mut s, Page::World);
        let few = keys(&s).len();
        assert_eq!(keys(&s).last(), Some(&""));
        stand(&mut s, "");
        act_on(&mut s, CONFIRM);
        assert!(keys(&s).len() > few);
        stand(&mut s, "");
        let room = draw::list_room();
        let bands = bands(&s, s.menu.tab, &items(&s, s.menu.tab));
        let whole = bands.last().map_or(0.0, |b| b.top + b.height);
        let scroll = s.menu.cursors[s.menu.tab].scroll;
        assert!((scroll - (whole - room).max(0.0)).abs() < 0.5, "{scroll}");
        act_on(&mut s, DOWN);
        assert_eq!(s.menu.cursors[s.menu.tab].scroll, 0.0, "round to the top");
        assert!(bands.windows(2).all(|w| w[0].top + w[0].height <= w[1].top));
    }

    #[test]
    fn every_page_is_painted_at_the_output_s_scale_and_each_part_can_be_pressed() {
        for tab in 0..TABS.len() {
            let mut s = blank("painted");
            s.menu.machine = fast();
            s.menu.more = [true; Page::ALL.len()];
            turn_to(&mut s, tab);
            let seen = view(&s);
            let one = draw::paint(&seen, 1920, 1080);
            let two = draw::paint(&seen, 3840, 2160);
            assert_eq!((two.width, two.height), (2 * one.width, 2 * one.height));
            let small = draw::paint(&seen, 640, 480);
            assert!(small.width <= 640 && small.height <= 480);
            draw::paint(&seen, 1920, 1080);
            draw::check_hits(&seen);
        }
    }

    /// Every page in the language of `TEMPO_LANGUAGE`, with a few options changed, written to
    /// `target/menu-samples` to be looked at: `cargo test -p tempo-hle menu_samples -- --ignored`.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn menu_samples() {
        if let Some(language) = std::env::var(tempo_theme::text::VARIABLE)
            .ok()
            .and_then(|code| tempo_theme::text::Language::from_code(&code))
        {
            tempo_theme::text::set(language);
        }
        let to = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/menu-samples");
        std::fs::create_dir_all(&to).expect("the folder");
        let mut s = blank("samples");
        s.menu.device = Device::Pad(look::Marks::Xbox);
        s.menu.playstation_pad = true;
        s.menu.machine = Machine {
            fast_cores: 6,
            ..fast()
        };
        saved(
            &mut s,
            &[
                ("resolution", "2560x1440"),
                ("upscaler", "dlss"),
                ("ray_reconstruction", "on"),
                ("frame_generation", "2x"),
                ("exposure", "+0.25"),
                ("motion_blur", "off"),
            ],
        );
        let write = |s: &mut State, name: String, (w, h): (u32, u32)| {
            draw::paint(&view(s), w, h);
            turn_to(s, s.menu.tab);
            let picture = draw::paint(&view(s), w, h);
            let mut ppm = format!("P6 {} {} 255\n", picture.width, picture.height).into_bytes();
            ppm.extend(picture.pixels.iter().flatten());
            std::fs::write(to.join(name + ".ppm"), ppm).expect("the picture");
        };
        for tab in 0..TABS.len() {
            turn_to(&mut s, tab);
            write(&mut s, format!("{tab:02}"), (1920, 1080));
        }
        // The README's, at twice the size it is shown at.
        page(&mut s, Page::Display);
        write(&mut s, "readme".to_owned(), (3200, 1800));
        turn_to(&mut s, TABS.iter().position(|&t| t == Tab::ThisPc).unwrap());
        s.menu.device = Device::Keys;
        let limit = place_of("frame_rate").unwrap();
        s.opts[limit].wanted = file::pick(s.opts[limit].def, "120").unwrap();
        write(&mut s, "this-pc".to_owned(), (1920, 1080));
        s.menu.machine = Machine::default();
        write(&mut s, "this-pc-none".to_owned(), (1920, 1080));
        s.menu.more = [true; Page::ALL.len()];
        page(&mut s, Page::World);
        s.menu.device = Device::Keys;
        stand(&mut s, "");
        write(&mut s, "more".to_owned(), (1920, 1080));
        page(&mut s, Page::Display);
        write(&mut s, "at-720".to_owned(), (1280, 720));
        write(&mut s, "at-1440".to_owned(), (2560, 1440));
        // DLSS chosen without its files: the cursor on its row, then the mouse over it.
        for option in &mut s.opts {
            option.running = option.wanted;
        }
        let missing = Some(Lack::Files);
        s.menu.here = without_dlss();
        stand(&mut s, "upscaler");
        write(&mut s, "lacking".to_owned(), (1920, 1080));
        let of = |s: &State, key: &str| {
            let items = items(s, s.menu.tab);
            items.iter().position(|i| i.key() == key).unwrap()
        };
        stand(&mut s, "sharpener");
        s.menu.hovered = Some((of(&s, "upscaler"), 1));
        write(&mut s, "lacking-under-the-mouse".to_owned(), (1920, 1080));
        s.menu.hovered = None;
        stand(&mut s, "upscaler");
        write(&mut s, "lacking-at-720".to_owned(), (1280, 720));
        write(&mut s, "lacking-at-480".to_owned(), (640, 480));
        // The generator of frames too, with nothing in its place.
        saved(&mut s, &[("frame_generator", "dlss")]);
        stand(&mut s, "frame_generator");
        write(&mut s, "lacking-generator".to_owned(), (1920, 1080));
        // Another maker's card without XeSS's files: a reason of each kind.
        s.menu.here = Here {
            dlss: Some(Lack::Card),
            ray_reconstruction: Some(Lack::Card),
            dlss_frames: Some(Lack::Card),
            xess: missing,
            xess_frames: missing,
            ..Here::default()
        };
        stand(&mut s, "upscaler");
        write(&mut s, "lacking-card".to_owned(), (1920, 1080));
        // Ray Reconstruction alone.
        s.menu.here = Here {
            ray_reconstruction: missing,
            ..Here::default()
        };
        stand(&mut s, "ray_reconstruction");
        write(&mut s, "lacking-rr".to_owned(), (1920, 1080));
        // Nothing but the game's own.
        s.menu.here = Here {
            fsr: missing,
            xess: missing,
            ..without_dlss()
        };
        stand(&mut s, "upscaler");
        write(&mut s, "lacking-all".to_owned(), (1920, 1080));
    }

    #[test]
    fn every_id_shown_over_the_game_is_a_text_s() {
        let sources = [
            include_str!("menu.rs"),
            include_str!("menu/draw.rs"),
            include_str!("../picker.rs"),
            include_str!("../picker/draw.rs"),
            include_str!("../look.rs"),
        ];
        // (the reasons stand there by themselves, shown from here)
        let advice = include_str!("../../../tempo-game/src/settings/advice.rs");
        let here = include_str!("../../../tempo-game/src/settings/here.rs");
        let advice = advice.split('"').filter(|t| t.starts_with("advice."));
        // (the tests' there have the names after the id)
        let here = here
            .split('"')
            .filter(|t| t.starts_with("lack.") && !t.contains(':'));
        let reasons = advice.chain(here);
        let mut lacking: Vec<String> = sources
            .iter()
            .flat_map(|s| tempo_theme::text::literals(s))
            .chain(reasons.map(str::to_owned))
            .filter(|t| !tempo_theme::text::known(t))
            .map(|t| format!("lacks {t:?}"))
            .collect();
        lacking.sort();
        lacking.dedup();
        assert!(
            lacking.is_empty(),
            "the files of tempo_theme::text:\n{}",
            lacking.join("\n")
        );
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
