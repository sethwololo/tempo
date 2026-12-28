//! The controls an option's value is chosen with, painted alike in the launcher's window and in
//! the menu over the game: a row of buttons, a switch, a slider, a field with a list's value.
//! Each is painted with its right side at a point, and gives back where it can be pressed: the
//! launcher asks egui about those places, the menu keeps them for a click on its picture.
//!
//! One rule for the colour: ivory while an option is at its default, amber once the player has
//! chosen something else.

use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Stroke, StrokeKind};
use egui::{pos2, vec2};

use crate::{colour, semibold};

/// How large the controls are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    /// Their text.
    pub text: f32,
    /// A row of buttons' height.
    pub button: f32,
    /// A field's height.
    pub field: f32,
    /// The least a slider's value takes at its right.
    pub value: f32,
}

/// In a window on the desk.
pub const WINDOW: Size = Size {
    text: 14.0,
    button: 28.0,
    field: 30.0,
    value: 52.0,
};
/// Over the game, seen from further off.
pub const OVER_GAME: Size = Size {
    text: 16.5,
    button: 32.0,
    field: 34.0,
    value: 60.0,
};

const RADIUS: f32 = 4.0;
/// Beside a button's text.
const BESIDE: f32 = 11.0;
/// A switch's size.
pub const SWITCH: egui::Vec2 = vec2(40.0, 22.0);
const RAIL: f32 = 180.0;
/// Between a slider's rail and its value.
const TO_VALUE: f32 = 14.0;
/// The end of a field its arrow stands in.
pub const ARROW: f32 = 28.0;

/// How a row of buttons stands. The default is of one with nothing chosen.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stands<'a> {
    /// The one chosen.
    pub on: Option<usize>,
    /// Whether that is the player's.
    pub changed: bool,
    /// By its place, whether each cannot be chosen here; shorter where the last ones can.
    pub lacking: &'a [bool],
    /// The one in use where the chosen one cannot be.
    pub instead: Option<usize>,
}

/// The ink of what is there and cannot be chosen.
fn faint() -> Color32 {
    colour::DIM.gamma_multiply(0.5)
}

/// The colour of a value: whether it is the player's.
pub fn tone(changed: bool) -> Color32 {
    if changed {
        colour::AMBER
    } else {
        colour::IVORY
    }
}

/// Each button's width: its text's at either weight, so that choosing one moves none.
fn widths(painter: &Painter, size: Size, labels: &[String]) -> Vec<f32> {
    let wide = |label: &String, font: FontId| {
        painter
            .layout_no_wrap(label.clone(), font, colour::TEXT)
            .size()
            .x
    };
    labels
        .iter()
        .map(|l| {
            let text = wide(l, FontId::proportional(size.text)).max(wide(l, semibold(size.text)));
            (text + 2.0 * BESIDE).ceil()
        })
        .collect()
}

/// The room a row of buttons takes across.
pub fn segments_width(painter: &Painter, size: Size, labels: &[String]) -> f32 {
    let n = labels.len().max(1) as f32;
    widths(painter, size, labels).iter().sum::<f32>() + (n - 1.0) + 2.0
}

/// A row of buttons in one border, its right side's middle at `right`: the one chosen filled. One
/// that cannot be chosen is faint; chosen earlier, it has a line around it, and the one in use
/// instead a plainer fill. Each button's place.
pub fn segments(
    painter: &Painter,
    size: Size,
    right: Pos2,
    labels: &[String],
    stands: Stands,
    pointer: Option<Pos2>,
) -> Vec<Rect> {
    let widths = widths(painter, size, labels);
    let whole = widths.iter().sum::<f32>() + (labels.len() as f32 - 1.0) + 2.0;
    let group = Rect::from_min_size(
        pos2(right.x - whole, right.y - size.button / 2.0 - 1.0),
        vec2(whole, size.button + 2.0),
    );
    painter.rect(
        group,
        RADIUS,
        colour::GROUND,
        Stroke::new(1.0_f32, colour::LINE),
        StrokeKind::Inside,
    );
    let last = labels.len().saturating_sub(1);
    let mut x = group.left() + 1.0;
    let mut places = Vec::with_capacity(labels.len());
    for (i, (label, width)) in labels.iter().zip(widths).enumerate() {
        let button = Rect::from_min_size(pos2(x, group.top() + 1.0), vec2(width, size.button));
        let on = stands.on == Some(i);
        let lacking = stands.lacking.get(i).is_some_and(|&l| l);
        let round = |outer: bool| if outer { RADIUS as u8 - 1 } else { 0 };
        let corners = CornerRadius {
            nw: round(i == 0),
            sw: round(i == 0),
            ne: round(i == last),
            se: round(i == last),
        };
        if on && lacking {
            let line = Stroke::new(1.0_f32, tone(stands.changed));
            painter.rect_stroke(button, corners, line, StrokeKind::Inside);
        } else if on {
            painter.rect_filled(button, corners, tone(stands.changed));
        } else if stands.instead == Some(i) {
            painter.rect_filled(button, corners, colour::LINE_STRONG);
        }
        let plain = FontId::proportional(size.text);
        let (font, ink) = match (on, lacking) {
            (true, true) => (plain, tone(stands.changed)),
            (true, false) => (semibold(size.text), colour::GROUND),
            (false, true) => (plain, faint()),
            _ if stands.instead == Some(i) => (semibold(size.text), colour::IVORY),
            _ if pointer.is_some_and(|p| button.contains(p)) => (plain, colour::IVORY),
            _ => (plain, colour::DIM),
        };
        painter.text(button.center(), Align2::CENTER_CENTER, label, font, ink);
        x += width;
        if i != last {
            painter.vline(
                x + 0.5,
                button.y_range(),
                Stroke::new(1.0_f32, colour::LINE),
            );
            x += 1.0;
        }
        places.push(button);
    }
    places
}

