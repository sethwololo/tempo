//! The layer's dialogs over the game that a player answers: the profile
//! picker, where the player picks the profile (`tempo_core::profiles`) a user
//! add with UI gives (`modules::xuser`) or names a new one, and the text box
//! a title asks for (`modules::xgameui`). Drawn with egui on the processor
//! ([`draw`], through `tempo_gpu::overlay::paint`) and shown by
//! `tempo_gpu::overlay` over the game blurred, in the settings menu's look and
//! at its scale.
//!
//! The picker lists the profiles with large names, each with its initials and
//! when it last saved, "New profile" under them, and, with more than one, the
//! switch that has the player asked who plays when the game opens. Picking a
//! profile makes it the one in use, which the game opens with next time too.
//!
//! A new profile's name and a title's text are typed in the same box: on the
//! keyboard, or with a pad on a keyboard drawn in the dialog (A types the key
//! the cursor is on, X erases, Start is done), shown only while a pad is in
//! use.
//!
//! Driven like the settings menu: a pad's d-pad or left stick, A and B, or
//! the keyboard's arrows, Enter and Escape (`modules::gameinput` gives the
//! actions held and the keys down at each of its polls). While a dialog is
//! open, and until everything is let go after it closes, the title is given
//! no pad or keyboard input. The mouse clicks its rows, its keys and its
//! prompts ([`click`]), and its wheel scrolls a long list ([`wheel`]).

mod draw;

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tempo_core::profiles::{self, Profile, Refused};
use tempo_gpu::overlay;
use tempo_theme::text::{Moment, tr, trf};

use crate::look::{self, Device};
use crate::settings::{BACK, CONFIRM, DOWN, LEFT, RIGHT, UP};

/// The dialogs' own actions, beside the settings menu's bits: a pad's X
/// (erase a character) and Start (done typing).
pub const ERASE: u32 = 0x1000;
pub const DONE: u32 = 0x2000;

const DIRECTIONS: u32 = UP | DOWN | LEFT | RIGHT;
/// A direction held repeats after this, then this often.
const REPEAT_AFTER: Duration = Duration::from_millis(350);
const REPEAT_EVERY: Duration = Duration::from_millis(90);

/// The most characters a title's text takes where it sets no limit.
const TEXT_MOST: usize = 256;

/// A key of the keyboard in the dialog.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Key {
    Char(char),
    Space,
    Erase,
    /// Between capitals and small letters.
    Shift,
    Done,
}

impl Key {
    /// The columns of the keyboard's ten it spans.
    fn span(self) -> usize {
        match self {
            Key::Space => 2,
            Key::Done => 10,
            _ => 1,
        }
    }
}

/// The keyboard in the dialog, row by row, as a QWERTY keyboard has its keys.
const KEYS: [&[Key]; 5] = {
    use Key::{Char as C, Done, Erase, Shift, Space};
    [
        &[
            C('1'),
            C('2'),
            C('3'),
            C('4'),
            C('5'),
            C('6'),
            C('7'),
            C('8'),
            C('9'),
            C('0'),
        ],
        &[
            C('q'),
            C('w'),
            C('e'),
            C('r'),
            C('t'),
            C('y'),
            C('u'),
            C('i'),
            C('o'),
            C('p'),
        ],
        &[
            C('a'),
            C('s'),
            C('d'),
            C('f'),
            C('g'),
            C('h'),
            C('j'),
            C('k'),
            C('l'),
            Erase,
        ],
        &[
            Shift,
            C('z'),
            C('x'),
            C('c'),
            C('v'),
            C('b'),
            C('n'),
            C('m'),
            Space,
        ],
        &[Done],
    ]
};
/// The keyboard's columns.
const COLUMNS: usize = 10;

/// The key of `row` that covers `column`, by its place in the row, and the column it starts at.
fn key_at(row: usize, column: usize) -> (usize, usize) {
    let mut start = 0;
    for (i, key) in KEYS[row].iter().enumerate() {
        if column < start + key.span() || i + 1 == KEYS[row].len() {
            return (i, start);
        }
        start += key.span();
    }
    unreachable!("a row has keys")
}

/// The column the key `i` of `row` starts at.
fn start_of(row: usize, i: usize) -> usize {
    KEYS[row][..i].iter().map(|k| k.span()).sum()
}

