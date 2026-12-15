//! Shaders: the caches a run fills (under the cache directory), their
//! sizes, the precompile of the pipelines earlier runs listed (`tempo
//! precompile`), and the clearing of a cache. Neither runs while the game
//! does: it reads and writes the same folders. Also whether tempo uses our
//! replacement shaders (`tempo_core::replacements`), and their folder.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use eframe::egui;
use egui::RichText;
use tempo_theme::colour;

use crate::App;
use crate::jobs::{self, State};
use crate::pages::{caption, card, cell, row, title, toggle};
use tempo_core::replacements;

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
    /// The replacement shaders' folder, found when the page is first shown.
    replacements: Option<Replacements>,
}

/// The replacement shaders' folder as `tempo.exe` finds it, and what it holds.
struct Replacements {
    /// The folder, or the folders looked for.
    folder: Result<PathBuf, Vec<PathBuf>>,
    /// Its replacements: the `.dxil` files.
    count: usize,
    /// Why the last turning on or off failed.
    failed: Option<String>,
}

impl Replacements {
    /// The folder for `tempo.exe` in `dir`.
    fn find(dir: &Path) -> Replacements {
        let folder = replacements::folder(dir);
        let count = folder.as_ref().map_or(0, |f| {
            std::fs::read_dir(f).map_or(0, |entries| {
                entries
                    .flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x == "dxil"))
                    .count()
            })
        });
        Replacements {
            folder,
            count,
            failed: None,
        }
    }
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
            card(ui, |ui| precompile(app, ui, &ctx));
            ui.add_space(16.0);
            card(ui, |ui| caches(app, ui, &ctx, &cache));
            ui.add_space(16.0);
            card(ui, |ui| replacement_shaders(app, ui));
        });
    if let Some(c) = app.shaders.asked {
        confirm(app, &ctx, &cache, c);
    }
}

/// `n` with its thousands apart: `90,553`.
pub fn thousands(n: u64) -> String {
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
        // The cache's name, and what it holds under it, wrapped: two lines
        // of it fit the row.
        row(ui, i, 60.0, |ui| {
            let gaps = 3.0 * ui.spacing().item_spacing.x;
            let width = ui.available_width() - gaps;
            let [w_name, w_size, w_files] = [0.60, 0.13, 0.13].map(|f| width * f);
            cell(ui, w_name, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(c.label()).color(colour::IVORY));
                    ui.add(
                        egui::Label::new(RichText::new(c.about()).size(12.5).color(colour::DIM))
                            .wrap(),
                    );
                });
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

/// Whether tempo uses the replacement shaders, a toggle that writes or
/// removes the folder's `.disable` file, and the folder under it.
fn replacement_shaders(app: &mut App, ui: &mut egui::Ui) {
    let dir = app.tempo.parent().unwrap_or(Path::new("."));
    let found = app
        .shaders
        .replacements
        .get_or_insert_with(|| Replacements::find(dir));
    caption(ui, "Replacement shaders", colour::DIM);
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(
            RichText::new(
                "Shaders of our own in place of the translation of some of the title's programs. Turned off, tempo translates every program itself. A change applies at the next start.",
            )
            .color(colour::DIM),
        )
        .wrap(),
    );
    ui.add_space(10.0);
    let folder = match &found.folder {
        Ok(folder) => folder.clone(),
        Err(looked) => {
            let looked: Vec<String> = looked.iter().map(|d| d.display().to_string()).collect();
            ui.colored_label(
                colour::ERROR,
                format!(
                    "No folder of replacement shaders, and tempo will not start without one: none of these exists: {}",
                    looked.join(", ")
                ),
            );
            return;
        }
    };
    let mut on = !replacements::disabled(&folder);
    ui.horizontal(|ui| {
        if toggle(ui, &mut on, "Use replacement shaders", colour::AMBER) {
            found.failed = replacements::set_disabled(&folder, !on)
                .err()
                .map(|e| format!("{}: {e}", folder.join(replacements::DISABLE).display()));
        }
        let held = match found.count {
            0 => "The folder holds none: tempo translates every program either way.".to_owned(),
            1 => "1 replacement in the folder.".to_owned(),
            n => format!("{n} replacements in the folder."),
        };
        ui.label(RichText::new(held).color(colour::TEXT));
    });
    if let Some(why) = &found.failed {
        ui.colored_label(colour::ERROR, why);
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(folder.display().to_string())
                .monospace()
                .color(colour::DIM),
        );
        if ui.small_button("Open its folder").clicked() {
            crate::open_folder(&folder);
        }
    });
}