/// A switch, its right side's middle at `right`. Its place.
pub fn switch(painter: &Painter, right: Pos2, on: bool, changed: bool) -> Rect {
    let colours = match (on, changed) {
        (true, _) => (tone(changed), tone(changed), colour::GROUND),
        (false, true) => (colour::GROUND, colour::AMBER, colour::AMBER),
        (false, false) => (colour::GROUND, colour::LINE_STRONG, colour::DIM),
    };
    switch_of(painter, right, on, colours)
}

/// A switch that cannot be turned on: faint, and a line alone where it was turned on earlier all
/// the same. Its place.
pub fn switch_lacking(painter: &Painter, right: Pos2, on: bool, changed: bool) -> Rect {
    let colours = match on {
        true => (colour::GROUND, tone(changed), tone(changed)),
        false => (colour::GROUND, colour::LINE, faint()),
    };
    switch_of(painter, right, on, colours)
}

/// A switch of the colours of its ground, its edge and its dot.
fn switch_of(
    painter: &Painter,
    right: Pos2,
    on: bool,
    (ground, edge, dot): (Color32, Color32, Color32),
) -> Rect {
    let place = Rect::from_min_size(pos2(right.x - SWITCH.x, right.y - SWITCH.y / 2.0), SWITCH);
    let round = SWITCH.y / 2.0;
    painter.rect(
        place,
        round,
        ground,
        Stroke::new(1.0_f32, edge),
        StrokeKind::Inside,
    );
    let x = if on {
        place.right() - round
    } else {
        place.left() + round
    };
    painter.circle_filled(pos2(x, place.center().y), 7.0, dot);
    place
}

/// A slider of `stops` values and the one it is `at`, its value written at the right, whose
/// middle is `right`; a tick stands where the default is, where that is one of the stops. The
/// rail's place, a little higher than it is painted: a press goes to the nearest stop
/// ([`stop_at`]).
pub fn slider(
    painter: &Painter,
    size: Size,
    right: Pos2,
    (stops, at, default): (usize, Option<usize>, Option<usize>),
    value: &str,
    changed: bool,
) -> Rect {
    let ink = tone(changed);
    let text = painter.layout_no_wrap(value.to_owned(), FontId::monospace(size.text), ink);
    let room = text.size().x.max(size.value).ceil();
    painter.galley(
        pos2(right.x - text.size().x, right.y - text.size().y / 2.0),
        text,
        ink,
    );
    let end = right.x - room - TO_VALUE;
    let rail = Rect::from_min_max(pos2(end - RAIL, right.y - 2.0), pos2(end, right.y + 2.0));
    let x = |stop: usize| {
        rail.left() + rail.width() * stop as f32 / stops.saturating_sub(1).max(1) as f32
    };
    painter.rect_filled(rail, 2.0, colour::LINE_STRONG);
    if let Some(d) = default {
        painter.rect_filled(
            Rect::from_center_size(pos2(x(d), right.y), vec2(2.0, 16.0)),
            0.0,
            colour::LINE_STRONG,
        );
    }
    if let Some(at) = at {
        painter.rect_filled(
            Rect::from_min_max(rail.min, pos2(x(at), rail.bottom())),
            2.0,
            ink,
        );
        painter.circle_filled(pos2(x(at), right.y), 6.0, ink);
    }
    rail.expand2(vec2(6.0, 10.0))
}

