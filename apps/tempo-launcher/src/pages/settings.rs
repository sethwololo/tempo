//! Settings: the layer's settings file for the title chosen
//! (`<data>/<title>/settings.ini`), edited line by line through the code the
//! runtime reads it with (`tempo_game::settings::file`), so its comments
//! stay; and the options read only at the start, which the launcher gives
//! the run in their variables.
//!
//! The runtime reads the file once, at its start: a change made here while
//! the game runs reaches it at the next start, while its own menu (F10)
//! changes most options at once. Each option says which of the two a
//! change in that menu does (`tempo_game::settings::When`).
//!
//! The tabs are bandaid's launcher's groups (`tempo_game::settings::Page`),
//! then the title's other graphics fields under Advanced. Each option is
//! shown with the control its values call for ([`Control`]): a row of
//! buttons for a few, a slider for a scale of numbers, a list for the rest.

use std::path::Path;

use eframe::egui;
use egui::{RichText, Stroke};
use tempo_game::settings::{Page, SETTINGS, Setting, When, file};
use tempo_theme::colour;

use crate::App;
use crate::pages::{cell, row, tabs, title};

/// The tabs before Advanced, in their order.
const MAIN: [Page; 5] = [
    Page::Display,
    Page::Upscaling,
    Page::Effects,
    Page::Game,
    Page::Controls,
];

/// A row's height, and its cells' shares of its width: the option and its
/// default, its value, and when a change reaches the game.
const ROW: f32 = 50.0;
const SHARES: [f32; 3] = [0.33, 0.45, 0.22];

/// The most a row of buttons holds: its choices and Default, and their
/// texts' letters in all.
const SEGMENTS: usize = 4;
const SEGMENT_LETTERS: usize = 34;

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let about = if app.game.running() {
        ""
    } else {
        "Each change is saved at once and read at the game's next start. In the game, its menu (F10) shows the same options and changes most of them at once."
    };
    title(ui, "Settings", about);
    let Some(folder) = app.title_folder() else {
        ui.label(
            RichText::new("Choose the game on the Play page first: its settings are its own.")
                .color(colour::DIM),
        );
        return;
    };
    if app.game.running() {
        ui.colored_label(
            colour::AMBER,
            "The game is running: what changes here reaches it at its next start. Its own menu (F10) changes these options while it runs.",
        );
        ui.add_space(8.0);
    }
    let path = folder.join("settings.ini");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| file::default_text());
    let mut parsed = file::File::parse(&text);
    let mut labels: Vec<&str> = MAIN.iter().map(|p| p.name()).collect();
    labels.push("Advanced");
    tabs(ui, &mut app.settings_tab, &labels);
    app.settings_tab = app.settings_tab.min(labels.len() - 1);
    let page = match MAIN.get(app.settings_tab) {
        Some(&page) => page,
        None => {
            let pages: Vec<Page> = Page::ALL.into_iter().filter(|p| p.advanced()).collect();
            let names: Vec<&str> = pages.iter().map(|p| p.name()).collect();
            ui.add_space(8.0);
            subtabs(ui, &mut app.settings_advanced, &names);
            app.settings_advanced = app.settings_advanced.min(pages.len() - 1);
            pages[app.settings_advanced]
        }
    };
    ui.add_space(6.0);
    ui.label(RichText::new(page_about(page)).color(colour::DIM));
    ui.add_space(8.0);
    let mut changed = None;
    let mut reset = None;
    let footer = 34.0;
    egui::ScrollArea::vertical()
        .id_salt(page.section())
        .auto_shrink(false)
        .max_height(ui.available_height() - footer)
        .show(ui, |ui| {
            let shown = SETTINGS.iter().filter(|s| s.page == page);
            for (n, s) in shown.enumerate() {
                let now = current(app, &parsed, s);
                row(ui, n, ROW, |ui| {
                    let [w_name, w_value, w_when] = widths(ui);
                    name(ui, w_name, s);
                    if let Some(to) = cell(ui, w_value, |ui| value(ui, w_value, s, &now)) {
                        changed = Some((s, to));
                    }
                    let back = cell(ui, w_when, |ui| marker(app, ui, s, &now));
                    if back {
                        changed = Some((s, None));
                    }
                });
            }
        });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(path.display().to_string())
                .monospace()
                .color(colour::DIM),
        );
        if ui.small_button("Open its folder").clicked() {
            crate::open_folder(&folder);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            reset = reset_buttons(ui, page);
        });
    });
    if let Some(all) = reset {
        let back = SETTINGS.iter().filter(|s| all || s.page == page);
        for s in back {
            if s.at_launch() {
                app.choices.at_launch.remove(s.key);
            } else if current(app, &parsed, s) != Ok(None) {
                parsed.set(s.key, "default", s.page);
            }
        }
        if let Err(e) = write(&path, &parsed.text()) {
            app.note = Some(format!("{}: {e}", path.display()));
        }
        return;
    }
    let Some((s, to)) = changed else { return };
    if s.at_launch() {
        match to {
            Some(i) => {
                app.choices
                    .at_launch
                    .insert(s.key.to_owned(), s.choices[i].text.to_owned());
            }
            None => {
                app.choices.at_launch.remove(s.key);
            }
        }
        return;
    }
    let text = to.map_or("default", |i| s.choices[i].text);
    parsed.set(s.key, text, s.page);
    if let Err(e) = write(&path, &parsed.text()) {
        app.note = Some(format!("{}: {e}", path.display()));
    }
}

