//! The profile picker: a dialog over the game where the player picks the
//! profile (`crate::profiles`) a user add with UI gives
//! (`modules::xuser`), or names a new one. Drawn with egui on the
//! processor (`egui_software_backend`) and shown by `tempo_gpu::overlay`.
//!
//! Driven like the settings menu: a pad's d-pad or left stick, A and B, or
//! the keyboard's arrows, Enter and Escape (`modules::gameinput` gives the
//! actions held and the keys down at each of its polls). A new profile's
//! name is typed on the keyboard, or on a keyboard in the dialog with the
//! pad (A types the key the cursor is on, X erases, Start is done). While
//! the picker is open, and until everything is let go after it closes, the
//! title is given no pad or keyboard input.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, vec2};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use tempo_gpu::overlay::{self, Picture};

use tempo_core::profiles::{self, Profile};
use crate::settings::{BACK, CONFIRM, DOWN, LEFT, RIGHT, UP};

/// The picker's own actions, beside the settings menu's bits: a pad's X
/// (erase a character) and Start (done naming).
pub const ERASE: u32 = 0x1000;
pub const DONE: u32 = 0x2000;

const DIRECTIONS: u32 = UP | DOWN | LEFT | RIGHT;
/// A direction held repeats after this, then this often.
const REPEAT_AFTER: Duration = Duration::from_millis(350);
const REPEAT_EVERY: Duration = Duration::from_millis(90);

/// The longest gamertag (`crate::profiles` refuses longer).
const NAME_MOST: usize = 15;

/// The keyboard in the dialog, row by row: a character, or one of the keys
/// below.
const KEYS: [[Key; 10]; 4] = {
    use Key::{Char as C, Done, Erase, Shift, Space};
    [
        [
            C('A'),
            C('B'),
            C('C'),
            C('D'),
            C('E'),
            C('F'),
            C('G'),
            C('H'),
            C('I'),
            C('J'),
        ],
        [
            C('K'),
            C('L'),
            C('M'),
            C('N'),
            C('O'),
            C('P'),
            C('Q'),
            C('R'),
            C('S'),
            C('T'),
        ],
        [
            C('U'),
            C('V'),
            C('W'),
            C('X'),
            C('Y'),
            C('Z'),
            C('0'),
            C('1'),
            C('2'),
            C('3'),
        ],
        [
            C('4'),
            C('5'),
            C('6'),
            C('7'),
            C('8'),
            C('9'),
            Space,
            Erase,
            Shift,
            Done,
        ],
    ]
};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Key {
    Char(char),
    Space,
    Erase,
    /// Between capitals and small letters.
    Shift,
    Done,
}

/// A new profile's name as it is being typed.
#[derive(Clone)]
struct Naming {
    text: String,
    /// The name taken if none is typed.
    suggested: String,
    /// The key the cursor is on: row, column of [`KEYS`].
    key: (usize, usize),
    /// Letters typed with the dialog's keyboard are capitals.
    capitals: bool,
}

/// What an open picker shows.
#[derive(Clone)]
struct View {
    profiles: Vec<Profile>,
    /// The XUID of the user the title has now.
    current: u64,
    /// The row the cursor is on; one past the profiles is "New profile".
    cursor: usize,
    /// While a new profile is being named.
    naming: Option<Naming>,
    /// A line under the rest (a name refused).
    note: Option<String>,
}

struct Open {
    view: View,
    /// What was held at the last poll (all at first, so that nothing held
    /// as the picker opens counts as pressed), and the keys that were down.
    held: u32,
    keys: Vec<u8>,
    repeat: Option<(u32, Instant)>,
}