/// The room a slider takes across, whatever its value's text.
pub fn slider_width(size: Size) -> f32 {
    RAIL + TO_VALUE + size.value + 6.0
}

/// The stop of a slider's `stops` nearest to a press at `x` on the place [`slider`] gave.
pub fn stop_at(place: Rect, stops: usize, x: f32) -> usize {
    let rail = place.shrink2(vec2(6.0, 0.0));
    let part = ((x - rail.left()) / rail.width().max(1.0)).clamp(0.0, 1.0);
    (part * stops.saturating_sub(1) as f32).round() as usize
}

/// What stands at a field's ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ends {
    /// Nothing: the field is a button.
    None,
    /// A list opens under it.
    Opens,
    /// The value before and the one after are a press away: whether there is one at each side.
    Steps(bool, bool),
}

/// The width of a field for any of `texts`, between bounds.
pub fn field_width<'a>(
    painter: &Painter,
    size: Size,
    texts: impl IntoIterator<Item = &'a str>,
    ends: Ends,
) -> f32 {
    let widest = texts
        .into_iter()
        .map(|t| {
            painter
                .layout_no_wrap(t.to_owned(), FontId::proportional(size.text), colour::TEXT)
                .size()
                .x
        })
        .fold(0.0, f32::max);
    let around = match ends {
        Ends::None => 2.0 * BESIDE,
        Ends::Opens => BESIDE + ARROW,
        Ends::Steps(..) => 2.0 * ARROW,
    };
    (widest + around).ceil().clamp(120.0, 340.0)
}

/// A field `width` wide holding `text`, its right side's middle at `right`. Its place; its
/// arrows stand in its last [`ARROW`] points at either end.
pub fn field(
    painter: &Painter,
    size: Size,
    right: Pos2,
    width: f32,
    text: &str,
    changed: bool,
    ends: Ends,
) -> Rect {
    let place = Rect::from_min_size(
        pos2(right.x - width, right.y - size.field / 2.0),
        vec2(width, size.field),
    );
    painter.rect(
        place,
        RADIUS,
        colour::GROUND,
        Stroke::new(1.0_f32, colour::LINE),
        StrokeKind::Inside,
    );
    let font = FontId::proportional(size.text);
    let middle = place.center().y;
    match ends {
        Ends::None => {
            painter.with_clip_rect(place.shrink2(vec2(4.0, 0.0))).text(
                place.center(),
                Align2::CENTER_CENTER,
                text,
                font,
                tone(changed),
            );
        }
        Ends::Opens => {
            let room = Rect::from_min_max(
                pos2(place.left() + BESIDE, place.top()),
                pos2(place.right() - ARROW, place.bottom()),
            );
            painter.with_clip_rect(room).text(
                pos2(room.left(), middle),
                Align2::LEFT_CENTER,
                text,
                font,
                tone(changed),
            );
            chevron(
                painter,
                pos2(place.right() - ARROW / 2.0, middle + 1.0),
                vec2(0.0, 1.0),
                colour::DIM,
            );
        }
        Ends::Steps(before, after) => {
            let room = place.shrink2(vec2(ARROW, 0.0));
            painter.with_clip_rect(room).text(
                room.center(),
                Align2::CENTER_CENTER,
                text,
                font,
                tone(changed),
            );
            for (x, d, there) in [
                (place.left() + ARROW / 2.0, -1.0, before),
                (place.right() - ARROW / 2.0, 1.0, after),
            ] {
                let ink = if there { colour::DIM } else { colour::LINE };
                chevron(painter, pos2(x, middle), vec2(d, 0.0), ink);
            }
        }
    }
    place
}

/// A profile's picture while it has none, filling `place` (a square): its initials in ivory on a
/// raised square with a strong line around it, or on the ground where the square stands on a
/// raised row (`on_raised`), so that it stays apart from it.
pub fn initials(painter: &Painter, place: Rect, initials: &str, on_raised: bool) {
    let fill = if on_raised {
        colour::GROUND
    } else {
        colour::RAISED
    };
    painter.rect(
        place,
        RADIUS,
        fill,
        Stroke::new(1.0_f32, colour::LINE_STRONG),
        StrokeKind::Inside,
    );
    let size = (place.height() * 0.42).round();
    painter.text(
        place.center(),
        Align2::CENTER_CENTER,
        initials,
        crate::bold(size),
        colour::IVORY,
    );
}

