//! Profiles: the players the title can see (`tempo_core::profiles`), each
//! with its saves, which are kept under its XUID. A profile can be made,
//! renamed (its saves stay its own) or removed (its saves stay on disk, and
//! its XUID is never given again); the default can be neither.

use std::path::Path;

use eframe::egui;
use egui::RichText;
use tempo_core::profiles::{self, Profile};
use tempo_theme::colour;

use crate::App;
use crate::pages::title;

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

/// The cards' least width, and the gap between them.
const CARD_LEAST: f32 = 250.0;
const GAP: f32 = 16.0;

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let Ok(data) = app.data.clone() else { return };
    title(
        ui,
        "Profiles",
        "Each profile is a player of its own, with its own saves. The game starts with the one selected; its account picker (Y at its prompt) switches between them while it runs.",
    );
    let saves = app.title_folder().map(|t| t.join("saves"));
    let mut changed = false;
    let profiles = app.profiles.clone();
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            let width = ui.available_width();
            let columns = (((width + GAP) / (CARD_LEAST + GAP)).floor() as usize).max(1);
            let card_width = (width - GAP * (columns - 1) as f32) / columns as f32;
            // The profiles, then the card that makes one.
            let count = profiles.len() + 1;
            for first in (0..count).step_by(columns) {
                // A row's cards are as tall as its tallest one's content,
                // as the last frame measured it (each one's own height
                // would leave them ragged).
                let id = egui::Id::new(("profiles-row", first, columns));
                let tallest: f32 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(0.0);
                let mut measured = 0.0_f32;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    for i in first..(first + columns).min(count) {
                        let down = egui::Layout::top_down(egui::Align::Min);
                        ui.allocate_ui_with_layout(egui::vec2(card_width, 0.0), down, |ui| {
                            ui.set_width(card_width);
                            let content = match profiles.get(i) {
                                Some(p) => profile(
                                    app,
                                    ui,
                                    &data,
                                    &saves,
                                    p,
                                    i == 0,
                                    tallest,
                                    &mut changed,
                                ),
                                None => new_profile(app, ui, &data, tallest, &mut changed),
                            };
                            measured = measured.max(content);
                        });
                    }
                });
                if (measured - tallest).abs() > 0.5 {
                    ui.ctx().data_mut(|d| d.insert_temp(id, measured));
                    ui.ctx().request_repaint();
                }
                ui.add_space(GAP);
            }
        });
    if let Some(p) = app.profiles_page.removing.clone() {
        remove(app, ui.ctx(), &data, &p, &saves, &mut changed);
    }
    if changed {
        app.reload_profiles();
    }
}

/// A profile's card: its initial and name, whether the game starts with
/// it, its XUID and saves, and its buttons; at least `tallest` high inside.
/// Its content's own height.
#[expect(clippy::too_many_arguments)]
fn profile(
    app: &mut App,
    ui: &mut egui::Ui,
    data: &Path,
    saves: &Option<std::path::PathBuf>,
    p: &Profile,
    default: bool,
    tallest: f32,
    changed: &mut bool,
) -> f32 {
    let selected = match &app.choices.profile {
        Some(name) => p.gamertag.eq_ignore_ascii_case(name),
        None => default,
    };
    let edge = if selected {
        colour::AMBER
    } else {
        colour::LINE
    };
    egui::Frame::new()
        .fill(colour::SURFACE)
        .stroke(egui::Stroke::new(1.0_f32, edge))
        .corner_radius(tempo_theme::RADIUS)
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let content = ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    initial(ui, &p.gamertag, selected);
                    ui.vertical(|ui| {
                        name(&mut app.profiles_page, ui, data, p, changed);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if selected {
                                badge(ui, "Selected", colour::AMBER)
                                    .on_hover_text("The game starts with this profile.");
                            }
                            if default {
                                badge(ui, "Default", colour::DIM).on_hover_text(
                                    "The first profile: it can be neither renamed nor removed.",
                                );
                            }
                        });
                    });
                });
                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!("{:016X}", p.xuid))
                        .monospace()
                        .size(12.0)
                        .color(colour::DIM),
                )
                .on_hover_text("Its XUID: the folder its saves are kept in.");
                match saves {
                    Some(saves) => {
                        let folder = saves.join(format!("{:016X}", p.xuid));
                        match size(&folder) {
                            0 => {
                                ui.label(RichText::new("No saves yet").color(colour::DIM));
                            }
                            bytes => {
                                let link = ui
                                    .link(format!("Saves · {}", megabytes(bytes)))
                                    .on_hover_text(folder.display().to_string());
                                if link.clicked() {
                                    crate::open_folder(&folder);
                                }
                            }
                        }
                    }
                    None => {
                        ui.label(
                            RichText::new("Choose the game to see its saves").color(colour::DIM),
                        );
                    }
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if !selected && ui.button("Select").clicked() {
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
            });
            ui.set_min_height(tallest);
            content.response.rect.height()
        })
        .inner
}