/// The buttons that put options back to their defaults: the tab's, or,
/// asked twice, all of them. `Some(true)` resets all, `Some(false)` the tab.
fn reset_buttons(ui: &mut egui::Ui, page: Page) -> Option<bool> {
    let id = egui::Id::new("settings-reset-all");
    let asked = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    let mut reset = None;
    let all = if asked {
        egui::Button::new(RichText::new("Reset all? Click again").color(colour::AMBER)).small()
    } else {
        egui::Button::new("Reset all to default").small()
    };
    let all = ui
        .add(all)
        .on_hover_text("Every option on every tab back to its default.");
    if all.clicked() {
        if asked {
            reset = Some(true);
        }
        ui.data_mut(|d| d.insert_temp(id, !asked));
    } else if asked && all.clicked_elsewhere() {
        ui.data_mut(|d| d.insert_temp(id, false));
    }
    let tab = format!("Reset {} to default", page.name());
    if ui
        .small_button(tab)
        .on_hover_text("This tab's options back to their defaults.")
        .clicked()
    {
        reset = Some(false);
    }
    reset
}

/// What a tab's options are.
fn page_about(page: Page) -> &'static str {
    match page {
        Page::Display => {
            "The game's output: its size and rate, its window and monitor, HDR, and the HUD on an ultrawide screen."
        }
        Page::Upscaling => {
            "The size the game renders at, its anti-aliasing, the upscaler that brings it to the output, and frame generation."
        }
        Page::Effects => {
            "The finished picture: its brightness and colour, sharpening, and the title's own screen effects."
        }
        Page::Game => "How the game starts, and its view.",
        Page::Controls => "The prompts, the mouse, and PlayStation pads.",
        _ => {
            "Settings the title reads whose effect on this host is not known: each may change the picture, or nothing."
        }
    }
}

/// The second row of tabs, under Advanced: smaller, the one shown in amber.
fn subtabs(ui: &mut egui::Ui, shown: &mut usize, labels: &[&str]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        for (i, label) in labels.iter().enumerate() {
            if segment(ui, label, *shown == i).clicked() {
                *shown = i;
            }
        }
    });
}

/// An option's value as it stands: its choice, `None` at default; `Err`
/// with the text of a value it does not take.
type Current = Result<Option<usize>, String>;

fn current(app: &App, parsed: &file::File, s: &Setting) -> Current {
    if s.at_launch() {
        return match app.choices.at_launch.get(s.key) {
            None => Ok(None),
            Some(text) => s
                .choices
                .iter()
                .position(|c| c.text.eq_ignore_ascii_case(text))
                .map(Some)
                .ok_or_else(|| text.clone()),
        };
    }
    let written = parsed
        .entries()
        .filter(|e| e.key == s.key)
        .last()
        .map(|e| e.value.to_owned());
    match written {
        None => Ok(None),
        Some(text) => file::pick(s, &text).ok_or(text),
    }
}