/// The precompile's last line of its own (`precompile     ...`), without
/// the word.
pub fn last_line(app: &App) -> Option<String> {
    let log = app.precompile.log.lock().unwrap();
    log.lines
        .iter()
        .rev()
        .find(|l| l.starts_with("precompile"))
        .map(|l| l["precompile".len()..].trim().to_owned())
}

/// How far a running precompile is: pipelines made, and of how many.
pub fn progress_now(app: &App) -> Option<(u64, u64)> {
    app.precompile
        .running()
        .then(|| last_line(app).as_deref().and_then(progress))
        .flatten()
}

/// How the pipelines stand, said for the player.
pub struct Summary {
    pub headline: String,
    pub tone: egui::Color32,
    pub about: String,
    /// A precompile would spare the next start minutes.
    pub suggest: bool,
}

/// How the pipelines stand: a running precompile, else the last one that
/// ended well against what stands now (`crate::precompiled`).
pub fn summary(app: &App) -> Option<Summary> {
    use crate::precompiled::Standing;
    let cache = app.cache.as_ref()?;
    let said = |headline: &str, tone, about: String, suggest| Summary {
        headline: headline.to_owned(),
        tone,
        about,
        suggest,
    };
    if app.precompile.running() {
        let about = match progress_now(app) {
            Some((made, of)) => format!(
                "{} of {} pipelines. Play waits for it to end.",
                thousands(made),
                thousands(of)
            ),
            None => "Reading the lists of earlier runs. Play waits for it to end.".to_owned(),
        };
        return Some(said("Precompiling", colour::AMBER, about, false));
    }
    let driver = app.driver();
    let facts = crate::precompiled::facts(&app.tempo, cache, driver.as_deref());
    let record = app
        .data
        .as_ref()
        .ok()
        .and_then(|d| crate::precompiled::load(d));
    let standing = crate::precompiled::standing(record.as_ref(), &facts);
    let suggest = standing.wants_precompile();
    Some(match standing {
        Standing::Made { pipelines, at } => said(
            "Shaders ready",
            colour::OK,
            format!(
                "All {} pipelines were made {}, with this driver and this build of tempo.",
                thousands(pipelines),
                crate::precompiled::ago(at)
            ),
            suggest,
        ),
        Standing::NewListed { pipelines, at } => said(
            "Shaders ready",
            colour::OK,
            format!(
                "{} pipelines were made {}; runs since listed a few more, which the next start makes as the title asks.",
                thousands(pipelines),
                crate::precompiled::ago(at)
            ),
            suggest,
        ),
        Standing::NoList => said(
            "No pipelines listed yet",
            colour::DIM,
            "The first start lists and compiles them while the title's menu shows, which takes minutes. The precompile is for the starts after a driver or tempo update.".to_owned(),
            suggest,
        ),
        Standing::Never => said(
            "Precompile recommended",
            colour::AMBER,
            "Not precompiled from this launcher yet: pipelines not made are compiled while the title's menu shows.".to_owned(),
            suggest,
        ),
        Standing::Cleared => said(
            "Precompile recommended",
            colour::AMBER,
            "The compiled pipelines were cleared: the next start compiles them all again.".to_owned(),
            suggest,
        ),
        Standing::NewDriver => said(
            "Precompile recommended",
            colour::AMBER,
            "The driver changed since the last precompile: it compiles every pipeline again, for minutes, at the next start.".to_owned(),
            suggest,
        ),
        Standing::NewTempo => said(
            "Precompile recommended",
            colour::AMBER,
            "tempo was updated since the last precompile: shaders whose translation changed are compiled again at the next start.".to_owned(),
            suggest,
        ),
    })
}

