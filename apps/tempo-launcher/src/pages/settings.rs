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
use tempo_game::settings::{Page, SETTINGS, Setting, When, file};

use crate::App;

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    ui.heading("Settings");
    ui.add_space(4.0);
    let Some(folder) = app.title_folder() else {
        ui.weak("Choose the game on the Play page first: its settings are its own.");
        return;
    };
    let path = folder.join("settings.ini");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| file::default_text());
    let mut parsed = file::File::parse(&text);
    if app.game.running() {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "The game is running: what changes here reaches it at its next start. Its own menu (F10) changes these options while it runs.",
        );
    } else {
        ui.weak("Each change is written at once and read at the game's next start. In the game, its menu (F10) shows the same options.");
    }
    ui.add_space(8.0);
    let mut changed = None;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.strong("At the start");
            ui.weak("Options the title takes only as it starts: given to the run, not kept in the file.");
            grid(ui, "launch", |ui| {
                for s in SETTINGS.iter().filter(|s| s.at_launch()) {
                    at_launch(app, ui, s);
                }
            });
            ui.add_space(12.0);
            ui.strong("Picture");
            grid(ui, "picture", |ui| {
                for s in SETTINGS
                    .iter()
                    .filter(|s| s.page == Page::Picture && !s.at_launch())
                {
                    if let Some(value) = row(app, ui, &parsed, s) {
                        changed = Some((s, value));
                    }
                }
            });
            ui.add_space(12.0);
            egui::CollapsingHeader::new("Untested: options the title reads whose effect on this host is not known")
                .show(ui, |ui| {
                    grid(ui, "untested", |ui| {
                        for s in SETTINGS.iter().filter(|s| s.page == Page::Untested) {
                            if let Some(value) = row(app, ui, &parsed, s) {
                                changed = Some((s, value));
                            }
                        }
                    });
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.weak(path.display().to_string());
                if ui.small_button("Open its folder").clicked() {
                    crate::open_folder(&folder);
                }
            });
        });
    if let Some((s, value)) = changed {
        parsed.set(s.key, value, s.page);
        if let Err(e) = write(&path, &parsed.text()) {
            app.note = Some(format!("{}: {e}", path.display()));
        }
    }
}

fn grid(ui: &mut egui::Ui, id: &str, rows: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id)
        .num_columns(3)
        .spacing([16.0, 6.0])
        .striped(true)
        .min_col_width(220.0)
        .show(ui, rows);
}

/// One option of the file: its value as the file has it, and the new
/// value's text if it was changed.
fn row(
    app: &App,
    ui: &mut egui::Ui,
    parsed: &file::File,
    s: &'static Setting,
) -> Option<&'static str> {
    ui.label(s.label).on_hover_text(s.about);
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
    egui::ComboBox::from_id_salt(s.key)
        .selected_text(shown)
        .width(200.0)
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
    marker(app, ui, s);
    ui.end_row();
    new
}

/// One option given at the launch: the title's own, or a choice.
fn at_launch(app: &mut App, ui: &mut egui::Ui, s: &'static Setting) {
    ui.label(s.label).on_hover_text(s.about);
    let current = app.choices.at_launch.get(s.key).cloned();
    egui::ComboBox::from_id_salt(s.key)
        .selected_text(
            current
                .clone()
                .unwrap_or_else(|| "the title's own".to_owned()),
        )
        .width(200.0)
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
    marker(app, ui, s);
    ui.end_row();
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
    ui.horizontal(|ui| {
        match s.when {
            When::Now => {}
            When::Reset => {
                ui.weak("renderer remade")
                    .on_hover_text(file::when(s.when));
            }
            When::Start(_) => {
                ui.colored_label(ui.visuals().warn_fg_color, "needs a restart")
                    .on_hover_text(file::when(s.when));
            }
        }
        let Some(var) = s.env else { return };
        if app.choices.safe_mode && crate::game::SAFE_MODE.iter().any(|(v, _)| *v == var) {
            ui.weak("off in safe mode");
        } else if let Ok(value) = std::env::var(var) {
            ui.colored_label(ui.visuals().warn_fg_color, format!("{var}={value} wins"))
                .on_hover_text("The launcher's environment sets this; the run inherits it, and it wins over the file.");
        }
    });
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    file::write(path, text)
}
