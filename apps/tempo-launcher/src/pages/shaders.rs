//! Shaders: the caches a run fills (under the cache directory), their
//! sizes, the precompile of the pipelines earlier runs listed (`tempo
//! precompile`), and the clearing of a cache. Neither runs while the game
//! does: it reads and writes the same folders.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use eframe::egui;
use egui::RichText;
use tempo_theme::colour;

use crate::App;
use crate::jobs::{self, State};
use crate::pages::{caption, card, cell, row, title};

/// A cache a run fills, by its folder under the cache directory.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cache {
    Translations,
    Pipelines,
    Images,
    DirectStorage,
}

impl Cache {
    const ALL: [Cache; 4] = [
        Cache::Translations,
        Cache::Pipelines,
        Cache::Images,
        Cache::DirectStorage,
    ];

    fn folder(self) -> &'static str {
        match self {
            Cache::Translations => "shaders",
            Cache::Pipelines => "pipelines",
            Cache::Images => "images",
            Cache::DirectStorage => "dstorage",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Cache::Translations => "Shader translations",
            Cache::Pipelines => "Compiled pipelines",
            Cache::Images => "Prepared programs",
            Cache::DirectStorage => "Decoded data",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Cache::Translations => {
                "The title's shaders translated for this computer. Made again by the precompile or the next start."
            }
            Cache::Pipelines => {
                "The driver's compiled pipelines. Made again by the precompile or the next start; the lists of the title's pipelines stay, so the precompile still knows them."
            }
            Cache::Images => {
                "The title's programs prepared to run here. Made again at the next start."
            }
            Cache::DirectStorage => {
                "The title's data as DirectStorage decoded it. Decoded again as the game reads it."
            }
        }
    }

    /// Clears the cache in `cache`: for the pipelines, their blobs only.
    fn clear(self, cache: &Path) -> std::io::Result<()> {
        let dir = cache.join(self.folder());
        if self != Cache::Pipelines {
            return match std::fs::remove_dir_all(&dir) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                done => done,
            };
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            let blobs = entry.file_name().to_string_lossy().starts_with("blobs");
            if blobs && entry.file_type().is_ok_and(|t| t.is_dir()) {
                std::fs::remove_dir_all(entry.path())?;
            }
        }
        Ok(())
    }
}

/// Bytes and files of each cache, in [`Cache::ALL`]'s order.
type Sizes = Vec<(u64, u64)>;

#[derive(Default)]
pub struct ShadersPage {
    /// The sizes, being counted or counted.
    sizes: Option<Arc<OnceLock<Sizes>>>,
    /// The cache the player asked to clear, until it is confirmed.
    asked: Option<Cache>,
    /// A clearing under way, or done with its outcome.
    clearing: Option<(Cache, Arc<OnceLock<Result<(), String>>>)>,
    /// The precompile ran at the last frame.
    precompiling: bool,
    /// A clearing ran at the last frame.
    was_clearing: bool,
}

/// Counts the caches' sizes on a thread: the pipelines are tens of
/// thousands of files.
fn count(cache: &Path, ctx: &egui::Context) -> Arc<OnceLock<Sizes>> {
    let out = Arc::new(OnceLock::new());
    let (cache, sizes, ctx) = (cache.to_owned(), out.clone(), ctx.clone());
    std::thread::spawn(move || {
        let counted = Cache::ALL
            .iter()
            .map(|c| size(&cache.join(c.folder())))
            .collect();
        let _ = sizes.set(counted);
        ctx.request_repaint();
    });
    out
}

/// Bytes and files under `dir`.
fn size(dir: &Path) -> (u64, u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    let mut total = (0, 0);
    for entry in entries.flatten() {
        let (bytes, files) = match entry.file_type() {
            Ok(t) if t.is_dir() => size(&entry.path()),
            _ => (entry.metadata().map_or(0, |m| m.len()), 1),
        };
        total.0 += bytes;
        total.1 += files;
    }
    total
}

