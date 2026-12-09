//! Profiles: the players the title can see (`tempo_core::profiles`), each
//! with its saves, which are kept under its XUID. A profile can be made,
//! renamed (its saves stay its own) or removed (its saves stay on disk, and
//! its XUID is never given again); the default can be neither.

use std::path::Path;

use eframe::egui;
use tempo_core::profiles::{self, Profile};

use crate::App;

#[derive(Default)]
pub struct ProfilesPage {
    /// The name being typed for a new profile.
    new_name: String,
    /// The profile being renamed, and the name being typed.
    renaming: Option<(u64, String)>,
    /// The profile asked to be removed, until it is confirmed.
    removing: Option<Profile>,
    /// What the last change could not do.
    refused: Option<String>,
}

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let Ok(data) = app.data.clone() else { return };
    ui.heading("Profiles");
    ui.add_space(4.0);
    ui.weak("Each profile is a player of its own, with its own saves. The game's account picker (Y at its prompt) switches between them while it runs.");
    ui.add_space(10.0);
    let saves = app.title_folder().map(|t| t.join("saves"));
    let playing = app.choices.profile.clone();
    let mut changed = false;
    egui::Grid::new("profiles")
        .num_columns(4)
        .spacing([18.0, 8.0])
        .striped(true)
        .show(ui, |ui| {
            ui.strong("Name");
            ui.strong("XUID");
            ui.strong("Saves");
            ui.label("");
            ui.end_row();
            for (i, p) in app.profiles.clone().iter().enumerate() {
                let default = i == 0;
                let chosen = match &playing {
                    Some(name) => p.gamertag.eq_ignore_ascii_case(name),
                    None => default,
                };
                name(&mut app.profiles_page, ui, &data, p, default, &mut changed);
                ui.monospace(format!("{:016X}", p.xuid));
                match &saves {
                    Some(saves) => {
                        let folder = saves.join(format!("{:016X}", p.xuid));
                        match size(&folder) {
                            0 => ui.weak("none"),
                            bytes => ui
                                .link(megabytes(bytes))
                                .on_hover_text(folder.display().to_string()),
                        }
                        .clicked()
                        .then(|| crate::open_folder(&folder));
                    }
                    None => {
                        ui.weak("choose the game");
                    }
                }
                ui.horizontal(|ui| {
                    if chosen {
                        ui.label("playing as");
                    } else if ui.button("Play as").clicked() {
                        app.choices.profile = (!default).then(|| p.gamertag.clone());
                    }
                    if !default {
                        if ui.button("Rename").clicked() {
                            app.profiles_page.renaming = Some((p.xuid, p.gamertag.clone()));
                        }
                        if ui.button("Remove").clicked() {
                            app.profiles_page.removing = Some(p.clone());
                        }
                    }
                });
                ui.end_row();
            }
        });
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        let page = &mut app.profiles_page;
        let hint = profiles::suggest(&data).unwrap_or_default();
        let field = ui.add(
            egui::TextEdit::singleline(&mut page.new_name)
                .hint_text(&hint)
                .char_limit(15)
                .desired_width(200.0),
        );
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.button("New profile").clicked() || entered {
            let name = if page.new_name.trim().is_empty() {
                hint
            } else {
                page.new_name.clone()
            };
            match profiles::create(&data, &name) {
                Ok(_) => {
                    page.new_name.clear();
                    page.refused = None;
                    changed = true;
                }
                Err(e) => page.refused = Some(format!("{e:#}")),
            }
        }
    });
    if let Some(why) = &app.profiles_page.refused {
        ui.colored_label(ui.visuals().warn_fg_color, why);
    }
    if let Some(p) = app.profiles_page.removing.clone() {
        remove(app, ui.ctx(), &data, &p, &saves, &mut changed);
    }
    if changed {
        app.reload_profiles();
    }
}

/// The profile's name, or the field it is being renamed in.
fn name(
    page: &mut ProfilesPage,
    ui: &mut egui::Ui,
    data: &Path,
    p: &Profile,
    default: bool,
    changed: &mut bool,
) {
    let Some((xuid, text)) = &mut page.renaming else {
        label(ui, p, default);
        return;
    };
    if *xuid != p.xuid {
        label(ui, p, default);
        return;
    }
    let field = ui.add(
        egui::TextEdit::singleline(text)
            .char_limit(15)
            .desired_width(160.0),
    );
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if enter {
        match profiles::rename(data, p.xuid, text) {
            Ok(_) => {
                page.renaming = None;
                page.refused = None;
                *changed = true;
            }
            Err(e) => page.refused = Some(format!("{e:#}")),
        }
    } else if escape {
        page.renaming = None;
    } else {
        field.request_focus();
    }
}

fn label(ui: &mut egui::Ui, p: &Profile, default: bool) {
    if default {
        ui.label(format!("{} (default)", p.gamertag));
    } else {
        ui.label(&p.gamertag);
    }
}

/// Asks before a profile is removed, saying where its saves stay.
fn remove(
    app: &mut App,
    ctx: &egui::Context,
    data: &Path,
    p: &Profile,
    saves: &Option<std::path::PathBuf>,
    changed: &mut bool,
) {
    let modal = egui::Modal::new(egui::Id::new("remove profile")).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.heading(format!("Remove {}?", p.gamertag));
        ui.add_space(6.0);
        ui.label(
            "It leaves the list. Its saves are not deleted, and no new profile will be given them.",
        );
        if let Some(saves) = saves {
            ui.weak(saves.join(format!("{:016X}", p.xuid)).display().to_string());
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button("Remove").clicked() {
                if let Err(e) = profiles::remove(data, p.xuid) {
                    app.profiles_page.refused = Some(format!("{e:#}"));
                }
                app.profiles_page.removing = None;
                *changed = true;
            }
            if ui.button("Cancel").clicked() {
                app.profiles_page.removing = None;
            }
        });
    });
    if modal.should_close() {
        app.profiles_page.removing = None;
    }
}

/// The bytes of the files under `dir`, 0 if there is none.
fn size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => size(&e.path()),
            _ => e.metadata().map_or(0, |m| m.len()),
        })
        .sum()
}

/// `12.3 MB`, `0.4 MB`.
fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_s_size_counts_its_subfolders() {
        let dir = std::env::temp_dir().join(format!("tempo-launcher-size-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("one"), [0u8; 10]).unwrap();
        std::fs::write(dir.join("a/b/two"), [0u8; 32]).unwrap();
        assert_eq!(size(&dir), 42);
        assert_eq!(size(&dir.join("none")), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
