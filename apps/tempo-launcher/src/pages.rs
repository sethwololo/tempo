//! The launcher's pages, and the pieces of the look they share: cards,
//! captions, tabs, the switch, a toolbar's chips and rows across the whole width.

pub mod components;
pub mod logs;
pub mod mods;
pub mod play;
pub mod profiles;
pub mod settings;
pub mod shaders;
pub mod system;
pub mod updates;

use eframe::egui;
use egui::{RichText, Stroke};
use tempo_game::settings::{Setting, shown_in};
use tempo_theme::colour;
use tempo_theme::text::{tr, tr_or, trf};

/// A choice's text as the controls show it, in the language in use: a name as it is written,
/// a word in the language.
pub fn choice(text: &str) -> String {
    shown_in(text, tr_or)
}

/// What an option's default is, as said under its name: `Default: <value>`, or `Default` alone
/// for a field of the game's whose own value is not known.
pub fn default_said(s: &Setting) -> String {
    match s.default_value() {
        Some(value) => trf("common.default_value", &[&choice(value)]),
        None => tr("common.default").to_owned(),
    }
}

/// A card: a surface with a line around it, its content `add`s.
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(colour::SURFACE)
        .stroke(Stroke::new(1.0_f32, colour::LINE))
        .corner_radius(tempo_theme::RADIUS)
        .inner_margin(egui::Margin::same(20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A card's caption: small capitals, spaced.
pub fn caption(ui: &mut egui::Ui, text: &str, tone: egui::Color32) {
    ui.label(
        RichText::new(text.to_uppercase())
            .font(tempo_theme::semibold(11.5))
            .extra_letter_spacing(1.2)
            .color(tone),
    );
}

/// A page's title, and what it is for under it.
pub fn title(ui: &mut egui::Ui, text: &str, about: &str) {
    ui.heading(RichText::new(text).color(colour::IVORY));
    if !about.is_empty() {
        ui.label(RichText::new(about).color(colour::DIM));
    }
    ui.add_space(12.0);
}

/// Tabs, as the game's menu has them: the one shown on ivory, the others
/// outlined. `shown` is the index of the one shown. Those the width has no room for start
/// another row.
pub fn tabs(ui: &mut egui::Ui, shown: &mut usize, labels: &[&str]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
        for (i, label) in labels.iter().enumerate() {
            let on = *shown == i;
            let text = RichText::new(*label).font(tempo_theme::semibold(14.0));
            let button = if on {
                egui::Button::new(text.color(colour::BLACK))
                    .fill(colour::IVORY)
                    .stroke(Stroke::new(1.0_f32, colour::IVORY))
            } else {
                egui::Button::new(text.color(colour::TEXT))
                    .fill(egui::Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0_f32, colour::LINE_STRONG))
            };
            if ui.add(button.min_size(egui::vec2(0.0, 30.0))).clicked() {
                *shown = i;
            }
        }
    });
}

/// The switch, the one control for what is on or off: a rail with a knob, amber when on, and
/// "On" or "Off" written beside it. True when it was pressed (`on` is then the new state).
pub fn switch(ui: &mut egui::Ui, on: &mut bool) -> bool {
    const SIZE: egui::Vec2 = egui::vec2(38.0, 20.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (rect, rail) = ui.allocate_exact_size(SIZE, egui::Sense::click());
        let said = if *on {
            tr("common.on")
        } else {
            tr("common.off")
        };
        rail.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, said)
        });
        if ui.is_rect_visible(rect) {
            let at = ui.ctx().animate_bool_responsive(rail.id, *on);
            let (fill, knob) = if *on {
                (colour::AMBER, colour::BLACK)
            } else {
                (colour::LINE_STRONG, colour::TEXT)
            };
            let radius = rect.height() / 2.0;
            ui.painter().rect_filled(rect, radius, fill);
            let x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), at);
            ui.painter()
                .circle_filled(egui::pos2(x, rect.center().y), radius - 3.5, knob);
        }
        let tone = if *on { colour::AMBER } else { colour::DIM };
        let word = ui.add(
            egui::Label::new(
                RichText::new(said)
                    .font(tempo_theme::semibold(13.5))
                    .color(tone),
            )
            .selectable(false)
            .sense(egui::Sense::click()),
        );
        if rail.hovered() || word.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let pressed = rail.clicked() || word.clicked();
        if pressed {
            *on = !*on;
        }
        pressed
    })
    .inner
}

