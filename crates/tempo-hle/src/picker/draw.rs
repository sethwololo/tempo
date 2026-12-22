//! The dialogs' pictures, in the settings menu's look and at its scale
//! (`overlay::dialog_scale`): the mark and a heading, the list of profiles
//! with large names (scrolled past the fifth), "New profile" and the switch
//! under it, or the box being typed in with the keyboard a pad types on, and
//! the prompts of the device in use along the foot. Where each part can be
//! pressed is given back with the picture.

use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, StrokeKind, pos2, vec2};
use tempo_gpu::overlay::{self, Picture};
use tempo_theme::controls;
use tempo_theme::text::{key, tr, trf};
use tempo_theme::{bold, colour, semibold};

use super::{BACK, CONFIRM, DONE, Dialog, ERASE, Field, Hit, KEYS, Key, List, Purpose, View};
use crate::look::{self, Button, Device, Hint};

/// The dialog's width on an output 1080 points high, in points.
const WIDTH: f32 = 660.0;
/// The heading's band and the prompts'.
const HEAD: f32 = 80.0;
const PROMPTS: f32 = 56.0;
/// Between the dialog's sides and its content.
const SIDE: f32 = 28.0;
/// Between the dialog's sides and the list's rows.
const LIST_SIDE: f32 = 16.0;
/// A profile's row, and from one row's top to the next one's.
pub(super) const ROW: f32 = 80.0;
pub(super) const STEP: f32 = ROW + 4.0;
/// The list's height when it has more than five profiles: it scrolls.
const LIST_MOST: f32 = 464.0;
/// Above a list that scrolls, under the heading's line.
const LIST_OVER: f32 = 6.0;
/// "New profile"'s row and the switch's, under the list.
const FOOT_ROW: f32 = 62.0;
/// A profile's picture in the list, in the foot, and beside a new name.
const PICTURE: f32 = 54.0;
const FOOT_PICTURE: f32 = 40.0;
const NAME_PICTURE: f32 = 60.0;
/// The box a name is typed in, and the line under it.
const FIELD: f32 = 60.0;
const NOTE: f32 = 24.0;
/// A key of the dialog's keyboard, and between two.
const KEY: f32 = 48.0;
const KEY_GAP: f32 = 6.0;

/// The top of the profile `n`'s row in the list, before scrolling.
pub(super) fn row_top(n: usize) -> f32 {
    n as f32 * STEP
}

/// The height of a list of `n` profiles.
pub(super) fn list_height(n: usize) -> f32 {
    (n as f32 * STEP - (STEP - ROW)).max(0.0)
}

/// How much of a list of `n` profiles is seen at once.
pub(super) fn list_room(n: usize) -> f32 {
    if n > 5 { LIST_MOST } else { list_height(n) }
}

/// The picker's height, in points.
fn list_dialog_height(list: &List) -> f32 {
    let n = list.rows.len();
    let over = if n > 5 { LIST_OVER } else { 0.0 };
    let foot = 10.0 + 1.0 + 10.0 + FOOT_ROW + 12.0;
    let ask = if list.ask_row().is_some() {
        4.0 + FOOT_ROW
    } else {
        0.0
    };
    HEAD + over + list_room(n) + foot + ask + PROMPTS
}

/// The keyboard's height, with the room under it.
fn keyboard_height() -> f32 {
    KEYS.len() as f32 * KEY + (KEYS.len() - 1) as f32 * KEY_GAP + 4.0 + 22.0
}

/// A box's dialog's height, in points, and the lines its text's description takes.
fn field_dialog_height(painter: &egui::Painter, field: &Field, device: Device) -> f32 {
    let about = match &field.purpose {
        Purpose::Profile => 0.0,
        Purpose::Text { about, .. } if about.trim().is_empty() => 0.0,
        Purpose::Text { about, .. } => about_galley(painter, about).size().y + 6.0,
    };
    let note = match field.purpose {
        Purpose::Profile => NOTE + 18.0,
        Purpose::Text { .. } => 0.0,
    };
    let keyboard = if matches!(device, Device::Pad(_)) {
        keyboard_height()
    } else {
        0.0
    };
    HEAD + about + 4.0 + FIELD + 18.0 + note + keyboard + PROMPTS
}