/// The cells' widths in a row `ui` lays out.
fn widths(ui: &egui::Ui) -> [f32; 3] {
    let gaps = 2.0 * ui.spacing().item_spacing.x;
    let width = ui.available_width() - gaps;
    SHARES.map(|share| (width * share).floor())
}

/// `text` with its first letter a capital.
fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(chars).collect())
}

/// The option's name, its hover saying what it does, and under it what
/// its default is.
fn name(ui: &mut egui::Ui, width: f32, s: &Setting) {
    cell(ui, width, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(egui::Label::new(RichText::new(s.label).color(colour::IVORY)).truncate())
                .on_hover_text(s.about);
            ui.add(
                egui::Label::new(
                    RichText::new(capital(&s.default_text()))
                        .size(12.0)
                        .color(colour::DIM),
                )
                .truncate(),
            )
            .on_hover_text(s.about);
        });
    });
}

/// How an option's value is chosen.
#[derive(Debug, PartialEq)]
enum Control {
    /// A row of buttons, Default first: two to four short choices.
    Segments,
    /// A slider along a scale of numbers, the choices by their numbers'
    /// order (indices into the choices).
    Slider(Vec<usize>),
    /// A list that drops down, Default first.
    List,
}

/// A choice's text as a number: `off` as 0, a sign, a percentage or a
/// fraction read; `None` for a name.
fn number(text: &str) -> Option<f64> {
    let t = text.trim().trim_start_matches('+').trim_end_matches('%');
    if t.eq_ignore_ascii_case("off") {
        return Some(0.0);
    }
    if let Some((a, b)) = t.split_once('/') {
        return Some(a.trim().parse::<f64>().ok()? / b.trim().parse::<f64>().ok()?);
    }
    t.parse().ok()
}

/// The control for `s`'s choices: a slider for five or more numbers (a
/// scale whose steps are many), buttons for up to four short choices (all
/// seen at once), a list for the rest (names too many or too long for a
/// row: sizes, upscalers, colours).
fn control(s: &Setting) -> Control {
    let numbers: Option<Vec<f64>> = s.choices.iter().map(|c| number(c.text)).collect();
    if let Some(numbers) = numbers
        && numbers.len() >= 5
    {
        let mut order: Vec<usize> = (0..numbers.len()).collect();
        order.sort_by(|&a, &b| numbers[a].total_cmp(&numbers[b]));
        return Control::Slider(order);
    }
    // Default has a button of its own unless a choice stands for it.
    let own = if as_default(s).is_some() {
        0
    } else {
        "Default".len()
    };
    let letters = own + s.choices.iter().map(|c| c.text.len()).sum::<usize>();
    if s.choices.len() <= SEGMENTS && letters <= SEGMENT_LETTERS {
        Control::Segments
    } else {
        Control::List
    }
}

/// The choice that `default` gives, where one does: for an option given at
/// the launch, the one that leaves its variable out; else the one whose
/// text (or number) is the default's ([`Setting::default_text`]'s value).
fn default_choice(s: &Setting) -> Option<usize> {
    if let Some(i) = s.choices.iter().position(|c| c.sets == Some("")) {
        return Some(i);
    }
    let text = s
        .target
        .layer_default()
        .or_else(|| tempo_game::settings::title_default(s.key))?;
    let first = text.split_whitespace().next().unwrap_or(text);
    s.choices.iter().position(|c| {
        c.text.eq_ignore_ascii_case(text)
            || number(c.text)
                .zip(number(first))
                .is_some_and(|(a, b)| (a - b).abs() < 1e-6)
    })
}

/// The option's control; the new value if it was changed (`None` for
/// default).
fn value(ui: &mut egui::Ui, width: f32, s: &Setting, now: &Current) -> Option<Option<usize>> {
    // A value the option does not take is shown, and changed, in the list.
    let control = if now.is_err() {
        Control::List
    } else {
        control(s)
    };
    match control {
        Control::Segments => segments(ui, s, now),
        Control::Slider(order) => slider(ui, width, s, now, &order),
        Control::List => list(ui, width, s, now),
    }
}