/// What a box is typed for.
#[derive(Clone, Debug, PartialEq)]
enum Purpose {
    /// A new profile's name.
    Profile,
    /// A title's text, with its heading and what it says of it.
    Text { title: String, about: String },
}

/// A box being typed in.
#[derive(Clone, Debug)]
struct Field {
    purpose: Purpose,
    text: String,
    /// Shown while nothing is typed, and taken if nothing is.
    placeholder: String,
    most: usize,
    /// The pad's cursor on the dialog's keyboard: a row of [`KEYS`] and a
    /// column of its ten, kept as the cursor goes up and down.
    row: usize,
    column: usize,
    /// Letters typed with the dialog's keyboard are capitals.
    capitals: bool,
    /// Why what was typed was refused.
    refused: Option<String>,
}

impl Field {
    fn new(purpose: Purpose, placeholder: String, most: usize) -> Field {
        Field {
            purpose,
            text: String::new(),
            placeholder,
            most,
            row: 1,
            column: 0,
            capitals: true,
            refused: None,
        }
    }

    /// The key the pad's cursor is on.
    fn key(&self) -> Key {
        KEYS[self.row][key_at(self.row, self.column).0]
    }

    /// What is taken when it is done: what was typed, or the placeholder.
    fn taken(&self) -> String {
        match self.text.trim() {
            "" => self.placeholder.clone(),
            typed => typed.to_owned(),
        }
    }
}

/// A profile as the list shows it.
#[derive(Clone, Debug)]
struct Row {
    profile: Profile,
    /// When it last saved, or that it has not.
    saved: String,
}

/// The picker's list.
#[derive(Clone, Debug)]
struct List {
    rows: Vec<Row>,
    /// The XUID of the user the title has now.
    current: u64,
    /// The name of the profile in use, which the game opens with.
    in_use: String,
    /// The player is asked who plays as the game opens.
    asks: bool,
    /// The row the cursor is on: a profile, then "New profile", then the
    /// switch (where there is more than one profile).
    cursor: usize,
    /// How far down the profiles are scrolled, in points.
    scroll: f32,
}

impl List {
    fn new_row(&self) -> usize {
        self.rows.len()
    }

    /// The switch's row, where it is shown.
    fn ask_row(&self) -> Option<usize> {
        (self.rows.len() > 1).then_some(self.rows.len() + 1)
    }

    fn row_count(&self) -> usize {
        self.rows.len() + 1 + usize::from(self.ask_row().is_some())
    }

    /// Scrolls so that the cursor's profile is seen whole.
    fn follow(&mut self) {
        if self.cursor >= self.rows.len() {
            return;
        }
        let top = draw::row_top(self.cursor);
        let room = draw::list_room(self.rows.len());
        if top < self.scroll {
            self.scroll = top;
        } else if top + draw::ROW > self.scroll + room {
            self.scroll = top + draw::ROW - room;
        }
    }

    /// Scrolls by `by` points, within the list.
    fn scroll_by(&mut self, by: f32) {
        let most = (draw::list_height(self.rows.len()) - draw::list_room(self.rows.len())).max(0.0);
        self.scroll = (self.scroll + by).clamp(0.0, most);
    }
}

/// What an open dialog shows.
#[derive(Clone, Debug)]
enum Dialog {
    /// The picker, and the new profile's box while it is being named.
    Pick { list: List, naming: Option<Field> },
    /// A title's text box.
    Text(Field),
}

#[derive(Clone, Debug)]
struct View {
    dialog: Dialog,
    /// The device the prompts (and the dialog's keyboard) are drawn for.
    device: Device,
}

/// What a dialog came to: the profile picked or the text typed, `None` if
/// the player backed out.
#[derive(Debug)]
enum Answer {
    Picked(Option<Profile>),
    Typed(Option<String>),
}

struct Open {
    view: View,
    /// What was held at the last poll (all at first, so that nothing held
    /// as the dialog opens counts as pressed), and the keys that were down.
    held: u32,
    keys: Vec<u8>,
    repeat: Option<(u32, Instant)>,
}