/// A title's description of its text, wrapped to the dialog's width in three lines at most.
fn about_galley(painter: &egui::Painter, about: &str) -> std::sync::Arc<egui::Galley> {
    controls::lines(
        painter,
        about,
        FontId::proportional(16.0),
        colour::TEXT,
        WIDTH - 2.0 * SIDE,
        3,
    )
}

/// The picture of `view` for an output `width` x `height`, scaled as the
/// settings menu is ([`overlay::dialog_scale`]), and what each of its parts presses.
pub(super) fn paint(view: &View, width: u32, height: u32) -> (Picture, Vec<(Rect, Hit)>) {
    let scale = overlay::dialog_scale(height);
    // The height goes by the text's layout: a first pass measures, the second paints.
    let mut tall = 0.0;
    let [r, g, b, _] = colour::GROUND.to_array();
    let _ = overlay::paint(1, 1, scale, [r, g, b], |ui| {
        tall = match &view.dialog {
            Dialog::Pick { list, naming: None } => list_dialog_height(list),
            Dialog::Pick {
                naming: Some(field),
                ..
            }
            | Dialog::Text(field) => field_dialog_height(ui.painter(), field, view.device),
        };
    });
    let (w, h) = (
        ((WIDTH * scale) as u32).min(width).max(1),
        ((tall * scale) as u32).min(height).max(1),
    );
    let mut hits = Vec::new();
    let picture = overlay::paint(w, h, scale, [r, g, b], |ui| {
        hits.clear();
        whole(ui, view, &mut hits);
    });
    (picture, hits)
}

fn whole(ui: &mut egui::Ui, view: &View, hits: &mut Vec<(Rect, Hit)>) {
    let all = ui.max_rect();
    let painter = ui.painter();
    let heading = match &view.dialog {
        Dialog::Pick { naming: None, .. } => tr("common.who_plays").to_owned(),
        Dialog::Pick {
            naming: Some(_), ..
        } => tr("common.new_profile").to_owned(),
        Dialog::Text(Field {
            purpose: Purpose::Text { title, .. },
            ..
        }) if !title.trim().is_empty() => title.clone(),
        Dialog::Text(_) => tr("picker.text").to_owned(),
    };
    let head = Rect::from_min_size(all.min, vec2(all.width(), HEAD));
    let mark = Rect::from_center_size(
        pos2(head.left() + SIDE + 12.5, head.center().y),
        vec2(25.0, 30.0),
    );
    tempo_theme::mark(painter, mark);
    let room = head.right() - SIDE - mark.right() - 13.0;
    let words = controls::cut(painter, &heading, bold(28.0), colour::IVORY, room);
    let at = pos2(mark.right() + 13.0, head.center().y - words.size().y / 2.0);
    painter.galley(at, words, colour::IVORY);
    let prompts = Rect::from_min_max(pos2(all.left(), all.bottom() - PROMPTS), all.max);
    let line = Stroke::new(1.0_f32, colour::LINE);
    painter.hline(prompts.x_range(), prompts.top(), line);
    let between = Rect::from_min_max(head.left_bottom(), prompts.right_top());
    let prompted = match &view.dialog {
        Dialog::Pick { list, naming: None } => list_ui(painter, between, list, hits),
        Dialog::Pick {
            naming: Some(field),
            ..
        }
        | Dialog::Text(field) => field_ui(painter, between, field, view.device, hits),
    };
    let shown: Vec<Hint> = prompted.iter().map(|(h, _)| *h).collect();
    let extents = look::hints(
        painter,
        prompts.left() + SIDE,
        prompts.center().y,
        &shown,
        view.device,
    );
    for (extent, &(_, act)) in extents.into_iter().zip(&prompted) {
        if act != 0 {
            hits.push((extent, Hit::Act(act)));
        }
    }
    // The line around, rounded as the overlay's copy cuts the corners.
    painter.rect_stroke(
        all,
        overlay::RADIUS as f32,
        Stroke::new(1.0_f32, colour::LINE_STRONG),
        StrokeKind::Inside,
    );
    ui.allocate_rect(all, egui::Sense::hover());
}