/// A button of a row of them: lit in amber when it is the one chosen.
fn segment(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    let text = RichText::new(label).size(13.5);
    let button = if on {
        egui::Button::new(text.color(colour::AMBER))
            .fill(colour::RAISED)
            .stroke(Stroke::new(1.0_f32, colour::AMBER))
    } else {
        egui::Button::new(text.color(colour::TEXT))
            .fill(egui::Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0_f32, colour::LINE_STRONG))
    };
    ui.add(button.min_size(egui::vec2(0.0, 26.0)))
}

/// The choice of an option given at the launch that is its default (the
/// one that leaves its variable out): it stands for Default in the
/// controls, which then have no Default of their own.
fn as_default(s: &Setting) -> Option<usize> {
    s.choices.iter().position(|c| c.sets == Some(""))
}

/// `to` as it is kept: the choice that is the default kept as default.
fn kept(s: &Setting, to: Option<usize>) -> Option<usize> {
    to.filter(|&i| Some(i) != as_default(s))
}

/// A choice's text as the controls show it: names and acronyms as they
/// are written, other words with a capital.
fn shown(text: &str) -> String {
    match text {
        "dlss" => "DLSS".to_owned(),
        "dlss-rr" => "DLSS Ray Reconstruction".to_owned(),
        "fsr" => "FSR".to_owned(),
        "dlaa" => "DLAA".to_owned(),
        "mvfg" => "MVFG".to_owned(),
        "dittosr" => "DittoSR".to_owned(),
        "playstation" => "PlayStation".to_owned(),
        "streamline" => "Streamline".to_owned(),
        t if t.len() == 1 => t.to_uppercase(),
        t => capital(t),
    }
}

fn segments(ui: &mut egui::Ui, s: &Setting, now: &Current) -> Option<Option<usize>> {
    let now = now.clone().ok().flatten();
    let stands = as_default(s);
    let mut new = None;
    ui.spacing_mut().item_spacing.x = 4.0;
    if stands.is_none()
        && segment(ui, "Default", now.is_none())
            .on_hover_text(capital(&s.default_text()))
            .clicked()
    {
        new = Some(None);
    }
    for (i, c) in s.choices.iter().enumerate() {
        let lit = now == Some(i) || (now.is_none() && stands == Some(i));
        if segment(ui, &shown(c.text), lit).clicked() {
            new = Some(kept(s, Some(i)));
        }
    }
    new.filter(|&to| to != now)
}

fn slider(
    ui: &mut egui::Ui,
    width: f32,
    s: &Setting,
    now: &Current,
    order: &[usize],
) -> Option<Option<usize>> {
    let now = now.clone().ok().flatten();
    let last = order.len() - 1;
    // At default, the knob stands where the default is, if it is a choice.
    let at = |i: usize| order.iter().position(|&o| o == i);
    let mut place = now
        .or_else(|| default_choice(s))
        .and_then(at)
        .unwrap_or(last / 2);
    let mut new = None;
    ui.spacing_mut().slider_width = (width - 150.0).max(80.0);
    // The rail in the line colour that can be pressed, filled up to the
    // knob in amber when a value is chosen.
    let visuals = ui.visuals_mut();
    visuals.widgets.inactive.bg_fill = colour::LINE_STRONG;
    visuals.selection.bg_fill = if now.is_some() {
        colour::AMBER
    } else {
        colour::DIM
    };
    let moved = ui.add(
        egui::Slider::new(&mut place, 0..=last)
            .show_value(false)
            .trailing_fill(true),
    );
    if moved.changed() {
        new = Some(kept(s, Some(order[place])));
    }
    match now {
        Some(i) => {
            ui.label(RichText::new(shown(s.choices[i].text)).color(colour::IVORY));
        }
        None => {
            ui.label(RichText::new("Default").color(colour::DIM))
                .on_hover_text(capital(&s.default_text()));
        }
    }
    new.filter(|&to| to != now)
}