/// The list of the title's pipelines earlier runs wrote, under the
/// pipelines' folder (`tempo_gpu`'s `pipeline::created`): without it the
/// precompile has nothing to make.
const LIST: &str = "created-pipelines.bin";

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    title(
        ui,
        "Shaders",
        "The title's shaders are translated and their pipelines compiled the first time, and kept in the cache. After a driver update, or once cleared, they are made again while the title's menu shows, which takes minutes: the precompile makes them beforehand.",
    );
    let Some(cache) = app.cache.clone() else {
        ui.colored_label(colour::ERROR, "No cache directory.");
        return;
    };
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            card(ui, |ui| precompile(app, ui, &ctx, &cache));
            ui.add_space(16.0);
            card(ui, |ui| caches(app, ui, &ctx, &cache));
        });
    if let Some(c) = app.shaders.asked {
        confirm(app, &ctx, &cache, c);
    }
}

/// `n` with its thousands apart: `90,553`.
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// What keeps the precompile and the clearing from running now, if
/// anything.
fn busy(app: &App) -> Option<&'static str> {
    if app.game.running() {
        Some(
            "The game is running: the precompile and the clearing wait for it to end, as they use the same folders.",
        )
    } else if !app.tempo.is_file() {
        Some("There is no tempo.exe beside the launcher.")
    } else {
        None
    }
}

/// The caches, their sizes and their buttons.
fn caches(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, cache: &Path) {
    let clearing = app
        .shaders
        .clearing
        .as_ref()
        .filter(|(_, done)| done.get().is_none())
        .map(|(c, _)| *c);
    // Counted while nothing is cleared, and again once a clearing ends.
    if app.shaders.was_clearing && clearing.is_none() {
        app.shaders.sizes = None;
    }
    app.shaders.was_clearing = clearing.is_some();
    if app.shaders.sizes.is_none() && clearing.is_none() {
        app.shaders.sizes = Some(count(cache, ctx));
    }
    let sizes = app.shaders.sizes.as_ref().and_then(|s| s.get()).cloned();
    ui.horizontal(|ui| {
        caption(ui, "Caches", colour::DIM);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Count again").clicked() {
                app.shaders.sizes = None;
            }
            if let Some(sizes) = &sizes {
                let (bytes, files) = sizes
                    .iter()
                    .fold((0, 0), |(b, f), (sb, sf)| (b + sb, f + sf));
                ui.label(
                    RichText::new(format!(
                        "{:.2} GB in {} files",
                        bytes as f64 / 1e9,
                        thousands(files)
                    ))
                    .color(colour::TEXT),
                );
            }
        });
    });
    ui.add_space(8.0);
    let blocked = busy(app);
    for (i, c) in Cache::ALL.iter().enumerate() {
        row(ui, i, 40.0, |ui| {
            let gaps = 4.0 * ui.spacing().item_spacing.x;
            let width = ui.available_width() - gaps;
            let [w_name, w_about, w_size, w_files] = [0.22, 0.42, 0.12, 0.12].map(|f| width * f);
            cell(ui, w_name, |ui| {
                ui.label(RichText::new(c.label()).color(colour::IVORY));
            });
            cell(ui, w_about, |ui| {
                ui.add(
                    egui::Label::new(RichText::new(c.about()).size(12.5).color(colour::DIM))
                        .truncate(),
                );
            });
            match &sizes {
                Some(sizes) => {
                    cell(ui, w_size, |ui| {
                        ui.label(
                            RichText::new(format!("{:.2} GB", sizes[i].0 as f64 / 1e9))
                                .monospace()
                                .color(colour::IVORY),
                        );
                    });
                    cell(ui, w_files, |ui| {
                        ui.label(
                            RichText::new(format!("{} files", thousands(sizes[i].1)))
                                .color(colour::DIM),
                        );
                    });
                }
                None => {
                    cell(ui, w_size, |ui| {
                        ui.spinner();
                    });
                    cell(ui, w_files, |_| {});
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if clearing == Some(*c) {
                    ui.label(RichText::new("clearing…").color(colour::DIM));
                    ui.spinner();
                    return;
                }
                let can = blocked.is_none() && !app.precompile.running() && clearing.is_none();
                let clear = ui
                    .add_enabled(can, egui::Button::new("Clear"))
                    .on_disabled_hover_text(
                        blocked.unwrap_or("Not while the precompile or another clearing runs."),
                    );
                if clear.clicked() {
                    app.shaders.asked = Some(*c);
                }
            });
        });
    }
    if let Some((c, done)) = &app.shaders.clearing
        && let Some(Err(why)) = done.get()
    {
        ui.colored_label(colour::ERROR, format!("{}: {why}", c.label()));
    }
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(cache.display().to_string())
                .monospace()
                .color(colour::DIM),
        );
        if ui.small_button("Open its folder").clicked() {
            crate::open_folder(cache);
        }
    });
}

