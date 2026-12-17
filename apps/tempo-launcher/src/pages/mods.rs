//! The Mods page: the switch of the settings' `mods` row, the mods folder, and the native mods
//! in it (`tempo_core::mods`): a folder for each mod, as its download unpacks, and the loose files,
//! each with the switch that turns it off or on by its name's ending.

use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::RichText;
use egui_flex::{Flex, FlexAlign, item};
use tempo_core::mods::{self, Mod, Package};
use tempo_game::settings::{SETTINGS, Setting, file};
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};

use super::settings::{current, on_off, switched, write};
use super::{caption, card, dim, row, switch, title};
use crate::App;

/// What the page keeps between frames.
#[derive(Default)]
pub struct ModsPage {
    /// Why the last change of a mod's file or of the folder failed.
    failed: Option<String>,
    /// The folder as it was last read, and when.
    read: Option<(Instant, Listing)>,
}

/// The mods folder as read: its mods in folders of their own and its loose mod files, or why
/// it was not read.
#[derive(Clone)]
struct Listing {
    found: Result<(Vec<Package>, Vec<Mod>), String>,
}

/// How long a reading of the folder is shown before it is read again: the page follows what is
/// put in the folder while it is open, without a read each frame.
const EVERY: Duration = Duration::from_secs(2);

impl ModsPage {
    /// The folder's listing, read again when the last one is [`EVERY`] old or was dropped
    /// ([`Self::look_again`]).
    fn listing(&mut self, folder: &Path) -> Listing {
        match &self.read {
            Some((when, listing)) if when.elapsed() < EVERY => listing.clone(),
            _ => {
                let read =
                    || Ok::<_, std::io::Error>((mods::packages(folder)?, mods::list(folder)?));
                let listing = Listing {
                    found: read().map_err(|e| e.to_string()),
                };
                self.read = Some((Instant::now(), listing.clone()));
                listing
            }
        }
    }

    /// The next frame reads the folder anew.
    fn look_again(&mut self) {
        self.read = None;
    }
}

/// The settings row that says whether mods are loaded, and the row of safe mode.
fn rows() -> Option<(&'static Setting, &'static Setting)> {
    let of = |key| SETTINGS.iter().find(|s| s.key == key);
    Some((of("mods")?, of("safe_mode")?))
}

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    title(
        ui,
        tr("Mods"),
        tr(
            "Programs by other people that run inside the game: script hooks, menus, plugins. tempo loads the ones that are on before the game starts.",
        ),
    );
    let Ok(data) = app.data.clone() else { return };
    let folder = mods::folder(&data);
    let listing = app.mods.listing(&folder);
    ui.ctx().request_repaint_after(EVERY);
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            card(ui, |ui| loading(app, ui));
            ui.add_space(16.0);
            card(ui, |ui| place(app, ui, &folder));
            ui.add_space(16.0);
            card(ui, |ui| files(app, ui, &folder, &listing.found));
        });
}

/// Whether mods are loaded at all: the settings' row as a switch, what safe mode does to it,
/// and what a mod is to this computer.
fn loading(app: &mut App, ui: &mut egui::Ui) {
    caption(ui, tr("At the game's start"), colour::DIM);
    ui.add_space(8.0);
    let row = rows().zip(app.title_folder());
    match row {
        Some(((s, safe), title)) => {
            let path = title.join("settings.ini");
            let text = std::fs::read_to_string(&path).unwrap_or_else(|_| file::default_text());
            let mut parsed = file::File::parse(&text);
            let now = current(&parsed, s).ok().flatten();
            let mut asked = None;
            ui.horizontal_wrapped(|ui| {
                if let Some((off, on)) = on_off(s) {
                    asked = switched(ui, s, now, off, on);
                }
                ui.add_space(8.0);
                ui.label(RichText::new(tr("Load mods")).color(colour::TEXT));
                ui.add_space(8.0);
                ui.label(RichText::new(super::default_said(s)).color(colour::DIM));
            });
            if let Some(to) = asked {
                let text = to.map_or("default", |i| s.choices[i].text);
                parsed.set(s.key, text, s.page);
                if let Err(e) = write(&path, &parsed.text()) {
                    app.note = Some(format!("{}: {e}", path.display()));
                }
            }
            let safe_on =
                matches!(current(&parsed, safe), Ok(Some(i)) if safe.choices[i].text == "on");
            if safe_on {
                ui.add_space(4.0);
                ui.colored_label(
                    colour::AMBER,
                    tr("Safe mode is on: no mod is loaded while it is."),
                );
            }
        }
        None => dim(
            ui,
            tr("Choose the game on the Play page first: its settings are its own."),
        ),
    }
    ui.add_space(8.0);
    dim(
        ui,
        tr(
            "A mod runs with the game and can do on this computer whatever you can: use only mods from people you trust. When the game crashes or looks wrong with mods on, try without them before reporting it.",
        ),
    );
}