const MOVE: Hint = Hint {
    pad: &[Button::UpDown],
    keys: &[look::Key::Up, look::Key::Down],
    what: key("common.move"),
};
const GO_BACK: (Hint, u32) = (
    Hint {
        pad: &[Button::B],
        keys: &[look::Key::Named("Esc")],
        what: key("picker.back"),
    },
    BACK,
);

/// A's prompt, saying `what` it does.
const fn confirm(what: &'static str) -> (Hint, u32) {
    (
        Hint {
            pad: &[Button::A],
            keys: &[look::Key::Named("Enter")],
            what,
        },
        CONFIRM,
    )
}

/// The profiles, "New profile" and the switch in `place`; the prompts.
fn list_ui(
    painter: &egui::Painter,
    place: Rect,
    list: &List,
    hits: &mut Vec<(Rect, Hit)>,
) -> Vec<(Hint, u32)> {
    let n = list.rows.len();
    let scrolls = n > 5;
    if scrolls {
        painter.hline(
            place.x_range(),
            place.top(),
            Stroke::new(1.0_f32, colour::LINE),
        );
    }
    let top = place.top() + if scrolls { LIST_OVER } else { 0.0 };
    let shown = Rect::from_min_max(
        pos2(place.left(), top),
        pos2(place.right(), top + list_room(n)),
    );
    let clipped = painter.with_clip_rect(shown.intersect(painter.clip_rect()));
    for (i, row) in list.rows.iter().enumerate() {
        let y = top + row_top(i) - list.scroll;
        let rect = Rect::from_min_max(
            pos2(place.left() + LIST_SIDE, y),
            pos2(place.right() - LIST_SIDE, y + ROW),
        );
        if !rect.intersects(shown) {
            continue;
        }
        hits.push((rect.intersect(shown), Hit::Row(i)));
        let on = list.cursor == i;
        if on {
            look::selected(&clipped, rect);
        }
        let picture = Rect::from_min_size(
            pos2(rect.left() + 14.0, rect.center().y - PICTURE / 2.0),
            vec2(PICTURE, PICTURE),
        );
        controls::initials(
            &clipped,
            picture,
            &tempo_core::profiles::initials(&row.profile.gamertag),
            on,
        );
        let left = picture.right() + 16.0;
        let right = rect.right() - 16.0;
        let name_top = rect.center().y - 27.0;
        let playing = (row.profile.xuid == list.current).then(|| {
            painter.layout_no_wrap(
                tr("picker.playing_now").to_owned(),
                FontId::proportional(16.0),
                colour::DIM,
            )
        });
        let beside = playing.as_ref().map_or(0.0, |p| p.size().x + 12.0);
        let name = controls::cut(
            &clipped,
            &row.profile.gamertag,
            bold(26.0),
            colour::IVORY,
            right - left - beside,
        );
        let name_end = left + name.size().x;
        clipped.galley(pos2(left, name_top), name, colour::IVORY);
        if let Some(playing) = playing {
            // On the name's baseline: Work Sans stands 0.93 of its size above it.
            let at = pos2(name_end + 12.0, name_top + 0.93 * (26.0 - 16.0));
            clipped.galley(at, playing, colour::DIM);
        }
        let saved = controls::cut(
            &clipped,
            &row.saved,
            FontId::proportional(16.0),
            colour::DIM,
            right - left,
        );
        clipped.galley(pos2(left, name_top + 32.0), saved, colour::DIM);
    }
    if scrolls {
        // A thin bar at the list's right: how much of it is seen, and where.
        let whole = list_height(n);
        let rail = Rect::from_min_max(
            pos2(shown.right() - 6.0, shown.top() + 4.0),
            pos2(shown.right() - 3.0, shown.bottom() - 4.0),
        );
        let part = (shown.height() / whole).min(1.0);
        let from = rail.top() + rail.height() * (list.scroll / whole);
        let thumb = Rect::from_min_max(
            pos2(rail.left(), from),
            pos2(rail.right(), from + rail.height() * part),
        );
        painter.rect_filled(thumb, 1.5, colour::LINE_STRONG);
    }
    // The foot: "New profile", and the switch where there is more than one profile.
    let foot = shown.bottom() + 10.0;
    painter.hline(place.x_range(), foot, Stroke::new(1.0_f32, colour::LINE));
    let mut y = foot + 1.0 + 10.0;
    let new = Rect::from_min_max(
        pos2(place.left() + LIST_SIDE, y),
        pos2(place.right() - LIST_SIDE, y + FOOT_ROW),
    );
    hits.push((new, Hit::Row(list.new_row())));
    if list.cursor == list.new_row() {
        look::selected(painter, new);
    }
    let plus = Rect::from_min_size(
        pos2(new.left() + 14.0, new.center().y - FOOT_PICTURE / 2.0),
        vec2(FOOT_PICTURE, FOOT_PICTURE),
    );
    controls::plus(painter, plus, colour::DIM);
    painter.text(
        pos2(plus.right() + 16.0, new.center().y),
        Align2::LEFT_CENTER,
        tr("common.new_profile"),
        semibold(18.0),
        colour::IVORY,
    );
    y += FOOT_ROW + 4.0;
    if let Some(at) = list.ask_row() {
        let ask = Rect::from_min_max(
            pos2(place.left() + LIST_SIDE, y),
            pos2(place.right() - LIST_SIDE, y + FOOT_ROW),
        );
        hits.push((ask, Hit::Row(at)));
        if list.cursor == at {
            look::selected(painter, ask);
        }
        let switch_right = pos2(ask.right() - 16.0, ask.center().y);
        controls::switch(painter, switch_right, list.asks, list.asks);
        let left = ask.left() + 14.0;
        let room = switch_right.x - controls::SWITCH.x - 16.0 - left;
        let label = controls::cut(
            painter,
            tr("common.ask_who_plays"),
            FontId::proportional(18.0),
            colour::TEXT,
            room,
        );
        let sub = if list.asks {
            tr("common.ask_who_plays_on").to_owned()
        } else {
            trf("common.ask_who_plays_off", &[&list.in_use])
        };
        let sub = controls::cut(painter, &sub, FontId::proportional(15.0), colour::DIM, room);
        let top = ask.center().y - (label.size().y + sub.size().y) / 2.0;
        let label_height = label.size().y;
        painter.galley(pos2(left, top), label, colour::TEXT);
        painter.galley(pos2(left, top + label_height), sub, colour::DIM);
    }
    let what = if list.cursor < n {
        key("picker.play")
    } else if list.cursor == list.new_row() {
        key("picker.new_profile")
    } else {
        key("picker.change")
    };
    vec![(MOVE, 0), confirm(what), GO_BACK]
}