/// The precompile: how it stands, its button, its progress and its outcome.
fn precompile(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, cache: &Path) {
    let (last, tail) = {
        let log = app.precompile.log.lock().unwrap();
        let last = log
            .lines
            .iter()
            .rev()
            .find(|l| l.starts_with("precompile"))
            .map(|l| l["precompile".len()..].trim().to_owned());
        let tail: Vec<String> = log
            .lines
            .iter()
            .rev()
            .filter(|l| !l.trim().is_empty() && !l.starts_with("launcher:"))
            .take(4)
            .cloned()
            .collect();
        (last, tail)
    };
    let listed = cache.join("pipelines").join(LIST).is_file();
    let running = app.precompile.running();
    let blocked = busy(app);
    caption(ui, "Precompile", colour::DIM);
    ui.add_space(4.0);
    let (headline, tone, about): (&str, _, String) = if running {
        (
            "Making the pipelines",
            colour::AMBER,
            "As a start would: the next start finds them made.".to_owned(),
        )
    } else if let Some(why) = blocked {
        ("Waiting", colour::DIM, why.to_owned())
    } else {
        match &app.precompile.state {
            State::Ended { code: Some(0), .. } => (
                "Up to date",
                colour::OK,
                last.clone().unwrap_or_default(),
            ),
            State::Stopped { .. } => (
                "Stopped",
                colour::AMBER,
                "What was made is kept; the precompile goes on from there.".to_owned(),
            ),
            State::Ended { .. } | State::Failed(_) => (
                "The last precompile failed",
                colour::ERROR,
                crate::status(&app.precompile.state),
            ),
            State::Idle | State::Running { .. } if !listed => (
                "No pipelines listed yet",
                colour::DIM,
                "A first run lists the pipelines the title makes; the precompile then makes them ahead of later starts, after a driver update or a cleared cache.".to_owned(),
            ),
            State::Idle | State::Running { .. } => (
                "Ready",
                colour::IVORY,
                "Makes every pipeline earlier runs listed, as a start does, and keeps them in the cache.".to_owned(),
            ),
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
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if running {
                let stop = egui::Button::new(
                    RichText::new("Stop")
                        .font(tempo_theme::semibold(15.0))
                        .color(colour::ERROR),
                )
                .fill(colour::RAISED)
                .stroke(egui::Stroke::new(1.0_f32, colour::ERROR));
                if ui.add_sized([150.0, 40.0], stop).clicked() {
                    app.precompile.stop();
                }
                return;
            }
            let go = egui::Button::new(
                RichText::new("Precompile")
                    .font(tempo_theme::bold(15.0))
                    .color(colour::BLACK),
            )
            .fill(colour::AMBER);
            let ready = blocked.is_none() && listed;
            let button = ui
                .add_enabled_ui(ready, |ui| ui.add_sized([150.0, 40.0], go))
                .inner;
            if button.clicked()
                && let Ok(data) = &app.data
                && std::fs::create_dir_all(data).is_ok()
            {
                let cmd = jobs::precompile(&app.tempo, data);
                app.precompile.start(cmd, data, " precompile", ctx);
            }
        });
    });
    if running {
        ui.add_space(12.0);
        match last.as_deref().and_then(progress) {
            Some((made, of)) => {
                let part = made as f32 / of.max(1) as f32;
                ui.add(
                    egui::ProgressBar::new(part)
                        .fill(colour::AMBER)
                        .desired_height(8.0)
                        .corner_radius(tempo_theme::RADIUS),
                );
                ui.label(
                    RichText::new(format!(
                        "{} of {} pipelines · {:.0}%",
                        thousands(made),
                        thousands(of),
                        part * 100.0
                    ))
                    .monospace()
                    .color(colour::TEXT),
                );
            }
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("reading the lists of earlier runs…").color(colour::DIM),
                    );
                });
            }
        }
    }
    let failed = match &app.precompile.state {
        State::Failed(_) => true,
        State::Ended { code, .. } => *code != Some(0),
        _ => false,
    };
    if failed && !running && !tail.is_empty() {
        ui.add_space(8.0);
        for line in tail.iter().rev() {
            ui.label(
                RichText::new(line)
                    .monospace()
                    .size(12.0)
                    .color(colour::DIM),
            );
        }
        if ui
            .link("Show the whole output in the logs folder")
            .clicked()
            && let Ok(data) = &app.data
        {
            crate::open_folder(&data.join("logs"));
        }
    }
    // The sizes change with it: counted again once it ends.
    if app.shaders.precompiling && !running {
        app.shaders.sizes = None;
    }
    app.shaders.precompiling = running;
}