struct State {
    open: Option<Open>,
    answer: Option<Answer>,
    /// Closed, and the title gets nothing until all is let go.
    swallow: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    open: None,
    answer: None,
    swallow: false,
});
/// Rung when a dialog answers and closes.
static ANSWERED: Condvar = Condvar::new();

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Shows `dialog` once no other is open, and waits for its answer. Called
/// on a thread of ours, never one the title polls input on.
fn run(dialog: Dialog) -> Answer {
    look::refresh();
    let view = View {
        dialog,
        device: look::device(),
    };
    let s = state();
    let mut s = ANSWERED
        .wait_while(s, |s| s.open.is_some())
        .unwrap_or_else(|e| e.into_inner());
    show(&view);
    s.open = Some(Open {
        view,
        held: u32::MAX,
        keys: Vec::new(),
        repeat: None,
    });
    s.answer = None;
    let mut s = ANSWERED
        .wait_while(s, |s| s.answer.is_none())
        .unwrap_or_else(|e| e.into_inner());
    s.answer.take().expect("answered")
}

/// The profiles of the data folder, the default only where there is none or
/// the list cannot be read.
fn profile_list() -> Vec<Profile> {
    match profiles::folder().map(profiles::list) {
        Some(Ok(profiles)) => profiles,
        Some(Err(e)) => {
            tracing::warn!(
                "profile picker: the list could not be read ({e:#}); the default profile only"
            );
            vec![profiles::default_profile()]
        }
        None => vec![profiles::default_profile()],
    }
}

/// When the profile `xuid` last saved, in the player's words.
fn saved(xuid: u64, now: Option<Moment>) -> String {
    let folder = profiles::saves_folder(&crate::runtime::title().saves(), xuid);
    let last = profiles::saves(&folder).last.and_then(Moment::local);
    match (last, now) {
        (Some(last), Some(now)) => trf("common.last_save", &[&tempo_theme::text::when(last, now)]),
        _ => tr("common.no_saves_yet").to_owned(),
    }
}

/// Shows the picker with the cursor on the profile whose XUID is `current`,
/// and waits until the player picks a profile (`None` if they back out).
/// The profile picked is the one in use from then on. Called on a thread of
/// ours, never one the title polls input on.
pub fn pick(current: u64) -> Option<Profile> {
    let now = Moment::now();
    let rows: Vec<Row> = profile_list()
        .into_iter()
        .map(|profile| Row {
            saved: saved(profile.xuid, now),
            profile,
        })
        .collect();
    let data = profiles::folder();
    let in_use = data
        .and_then(|d| profiles::in_use(d).ok())
        .map_or_else(|| profiles::default_profile().gamertag, |p| p.gamertag);
    let asks = data.and_then(|d| profiles::asks(d).ok()).unwrap_or(false);
    let cursor = rows
        .iter()
        .position(|r| r.profile.xuid == current)
        .unwrap_or(0);
    let mut list = List {
        rows,
        current,
        in_use,
        asks,
        cursor,
        scroll: 0.0,
    };
    list.follow();
    match run(Dialog::Pick { list, naming: None }) {
        Answer::Picked(picked) => picked,
        Answer::Typed(_) => unreachable!("the picker answers with a profile"),
    }
}

/// Shows a title's text box (its heading `title`, what it says of the text,
/// the text taken if none is typed, and the most characters, 0 for no limit)
/// and waits until the player is done (`None` if they back out). Called on a
/// thread of ours, never one the title polls input on.
pub fn ask_text(title: &str, about: &str, default: &str, most: u32) -> Option<String> {
    let most = match most as usize {
        0 => TEXT_MOST,
        most => most,
    };
    let purpose = Purpose::Text {
        title: title.to_owned(),
        about: about.to_owned(),
    };
    let field = Field::new(purpose, default.chars().take(most).collect(), most);
    match run(Dialog::Text(field)) {
        Answer::Typed(typed) => typed,
        Answer::Picked(_) => unreachable!("the text box answers with text"),
    }
}

/// The dialogs' share of a poll of the input: `held`, the actions held now
/// (`crate::settings`' bits and [`ERASE`] and [`DONE`]), `keys`, the
/// virtual keys down, and whether anything at all is pressed. True if the
/// title is to get no input from this poll.
pub fn input(held: u32, keys: &[u8], anything: bool) -> bool {
    let mut s = state();
    let Some(open) = s.open.as_mut() else {
        if s.swallow && anything {
            return true;
        }
        s.swallow = false;
        return false;
    };
    let pressed = held & !open.held;
    open.held = held;
    let new_keys: Vec<u8> = keys
        .iter()
        .copied()
        .filter(|k| !open.keys.contains(k))
        .collect();
    open.keys = keys.to_vec();
    let now = Instant::now();
    let mut act = pressed;
    match open.repeat {
        _ if pressed & DIRECTIONS != 0 => {
            let d = pressed & DIRECTIONS;
            open.repeat = Some((d & d.wrapping_neg(), now + REPEAT_AFTER));
        }
        Some((d, _)) if held & d == 0 => open.repeat = None,
        Some((d, at)) if now >= at => {
            act |= d;
            open.repeat = Some((d, now + REPEAT_EVERY));
        }
        _ => {}
    }
    let shift = keys.iter().any(|&k| matches!(k, 0x10 | 0xA0 | 0xA1));
    // The prompts follow the device in use.
    let device = look::device();
    let moved = device != open.view.device;
    open.view.device = device;
    let changed = act != 0 || !new_keys.is_empty() || moved;
    apply(&mut s, act, &new_keys, shift, changed);
    true
}