struct State {
    open: Option<Open>,
    /// What the last picker came to: `Some(None)` if the player backed out.
    answer: Option<Option<Profile>>,
    /// Closed, and the title gets nothing until all is let go.
    swallow: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    open: None,
    answer: None,
    swallow: false,
});
static ANSWERED: Condvar = Condvar::new();

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Shows the picker with the cursor on the profile whose XUID is `current`,
/// and waits until the player picks a profile (`None` if they back out).
/// Called on a thread of ours, never one the title polls input on.
pub fn pick(current: u64) -> Option<Profile> {
    let profiles = match profiles::folder().map(profiles::list) {
        Some(Ok(profiles)) => profiles,
        Some(Err(e)) => {
            tracing::warn!(
                "profile picker: the list could not be read ({e:#}); the default profile only"
            );
            vec![profiles::default_profile()]
        }
        None => vec![profiles::default_profile()],
    };
    let cursor = profiles.iter().position(|p| p.xuid == current).unwrap_or(0);
    let view = View {
        profiles,
        current,
        cursor,
        naming: None,
        note: None,
    };
    let mut s = state();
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
    s.answer.take().flatten()
}

/// The picker's share of a poll of the input: `held`, the actions held now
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
    let answer = if open.view.naming.is_some() {
        name_input(&mut open.view, act, &new_keys, shift)
    } else {
        list_input(&mut open.view, act)
    };
    if let Some(answer) = answer {
        s.open = None;
        s.swallow = true;
        s.answer = Some(answer);
        overlay::hide_dialog();
        ANSWERED.notify_all();
    } else if act != 0 || !new_keys.is_empty() {
        show(&open.view);
    }
    true
}

/// The list's share: moves the cursor, picks a profile or starts naming a
/// new one. The answer, if the picker is done.
fn list_input(view: &mut View, act: u32) -> Option<Option<Profile>> {
    let rows = view.profiles.len() + 1;
    if act & BACK != 0 {
        return Some(None);
    }
    if act & CONFIRM != 0 {
        if let Some(profile) = view.profiles.get(view.cursor) {
            return Some(Some(profile.clone()));
        }
        let suggested = match profiles::folder().map(profiles::suggest) {
            Some(Ok(name)) => name,
            _ => "Player 2".to_owned(),
        };
        view.naming = Some(Naming {
            text: String::new(),
            suggested,
            key: (0, 0),
            capitals: true,
        });
        view.note = None;
        return None;
    }
    if act & UP != 0 {
        view.cursor = (view.cursor + rows - 1) % rows;
    }
    if act & DOWN != 0 {
        view.cursor = (view.cursor + 1) % rows;
    }
    None
}

/// The naming's share: types, erases, moves on the dialog's keyboard, and
/// makes the profile when done. The answer, if the picker is done.
fn name_input(view: &mut View, act: u32, new_keys: &[u8], shift: bool) -> Option<Option<Profile>> {
    let naming = view.naming.as_mut().expect("naming");
    if act & BACK != 0 {
        view.naming = None;
        view.note = None;
        return None;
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
        let (row, column) = naming.key;
        match KEYS[row][column] {
            Key::Char(c) if c.is_ascii_alphabetic() => typed.push(Key::Char(if naming.capitals {
                c
            } else {
                c.to_ascii_lowercase()
            })),
            Key::Done => done = true,
            Key::Shift => naming.capitals = !naming.capitals,
            key => typed.push(key),
        }
    }
    if act & ERASE != 0 {
        typed.push(Key::Erase);
    }
    for key in typed {
        match key {
            Key::Erase => {
                naming.text.pop();
            }
            Key::Space if !naming.text.is_empty() && naming.text.chars().count() < NAME_MOST => {
                naming.text.push(' ')
            }
            Key::Char(c) if naming.text.chars().count() < NAME_MOST => {
                naming.text.push(c);
                // After the first letter typed on the dialog's keyboard,
                // small letters, as a name is written.
                if naming.text.chars().count() == 1 {
                    naming.capitals = false;
                }
            }
            _ => {}
        }
        view.note = None;
    }
    let (rows, columns) = (KEYS.len(), KEYS[0].len());
    let (row, column) = &mut naming.key;
    if act & UP != 0 {
        *row = (*row + rows - 1) % rows;
    }
    if act & DOWN != 0 {
        *row = (*row + 1) % rows;
    }
    if act & LEFT != 0 {
        *column = (*column + columns - 1) % columns;
    }
    if act & RIGHT != 0 {
        *column = (*column + 1) % columns;
    }
    if !done {
        return None;
    }
    let name = if naming.text.trim().is_empty() {
        naming.suggested.clone()
    } else {
        naming.text.trim().to_owned()
    };
    match profiles::folder().map(|data| profiles::create(data, &name)) {
        Some(Ok(profile)) => Some(Some(profile)),
        Some(Err(e)) => {
            view.note = Some(format!("{e:#}"));
            None
        }
        None => {
            view.note = Some("no data folder to keep profiles in".to_owned());
            None
        }
    }
}