/// The folder: where it is, and the buttons that open it and copy its path.
fn place(app: &mut App, ui: &mut egui::Ui, folder: &Path) {
    caption(ui, tr("Mods folder"), colour::DIM);
    ui.add_space(8.0);
    let shown = folder.display().to_string();
    ui.add(egui::Label::new(RichText::new(&shown).monospace().color(colour::TEXT)).wrap());
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        if ui.button(tr("Open folder")).clicked() {
            match std::fs::create_dir_all(folder) {
                Ok(()) => crate::open_folder(folder),
                Err(e) => app.mods.failed = Some(format!("{shown}: {e}")),
            }
        }
        if ui.button(tr("Copy path")).clicked() {
            ui.ctx().copy_text(shown.clone());
        }
        if ui.button(tr("Refresh the list")).clicked() {
            app.mods.failed = None;
            app.mods.look_again();
        }
    });
    ui.add_space(8.0);
    dim(
        ui,
        tr(
            "Unpack each mod's download here as a folder of its own: its files stay together, and it has its own switch below. Loose files put here as a mod's instructions say for a layer's mods folder load too, and an installer that asks for the folder takes this path.",
        ),
    );
}

/// `1.4 MB`, or `312 KB` under one.
fn size(bytes: u64) -> String {
    if bytes < 1_048_576 {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    }
}

/// What is said of a mod beside its name: that it is a plugin host, or that the host loads it.
fn part(m: &Mod, host: Option<&Mod>) -> String {
    match host {
        _ if m.is_host() => tr("Plugin host").to_owned(),
        Some(host) if m.on && m.is_asi() => trf("Loaded by {0}", &[&host.name]),
        _ => String::new(),
    }
}

/// The mod files of a mod's folder as its row says them: the first few, and how many more.
fn named(package: &Package) -> String {
    const SHOWN: usize = 3;
    let names: Vec<&str> = package.files().map(|m| &*m.name).collect();
    let mut said = names[..names.len().min(SHOWN)].join(", ");
    if names.len() > SHOWN {
        said.push_str(&format!(" +{}", names.len() - SHOWN));
    }
    said
}

/// The mods that are on and bring a plugin host, by name: more than one hook the same game.
fn hosts(packages: &[Package], loose: &[Mod]) -> Vec<String> {
    let brings = |p: &&Package| p.on && p.files().any(|m| m.on && m.is_host());
    let loose = mods::host(loose).map(|host| host.name.clone());
    let folders = packages.iter().filter(brings).map(|p| p.name.clone());
    loose.into_iter().chain(folders).collect()
}

/// What a row asked for.
enum Asked<'a> {
    Folder(&'a Package, bool),
    File(&'a Mod, bool),
    /// The mod one place earlier (`true`) or later in the order they load in.
    Move(&'a Package, bool),
}

/// What was done to a row: its switch moved to this, or its arrow up (`true`) or down pressed.
enum Did {
    Switch(bool),
    Move(bool),
}

/// A small button with an arrowhead, up or down, painted: the launcher's fonts have no such
/// sign of their own.
fn arrow(ui: &mut egui::Ui, up: bool, enabled: bool) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), sense);
    let tone = match (enabled, response.hovered()) {
        (false, _) => colour::LINE,
        (true, true) => colour::IVORY,
        (true, false) => colour::DIM,
    };
    if enabled && response.hovered() {
        ui.painter()
            .rect_filled(rect, tempo_theme::RADIUS, colour::SURFACE);
    }
    let (c, w, h) = (rect.center(), 5.0, if up { -3.0 } else { 3.0 });
    let points = vec![
        egui::pos2(c.x - w, c.y - h),
        egui::pos2(c.x, c.y + h),
        egui::pos2(c.x + w, c.y - h),
    ];
    let stroke = egui::Stroke::new(1.6_f32, tone);
    ui.painter().add(egui::Shape::line(points, stroke));
    response
}

