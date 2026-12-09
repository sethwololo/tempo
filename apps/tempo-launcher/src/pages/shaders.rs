//! Shaders: the caches a run fills (under the cache directory), their
//! sizes, the precompile of the pipelines earlier runs listed (`tempo
//! precompile`), and the clearing of a cache. Neither runs while the game
//! does: it reads and writes the same folders.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use eframe::egui;

use crate::App;
use crate::jobs::{self, State};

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

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    ui.heading("Shaders");
    ui.add_space(4.0);
    let Some(cache) = app.cache.clone() else {
        ui.colored_label(ui.visuals().error_fg_color, "No cache directory.");
        return;
    };
    ui.weak("The title's shaders are translated and their pipelines compiled the first time, and kept here. After a driver update, or once cleared, they are made again while the title's menu shows, which takes minutes: the precompile makes them beforehand.");
    ui.add_space(10.0);
    precompile(app, ui, &ctx);
    ui.add_space(14.0);
    let busy = app.game.running() || app.precompile.running();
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
        app.shaders.sizes = Some(count(&cache, &ctx));
    }
    let sizes = app.shaders.sizes.as_ref().and_then(|s| s.get()).cloned();
    egui::Grid::new("caches")
        .num_columns(4)
        .spacing([18.0, 8.0])
        .striped(true)
        .show(ui, |ui| {
            for (i, c) in Cache::ALL.iter().enumerate() {
                ui.label(c.label()).on_hover_text(c.about());
                match &sizes {
                    Some(sizes) => {
                        ui.label(format!("{:.2} GB", sizes[i].0 as f64 / 1e9));
                        ui.weak(format!("{} files", sizes[i].1));
                    }
                    None => {
                        ui.spinner();
                        ui.label("");
                    }
                }
                if clearing == Some(*c) {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.weak("clearing…");
                    });
                } else {
                    let clear = ui
                        .add_enabled(!busy && clearing.is_none(), egui::Button::new("Clear"))
                        .on_disabled_hover_text("Not while the game or the precompile runs.");
                    if clear.clicked() {
                        app.shaders.asked = Some(*c);
                    }
                }
                ui.end_row();
            }
        });
    if let Some((c, done)) = &app.shaders.clearing
        && let Some(Err(why)) = done.get()
    {
        ui.colored_label(ui.visuals().error_fg_color, format!("{}: {why}", c.label()));
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.weak(cache.display().to_string());
        if ui.small_button("Open its folder").clicked() {
            crate::open_folder(&cache);
        }
        if ui.small_button("Count again").clicked() {
            app.shaders.sizes = None;
        }
    });
    if let Some(c) = app.shaders.asked {
        confirm(app, &ctx, &cache, c);
    }
}

/// The precompile's button, its progress and its outcome.
fn precompile(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let last = {
        let log = app.precompile.log.lock().unwrap();
        log.lines
            .iter()
            .rev()
            .find(|l| l.starts_with("precompile"))
            .map(|l| l["precompile".len()..].trim().to_owned())
    };
    ui.horizontal(|ui| {
        if app.precompile.running() {
            if ui.button("Stop").clicked() {
                app.precompile.stop();
            }
            let fraction = last.as_deref().and_then(progress);
            match fraction {
                Some((made, of)) => {
                    let bar = egui::ProgressBar::new(made as f32 / of.max(1) as f32)
                        .text(format!("{made} of {of} pipelines"))
                        .desired_width(360.0);
                    ui.add(bar);
                }
                None => {
                    ui.spinner();
                    ui.weak("reading the lists of earlier runs…");
                }
            }
        } else {
            let ready = !app.game.running() && app.tempo.is_file();
            let button = ui
                .add_enabled(ready, egui::Button::new("Precompile"))
                .on_hover_text("Makes every pipeline earlier runs listed, as a start does, and keeps them in the cache.")
                .on_disabled_hover_text("Not while the game runs.");
            if button.clicked()
                && let Ok(data) = &app.data
                && std::fs::create_dir_all(data).is_ok()
            {
                let cmd = jobs::precompile(&app.tempo, data);
                app.precompile.start(cmd, data, " precompile", ctx);
            }
            match &app.precompile.state {
                State::Ended { code: Some(0), .. } => {
                    ui.label(last.unwrap_or_default());
                }
                State::Idle => {}
                state => {
                    ui.colored_label(ui.visuals().warn_fg_color, crate::status(state));
                }
            }
        }
    });
    // The sizes change with it: counted again once it ends.
    let running = app.precompile.running();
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