/// The box being typed in, its picture or its description, the line under it and, with a
/// pad, the keyboard, in `place`; the prompts.
fn field_ui(
    painter: &egui::Painter,
    place: Rect,
    field: &Field,
    device: Device,
    hits: &mut Vec<(Rect, Hit)>,
) -> Vec<(Hint, u32)> {
    let inner = place.shrink2(vec2(SIDE, 0.0));
    let mut y = place.top();
    if let Purpose::Text { about, .. } = &field.purpose
        && !about.trim().is_empty()
    {
        let about = about_galley(painter, about);
        let high = about.size().y;
        painter.galley(pos2(inner.left(), y), about, colour::TEXT);
        y += high + 6.0;
    }
    y += 4.0;
    let mut left = inner.left();
    if field.purpose == Purpose::Profile {
        let picture = Rect::from_min_size(pos2(left, y), vec2(NAME_PICTURE, NAME_PICTURE));
        let shown = if field.text.trim().is_empty() {
            &field.placeholder
        } else {
            &field.text
        };
        controls::initials(
            painter,
            picture,
            &tempo_core::profiles::initials(shown),
            false,
        );
        left = picture.right() + 18.0;
    }
    let boxed = Rect::from_min_max(pos2(left, y), pos2(inner.right(), y + FIELD));
    let edge = if field.refused.is_some() {
        colour::ERROR
    } else {
        colour::LINE_STRONG
    };
    painter.rect_filled(
        Rect::from_min_max(pos2(boxed.left(), boxed.bottom() - 2.0), boxed.max),
        0.0,
        edge,
    );
    let count = controls::figures(
        painter,
        &trf("common.of", &[&field.text.chars().count(), &field.most]),
        15.0,
        colour::DIM,
    );
    let count_at = pos2(
        boxed.right() - count.size().x,
        boxed.center().y - count.size().y / 2.0,
    );
    let room = count_at.x - 12.0 - boxed.left();
    let (text, ink) = if field.text.is_empty() {
        (field.placeholder.as_str(), colour::DIM)
    } else {
        (field.text.as_str(), colour::IVORY)
    };
    // The end of a long text is the part seen, where the next letter goes.
    let laid = painter.layout_no_wrap(text.to_owned(), bold(30.0), ink);
    let clip = Rect::from_min_max(boxed.min, pos2(boxed.left() + room, boxed.bottom()));
    let start = boxed.left() - (laid.size().x + 4.0 - room).max(0.0);
    let text_top = boxed.center().y - laid.size().y / 2.0;
    let text_wide = laid.size().x;
    painter
        .with_clip_rect(clip.intersect(painter.clip_rect()))
        .galley(pos2(start, text_top), laid, ink);
    painter.galley(count_at, count, colour::DIM);
    // Where the next letter goes.
    let caret = if field.text.is_empty() {
        boxed.left()
    } else {
        (start + text_wide + 2.0).min(clip.right() - 1.0)
    };
    painter.vline(
        caret,
        boxed.center().y - 17.0..=boxed.center().y + 17.0,
        Stroke::new(2.0_f32, colour::AMBER),
    );
    y = boxed.bottom() + 18.0;
    if field.purpose == Purpose::Profile {
        let (said, ink) = match &field.refused {
            Some(why) => (why.as_str(), colour::ERROR),
            None => (tr("common.profile_name_rule"), colour::DIM),
        };
        let said = controls::cut(
            painter,
            said,
            FontId::proportional(16.0),
            ink,
            inner.width(),
        );
        painter.galley(pos2(inner.left(), y), said, ink);
        y += NOTE + 18.0;
    }
    let (done_key, done_hint) = match field.purpose {
        Purpose::Profile => (
            tr("picker.key_create_and_play"),
            key("picker.create_and_play"),
        ),
        Purpose::Text { .. } => (tr("picker.key_done"), key("picker.done")),
    };
    let done = (
        Hint {
            pad: &[Button::Menu],
            keys: &[look::Key::Named("Enter")],
            what: done_hint,
        },
        DONE,
    );
    match device {
        Device::Pad(_) => {
            keyboard(painter, inner, y, field, done_key, hits);
            vec![
                (
                    Hint {
                        pad: &[Button::A],
                        keys: &[],
                        what: key("picker.type"),
                    },
                    0,
                ),
                (
                    Hint {
                        pad: &[Button::X],
                        keys: &[],
                        what: key("picker.erase"),
                    },
                    ERASE,
                ),
                done,
                GO_BACK,
            ]
        }
        Device::Keys => vec![done, GO_BACK],
    }
}