/// The square beside "New profile", as large as a profile's picture: a plus in a square of line.
pub fn plus(painter: &Painter, place: Rect, ink: Color32) {
    painter.rect_stroke(
        place,
        RADIUS,
        Stroke::new(1.0_f32, colour::LINE_STRONG),
        StrokeKind::Inside,
    );
    let arm = (place.width() * 0.19).round();
    let line = Stroke::new(1.4_f32, ink);
    let c = place.center();
    painter.hline(c.x - arm..=c.x + arm, c.y, line);
    painter.vline(c.x, c.y - arm..=c.y + arm, line);
}

/// Two strokes that meet at a point, facing along `d` (a unit vector) around `at`.
pub fn chevron(painter: &Painter, at: Pos2, d: egui::Vec2, ink: Color32) {
    const REACH: f32 = 4.0;
    let across = vec2(-d.y, d.x) * REACH;
    let tip = at + d * (REACH / 2.0);
    let back = at - d * (REACH / 2.0);
    painter.add(egui::Shape::line(
        vec![back - across, tip, back + across],
        Stroke::new(1.8_f32, ink),
    ));
}

/// `text` on one line, `size` points in `ink`: its figures in Nordwand Mono, its words in Work
/// Sans (a count, `4 of 15`).
pub fn figures(
    painter: &Painter,
    text: &str,
    size: f32,
    ink: Color32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let digit = first.is_ascii_digit();
        let end = rest
            .find(|c: char| c.is_ascii_digit() != digit)
            .unwrap_or(rest.len());
        let font = if digit {
            FontId::monospace(size)
        } else {
            FontId::proportional(size)
        };
        job.append(&rest[..end], 0.0, egui::TextFormat::simple(font, ink));
        rest = &rest[end..];
    }
    painter.layout_job(job)
}

/// A line's words cut to `width` with an ellipsis, laid out in `font` and `ink`.
pub fn cut(
    painter: &Painter,
    text: &str,
    font: FontId,
    ink: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    lines(painter, text, font, ink, width, 1)
}

/// `text` wrapped to `width` in at most `rows` lines, the last ending in an ellipsis where more
/// of it is left.
pub fn lines(
    painter: &Painter,
    text: &str,
    font: FontId,
    ink: Color32,
    width: f32,
    rows: usize,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, ink, width.max(1.0));
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = rows == 1;
    job.wrap.overflow_character = Some('\u{2026}');
    painter.layout_job(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_on_a_rail_goes_to_the_nearest_stop() {
        let place = Rect::from_min_size(pos2(94.0, 0.0), vec2(192.0, 24.0));
        // The rail runs from 100 to 280; five stops stand 45 apart.
        assert_eq!(stop_at(place, 5, 100.0), 0);
        assert_eq!(stop_at(place, 5, 121.0), 0);
        assert_eq!(stop_at(place, 5, 123.0), 1);
        assert_eq!(stop_at(place, 5, 280.0), 4);
        assert_eq!(stop_at(place, 5, 500.0), 4);
        assert_eq!(stop_at(place, 1, 200.0), 0);
    }

    #[test]
    fn a_control_ends_at_its_right_and_its_places_are_inside_it() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts());
        let mut seen = false;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter();
            let right = pos2(600.0, 100.0);
            let labels: Vec<String> = ["Low", "Medium", "High", "Ultra"].map(str::to_owned).into();
            let stands = Stands {
                on: Some(1),
                changed: true,
                lacking: &[false, true],
                instead: Some(2),
            };
            for size in [WINDOW, OVER_GAME] {
                let places = segments(painter, size, right, &labels, stands, None);
                assert_eq!(places.len(), 4);
                assert_eq!(places[3].right(), right.x - 1.0);
                let whole = segments_width(painter, size, &labels);
                assert_eq!(places[0].left(), right.x - whole + 1.0);
                assert!(places.windows(2).all(|w| w[0].right() < w[1].left()));
                let rail = slider(painter, size, right, (5, Some(2), Some(1)), "1.5", false);
                assert!(rail.right() < right.x - size.value);
                assert!(right.x - rail.left() <= slider_width(size) + 6.0);
                let ends = Ends::Steps(true, false);
                let width = field_width(painter, size, ["Ultra performance"], ends);
                let place = field(painter, size, right, width, "Balanced", false, ends);
                assert_eq!(place.right(), right.x);
            }
            assert_eq!(switch(painter, right, true, false).right(), right.x);
            seen = true;
        });
        assert!(seen);
    }
}