/// Has the overlay show `view` from the next present on.
fn show(view: &View) {
    let view = view.clone();
    overlay::show_dialog(Arc::new(move |width, height| paint(&view, width, height)));
}

/// egui's state and the renderer's (its font atlas), kept between
/// paintings.
static PAINTER: Mutex<Option<(egui::Context, EguiSoftwareRender)>> = Mutex::new(None);

const BACKGROUND: Color32 = Color32::from_rgb(16, 18, 24);
const BORDER: Color32 = Color32::from_rgb(58, 74, 102);
const SELECTED: Color32 = Color32::from_rgb(36, 54, 86);
const FIELD: Color32 = Color32::from_rgb(26, 32, 46);
const HEADING: Color32 = Color32::from_rgb(238, 241, 246);
const TEXT: Color32 = Color32::from_rgb(214, 220, 230);
const DIM: Color32 = Color32::from_rgb(128, 138, 152);
const VALUE: Color32 = Color32::from_rgb(146, 210, 255);
const WARN: Color32 = Color32::from_rgb(228, 182, 100);

/// A row's height, in points.
const ROW: f32 = 44.0;
/// Around the content, in points.
const MARGIN: f32 = 28.0;
/// The dialog's width, in points.
const WIDTH: f32 = 560.0;
/// A key of the dialog's keyboard, in points.
const KEY: f32 = 46.0;

/// The dialog's height in points.
fn height_of(view: &View) -> f32 {
    let body = match view.naming {
        Some(_) => ROW + 16.0 + KEYS.len() as f32 * KEY,
        None => (view.profiles.len() + 1) as f32 * ROW,
    };
    2.0 * MARGIN + 40.0 + body + if view.note.is_some() { 30.0 } else { 0.0 } + 44.0
}

/// The picture of `view` for an output `width` x `height`: in points of
/// one pixel each for each 1080 rows of the output, as the settings menu
/// scales.
fn paint(view: &View, width: u32, height: u32) -> Picture {
    let scale = (height / 1080).max(1) as f32;
    let (w, h) = (
        ((WIDTH * scale) as u32).min(width).max(1),
        ((height_of(view) * scale) as u32).min(height).max(1),
    );
    let mut painter = PAINTER.lock().unwrap_or_else(|e| e.into_inner());
    let (ctx, render) = painter.get_or_insert_with(|| {
        (
            egui::Context::default(),
            EguiSoftwareRender::new(ColorFieldOrder::Rgba),
        )
    });
    // The scale goes in with the input, so that this pass draws at it
    // (`Context::set_pixels_per_point` takes effect a pass later, and a
    // pass at a new scale would draw nothing).
    let mut input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            vec2(w as f32 / scale, h as f32 / scale),
        )),
        ..Default::default()
    };
    input
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(scale);
    let out = ctx.run_ui(input, |ui| ui_of(ui, view));
    let primitives = ctx.tessellate(out.shapes, out.pixels_per_point);
    let [r, g, b, _] = BACKGROUND.to_array();
    let mut buffer = vec![[r, g, b, 255]; (w * h) as usize];
    render.render(
        &mut BufferMutRef::new(&mut buffer, w as usize, h as usize),
        &primitives,
        &out.textures_delta,
        out.pixels_per_point,
    );
    Picture {
        width: w,
        height: h,
        pixels: buffer.iter().map(|&[r, g, b, _]| [r, g, b]).collect(),
    }
}