/// One row of the list: a name, what is said of it, its size, the arrows that move it in the
/// order (`moves`: whether it can go up and down; none for a loose file) and its switch; what
/// was done to it.
fn line(
    ui: &mut egui::Ui,
    n: usize,
    (name, on): (&str, bool),
    (said, about): (&str, &str),
    bytes: u64,
    moves: Option<(bool, bool)>,
    running: bool,
) -> Option<Did> {
    // The name takes the room the rest leaves, and the rest keeps its width from one row to
    // the next (the switch's is its rail and the longer of its two words).
    let word = |text| super::text_width(ui, tr(text), tempo_theme::semibold(13.5));
    let w_switch = 38.0 + 8.0 + word("On").max(word("Off")).ceil() + 2.0;
    let w_part = (ui.available_width() * 0.32).floor();
    let mut asked = None;
    row(ui, n, 40.0, |ui| {
        Flex::horizontal()
            .w_full()
            .gap(egui::vec2(12.0, 0.0))
            .align_items(FlexAlign::Center)
            .show(ui, |flex| {
                // Text goes in with `add_ui`, which lays it from the cell's left: a widget
                // added as one is centred in its cell.
                let tone = if on { colour::IVORY } else { colour::DIM };
                flex.add_ui(item().grow(1.0).basis(60.0), |ui| {
                    let name = RichText::new(name).color(tone);
                    ui.add(egui::Label::new(name).truncate())
                        .on_hover_text(about);
                });
                flex.add_ui(item().basis(w_part), |ui| {
                    let said = RichText::new(said).color(colour::DIM);
                    ui.add(egui::Label::new(said).truncate());
                });
                flex.add_ui(item().basis(64.0), |ui| {
                    ui.label(RichText::new(size(bytes)).color(colour::DIM));
                });
                flex.add_ui(item().basis(48.0), |ui| {
                    let Some((up, down)) = moves else { return };
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.horizontal(|ui| {
                        let earlier = arrow(ui, true, up && !running);
                        if earlier.on_hover_text(tr("Load earlier")).clicked() {
                            asked = Some(Did::Move(true));
                        }
                        let later = arrow(ui, false, down && !running);
                        if later.on_hover_text(tr("Load later")).clicked() {
                            asked = Some(Did::Move(false));
                        }
                    });
                });
                flex.add_ui(item().basis(w_switch).enabled(!running), |ui| {
                    let mut to = on;
                    if switch(ui, &mut to) {
                        asked = Some(Did::Switch(to));
                    }
                });
            });
    });
    asked
}