/// `act` and the keys `new_keys` pressed on the open dialog: it answers and
/// closes, or is shown again if `changed`.
fn apply(s: &mut State, act: u32, new_keys: &[u8], shift: bool, changed: bool) {
    let Some(open) = s.open.as_mut() else { return };
    let answer = match &mut open.view.dialog {
        Dialog::Pick { list, naming } => match naming {
            Some(field) => match field_input(field, act, new_keys, shift) {
                Typing::Going => None,
                Typing::Back => {
                    *naming = None;
                    list.cursor = list.new_row();
                    None
                }
                Typing::Done(name) => make(field, &name).map(|p| Answer::Picked(Some(p))),
            },
            None => list_input(list, naming, act),
        },
        Dialog::Text(field) => match field_input(field, act, new_keys, shift) {
            Typing::Going => None,
            Typing::Back => Some(Answer::Typed(None)),
            Typing::Done(text) => Some(Answer::Typed(Some(text))),
        },
    };
    if let Some(answer) = answer {
        s.open = None;
        s.swallow = true;
        s.answer = Some(answer);
        overlay::hide_dialog();
        ANSWERED.notify_all();
    } else if changed {
        show(&open.view);
    }
}

/// What a click on a dialog's picture does, by where it lands.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    /// A row of the picker's list.
    Row(usize),
    /// A key of the dialog's keyboard: its row of [`KEYS`] and its place in it.
    Key(usize, usize),
    /// A prompt: the actions it stands for.
    Act(u32),
}

/// What the picture last painted has to click, in points.
static HITS: Mutex<Vec<(egui::Rect, Hit)>> = Mutex::new(Vec::new());

/// A click on the output at `fx`, `fy` (fractions of its width and
/// height): true if a dialog is open (a click beside it does nothing to
/// the title either).
pub fn click(fx: f32, fy: f32) -> bool {
    let mut s = state();
    let Some(open) = s.open.as_mut() else {
        return false;
    };
    let Some(at) = overlay::dialog_point(fx, fy) else {
        return true;
    };
    let hit = HITS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .rev()
        .find(|(r, _)| r.contains(at))
        .map(|&(_, h)| h);
    let act = match hit {
        None => return true,
        Some(Hit::Row(n)) => {
            if let Dialog::Pick { list, naming: None } = &mut open.view.dialog {
                list.cursor = n;
            }
            CONFIRM
        }
        Some(Hit::Key(row, i)) => {
            let field = match &mut open.view.dialog {
                Dialog::Pick { naming, .. } => naming.as_mut(),
                Dialog::Text(field) => Some(field),
            };
            if let Some(field) = field {
                field.row = row;
                field.column = start_of(row, i);
            }
            CONFIRM
        }
        Some(Hit::Act(act)) => act,
    };
    apply(&mut s, act, &[], false, true);
    true
}

/// A turn of the mouse's wheel by `delta` (120 a notch, up positive): scrolls
/// the picker's list. True if a dialog is open.
pub fn wheel(delta: i32) -> bool {
    let mut s = state();
    let Some(open) = s.open.as_mut() else {
        return false;
    };
    if let Dialog::Pick { list, naming: None } = &mut open.view.dialog {
        list.scroll_by(-(delta as f32) / 120.0 * draw::STEP);
        show(&open.view);
    }
    true
}