/// The card that makes a profile: a name (the next free one if none is
/// typed) and its button; at least `tallest` high inside. Its content's
/// own height.
fn new_profile(
    app: &mut App,
    ui: &mut egui::Ui,
    data: &Path,
    tallest: f32,
    changed: &mut bool,
) -> f32 {
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0_f32, colour::LINE_STRONG))
        .corner_radius(tempo_theme::RADIUS)
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let content = ui.vertical(|ui| {
                let page = &mut app.profiles_page;
                ui.label(
                    RichText::new("New profile")
                        .font(tempo_theme::semibold(16.0))
                        .color(colour::IVORY),
                );
                ui.label(RichText::new("A player of its own, with no saves.").color(colour::DIM));
                ui.add_space(8.0);
                let hint = profiles::suggest(data).unwrap_or_default();
                let field = ui.add(
                    egui::TextEdit::singleline(&mut page.new_name)
                        .hint_text(&hint)
                        .char_limit(15)
                        .desired_width(ui.available_width())
                        .margin(egui::Margin::symmetric(8, 5)),
                );
                let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.add_space(6.0);
                let make = egui::Button::new(
                    RichText::new("Make it")
                        .font(tempo_theme::semibold(14.0))
                        .color(colour::BLACK),
                )
                .fill(colour::AMBER);
                if ui.add(make).clicked() || entered {
                    let name = if page.new_name.trim().is_empty() {
                        hint
                    } else {
                        page.new_name.clone()
                    };
                    match profiles::create(data, &name) {
                        Ok(_) => {
                            page.new_name.clear();
                            page.refused = None;
                            *changed = true;
                        }
                        Err(e) => page.refused = Some(format!("{e:#}")),
                    }
                }
                if let Some(why) = &page.refused {
                    ui.colored_label(colour::ORANGE, why);
                }
            });
            ui.set_min_height(tallest);
            content.response.rect.height()
        })
        .inner
}

/// The name's first letter in a circle, amber for the profile selected.
fn initial(ui: &mut egui::Ui, name: &str, selected: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
    let (fill, text) = if selected {
        (colour::AMBER, colour::BLACK)
    } else {
        (colour::RAISED, colour::IVORY)
    };
    ui.painter().circle_filled(rect.center(), 20.0, fill);
    let letter = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        letter,
        tempo_theme::bold(18.0),
        text,
    );
}

/// A small word in a box of its colour.
fn badge(ui: &mut egui::Ui, text: &str, tone: egui::Color32) -> egui::Response {
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0_f32, tone))
        .corner_radius(tempo_theme::RADIUS)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).color(tone));
        })
        .response
}

/// The profile's name, or the field it is being renamed in.
fn name(page: &mut ProfilesPage, ui: &mut egui::Ui, data: &Path, p: &Profile, changed: &mut bool) {
    let label = |ui: &mut egui::Ui| {
        ui.label(
            RichText::new(&p.gamertag)
                .font(tempo_theme::bold(17.0))
                .color(colour::IVORY),
        );
    };
    let Some((xuid, text)) = &mut page.renaming else {
        label(ui);
        return;
    };
    if *xuid != p.xuid {
        label(ui);
        return;
    }
    let field = ui.add(
        egui::TextEdit::singleline(text)
            .char_limit(15)
            .desired_width(ui.available_width().min(170.0)),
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