/// A chip of a toolbar that shows or hides something of a view (a kind of log line, its
/// following of the last line): lit in `tone` when on, outlined when off. What is on or off for
/// the game or the launcher is a [`switch`].
pub fn filter(ui: &mut egui::Ui, on: &mut bool, label: &str, tone: egui::Color32) -> bool {
    let text = RichText::new(label).size(13.5);
    let button = if *on {
        egui::Button::new(text.color(tone))
            .fill(colour::RAISED)
            .stroke(Stroke::new(1.0_f32, tone))
    } else {
        egui::Button::new(text.color(colour::DIM))
            .fill(egui::Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0_f32, colour::LINE))
    };
    let clicked = ui.add(button.min_size(egui::vec2(0.0, 26.0))).clicked();
    if clicked {
        *on = !*on;
    }
    clicked
}

/// How wide a button with `text` is: the text in the buttons' font, and their padding.
pub fn button_width(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    text_width(ui, text, font) + 2.0 * ui.spacing().button_padding.x
}

/// How wide `text` is on one line in `font`.
pub fn text_width(ui: &egui::Ui, text: &str, font: egui::FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), font, colour::TEXT)
        .size()
        .x
}

/// How many rows things of these widths take, `gap` apart, in a wrapped row `room` wide: one
/// that does not fit in what is left of a row starts the next.
pub fn rows(widths: &[f32], gap: f32, room: f32) -> usize {
    let mut rows = 1;
    let mut used = 0.0;
    for width in widths {
        if used > 0.0 && used + gap + width > room {
            rows += 1;
            used = 0.0;
        }
        used += if used > 0.0 { gap + width } else { *width };
    }
    rows
}

/// In a wrapped row, the gap that puts what comes next, `need` wide in all, at the row's right
/// end: on this row where it has the room, else on the next (and from the left there, where even
/// a whole row is too narrow for it).
pub fn trailing(ui: &mut egui::Ui, need: f32) {
    let gap = ui.spacing().item_spacing.x;
    if ui.available_size_before_wrap().x < need + gap {
        ui.end_row();
    }
    let room = ui.available_size_before_wrap().x - need - 1.0;
    if room > 0.0 {
        ui.add_space(room);
    }
}

/// A line of text in the dim colour that wraps at the width there is.
pub fn dim(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(colour::DIM)).wrap());
}

/// A row `height` points high across the whole width, every other one
/// (`n` odd) on a stripe; `add` lays its cells out left to right.
pub fn row<R>(ui: &mut egui::Ui, n: usize, height: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    if n % 2 == 1 {
        ui.painter()
            .rect_filled(rect, tempo_theme::RADIUS, colour::SURFACE);
    }
    let inner = rect.shrink2(egui::vec2(10.0, 0.0));
    let mut cells = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    add(&mut cells)
}

/// A cell of a [`row`], `width` points wide whatever it holds.
pub fn cell<R>(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let height = ui.available_height();
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(width);
            add(ui)
        },
    )
    .inner
}

#[cfg(test)]
mod tests {
    use super::rows;

    #[test]
    fn a_wrapped_row_starts_another_where_the_next_thing_does_not_fit() {
        // Three buttons and the gaps between them: 100 + 8 + 100 + 8 + 100.
        assert_eq!(rows(&[100.0, 100.0, 100.0], 8.0, 316.0), 1);
        assert_eq!(rows(&[100.0, 100.0, 100.0], 8.0, 315.0), 2);
        assert_eq!(rows(&[100.0, 100.0, 100.0], 8.0, 207.0), 3);
        // One wider than the row still takes a row of its own, and nothing takes one.
        assert_eq!(rows(&[400.0, 100.0], 8.0, 300.0), 2);
        assert_eq!(rows(&[], 8.0, 300.0), 1);
    }
}
