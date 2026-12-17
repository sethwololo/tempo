//! The Mods page: the switch of the settings' `mods` row, the mods folder, and the native mods
//! in it (`tempo_core::mods`), each with the switch that turns its file off or on. A download
//! unpacked into the folder is shown too, with why it does not load from where it is.

use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::RichText;
use egui_flex::{Flex, FlexAlign, item};
use tempo_core::mods::{self, Mod, Nested};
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

/// The mods folder as read: its mod files (or why it was not read) and the folders in it that
/// hold mod files further in.
#[derive(Clone)]
struct Listing {
    found: Result<Vec<Mod>, String>,
    nested: Vec<Nested>,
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
                let listing = Listing {
                    found: mods::list(folder).map_err(|e| e.to_string()),
                    nested: mods::nested(folder).unwrap_or_default(),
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
            if !listing.nested.is_empty() {
                ui.add_space(16.0);
                card(ui, |ui| inside(app, ui, &folder, &listing.nested));
            }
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
            "Put a mod's files here as its instructions say for a layer's mods folder; an installer that asks for the folder takes this path. A plugin host keeps its plugins, scripts, settings and log here too.",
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

/// The mod files of a download as the page says them: the first few, and how many more.
fn named(files: &[String]) -> String {
    const SHOWN: usize = 4;
    let mut said = files[..files.len().min(SHOWN)].join(", ");
    if files.len() > SHOWN {
        said.push_str(&format!(" +{}", files.len() - SHOWN));
    }
    said
}

/// The downloads unpacked into the folder: why they do not load, and for the ones laid out as a
/// layer's folder the button that moves their `mods` folder's entries up.
fn inside(app: &mut App, ui: &mut egui::Ui, folder: &Path, nested: &[Nested]) {
    caption(
        ui,
        tr("Not loaded: in a folder of their own"),
        colour::AMBER,
    );
    ui.add_space(8.0);
    dim(
        ui,
        tr(
            "tempo loads the .dll and .asi files that are in the mods folder itself. These folders hold such files further in, where nothing loads them.",
        ),
    );
    let running = app.game.running();
    let mut asked = None;
    for n in nested {
        ui.add_space(10.0);
        ui.label(RichText::new(&n.name).color(colour::IVORY));
        ui.add(egui::Label::new(RichText::new(named(&n.files)).color(colour::DIM)).truncate());
        ui.add_space(4.0);
        match &n.ready {
            Some(from) => {
                let button = egui::Button::new(tr("Move into the mods folder"));
                let about = trf(
                    "Moves what is in {0} into the mods folder. The rest of the folder stays where it is.",
                    &[&from.display()],
                );
                if ui
                    .add_enabled(!running, button)
                    .on_hover_text(about)
                    .clicked()
                {
                    asked = Some((n, from));
                }
            }
            None => dim(
                ui,
                tr("Not laid out as a mods folder: its own instructions say where its files go."),
            ),
        }
    }
    if let Some((n, from)) = asked {
        app.mods.failed = mods::move_in(from, folder)
            .err()
            .map(|e| format!("{}: {e}", n.name));
        app.mods.look_again();
    }
}

/// The folder's native mods, each with its switch.
fn files(app: &mut App, ui: &mut egui::Ui, folder: &Path, found: &Result<Vec<Mod>, String>) {
    caption(ui, tr("In the folder"), colour::DIM);
    ui.add_space(8.0);
    let found = match found {
        Ok(found) => found,
        Err(e) => {
            ui.colored_label(colour::ERROR, format!("{}: {e}", folder.display()));
            return;
        }
    };
    if found.is_empty() {
        dim(ui, tr("No .dll or .asi file in the folder."));
    }
    let running = app.game.running();
    if running && !found.is_empty() {
        ui.colored_label(
            colour::AMBER,
            tr("The game is running: a mod is turned on or off after it closes."),
        );
        ui.add_space(6.0);
    }
    let host = mods::host(found);
    let mut asked = None;
    // A row a mod: its name takes the room the rest leaves, and the rest keeps its width from
    // one row to the next (the switch's is its rail and the longer of its two words).
    let word = |text| super::text_width(ui, tr(text), tempo_theme::semibold(13.5));
    let w_switch = 38.0 + 8.0 + word("On").max(word("Off")).ceil() + 2.0;
    let w_part = (ui.available_width() * 0.3).floor();
    for (n, m) in found.iter().enumerate() {
        row(ui, n, 40.0, |ui| {
            Flex::horizontal()
                .w_full()
                .gap(egui::vec2(12.0, 0.0))
                .align_items(FlexAlign::Center)
                .show(ui, |flex| {
                    // Text goes in with `add_ui`, which lays it from the cell's left: a widget
                    // added as one is centred in its cell.
                    let tone = if m.on { colour::IVORY } else { colour::DIM };
                    flex.add_ui(item().grow(1.0).basis(60.0), |ui| {
                        let name = RichText::new(&m.name).color(tone);
                        ui.add(egui::Label::new(name).truncate())
                            .on_hover_text(m.path.display().to_string());
                    });
                    flex.add_ui(item().basis(w_part), |ui| {
                        let said = RichText::new(part(m, host)).color(colour::DIM);
                        ui.add(egui::Label::new(said).truncate());
                    });
                    flex.add_ui(item().basis(64.0), |ui| {
                        ui.label(RichText::new(size(m.size)).color(colour::DIM));
                    });
                    flex.add_ui(item().basis(w_switch).enabled(!running), |ui| {
                        let mut on = m.on;
                        if switch(ui, &mut on) {
                            asked = Some((m, on));
                        }
                    });
                });
        });
    }
    if let Some((m, on)) = asked {
        app.mods.failed = mods::set_on(m, on)
            .err()
            .map(|e| format!("{}: {e}", m.name));
        app.mods.look_again();
    }
    if let Some(why) = &app.mods.failed {
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(why).color(colour::ERROR)).wrap());
    }
    ui.add_space(8.0);
    dim(
        ui,
        tr(
            "Listed: the .dll and .asi files, which tempo loads. A file turned off keeps its place under another ending (.off). What a plugin host loads from its own folders (scripts, data) is turned on and off in its own menu or tool.",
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

    #[test]
    fn a_download_s_files_are_said_by_the_first_few() {
        let files: Vec<String> = ["a.dll", "b.asi", "c.asi", "d.asi", "e.asi", "f.asi"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(named(&files[..2]), "a.dll, b.asi");
        assert_eq!(named(&files), "a.dll, b.asi, c.asi, d.asi +2");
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
