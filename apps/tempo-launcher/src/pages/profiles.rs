//! Profiles: the players the title can see (`tempo_core::profiles`), each
//! with its saves, which are kept under its XUID. A profile can be made,
//! renamed (its saves stay its own) or removed (its saves stay on disk, and
//! its XUID is never given again); the default can be neither.

use std::path::Path;

use eframe::egui;
use egui::RichText;
use tempo_core::profiles::{self, Profile};
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};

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
    if ui.link(format!("\u{2039} {}", tr("common.play"))).clicked() {
        app.page = crate::Page::Play;
    }
    ui.add_space(6.0);
    title(
        ui,
        tr("common.profiles"),
        tr("launcher.profiles.each_profile_is_a_player_of"),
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
                // A row's cards are as tall as its tallest: each one's
                // background is painted under its content once the row is
                // laid out, at the row's height.
                let mut cards = Vec::new();
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    for i in first..(first + columns).min(count) {
                        let under = ui.painter().add(egui::Shape::Noop);
                        let down = egui::Layout::top_down(egui::Align::Min);
                        let card =
                            ui.allocate_ui_with_layout(egui::vec2(card_width, 0.0), down, |ui| {
                                ui.set_width(card_width);
                                egui::Frame::new()
                                    .inner_margin(egui::Margin::same(16))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        match profiles.get(i) {
                                            Some(p) => profile(
                                                app,
                                                ui,
                                                &data,
                                                &saves,
                                                p,
                                                i == 0,
                                                &mut changed,
                                            ),
                                            None => new_profile(app, ui, &data, &mut changed),
                                        }
                                    })
                                    .inner
                            });
                        cards.push((under, card.response.rect, card.inner));
                    }
                });
                let tallest = cards.iter().map(|c| c.1.height()).fold(0.0, f32::max);
                for (under, rect, (fill, edge)) in cards {
                    let rect =
                        egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), tallest));
                    ui.painter().set(
                        under,
                        egui::epaint::RectShape::new(
                            rect,
                            tempo_theme::RADIUS,
                            fill,
                            egui::Stroke::new(1.0_f32, edge),
                            egui::StrokeKind::Inside,
                        ),
                    );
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

/// A profile's card's content: its initial and name, whether the game
/// starts with it, its XUID and saves, and its buttons. The card's fill and
/// edge, which the caller paints under it.
fn profile(
    app: &mut App,
    ui: &mut egui::Ui,
    data: &Path,
    saves: &Option<std::path::PathBuf>,
    p: &Profile,
    default: bool,
    changed: &mut bool,
) -> (egui::Color32, egui::Color32) {
    let selected = match &app.choices.profile {
        Some(name) => p.gamertag.eq_ignore_ascii_case(name),
        None => default,
    };
    let edge = if selected {
        colour::AMBER
    } else {
        colour::LINE
    };
    ui.horizontal(|ui| {
        initial(ui, &p.gamertag, selected);
        ui.vertical(|ui| {
            name(&mut app.profiles_page, ui, data, p, changed);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if selected {
                    badge(ui, tr("launcher.profiles.selected"), colour::AMBER)
                        .on_hover_text(tr("launcher.profiles.the_game_starts_with_this_profile"));
                }
                if default {
                    badge(ui, tr("common.default"), colour::DIM)
                        .on_hover_text(tr("launcher.profiles.the_first_profile_it_can_be"));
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
    .on_hover_text(tr("launcher.profiles.its_xuid_the_folder_its_saves"));
    match saves {
        Some(saves) => {
            let folder = saves.join(format!("{:016X}", p.xuid));
            match size(&folder) {
                0 => {
                    ui.label(
                        RichText::new(tr("launcher.profiles.no_saves_yet")).color(colour::DIM),
                    );
                }
                bytes => {
                    let link = ui
                        .link(trf("launcher.profiles.saves", &[&megabytes(bytes)]))
                        .on_hover_text(folder.display().to_string());
                    if link.clicked() {
                        crate::open_folder(&folder);
                    }
                }
            }
        }
        None => {
            ui.label(
                RichText::new(tr("launcher.profiles.choose_the_game_to_see_its"))
                    .color(colour::DIM),
            );
        }
    }
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        if !selected && ui.button(tr("launcher.profiles.select")).clicked() {
            app.choices.profile = (!default).then(|| p.gamertag.clone());
        }
        if !default {
            if ui.button(tr("launcher.profiles.rename")).clicked() {
                app.profiles_page.renaming = Some((p.xuid, p.gamertag.clone()));
            }
            if ui.button(tr("common.remove")).clicked() {
                app.profiles_page.removing = Some(p.clone());
            }
        }
    });
    (colour::SURFACE, edge)
}

/// The content of the card that makes a profile: a name (the next free
/// one if none is typed) and its button. The card's fill and edge, which
/// the caller paints under it.
fn new_profile(
    app: &mut App,
    ui: &mut egui::Ui,
    data: &Path,
    changed: &mut bool,
) -> (egui::Color32, egui::Color32) {
    let page = &mut app.profiles_page;
    ui.label(
        RichText::new(tr("common.new_profile"))
            .font(tempo_theme::semibold(16.0))
            .color(colour::IVORY),
    );
    ui.label(RichText::new(tr("launcher.profiles.a_player_of_its_own_with")).color(colour::DIM));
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
        RichText::new(tr("launcher.profiles.create"))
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
    (egui::Color32::TRANSPARENT, colour::LINE_STRONG)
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
        ui.heading(trf("common.remove_ask", &[&p.gamertag]));
        ui.add_space(6.0);
        ui.label(tr("launcher.profiles.it_leaves_the_list_its_saves"));
        if let Some(saves) = saves {
            ui.weak(saves.join(format!("{:016X}", p.xuid)).display().to_string());
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button(tr("common.remove")).clicked() {
                if let Err(e) = profiles::remove(data, p.xuid) {
                    app.profiles_page.refused = Some(format!("{e:#}"));
                }
                app.profiles_page.removing = None;
                *changed = true;
            }
            if ui.button(tr("common.cancel")).clicked() {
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