fn ui_of(ui: &mut egui::Ui, view: &View) {
    let whole = ui.max_rect();
    let painter = ui.painter();
    painter.rect(
        whole,
        0.0,
        BACKGROUND,
        Stroke::new(1.0_f32, BORDER),
        egui::StrokeKind::Inside,
    );
    let inner = whole.shrink(MARGIN);
    let heading = if view.naming.is_some() {
        "Name the new profile"
    } else {
        "Choose a profile"
    };
    painter.text(
        Pos2::new(inner.left(), inner.top()),
        Align2::LEFT_TOP,
        heading,
        FontId::proportional(26.0),
        HEADING,
    );
    let mut at = inner.top() + 40.0;
    let footer = match &view.naming {
        Some(naming) => {
            at = naming_ui(painter, inner, at, naming);
            "A  type    X  erase    Start  done    B  back"
        }
        None => {
            at = list_ui(painter, inner, at, view);
            "A  choose        B  back"
        }
    };
    if let Some(note) = &view.note {
        painter.text(
            Pos2::new(inner.left(), at + 4.0),
            Align2::LEFT_TOP,
            note,
            FontId::proportional(16.0),
            WARN,
        );
    }
    painter.text(
        Pos2::new(inner.right(), inner.bottom()),
        Align2::RIGHT_BOTTOM,
        footer,
        FontId::proportional(18.0),
        DIM,
    );
    ui.allocate_rect(whole, Sense::hover());
}

/// The profiles and "New profile", from `at` down; where they end.
fn list_ui(painter: &egui::Painter, inner: Rect, mut at: f32, view: &View) -> f32 {
    let texts = view
        .profiles
        .iter()
        .map(|p| {
            (
                p.gamertag.as_str(),
                if p.xuid == view.current {
                    "playing now"
                } else {
                    ""
                },
            )
        })
        .chain([("+ New profile", "")]);
    for (n, (text, hint)) in texts.enumerate() {
        let rect = Rect::from_min_size(Pos2::new(inner.left(), at), vec2(inner.width(), ROW - 4.0));
        if n == view.cursor {
            painter.rect_filled(rect, 6.0, SELECTED);
        }
        let colour = if n == view.profiles.len() {
            VALUE
        } else {
            TEXT
        };
        painter.text(
            rect.left_center() + vec2(14.0, 0.0),
            Align2::LEFT_CENTER,
            text,
            FontId::proportional(20.0),
            colour,
        );
        if !hint.is_empty() {
            painter.text(
                rect.right_center() - vec2(14.0, 0.0),
                Align2::RIGHT_CENTER,
                hint,
                FontId::proportional(16.0),
                DIM,
            );
        }
        at += ROW;
    }
    at
}