/// The list's share: moves the cursor, picks a profile, starts naming a new
/// one or turns the switch. The answer, if the picker is done.
fn list_input(list: &mut List, naming: &mut Option<Field>, act: u32) -> Option<Answer> {
    if act & BACK != 0 {
        return Some(Answer::Picked(None));
    }
    if act & CONFIRM != 0 {
        if let Some(row) = list.rows.get(list.cursor) {
            let profile = row.profile.clone();
            if let Some(data) = profiles::folder()
                && let Err(e) = profiles::use_profile(data, profile.xuid)
            {
                tracing::warn!(
                    "profile picker: {} not kept as in use: {e:#}",
                    profile.gamertag
                );
            }
            return Some(Answer::Picked(Some(profile)));
        }
        if list.cursor == list.new_row() {
            let suggested = match profiles::folder().map(profiles::suggest) {
                Some(Ok(name)) => name,
                _ => "Player 2".to_owned(),
            };
            *naming = Some(Field::new(Purpose::Profile, suggested, profiles::NAME_MOST));
        } else if Some(list.cursor) == list.ask_row() {
            list.asks = !list.asks;
            if let Some(data) = profiles::folder()
                && let Err(e) = profiles::set_asks(data, list.asks)
            {
                tracing::warn!("profile picker: the question not kept: {e:#}");
            }
        }
        return None;
    }
    let rows = list.row_count();
    if act & UP != 0 {
        list.cursor = (list.cursor + rows - 1) % rows;
    }
    if act & DOWN != 0 {
        list.cursor = (list.cursor + 1) % rows;
    }
    list.follow();
    None
}

/// Where typing in a box stands after a poll.
#[derive(Debug, PartialEq)]
enum Typing {
    Going,
    /// Backed out.
    Back,
    /// Done, with what is taken.
    Done(String),
}

/// A box's share: types, erases and moves on the dialog's keyboard.
fn field_input(field: &mut Field, act: u32, new_keys: &[u8], shift: bool) -> Typing {
    if act & BACK != 0 {
        return Typing::Back;
    }
    let mut done = act & DONE != 0;
    let mut typed: Vec<Key> = Vec::new();
    for &k in new_keys {
        match k {
            0x0D => done = true,
            0x08 => typed.push(Key::Erase),
            0x20 => typed.push(Key::Space),
            0x30..=0x39 => typed.push(Key::Char(char::from(k))),
            0x60..=0x69 => typed.push(Key::Char(char::from(b'0' + k - 0x60))),
            0x41..=0x5A => {
                let c = char::from(k);
                typed.push(Key::Char(if shift { c } else { c.to_ascii_lowercase() }));
            }
            _ => {}
        }
    }
    // Enter is the keyboard's "done": its CONFIRM types no key.
    let from_keyboard = new_keys.contains(&0x0D);
    if act & CONFIRM != 0 && !from_keyboard {
        match field.key() {
            Key::Char(c) if c.is_ascii_alphabetic() => typed.push(Key::Char(if field.capitals {
                c.to_ascii_uppercase()
            } else {
                c
            })),
            Key::Done => done = true,
            Key::Shift => field.capitals = !field.capitals,
            key => typed.push(key),
        }
    }
    if act & ERASE != 0 {
        typed.push(Key::Erase);
    }
    for key in typed {
        let room = field.text.chars().count() < field.most;
        match key {
            Key::Erase => {
                field.text.pop();
            }
            Key::Space if room && !field.text.is_empty() => field.text.push(' '),
            Key::Char(c) if room => {
                field.text.push(c);
                // After the first letter typed on the dialog's keyboard,
                // small letters, as a name is written.
                if field.text.chars().count() == 1 {
                    field.capitals = false;
                }
            }
            _ => {}
        }
        field.refused = None;
    }
    let row = field.row;
    let (i, _) = key_at(row, field.column);
    if act & LEFT != 0 {
        let i = (i + KEYS[row].len() - 1) % KEYS[row].len();
        field.column = start_of(row, i);
    }
    if act & RIGHT != 0 {
        let i = (i + 1) % KEYS[row].len();
        field.column = start_of(row, i);
    }
    if act & UP != 0 {
        field.row = (field.row + KEYS.len() - 1) % KEYS.len();
    }
    if act & DOWN != 0 {
        field.row = (field.row + 1) % KEYS.len();
    }
    if done {
        Typing::Done(field.taken())
    } else {
        Typing::Going
    }
}