/// `<made> of <of> made`, the precompile's progress line.
fn progress(line: &str) -> Option<(u64, u64)> {
    let (made, rest) = line.split_once(" of ")?;
    let of = rest.strip_suffix(" made")?;
    Some((made.parse().ok()?, of.parse().ok()?))
}

/// Asks before a cache is cleared, then clears it on a thread.
fn confirm(app: &mut App, ctx: &egui::Context, cache: &Path, c: Cache) {
    let modal = egui::Modal::new(egui::Id::new("clear cache")).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.heading(format!("Clear the {}?", c.label().to_lowercase()));
        ui.add_space(6.0);
        ui.label(c.about());
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button("Clear").clicked() {
                let done = Arc::new(OnceLock::new());
                let (dir, out, ctx) = (cache.to_owned(), done.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let _ = out.set(c.clear(&dir).map_err(|e| e.to_string()));
                    ctx.request_repaint();
                });
                app.shaders.clearing = Some((c, done));
                app.shaders.sizes = None;
                app.shaders.was_clearing = true;
                app.shaders.asked = None;
            }
            if ui.button("Cancel").clicked() {
                app.shaders.asked = None;
            }
        });
    });
    if modal.should_close() {
        app.shaders.asked = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thousands_are_set_apart() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(553), "553");
        assert_eq!(thousands(90_553), "90,553");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn the_progress_line_reads_back() {
        assert_eq!(progress("1234 of 90553 made"), Some((1234, 90553)));
        assert_eq!(progress("done: 90553 pipelines in 17 s"), None);
    }

    #[test]
    fn clearing_the_pipelines_keeps_their_lists() {
        let cache =
            std::env::temp_dir().join(format!("tempo-launcher-clear-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let pipelines = cache.join("pipelines");
        std::fs::create_dir_all(pipelines.join("blobs/ab")).unwrap();
        std::fs::create_dir_all(pipelines.join("blobs-pix")).unwrap();
        std::fs::write(pipelines.join("blobs/ab/cd"), b"blob").unwrap();
        std::fs::write(pipelines.join("created-pipelines.bin"), b"list").unwrap();
        Cache::Pipelines.clear(&cache).unwrap();
        assert!(!pipelines.join("blobs").exists());
        assert!(!pipelines.join("blobs-pix").exists());
        assert!(pipelines.join("created-pipelines.bin").exists());
        Cache::Translations.clear(&cache).unwrap();
        let _ = std::fs::remove_dir_all(&cache);
    }
}