/// The name typed so far and the dialog's keyboard, from `at` down; where
/// they end.
fn naming_ui(painter: &egui::Painter, inner: Rect, mut at: f32, naming: &Naming) -> f32 {
    let field = Rect::from_min_size(Pos2::new(inner.left(), at), vec2(inner.width(), ROW - 4.0));
    painter.rect(
        field,
        6.0,
        FIELD,
        Stroke::new(1.0_f32, BORDER),
        egui::StrokeKind::Inside,
    );
    let (text, colour) = if naming.text.is_empty() {
        (naming.suggested.clone(), DIM)
    } else {
        (format!("{}_", naming.text), HEADING)
    };
    painter.text(
        field.left_center() + vec2(14.0, 0.0),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(22.0),
        colour,
    );
    at += ROW + 16.0;
    let gap = 4.0;
    let key_w = (inner.width() - gap * (KEYS[0].len() - 1) as f32) / KEYS[0].len() as f32;
    for (r, row) in KEYS.iter().enumerate() {
        for (c, key) in row.iter().enumerate() {
            let rect = Rect::from_min_size(
                Pos2::new(inner.left() + c as f32 * (key_w + gap), at),
                vec2(key_w, KEY - gap),
            );
            let on = naming.key == (r, c);
            painter.rect_filled(rect, 5.0, if on { SELECTED } else { FIELD });
            let (label, size) = match *key {
                Key::Char(ch) if ch.is_ascii_alphabetic() && !naming.capitals => {
                    (ch.to_ascii_lowercase().to_string(), 20.0)
                }
                Key::Char(ch) => (ch.to_string(), 20.0),
                Key::Space => ("space".to_owned(), 13.0),
                Key::Erase => ("del".to_owned(), 14.0),
                Key::Shift => (
                    (if naming.capitals { "abc" } else { "ABC" }).to_owned(),
                    13.0,
                ),
                Key::Done => ("OK".to_owned(), 16.0),
            };
            let colour = if matches!(key, Key::Done) {
                VALUE
            } else {
                TEXT
            };
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(size),
                colour,
            );
        }
        at += KEY;
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> View {
        View {
            profiles: vec![
                profiles::default_profile(),
                Profile {
                    xuid: 2,
                    gamertag: "Ana".to_owned(),
                },
            ],
            current: 2,
            cursor: 1,
            naming: None,
            note: None,
        }
    }

    fn naming() -> View {
        View {
            naming: Some(Naming {
                text: String::new(),
                suggested: "Player 3".to_owned(),
                key: (0, 0),
                capitals: true,
            }),
            ..view()
        }
    }

    /// The share of a picture's pixels that are not the background.
    fn drawn(picture: &Picture) -> f64 {
        let [r, g, b, _] = BACKGROUND.to_array();
        picture.pixels.iter().filter(|&&p| p != [r, g, b]).count() as f64
            / picture.pixels.len() as f64
    }

    #[test]
    fn every_painting_draws_at_the_output_s_scale() {
        // One painting is all an output size gets: the first at a new
        // scale must draw too.
        let two = paint(&view(), 3840, 2160);
        let one = paint(&view(), 1920, 1080);
        assert_eq!((two.width, two.height), (2 * one.width, 2 * one.height));
        for picture in [&two, &one, &paint(&naming(), 1920, 1080)] {
            assert!(
                drawn(picture) > 0.02,
                "{:.4} of the pixels drawn",
                drawn(picture)
            );
        }
    }

    #[test]
    fn a_picture_larger_than_the_output_is_cut_to_it() {
        let small = paint(&view(), 320, 200);
        assert!(small.width <= 320 && small.height <= 200);
    }

    fn text_of(view: &View) -> &str {
        &view.naming.as_ref().unwrap().text
    }

    #[test]
    fn the_keyboard_types_with_shift_for_capitals() {
        let mut v = naming();
        // Shift held, then b, then a without shift, then 7 and backspace.
        name_input(&mut v, 0, &[0x42], true);
        name_input(&mut v, 0, &[0x41], false);
        name_input(&mut v, 0, &[0x37], false);
        assert_eq!(text_of(&v), "Ba7");
        name_input(&mut v, 0, &[0x08], false);
        assert_eq!(text_of(&v), "Ba");
    }

    #[test]
    fn the_dialog_s_keyboard_types_a_capital_then_small_letters() {
        let mut v = naming();
        // A on "A", right to "B", A again; X erases.
        name_input(&mut v, CONFIRM, &[], false);
        name_input(&mut v, RIGHT, &[], false);
        name_input(&mut v, CONFIRM, &[], false);
        assert_eq!(text_of(&v), "Ab");
        name_input(&mut v, ERASE, &[], false);
        assert_eq!(text_of(&v), "A");
    }

    #[test]
    fn enter_is_done_and_types_no_key() {
        let mut v = naming();
        name_input(&mut v, 0, &[0x5A], true);
        // Enter arrives as CONFIRM too; it must not type the key under the
        // cursor. With no data folder the profile is refused with a note.
        let answer = name_input(&mut v, CONFIRM, &[0x0D], false);
        assert!(answer.is_none());
        assert_eq!(text_of(&v), "Z");
        assert!(v.note.is_some());
    }

    #[test]
    fn a_name_stops_at_fifteen_characters() {
        let mut v = naming();
        for _ in 0..20 {
            name_input(&mut v, 0, &[0x41], false);
            name_input(&mut v, 0, &[], false);
        }
        assert_eq!(text_of(&v).len(), NAME_MOST);
    }

    #[test]
    fn back_leaves_naming_for_the_list() {
        let mut v = naming();
        assert!(name_input(&mut v, BACK, &[], false).is_none());
        assert!(v.naming.is_none());
    }
}