/// The keyboard a pad types on, from `top` across `inner`, its last row the key that is done
/// (`done`).
fn keyboard(
    painter: &egui::Painter,
    inner: Rect,
    top: f32,
    field: &Field,
    done: &str,
    hits: &mut Vec<(Rect, Hit)>,
) {
    let column = (inner.width() - (super::COLUMNS - 1) as f32 * KEY_GAP) / super::COLUMNS as f32;
    let (on_row, on_key) = (field.row, super::key_at(field.row, field.column).0);
    let mut y = top;
    for (r, row) in KEYS.iter().enumerate() {
        if r == KEYS.len() - 1 {
            y += 4.0;
        }
        let mut c = 0;
        for (i, &key) in row.iter().enumerate() {
            let span = key.span();
            let rect = Rect::from_min_size(
                pos2(inner.left() + c as f32 * (column + KEY_GAP), y),
                vec2(span as f32 * column + (span - 1) as f32 * KEY_GAP, KEY),
            );
            c += span;
            hits.push((rect, Hit::Key(r, i)));
            let on = (r, i) == (on_row, on_key);
            if key == Key::Done {
                painter.rect_filled(rect, 4.0, colour::AMBER);
                if on {
                    painter.rect_stroke(
                        rect.shrink(2.0),
                        3.0,
                        Stroke::new(2.0_f32, colour::GROUND),
                        StrokeKind::Inside,
                    );
                }
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    done,
                    bold(18.0),
                    colour::GROUND,
                );
                continue;
            }
            let (fill, edge) = if on {
                (colour::RAISED, Stroke::new(2.0_f32, colour::AMBER))
            } else {
                (colour::PANEL, Stroke::new(1.0_f32, colour::LINE))
            };
            painter.rect(rect, 4.0, fill, edge, StrokeKind::Inside);
            let ink = colour::IVORY;
            match key {
                Key::Char(ch) => {
                    let ch = if field.capitals {
                        ch.to_ascii_uppercase()
                    } else {
                        ch
                    };
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        ch,
                        FontId::proportional(20.0),
                        ink,
                    );
                }
                Key::Shift => {
                    let label = if field.capitals { "abc" } else { "ABC" };
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        label,
                        FontId::proportional(15.0),
                        ink,
                    );
                }
                Key::Erase => erase_mark(painter, rect.center(), ink),
                Key::Space => space_mark(painter, rect.center(), ink),
                Key::Done => {}
            }
        }
        y += KEY + KEY_GAP;
    }
}

