//! Settings: the layer's settings file for the title chosen
//! (`<data>/<title>/settings.ini`), edited line by line through the code the
//! runtime reads it with (`tempo_game::settings::file`), so its comments
//! stay; and the options the title takes only at its start, which the
//! launcher gives the run in their variables.
//!
//! The runtime reads the file once, at its start: a change made here while
//! the game runs reaches it at the next start, while its own menu (F10)
//! changes most options at once. Each option says which of the two a
//! change in that menu does (`tempo_game::settings::When`).

use std::path::Path;

use eframe::egui;
use egui::RichText;
use tempo_game::settings::{Page, SETTINGS, Setting, When, file};
use tempo_theme::colour;

use crate::App;
use crate::pages::{cell, row, tabs, title};

/// The tabs, in their order: the options read in the title's code (those
/// given at the start first), and those whose effect is not known.
const TABS: [&str; 2] = ["Picture", "Untested"];

/// A row's height, and its cells' shares of its width: the option, its
/// value, and when a change reaches the game.
const ROW: f32 = 36.0;
const SHARES: [f32; 3] = [0.32, 0.40, 0.28];

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let about = if app.game.running() {
        ""
    } else {
        "Each change is written at once and read at the game's next start. In the game, its menu (F10) shows the same options."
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
    tabs(ui, &mut app.settings_tab, &TABS);
    ui.add_space(6.0);
    app.settings_tab = app.settings_tab.min(TABS.len() - 1);
    let about = match app.settings_tab {
        0 => {
            "Options whose effect was read in the title's code, and the layer's own. Those that need a restart are given to the run as it starts, not kept in the file."
        }
        _ => "Options the title reads whose effect on this host is not known.",
    };
    ui.label(RichText::new(about).color(colour::DIM));
    ui.add_space(8.0);
    let mut changed = None;
    let footer = 34.0;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .max_height(ui.available_height() - footer)
        .show(ui, |ui| {
            // On the first tab, the options given at the start come first.
            let mut shown: Vec<&'static Setting> = SETTINGS
                .iter()
                .filter(|s| match app.settings_tab {
                    0 => s.at_launch() || s.page == Page::Picture,
                    _ => s.page == Page::Untested && !s.at_launch(),
                })
                .collect();
            shown.sort_by_key(|s| !s.at_launch());
            for (n, s) in shown.into_iter().enumerate() {
                row(ui, n, ROW, |ui| {
                    if s.at_launch() {
                        at_launch(app, ui, s);
                    } else if let Some(value) = option(app, ui, &parsed, s) {
                        changed = Some((s, value));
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
    });
    if let Some((s, value)) = changed {
        parsed.set(s.key, value, s.page);
        if let Err(e) = write(&path, &parsed.text()) {
            app.note = Some(format!("{}: {e}", path.display()));
        }
    }
}

/// The cells' widths in a row `ui` lays out.
fn widths(ui: &egui::Ui) -> [f32; 3] {
    let gaps = 2.0 * ui.spacing().item_spacing.x;
    let width = ui.available_width() - gaps;
    SHARES.map(|share| (width * share).floor())
}

/// The option's name, its hover saying what it does.
fn name(ui: &mut egui::Ui, width: f32, s: &Setting) {
    cell(ui, width, |ui| {
        ui.add(egui::Label::new(RichText::new(s.label).color(colour::IVORY)).truncate())
            .on_hover_text(s.about);
    });
}

/// One option of the file: its value as the file has it, and the new
/// value's text if it was changed.
fn option(
    app: &App,
    ui: &mut egui::Ui,
    parsed: &file::File,
    s: &'static Setting,
) -> Option<&'static str> {
    let [w_name, w_value, w_when] = widths(ui);
    name(ui, w_name, s);
    let written = parsed
        .entries()
        .filter(|e| e.key == s.key)
        .last()
        .map(|e| e.value.to_owned());
    let pick = written.as_deref().map_or(Some(None), |v| file::pick(s, v));
    let shown = match pick {
        Some(Some(i)) => s.choices[i].text.to_owned(),
        Some(None) => default_text(s),
        None => format!("{} (not a value it takes)", written.unwrap_or_default()),
    };
    let mut new = None;
    cell(ui, w_value, |ui| {
        egui::ComboBox::from_id_salt(s.key)
            .selected_text(shown)
            .width(w_value - 8.0)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(pick == Some(None), default_text(s))
                    .clicked()
                {
                    new = Some("default");
                }
                for (i, c) in s.choices.iter().enumerate() {
                    if ui.selectable_label(pick == Some(Some(i)), c.text).clicked() {
                        new = Some(c.text);
                    }
                }
            });
    });
    cell(ui, w_when, |ui| marker(app, ui, s));
    new
}

/// One option given at the launch: the title's own, or a choice.
fn at_launch(app: &mut App, ui: &mut egui::Ui, s: &'static Setting) {
    let [w_name, w_value, w_when] = widths(ui);
    name(ui, w_name, s);
    let current = app.choices.at_launch.get(s.key).cloned();
    cell(ui, w_value, |ui| {
        egui::ComboBox::from_id_salt(s.key)
            .selected_text(
                current
                    .clone()
                    .unwrap_or_else(|| "the title's own".to_owned()),
            )
            .width(w_value - 8.0)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(current.is_none(), "the title's own")
                    .clicked()
                {
                    app.choices.at_launch.remove(s.key);
                }
                for c in s.choices {
                    let chosen = current
                        .as_deref()
                        .is_some_and(|t| t.eq_ignore_ascii_case(c.text));
                    if ui.selectable_label(chosen, c.text).clicked() {
                        app.choices
                            .at_launch
                            .insert(s.key.to_owned(), c.text.to_owned());
                    }
                }
            });
    });
    cell(ui, w_when, |ui| marker(app, ui, s));
}

/// `default` as the menu says it: the layer's own default, or the title's.
fn default_text(s: &Setting) -> String {
    match s.target.layer_default() {
        Some(ours) => format!("default ({ours})"),
        None => "the title's own".to_owned(),
    }
}

/// When a change reaches the game, and what fixes the option over the
/// file for a run from here.
fn marker(app: &App, ui: &mut egui::Ui, s: &Setting) {
    match s.when {
        When::Now => {}
        When::Reset => {
            ui.label(RichText::new("renderer remade").color(colour::DIM))
                .on_hover_text(file::when(s.when));
        }
        When::Start(_) => {
            ui.colored_label(colour::AMBER, "needs a restart")
                .on_hover_text(file::when(s.when));
        }
    }
    let Some(var) = s.env else { return };
    if app.choices.safe_mode && crate::jobs::SAFE_MODE.iter().any(|(v, _)| *v == var) {
        ui.label(RichText::new("off in safe mode").color(colour::DIM));
    } else if let Ok(value) = std::env::var(var) {
        ui.colored_label(colour::ORANGE, format!("{var}={value} wins"))
            .on_hover_text(
                "The launcher's environment sets this; the run inherits it, and it wins over the file.",
            );
    }
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    file::write(path, text)
}