/// Makes the profile named `name` and makes it the one in use; `None`, with
/// why under the name, where it is refused.
fn make(field: &mut Field, name: &str) -> Option<Profile> {
    let Some(data) = profiles::folder() else {
        field.refused = Some(tr("picker.no_data_folder_to_keep_profiles").to_owned());
        return None;
    };
    match profiles::create(data, name) {
        Ok(profile) => {
            if let Err(e) = profiles::use_profile(data, profile.xuid) {
                tracing::warn!(
                    "profile picker: {} not kept as in use: {e:#}",
                    profile.gamertag
                );
            }
            Some(profile)
        }
        Err(e) => {
            field.refused = Some(refusal(&e));
            None
        }
    }
}

/// Why a name was refused, in the player's words.
fn refusal(e: &anyhow::Error) -> String {
    match e.downcast_ref::<Refused>() {
        Some(Refused::Taken(name)) => trf("common.profile_name_taken", &[name]),
        Some(Refused::StartsWithDigit) => tr("common.profile_name_starts_with_a_letter").to_owned(),
        Some(Refused::Unfit) => tr("common.profile_name_rule").to_owned(),
        None => format!("{e:#}"),
    }
}

/// Has the overlay show `view` from the next present on.
fn show(view: &View) {
    let view = view.clone();
    overlay::show_dialog(Arc::new(move |width, height| {
        let (picture, hits) = draw::paint(&view, width, height);
        *HITS.lock().unwrap_or_else(|e| e.into_inner()) = hits;
        picture
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(n: usize) -> List {
        let rows = (0..n)
            .map(|i| Row {
                profile: Profile {
                    xuid: i as u64 + 1,
                    gamertag: format!("Name {i}"),
                },
                saved: String::new(),
            })
            .collect();
        List {
            rows,
            current: 1,
            in_use: "Name 0".to_owned(),
            asks: false,
            cursor: 0,
            scroll: 0.0,
        }
    }

    fn naming() -> Field {
        Field::new(Purpose::Profile, "Player 3".to_owned(), profiles::NAME_MOST)
    }

    #[test]
    fn the_keyboard_types_with_shift_for_capitals() {
        let mut f = naming();
        // Shift held, then b, then a without shift, then 7 and backspace.
        field_input(&mut f, 0, &[0x42], true);
        field_input(&mut f, 0, &[0x41], false);
        field_input(&mut f, 0, &[0x37], false);
        assert_eq!(f.text, "Ba7");
        field_input(&mut f, 0, &[0x08], false);
        assert_eq!(f.text, "Ba");
    }

    #[test]
    fn the_dialog_s_keyboard_types_a_capital_then_small_letters() {
        let mut f = naming();
        // The cursor starts on Q; A types it, right to W, A again; X erases.
        field_input(&mut f, CONFIRM, &[], false);
        field_input(&mut f, RIGHT, &[], false);
        field_input(&mut f, CONFIRM, &[], false);
        assert_eq!(f.text, "Qw");
        field_input(&mut f, ERASE, &[], false);
        assert_eq!(f.text, "Q");
    }

    #[test]
    fn the_cursor_keeps_its_column_through_the_wide_keys() {
        let mut f = naming();
        // Q's row to L's, then along to L and down to the space bar.
        field_input(&mut f, DOWN, &[], false);
        for _ in 0..8 {
            field_input(&mut f, RIGHT, &[], false);
        }
        assert_eq!(f.key(), Key::Char('l'));
        field_input(&mut f, DOWN, &[], false);
        assert_eq!(f.key(), Key::Space);
        field_input(&mut f, DOWN, &[], false);
        assert_eq!(f.key(), Key::Done);
        // Up from Done comes back to where it was.
        field_input(&mut f, UP, &[], false);
        field_input(&mut f, UP, &[], false);
        assert_eq!(f.key(), Key::Char('l'));
        // Right of L is the erase key; right again, round to A.
        field_input(&mut f, RIGHT, &[], false);
        assert_eq!(f.key(), Key::Erase);
        field_input(&mut f, RIGHT, &[], false);
        assert_eq!(f.key(), Key::Char('a'));
    }

    #[test]
    fn enter_is_done_and_types_no_key() {
        let mut f = naming();
        field_input(&mut f, 0, &[0x5A], true);
        // Enter arrives as CONFIRM too; it must not type the key under the
        // cursor.
        let typing = field_input(&mut f, CONFIRM, &[0x0D], false);
        assert_eq!(typing, Typing::Done("Z".to_owned()));
        assert_eq!(f.text, "Z");
    }

    #[test]
    fn nothing_typed_takes_the_placeholder() {
        let mut f = naming();
        assert_eq!(
            field_input(&mut f, DONE, &[], false),
            Typing::Done("Player 3".to_owned())
        );
    }

    #[test]
    fn a_name_stops_at_its_most_characters() {
        let mut f = naming();
        for _ in 0..20 {
            field_input(&mut f, 0, &[0x41], false);
            field_input(&mut f, 0, &[], false);
        }
        assert_eq!(f.text.len(), profiles::NAME_MOST);
    }

    #[test]
    fn back_leaves_the_box() {
        let mut f = naming();
        assert_eq!(field_input(&mut f, BACK, &[], false), Typing::Back);
    }

    #[test]
    fn the_list_goes_round_its_rows_and_the_switch_is_one_of_them() {
        let mut l = list(2);
        let mut naming = None;
        // Two profiles, "New profile" and the switch.
        for at in [1, 2, 3, 0] {
            list_input(&mut l, &mut naming, DOWN);
            assert_eq!(l.cursor, at);
        }
        let mut one = list(1);
        list_input(&mut one, &mut naming, DOWN);
        list_input(&mut one, &mut naming, DOWN);
        assert_eq!(one.cursor, 0, "with one profile there is no switch");
        // "New profile" opens the box with a name suggested.
        l.cursor = l.new_row();
        assert!(list_input(&mut l, &mut naming, CONFIRM).is_none());
        assert!(naming.is_some());
        assert!(matches!(
            list_input(&mut l, &mut None, BACK),
            Some(Answer::Picked(None))
        ));
    }

    #[test]
    fn a_long_list_scrolls_with_the_cursor() {
        let mut l = list(12);
        let mut naming = None;
        for _ in 0..9 {
            list_input(&mut l, &mut naming, DOWN);
        }
        let room = draw::list_room(12);
        let top = draw::row_top(9);
        assert!(l.scroll > 0.0);
        assert!(top >= l.scroll && top + draw::ROW <= l.scroll + room + 0.5);
        // Round to the top.
        for _ in 9..l.row_count() {
            list_input(&mut l, &mut naming, DOWN);
        }
        assert_eq!(l.cursor, 0);
        assert_eq!(l.scroll, 0.0);
        l.scroll_by(10_000.0);
        assert!((l.scroll - (draw::list_height(12) - room)).abs() < 0.5);
    }

    #[test]
    fn a_refusal_is_said_in_the_player_s_words() {
        tempo_theme::text::set(tempo_theme::text::Language::En);
        let taken = anyhow::Error::from(Refused::Taken("Ana".to_owned()));
        assert!(refusal(&taken).contains("Ana"));
        let digit = anyhow::Error::from(Refused::StartsWithDigit);
        assert_eq!(
            refusal(&digit),
            tr("common.profile_name_starts_with_a_letter")
        );
    }

    /// The share of a picture's pixels that are not the background.
    fn drawn(picture: &tempo_gpu::overlay::Picture) -> f64 {
        let [r, g, b, _] = tempo_theme::colour::GROUND.to_array();
        picture.pixels.iter().filter(|&&p| p != [r, g, b]).count() as f64
            / picture.pixels.len() as f64
    }

    fn views() -> Vec<View> {
        let pad = Device::Pad(look::Marks::Xbox);
        let mut named = naming();
        named.text = "Rafa".to_owned();
        let text = Field::new(
            Purpose::Text {
                title: "Photo name".to_owned(),
                about: "Who opens the album sees this name.".to_owned(),
            },
            "Photo 12".to_owned(),
            24,
        );
        vec![
            View {
                dialog: Dialog::Pick {
                    list: list(4),
                    naming: None,
                },
                device: Device::Keys,
            },
            View {
                dialog: Dialog::Pick {
                    list: list(12),
                    naming: None,
                },
                device: pad,
            },
            View {
                dialog: Dialog::Pick {
                    list: list(4),
                    naming: Some(named),
                },
                device: pad,
            },
            View {
                dialog: Dialog::Text(text),
                device: Device::Keys,
            },
        ]
    }

    #[test]
    fn every_painting_draws_at_the_output_s_scale() {
        for view in views() {
            // One painting is all an output size gets: the first at a new
            // scale must draw too.
            let (two, _) = draw::paint(&view, 3840, 2160);
            let (one, hits) = draw::paint(&view, 1920, 1080);
            assert_eq!((two.width, two.height), (2 * one.width, 2 * one.height));
            assert!(drawn(&one) > 0.02, "{:.4} of the pixels drawn", drawn(&one));
            assert!(!hits.is_empty());
        }
    }

    #[test]
    fn a_picture_larger_than_the_output_is_cut_to_it() {
        for view in views() {
            let (small, _) = draw::paint(&view, 320, 200);
            assert!(small.width <= 320 && small.height <= 200);
        }
    }

    /// The dialogs in the language of `TEMPO_LANGUAGE`, written to `target/menu-samples` to be
    /// looked at: `cargo test -p tempo-hle picker_samples -- --ignored`.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn picker_samples() {
        if let Some(language) = std::env::var(tempo_theme::text::VARIABLE)
            .ok()
            .and_then(|code| tempo_theme::text::Language::from_code(&code))
        {
            tempo_theme::text::set(language);
        }
        let to = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/menu-samples");
        std::fs::create_dir_all(&to).expect("the folder");
        let write = |view: &View, name: &str, (w, h): (u32, u32)| {
            let (picture, _) = draw::paint(view, w, h);
            let mut ppm = format!("P6 {} {} 255\n", picture.width, picture.height).into_bytes();
            ppm.extend(picture.pixels.iter().flatten());
            std::fs::write(to.join(format!("picker-{name}.ppm")), ppm).expect("the picture");
        };
        let names = [
            "Player", "Marina", "Téo", "Dona Lu", "Rafa", "Player 2", "Player 3", "Iuri", "Sofia",
            "Visita", "Caio", "Noah",
        ];
        let saved = [
            trf(
                "common.last_save",
                &[&trf("common.on_saturday_at", &[&"16:05"])],
            ),
            trf(
                "common.last_save",
                &[&trf("common.yesterday_at", &[&"21:40"])],
            ),
            trf("common.last_save", &[&trf("common.today_at", &[&"09:12"])]),
            tr("common.no_saves_yet").to_owned(),
        ];
        let list = |n: usize, cursor: usize| List {
            rows: names[..n]
                .iter()
                .enumerate()
                .map(|(i, name)| Row {
                    profile: Profile {
                        xuid: i as u64 + 1,
                        gamertag: (*name).to_owned(),
                    },
                    saved: saved[i % saved.len()].clone(),
                })
                .collect(),
            current: 2,
            in_use: "Marina".to_owned(),
            asks: false,
            cursor,
            scroll: 0.0,
        };
        let pad = Device::Pad(look::Marks::Xbox);
        let pick = |list: List, naming: Option<Field>, device| View {
            dialog: Dialog::Pick { list, naming },
            device,
        };
        write(&pick(list(1, 0), None, pad), "one", (1920, 1080));
        write(&pick(list(4, 1), None, pad), "four", (1920, 1080));
        let mut asks = list(4, 5);
        asks.asks = true;
        write(&pick(asks, None, Device::Keys), "four-asks", (1920, 1080));
        let mut twelve = list(12, 6);
        twelve.follow();
        write(&pick(twelve.clone(), None, pad), "twelve", (1920, 1080));
        write(&pick(list(4, 1), None, pad), "four-720", (1280, 720));
        write(&pick(twelve, None, pad), "twelve-1440", (3440, 1440));
        let mut named = naming();
        named.text = "Rafa".to_owned();
        named.capitals = false;
        write(
            &pick(list(4, 4), Some(named.clone()), pad),
            "new-pad",
            (1920, 1080),
        );
        write(
            &pick(list(4, 4), Some(named.clone()), Device::Keys),
            "new-keys",
            (1920, 1080),
        );
        named.text = "Marina".to_owned();
        named.refused = Some(trf("common.profile_name_taken", &[&"Marina"]));
        write(
            &pick(list(4, 4), Some(named), Device::Keys),
            "new-taken",
            (1920, 1080),
        );
        write(
            &pick(list(4, 4), Some(naming()), pad),
            "new-empty",
            (1920, 1080),
        );
        let mut text = Field::new(
            Purpose::Text {
                title: "Photo name".to_owned(),
                about: "Who opens the album sees this name.".to_owned(),
            },
            "Photo 12".to_owned(),
            24,
        );
        text.text = "Pier".to_owned();
        text.capitals = false;
        let view = View {
            dialog: Dialog::Text(text),
            device: pad,
        };
        write(&view, "text", (1920, 1080));
    }
}