/// The erase key's mark: a tag pointing left with a cross in it.
fn erase_mark(painter: &egui::Painter, c: Pos2, ink: Color32) {
    let line = Stroke::new(1.6_f32, ink);
    let (w, h) = (23.0, 15.0);
    let left = c.x - w / 2.0;
    let points = vec![
        pos2(left, c.y),
        pos2(left + 6.5, c.y - h / 2.0),
        pos2(left + w, c.y - h / 2.0),
        pos2(left + w, c.y + h / 2.0),
        pos2(left + 6.5, c.y + h / 2.0),
    ];
    painter.add(egui::Shape::closed_line(points, line));
    let x = c.x + 3.5;
    for d in [-1.0, 1.0] {
        painter.line_segment(
            [pos2(x - 3.5, c.y - 3.5 * d), pos2(x + 3.5, c.y + 3.5 * d)],
            line,
        );
    }
}

/// The space bar's mark: a line with its ends turned up.
fn space_mark(painter: &egui::Painter, c: Pos2, ink: Color32) {
    let line = Stroke::new(1.6_f32, ink);
    let points = vec![
        pos2(c.x - 18.5, c.y - 4.0),
        pos2(c.x - 18.5, c.y + 3.5),
        pos2(c.x + 18.5, c.y + 3.5),
        pos2(c.x + 18.5, c.y - 4.0),
    ];
    painter.add(egui::Shape::line(points, line));
}
