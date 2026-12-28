//! The launcher's pages, and the pieces of the look they share: cards,
//! headings, tabs, the switch, links, a toolbar's chips and rows across the whole width.

pub mod benchmark;
pub mod components;
pub mod folders;
pub mod import;
pub mod logs;
pub mod mods;
pub mod options;
pub mod play;
pub mod presets;
pub mod profiles;
pub mod settings;
pub mod shaders;
pub mod system;
pub mod textures;
pub mod updates;
pub mod welcome;

use eframe::egui;
use egui::{RichText, Stroke};
use tempo_theme::{colour, controls};

/// Between the window's sides and a page's content.
pub const SIDE: f32 = 28.0;

/// A card: a surface with a line around it, its content `add`s.
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(colour::PANEL)
        .stroke(Stroke::new(1.0_f32, colour::LINE))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::same(20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A card's heading.
pub fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(tempo_theme::semibold(16.0))
            .color(colour::IVORY),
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

/// A page's name in a row of them, `height` high: the one shown in ivory on an amber line, the
/// others dim until the pointer is on them. With `marked`, a dot after it: something there waits
/// for the player. True when it was pressed.
pub fn tab(ui: &mut egui::Ui, label: &str, shown: bool, height: f32, marked: bool) -> bool {
    // (as wide at either weight, so that choosing one moves none)
    let size = 15.0;
    let plain = egui::FontId::proportional(size);
    let strong = tempo_theme::semibold(size);
    let width = text_width(ui, label, plain.clone()).max(text_width(ui, label, strong.clone()));
    let (place, tab) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    tab.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            shown,
            label,
        )
    });
    let (font, ink) = match shown {
        true => (strong, colour::IVORY),
        false if tab.hovered() || tab.has_focus() => (plain, colour::IVORY),
        false => (plain, colour::DIM),
    };
    let painter = ui.painter();
    painter.text(
        place.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        ink,
    );
    if marked {
        // (in the room between two names, so that it moves none)
        let dot = place.right_center() + egui::vec2(8.0, -6.0);
        painter.circle_filled(dot, 3.5, colour::AMBER);
    }
    if shown {
        let line = place.with_min_y(place.bottom() - 2.0);
        painter.rect_filled(line, 0.0, colour::AMBER);
    }
    if tab.has_focus() {
        let around = place.shrink2(egui::vec2(-6.0, 6.0));
        let line = Stroke::new(2.0_f32, colour::IVORY);
        painter.rect_stroke(around, 4.0, line, egui::StrokeKind::Inside);
    }
    if tab.hovered() && !shown {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    tab.clicked()
}

/// Tabs over a line. `shown` is the index of the one shown, `marked` that of one where something
/// waits for the player. Those the width has no room for start another row.
pub fn tabs(ui: &mut egui::Ui, shown: &mut usize, labels: &[&str], marked: Option<usize>) {
    let row = ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(24.0, 0.0);
        for (i, label) in labels.iter().enumerate() {
            if tab(ui, label, *shown == i, 38.0, marked == Some(i)) {
                *shown = i;
            }
        }
    });
    let under = row.response.rect;
    ui.painter().hline(
        under.left()..=under.left() + ui.available_width(),
        under.bottom(),
        Stroke::new(1.0_f32, colour::LINE),
    );
}

/// The switch, the one control for what is on or off: ivory where it is on by default, amber
/// where the player has turned it (`default` is how it stands by itself). True when it was
/// pressed (`on` is then the new state).
pub fn switch(ui: &mut egui::Ui, on: &mut bool, default: bool, label: &str) -> bool {
    let (rect, rail) = ui.allocate_exact_size(controls::SWITCH, egui::Sense::click());
    rail.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, label)
    });
    controls::switch(ui.painter(), rect.right_center(), *on, *on != default);
    if rail.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if rail.has_focus() {
        let line = Stroke::new(2.0_f32, colour::IVORY);
        ui.painter()
            .rect_stroke(rect.expand(2.0), 13.0, line, egui::StrokeKind::Outside);
    }
    if rail.clicked() {
        *on = !*on;
    }
    rail.clicked()
}

/// Words that do something or lead somewhere: underlined, the line brighter under the pointer.
pub fn link(ui: &mut egui::Ui, text: &str, size: f32) -> egui::Response {
    let room = ui.available_width().max(1.0);
    let words = controls::cut(
        ui.painter(),
        text,
        egui::FontId::proportional(size),
        colour::IVORY,
        room,
    );
    let (place, link) =
        ui.allocate_exact_size(words.size() + egui::vec2(0.0, 3.0), egui::Sense::click());
    link.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, ui.is_enabled(), text));
    let line = if link.hovered() || link.has_focus() {
        colour::IVORY
    } else {
        colour::LINE_STRONG
    };
    ui.painter().galley(place.min, words, colour::IVORY);
    ui.painter().hline(
        place.x_range(),
        place.bottom() - 1.0,
        Stroke::new(if link.has_focus() { 2.0_f32 } else { 1.0 }, line),
    );
    if link.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    link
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

/// Text to be read, `size` points in `ink`, that wraps at the width there is.
pub fn prose(ui: &mut egui::Ui, text: &str, size: f32, ink: egui::Color32) {
    let text = RichText::new(text).size(size).color(ink);
    let text = text.line_height(Some(line_height(size)));
    ui.add(egui::Label::new(text).wrap());
}

fn line_height(size: f32) -> f32 {
    (size * 1.4).round()
}

/// How high [`prose`] is with `text` in the width there is.
pub fn prose_height(ui: &egui::Ui, text: &str, size: f32) -> f32 {
    let (font, width) = (egui::FontId::proportional(size), ui.available_width());
    let text = ui
        .painter()
        .layout(text.to_owned(), font, colour::DIM, width);
    text.rows.len() as f32 * line_height(size)
}

/// Text in the dim colour that wraps at the width there is.
pub fn dim(ui: &mut egui::Ui, text: &str) {
    prose(ui, text, 14.5, colour::DIM);
}

/// A row `height` points high across the whole width; `add` lays its cells out left to right.
pub fn row<R>(ui: &mut egui::Ui, height: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let mut cells = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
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