/// Why the precompile cannot start now, if it cannot.
pub fn cannot_precompile(app: &App) -> Option<&'static str> {
    if let Some(why) = busy(app) {
        return Some(why);
    }
    let listed = app.cache.as_ref().is_some_and(|c| {
        crate::precompiled::facts(&app.tempo, c, None)
            .list
            .is_some()
    });
    (!listed).then_some("No pipelines listed yet: a first start lists them.")
}

/// Starts the precompile.
pub fn start_precompile(app: &mut App, ctx: &egui::Context) {
    if let Ok(data) = &app.data
        && std::fs::create_dir_all(data).is_ok()
    {
        let cmd = jobs::precompile(&app.tempo, data);
        app.precompile.start(cmd, data, " precompile", ctx);
    }
}

/// The amber Precompile button, or the Stop one while it runs, `size`
/// points.
pub fn precompile_button(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, size: [f32; 2]) {
    if app.precompile.running() {
        let stop = egui::Button::new(
            RichText::new("Stop")
                .font(tempo_theme::semibold(15.0))
                .color(colour::ERROR),
        )
        .fill(colour::RAISED)
        .stroke(egui::Stroke::new(1.0_f32, colour::ERROR));
        if ui.add_sized(size, stop).clicked() {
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
    let blocked = cannot_precompile(app);
    let button = ui
        .add_enabled_ui(blocked.is_none(), |ui| ui.add_sized(size, go))
        .inner
        .on_disabled_hover_text(blocked.unwrap_or_default());
    if button.clicked() {
        start_precompile(app, ctx);
    }
}

/// The bar of a running precompile.
pub fn progress_bar(app: &App, ui: &mut egui::Ui) {
    let part = progress_now(app).map_or(0.0, |(made, of)| made as f32 / of.max(1) as f32);
    ui.add(
        egui::ProgressBar::new(part)
            .fill(colour::AMBER)
            .desired_height(8.0)
            .corner_radius(tempo_theme::RADIUS),
    );
}

/// The precompile: how it stands, its button, its progress and its outcome.
fn precompile(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let tail: Vec<String> = {
        let log = app.precompile.log.lock().unwrap();
        log.lines
            .iter()
            .rev()
            .filter(|l| !l.trim().is_empty() && !l.starts_with("launcher:"))
            .take(4)
            .cloned()
            .collect()
    };
    let running = app.precompile.running();
    caption(ui, "Precompile", colour::DIM);
    ui.add_space(4.0);
    // What the last precompile of this session came to, where it went
    // wrong; else how the pipelines stand.
    let (headline, tone, about) = match &app.precompile.state {
        State::Stopped { .. } if !running => (
            "Stopped".to_owned(),
            colour::AMBER,
            "What was made is kept; the precompile goes on from there.".to_owned(),
        ),
        State::Ended { code, .. } if !running && *code != Some(0) => (
            "The last precompile failed".to_owned(),
            colour::ERROR,
            crate::status(&app.precompile.state),
        ),
        State::Failed(_) => (
            "The precompile did not start".to_owned(),
            colour::ERROR,
            crate::status(&app.precompile.state),
        ),
        _ => match summary(app) {
            Some(s) => (s.headline, s.tone, s.about),
            None => return,
        },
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
            if let Some(why) = busy(app).filter(|_| !running) {
                ui.label(RichText::new(why).color(colour::DIM));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            precompile_button(app, ui, ctx, [150.0, 40.0]);
        });
    });
    if running {
        ui.add_space(12.0);
        progress_bar(app, ui);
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
