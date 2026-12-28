//! The texture packs, a card of the System page's Shaders tab: the game's texture archives packed
//! once (`tempo textures`) so that the graphics card unpacks them, which the `texture_packs` option
//! turns on.

use std::path::Path;

use eframe::egui;
use egui::RichText;
use tempo_core::vendor;
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};

use crate::jobs::{self, State};
use crate::pages::caption;
use crate::{App, components};

/// How far the packing is: the archives' megabytes read, and of how many.
pub fn progress(app: &App) -> Option<(u64, u64)> {
    let log = app.textures.log.lock().unwrap();
    app.textures
        .running()
        .then(|| log.lines.iter().rev().find_map(|l| read(l)))
        .flatten()
}

/// `textures       <read> of <all> read`, the packing's progress line.
fn read(line: &str) -> Option<(u64, u64)> {
    let (read, of) = line
        .strip_prefix("textures")?
        .trim_start()
        .strip_suffix(" read")?
        .split_once(" of ")?;
    Some((read.parse().ok()?, of.parse().ok()?))
}

/// Megabytes made of all, said in gigabytes.
pub fn gigabytes((made, of): (u64, u64)) -> String {
    let gb = |mb: u64| format!("{:.1}", mb as f64 * 1.048_576 / 1e3);
    trf("launcher.textures.gb_of_gb", &[&gb(made), &gb(of)])
}

/// Whether there are packs in `folder`: none, some with one left half made, or whole ones only.
fn there(folder: &Path) -> (bool, bool) {
    let (mut packs, mut parts) = (false, false);
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            match path.extension().and_then(|e| e.to_str()) {
                Some("txp") => packs = true,
                Some("part") => parts = true,
                _ if entry.file_type().is_ok_and(|t| t.is_dir()) => folders.push(path),
                _ => {}
            }
        }
    }
    (packs, parts)
}

/// Why the packs cannot be made now, if they cannot.
fn cannot(app: &App) -> Option<&'static str> {
    if let Some(why) = super::shaders::busy(app) {
        Some(why)
    } else if app.precompile.running() || app.shaders.clearing() || app.components.installing() {
        Some(tr("common.not_while_the_game_the_precompile"))
    } else if app.choices.game.is_none() {
        Some(tr("common.choose_the_game_on_the_play"))
    } else if !app
        .tempo
        .parent()
        .is_some_and(|dir| components::whole(vendor::DIRECTSTORAGE, dir))
    {
        Some(tr("launcher.textures.needs_directstorage"))
    } else {
        None
    }
}

pub fn ui(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let running = app.textures.running();
    let made = progress(app);
    let blocked = cannot(app);
    caption(ui, tr("launcher.textures.packs"));
    ui.add_space(4.0);
    let (headline, tone, about) = match &app.textures.state {
        State::Running { .. } => (
            tr("launcher.textures.packing"),
            colour::IVORY,
            match made {
                Some(made) => gigabytes(made),
                None => tr("launcher.textures.looking").to_owned(),
            },
        ),
        State::Stopped { .. } => (
            tr("launcher.shaders.stopped"),
            colour::IVORY,
            tr("launcher.textures.what_was_made_is_kept").to_owned(),
        ),
        State::Ended { code, .. } if *code != Some(0) => (
            tr("launcher.textures.failed"),
            colour::ERROR,
            why(app).unwrap_or_else(|| crate::status(&app.textures.state)),
        ),
        State::Failed(_) => (
            tr("launcher.textures.failed"),
            colour::ERROR,
            crate::status(&app.textures.state),
        ),
        _ => {
            let folder = app.cache.as_ref().map(|c| c.join("textures"));
            let after = tr("launcher.textures.after_a_game_update").to_owned();
            match folder.as_deref().map(there).unwrap_or_default() {
                (true, false) => (tr("launcher.textures.ready"), colour::OK, after),
                (true, true) => (
                    tr("launcher.textures.some"),
                    colour::IVORY,
                    tr("launcher.textures.what_was_made_is_kept").to_owned(),
                ),
                (false, _) => (
                    tr("launcher.textures.none"),
                    colour::IVORY,
                    tr("launcher.textures.about").to_owned(),
                ),
            }
        }
    };
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - 190.0).max(200.0));
            ui.label(
                RichText::new(headline)
                    .font(tempo_theme::bold(20.0))
                    .color(tone),
            );
            ui.label(RichText::new(about).color(colour::TEXT));
            if let Some(why) = blocked.filter(|_| !running) {
                ui.label(RichText::new(why).color(colour::DIM));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            button(app, ui, ctx, blocked);
        });
    });
    if running {
        ui.add_space(12.0);
        super::shaders::progress_bar(made, ui);
    }
}

/// What the packing said went wrong, its last such line.
fn why(app: &App) -> Option<String> {
    let log = app.textures.log.lock().unwrap();
    let mut said = log.lines.iter().rev();
    said.find(|l| l.contains(" failed: ") || l.starts_with("Error: "))
        .map(|l| {
            let l = l.strip_prefix("textures").unwrap_or(l);
            l.trim().trim_start_matches("Error: ").to_owned()
        })
}

fn button(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, blocked: Option<&'static str>) {
    let running = app.textures.running();
    let (text, ink, fill) = if running {
        (tr("common.stop"), colour::IVORY, colour::RAISED)
    } else if blocked.is_some() {
        (tr("launcher.textures.make"), colour::DIM, colour::RAISED)
    } else {
        // Not the page's amber: the packs raise no frame rate (docs/notes/texture-packs.md).
        (tr("launcher.textures.make"), colour::IVORY, colour::RAISED)
    };
    let words = RichText::new(text).font(tempo_theme::bold(15.0)).color(ink);
    let button = ui
        .add_enabled_ui(running || blocked.is_none(), |ui| {
            ui.add_sized([150.0, 40.0], egui::Button::new(words).fill(fill))
        })
        .inner
        .on_disabled_hover_text(blocked.unwrap_or_default());
    if !button.clicked() {
        return;
    }
    if running {
        app.textures.stop();
    } else if let (Ok(data), Some(game)) = (&app.data, &app.choices.game)
        && std::fs::create_dir_all(data).is_ok()
    {
        let cmd = jobs::textures(&app.tempo, game, data);
        app.textures.start(cmd, data, " textures", ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_progress_line_reads_back() {
        assert_eq!(
            read("textures       11513 of 59334 read"),
            Some((11513, 59334))
        );
        assert_eq!(read("textures       done: 57 archives"), None);
        // In the language of the run: the numbers are the same in all.
        let said = gigabytes((9537, 59_334));
        assert!(said.contains("10.0") && said.contains("62.2"), "{said}");
    }
}