/// The folder's mods: a row for each mod in a folder of its own, then one for each loose file,
/// each with its switch.
fn files(
    app: &mut App,
    ui: &mut egui::Ui,
    folder: &Path,
    found: &Result<(Vec<Package>, Vec<Mod>), String>,
) {
    caption(ui, tr("In the folder"), colour::DIM);
    ui.add_space(8.0);
    let (packages, loose) = match found {
        Ok(found) => found,
        Err(e) => {
            ui.colored_label(colour::ERROR, format!("{}: {e}", folder.display()));
            return;
        }
    };
    if packages.is_empty() && loose.is_empty() {
        dim(ui, tr("No .dll or .asi file in the folder."));
    }
    let running = app.game.running();
    if running && !(packages.is_empty() && loose.is_empty()) {
        ui.colored_label(
            colour::AMBER,
            tr("The game is running: a mod is turned on or off after it closes."),
        );
        ui.add_space(6.0);
    }
    let with_hosts = hosts(packages, loose);
    if with_hosts.len() > 1 {
        let said = trf(
            "More than one of the mods that are on brings a plugin host ({0}). They hook the same game: tempo loads the first one's, and the others may not work beside it.",
            &[&with_hosts.join(", ")],
        );
        ui.add(egui::Label::new(RichText::new(said).color(colour::AMBER)).wrap());
        ui.add_space(6.0);
    }
    let host = mods::host(loose);
    let mut asked = None;
    // The loose files load first, then the mods from the top down.
    for (n, m) in loose.iter().enumerate() {
        let about = m.path.display().to_string();
        let said = part(m, host);
        let did = line(
            ui,
            n,
            (&m.name, m.on),
            (&said, &about),
            m.size,
            None,
            running,
        );
        if let Some(Did::Switch(to)) = did {
            asked = Some(Asked::File(m, to));
        }
    }
    for (n, p) in packages.iter().enumerate() {
        let bytes = p.files().map(|m| m.size).sum();
        let about = p.path.display().to_string();
        let moves = Some((n > 0, n + 1 < packages.len()));
        let (name, said, n) = ((&*p.name, p.on), (&*named(p), &*about), loose.len() + n);
        match line(ui, n, name, said, bytes, moves, running) {
            Some(Did::Switch(to)) => asked = Some(Asked::Folder(p, to)),
            Some(Did::Move(up)) => asked = Some(Asked::Move(p, up)),
            None => {}
        }
    }
    if let Some(asked) = asked {
        let (name, done) = match asked {
            Asked::Folder(p, on) => (&p.name, mods::set_package_on(p, on).map(drop)),
            Asked::File(m, on) => (&m.name, mods::set_on(m, on).map(drop)),
            Asked::Move(p, up) => (&p.name, mods::move_package(folder, &p.name, up)),
        };
        app.mods.failed = done.err().map(|e| format!("{name}: {e}"));
        app.mods.look_again();
    }
    if let Some(why) = &app.mods.failed {
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(why).color(colour::ERROR)).wrap());
    }
    if packages.len() > 1 {
        ui.add_space(8.0);
        dim(
            ui,
            tr(
                "The mods load from the top down, and the arrows move one in that order: of a file two of them bring, the upper one's is loaded.",
            ),
        );
    }
    ui.add_space(8.0);
    dim(
        ui,
        tr(
            "Listed: a mod for each folder with .dll or .asi files in it or in the mods folder inside it, and the loose .dll and .asi files; tempo loads those files. One turned off keeps its place under another ending (.off). What a plugin host loads from its own folders (scripts, data) is turned on and off in its own menu or tool.",
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rows_the_page_reads_are_in_the_settings() {
        let (mods, safe) = rows().expect("the mods and safe_mode rows");
        assert!(on_off(mods).is_some(), "mods is shown as the switch");
        assert!(safe.choices.iter().any(|c| c.text == "on"));
    }

    fn file(name: &str, on: bool) -> Mod {
        Mod {
            name: name.to_owned(),
            path: name.into(),
            on,
            size: 0,
        }
    }

    fn folder(name: &str, on: bool, files: &[&str]) -> Package {
        Package {
            name: name.to_owned(),
            path: name.into(),
            on,
            folders: vec![files.iter().map(|f| file(f, true)).collect()],
        }
    }

    #[test]
    fn a_mod_s_files_are_said_by_the_first_few() {
        assert_eq!(
            named(&folder("a", true, &["a.dll", "b.asi"])),
            "a.dll, b.asi"
        );
        let many = folder("a", true, &["a.dll", "b.asi", "c.asi", "d.asi", "e.asi"]);
        assert_eq!(named(&many), "a.dll, b.asi, c.asi +2");
    }

    #[test]
    fn the_mods_that_bring_a_plugin_host_are_the_ones_that_are_on() {
        let packages = [
            folder("Menu", true, &["ViceHook.dll", "menu.asi"]),
            folder("Bundle", true, &["vicehook.dll", "core.dll"]),
            folder("Off", false, &["ViceHook.dll"]),
            folder("Plain", true, &["tool.dll"]),
        ];
        assert_eq!(hosts(&packages, &[]), ["Menu", "Bundle"]);
        let loose = [file("ViceHook.dll", true)];
        assert_eq!(hosts(&packages[3..], &loose), ["ViceHook.dll"]);
        assert!(hosts(&packages[2..], &[file("ViceHook.dll", false)]).is_empty());
    }

    #[test]
    fn a_size_is_said_in_the_unit_that_fits_it() {
        assert_eq!(size(1), "1 KB");
        assert_eq!(size(320_000), "313 KB");
        assert_eq!(size(1_500_000), "1.4 MB");
    }

    #[test]
    fn an_asi_is_said_to_be_the_host_s_while_both_are_on() {
        let named = |name: &str, on| Mod {
            name: name.to_owned(),
            path: name.into(),
            on,
            size: 0,
        };
        let host = named("ViceHook.dll", true);
        assert_eq!(part(&host, Some(&host)), tr("Plugin host"));
        assert_eq!(
            part(&named("menu.asi", true), Some(&host)),
            trf("Loaded by {0}", &[&"ViceHook.dll"])
        );
        assert_eq!(part(&named("menu.asi", false), Some(&host)), "");
        assert_eq!(part(&named("menu.asi", true), None), "");
        assert_eq!(part(&named("other.dll", true), Some(&host)), "");
    }
}