fn list(ui: &mut egui::Ui, width: f32, s: &Setting, now: &Current) -> Option<Option<usize>> {
    let stands = as_default(s);
    let default = capital(&s.default_text());
    let text_of = |i: usize| {
        if Some(i) == stands {
            format!("{} (default)", shown(s.choices[i].text))
        } else {
            shown(s.choices[i].text)
        }
    };
    let selected = match now {
        Ok(Some(i)) => text_of(*i),
        Ok(None) => stands.map_or_else(|| default.clone(), text_of),
        Err(text) => format!("{text} (not a value it takes)"),
    };
    let chosen = now.clone().ok();
    let mut new = None;
    egui::ComboBox::from_id_salt(s.key)
        .selected_text(selected)
        .width(width - 8.0)
        .show_ui(ui, |ui| {
            if stands.is_none()
                && ui
                    .selectable_label(chosen == Some(None), &default)
                    .clicked()
            {
                new = Some(None);
            }
            for i in 0..s.choices.len() {
                let lit = chosen == Some(Some(i)) || (chosen == Some(None) && stands == Some(i));
                if ui.selectable_label(lit, text_of(i)).clicked() {
                    new = Some(kept(s, Some(i)));
                }
            }
        });
    new.filter(|&to| Some(to) != chosen)
}

/// Whether the option is given only as the game starts, and what fixes it
/// over the file for a run from here. (Where the menu's change waits for
/// the title's frame reset, nothing is said: from here every change waits
/// for the next start alike.) First, when the option is not at its default,
/// a button that puts it back: whether it was pressed.
fn marker(app: &App, ui: &mut egui::Ui, s: &Setting, now: &Current) -> bool {
    let back = *now != Ok(None)
        && ui
            .small_button("Reset")
            .on_hover_text(format!("Back to {}", s.default_text()))
            .clicked();
    if let When::Start(_) = s.when {
        ui.colored_label(colour::SAND, "at the start")
            .on_hover_text(
                "Given to the game as it starts: a change here is taken at the next start.",
            );
    }
    let Some(var) = s.env else { return back };
    if app.choices.safe_mode && crate::jobs::SAFE_MODE.iter().any(|(v, _)| *v == var) {
        ui.label(RichText::new("off in safe mode").color(colour::DIM));
    } else if let Ok(value) = std::env::var(var) {
        ui.colored_label(colour::ORANGE, format!("{var}={value} wins"))
            .on_hover_text(
                "The launcher's environment sets this; the run inherits it, and it wins over the file.",
            );
    }
    back
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    file::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(key: &str) -> &'static Setting {
        SETTINGS.iter().find(|s| s.key == key).unwrap()
    }

    #[test]
    fn scales_of_numbers_are_sliders_and_few_short_choices_buttons() {
        for key in [
            "exposure",
            "gamma",
            "upscaler_sharpening",
            "hud_scale",
            "mouse_sensitivity",
            "vibrance",
            "lod_scale",
        ] {
            assert!(matches!(control(setting(key)), Control::Slider(_)), "{key}");
        }
        for key in ["motion_blur", "reflex", "taa", "lighting_quality", "movies"] {
            assert_eq!(control(setting(key)), Control::Segments, "{key}");
        }
        for key in ["resolution", "upscaler", "upscaler_mode", "ds_lightbar"] {
            assert_eq!(control(setting(key)), Control::List, "{key}");
        }
    }

    #[test]
    fn a_slider_goes_by_the_numbers_order() {
        // 1/1 is listed first but is the largest.
        let Control::Slider(order) = control(setting("scaling_mode")) else {
            panic!("the render scale is a slider");
        };
        assert_eq!(order.first(), Some(&1));
        assert_eq!(order.last(), Some(&0));
    }

    #[test]
    fn the_default_is_a_choice_where_one_says_it() {
        assert_eq!(default_choice(setting("gamma")), Some(15));
        assert_eq!(default_choice(setting("upscaler_sharpening")), Some(0));
        assert_eq!(default_choice(setting("exposure")), Some(6));
        assert_eq!(default_choice(setting("mouse_sensitivity")), Some(4));
        assert_eq!(default_choice(setting("lighting_quality")), None);
    }
}
