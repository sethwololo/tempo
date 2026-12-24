//! The Mods page: the switch of the settings' `mods` row, the mods folder, and the native mods
//! in it (`tempo_core::mods`): a row for each mod, a folder as its download unpacks, which opens
//! to its files where it has more than one, and one row for the loose files. A mod's switch
//! turns its folder off or on and a file's its file, each by its name's ending, so neither
//! changes the other.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::RichText;
use egui_flex::{Flex, FlexAlign, item};
use tempo_core::mods::{self, Mod, Package};
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};

use super::options::{Options, option};
use super::{caption, card, dim, switch, title};
use crate::App;

/// What the page keeps between frames.
#[derive(Default)]
pub struct ModsPage {
    /// Why the last change of a mod's file or of the folder failed.
    failed: Option<String>,
    /// The folder as it was last read, and when.
    read: Option<(Instant, Listing)>,
    /// The mods whose files are shown under them, by name in lower case; the loose files' row
    /// is the empty name.
    open: BTreeSet<String>,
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

#[cfg(test)]
impl ModsPage {
    /// The page with the files of these mods shown (tests' pictures).
    pub fn opened(names: &[&str]) -> ModsPage {
        ModsPage {
            open: names.iter().map(|n| n.to_lowercase()).collect(),
            ..Default::default()
        }
    }
}

/// How the mods stand, in a few words: how many are on, or that none are loaded.
pub fn standing(app: &mut App) -> String {
    let Ok(data) = &app.data else {
        return String::new();
    };
    let folder = mods::folder(data);
    let on = how_many_on(&app.mods.listing(&folder).found);
    let loaded = Options::read(app).is_some_and(|o| !o.safe_mode() && loads(&o));
    match on {
        0 => tr("launcher.mods.none").to_owned(),
        _ if !loaded => tr("launcher.mods.not_loaded").to_owned(),
        on => trf("launcher.mods.mods_on", &[&on]),
    }
}

/// The mods of the folder that are on: each folder one, and each loose file.
fn how_many_on(found: &Result<(Vec<Package>, Vec<Mod>), String>) -> usize {
    found.as_ref().map_or(0, |(packages, loose)| {
        packages.iter().filter(|p| p.on).count() + loose.iter().filter(|m| m.on).count()
    })
}

/// Whether the settings' row of mods is on.
fn loads(o: &Options) -> bool {
    let s = option("mods");
    let default = s.default_choice(o.console);
    let now = o.current(s).ok().flatten().or(default);
    now.is_some_and(|i| s.choices[i].text == "on")
}

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    title(
        ui,
        tr("common.mods"),
        tr("launcher.mods.programs_by_other_people_that_run"),
    );
    let Ok(data) = app.data.clone() else { return };
    let folder = mods::folder(&data);
    let listing = app.mods.listing(&folder);
    ui.ctx().request_repaint_after(EVERY);
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            card(ui, |ui| loading(app, ui, &listing.found));
            ui.add_space(16.0);
            card(ui, |ui| place(app, ui, &folder));
            ui.add_space(16.0);
            card(ui, |ui| files(app, ui, &folder, &listing.found));
        });
}

/// Whether mods are loaded at all: the settings' row as a switch, what safe mode does to it,
/// and what a mod is to this computer.
fn loading(app: &mut App, ui: &mut egui::Ui, found: &Result<(Vec<Package>, Vec<Mod>), String>) {
    caption(ui, tr("launcher.mods.at_the_games_start"));
    ui.add_space(8.0);
    match Options::read(app) {
        Some(mut o) => {
            let s = option("mods");
            let mut on = loads(&o);
            let mut pressed = false;
            ui.horizontal(|ui| {
                let label = tr("launcher.mods.load_mods");
                pressed = switch(ui, &mut on, true, label);
                ui.add_space(4.0);
                ui.label(RichText::new(label).color(colour::TEXT));
            });
            if pressed {
                let to = s
                    .choices
                    .iter()
                    .position(|c| c.text == if on { "on" } else { "off" });
                let ctx = ui.ctx().clone();
                o.set(app, &ctx, [(s, to)]);
            }
            if o.safe_mode() {
                ui.add_space(4.0);
                ui.colored_label(colour::ERROR, tr("launcher.mods.safe_mode_is_on_no_mod"));
            } else if !on && how_many_on(found) > 0 {
                ui.add_space(4.0);
                ui.label(tr("launcher.mods.while_this_is_off_none_loads"));
            }
        }
        None => dim(ui, tr("common.choose_the_game_on_the_play")),
    }
    ui.add_space(8.0);
    dim(ui, tr("launcher.mods.a_mod_runs_with_the_game"));
}

/// The folder: where it is, and the buttons that open it and copy its path.
fn place(app: &mut App, ui: &mut egui::Ui, folder: &Path) {
    caption(ui, tr("launcher.mods.mods_folder"));
    ui.add_space(8.0);
    let shown = folder.display().to_string();
    ui.add(egui::Label::new(RichText::new(&shown).monospace().color(colour::TEXT)).wrap());
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        if ui.button(tr("launcher.mods.open_folder")).clicked() {
            match std::fs::create_dir_all(folder) {
                Ok(()) => crate::open_folder(folder),
                Err(e) => app.mods.failed = Some(format!("{shown}: {e}")),
            }
        }
        if ui.button(tr("launcher.mods.copy_path")).clicked() {
            ui.ctx().copy_text(shown.clone());
        }
        if ui.button(tr("launcher.mods.refresh_the_list")).clicked() {
            app.mods.failed = None;
            app.mods.look_again();
        }
    });
    ui.add_space(8.0);
    dim(ui, tr("launcher.mods.unpack_each_mods_download_here_as"));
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
        _ if m.is_host() => tr("launcher.mods.plugin_host").to_owned(),
        Some(host) if m.on && m.is_asi() => trf("launcher.mods.loaded_by", &[&host.name]),
        _ => String::new(),
    }
}

/// A mod's files as its row says them, by name or, past two, how many they are; and all their
/// names, a line each, for the pointer over their number.
fn named<'a>(files: impl Iterator<Item = &'a Mod>) -> (String, String) {
    let names: Vec<&str> = files.map(|m| &*m.name).collect();
    match names.len() {
        0..=2 => (names.join(", "), String::new()),
        several => (trf("common.files", &[&several]), names.join("\n")),
    }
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

/// What was done to a row: its switch moved to this, its arrow up (`true`) or down pressed, or
/// its name pressed to show or hide its files.
enum Did {
    Switch(bool),
    Move(bool),
    Fold,
}

/// An arrowhead painted around `c`, its point towards `to` (one step long) and `half` wide to
/// each side: the launcher's fonts have no such sign of their own.
fn head(ui: &egui::Ui, c: egui::Pos2, to: egui::Vec2, half: f32, tone: egui::Color32) {
    let across = egui::vec2(-to.y, to.x) * half;
    let (back, point) = (c - to * (half * 0.6), c + to * (half * 0.6));
    let points = vec![back - across, point, back + across];
    let stroke = egui::Stroke::new(1.6_f32, tone);
    ui.painter().add(egui::Shape::line(points, stroke));
}

/// A small button with an arrowhead, up or down.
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
            .rect_filled(rect, tempo_theme::RADIUS, colour::RAISED);
    }
    let to = egui::vec2(0.0, if up { -1.0 } else { 1.0 });
    head(ui, rect.center(), to, 5.0, tone);
    response
}

/// One row of the list: a mod, or a file of the mod above it.
struct Row<'a> {
    name: &'a str,
    /// Said under the pointer: where it is.
    about: &'a str,
    /// Said beside the name: a mod's files, or what a file is to its plugin host.
    said: &'a str,
    /// The names of the files `said` counts; empty where it says them itself.
    names: &'a str,
    bytes: u64,
    /// Whether it reads as one that loads: a file of a mod turned off does not.
    lit: bool,
    /// Its switch as it stands; none for the row of several loose files, which has no folder
    /// to turn off.
    switch: Option<bool>,
    /// Its place in the order the mods load in, from 1; none for a file of the mod above it.
    place: Option<usize>,
    /// Whether it can move up and down in the order; none for what has no place in it.
    moves: Option<(bool, bool)>,
    /// Whether its files are shown under it; none for a row that has none to show.
    open: Option<bool>,
    /// A file of the mod above it, and whether it is the first and the last of them.
    child: Option<(bool, bool)>,
}

/// A mod's row's height.
const HIGH: f32 = 42.0;

/// The height of a file's row, which stands closer to its mod's and the other files'.
const FILE_HIGH: f32 = 28.0;

/// Under a mod's last file, which leaves its switch as far from the next mod's ground as a
/// mod's own is.
const FOOT: f32 = (HIGH - FILE_HIGH) / 2.0;

/// Between a row's ground and what stands in it, at either side, and as much from where a mod's
/// name starts to where its files' do.
const INSET: f32 = 14.0;

/// Between the pieces before a name.
const APART: f32 = 6.0;

/// The width of a mod's place in the order, before its name.
const PLACE: f32 = 18.0;

/// The width of the mark before a mod's name that says whether its files are shown.
const FOLD: f32 = 16.0;

/// The height of the line over the rows that says what each column is.
const HEADER: f32 = 32.0;

/// Between two columns.
const GAP: f32 = 12.0;

/// The width of the columns past the names: the files take a part of the whole, and the size, the
/// arrows and the switch what they need.
fn columns(whole: f32) -> [f32; 4] {
    let part = (whole * 0.32).floor();
    [part, 72.0, 56.0, tempo_theme::controls::SWITCH.x]
}

/// What each column is, over the rows, and the line that parts them.
fn header(ui: &mut egui::Ui) {
    let size_of = egui::vec2(ui.available_width(), HEADER);
    let (rect, _) = ui.allocate_exact_size(size_of, egui::Sense::hover());
    let say = |x: f32, text: &str| {
        let at = egui::pos2(x, rect.center().y);
        let font = egui::FontId::proportional(12.5);
        ui.painter()
            .text(at, egui::Align2::LEFT_CENTER, text, font, colour::DIM);
    };
    let left = rect.left() + INSET;
    say(left, "#");
    say(left + PLACE + APART + FOLD + APART, tr("launcher.mods.mod"));
    let mut x = rect.right() - INSET;
    let names = [
        tr("launcher.mods.files"),
        tr("launcher.mods.size"),
        tr("launcher.mods.order"),
        tr("launcher.mods.on"),
    ];
    for (width, name) in columns(rect.width()).into_iter().zip(names).rev() {
        x -= width;
        say(x, name);
        x -= GAP;
    }
    let under = rect.bottom() - 0.5;
    let line = egui::Stroke::new(1.0_f32, colour::LINE);
    ui.painter().hline(rect.x_range(), under, line);
}

/// The ground of a row of the `n`th mod, every other mod's on a stripe with its files. A file is
/// tied to the mod by a line down from the mark that says it is open and a step to the file.
fn ground(ui: &egui::Ui, row: egui::Rect, n: usize, child: Option<(bool, bool)>) {
    let painter = ui.painter();
    if n % 2 == 1 {
        painter.rect_filled(row, 0.0, colour::STRIPE);
    }
    let Some((first, last)) = child else { return };
    let mark = row.left() + INSET + PLACE + APART + FOLD / 2.0;
    let name = mark + FOLD / 2.0 + APART + INSET;
    let line = egui::Stroke::new(1.5_f32, colour::LINE_STRONG);
    let (middle, end) = (row.top() + FILE_HIGH / 2.0, row.bottom());
    let start = row.top() - if first { HIGH / 2.0 - 9.0 } else { 0.0 };
    painter.vline(mark, start..=if last { middle } else { end }, line);
    painter.hline(mark..=name - APART, middle, line);
}

/// Draws one row of the list, of the `n`th mod; what was done to it.
fn line(ui: &mut egui::Ui, n: usize, r: &Row, running: bool) -> Option<Did> {
    let (high, foot) = match r.child {
        Some((_, last)) => (FILE_HIGH, if last { FOOT } else { 0.0 }),
        None => (HIGH, 0.0),
    };
    let size_of = egui::vec2(ui.available_width(), high);
    let (rect, _) = ui.allocate_exact_size(size_of, egui::Sense::hover());
    ground(ui, rect.with_max_y(rect.bottom() + foot), n, r.child);
    // The name takes the room the rest leaves, and the rest keeps its width from one row to
    // the next.
    let [w_part, w_size, w_moves, w_switch] = columns(rect.width());
    let mut asked = None;
    let inner = rect.shrink2(egui::vec2(INSET, 0.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        Flex::horizontal()
            .w_full()
            .h_full()
            .gap(egui::vec2(GAP, 0.0))
            .align_items(FlexAlign::Center)
            .show(ui, |flex| {
                // Text goes in with `add_ui`, which lays it from the cell's left: a widget
                // added as one is centred in its cell.
                flex.add_ui(item().grow(1.0).basis(60.0), |ui| {
                    ui.spacing_mut().item_spacing.x = APART;
                    ui.horizontal(|ui| {
                        let size = egui::vec2(PLACE, 22.0);
                        let (at, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                        if let Some(place) = r.place {
                            ui.painter().text(
                                at.left_center(),
                                egui::Align2::LEFT_CENTER,
                                place,
                                egui::FontId::monospace(13.0),
                                colour::DIM,
                            );
                        }
                        let sense = match r.open {
                            Some(_) => egui::Sense::click(),
                            None => egui::Sense::hover(),
                        };
                        let (mark, pressed) = ui.allocate_exact_size(egui::vec2(FOLD, 22.0), sense);
                        if r.child.is_some() {
                            ui.add_space(INSET);
                        }
                        let tone = if r.lit { colour::IVORY } else { colour::DIM };
                        let name = RichText::new(r.name).color(tone);
                        let name = ui
                            .add(egui::Label::new(name).truncate().sense(sense))
                            .on_hover_text(r.about);
                        let Some(open) = r.open else { return };
                        let over = pressed.hovered() || name.hovered();
                        let to = if open {
                            egui::vec2(0.0, 1.0)
                        } else {
                            egui::vec2(1.0, 0.0)
                        };
                        let tone = if over { colour::IVORY } else { colour::DIM };
                        head(ui, mark.center(), to, 4.0, tone);
                        if over {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if pressed.clicked() || name.clicked() {
                            asked = Some(Did::Fold);
                        }
                    });
                });
                flex.add_ui(item().basis(w_part), |ui| {
                    let said = RichText::new(r.said).color(colour::DIM);
                    let said = ui.add(egui::Label::new(said).truncate());
                    if !r.names.is_empty() {
                        said.on_hover_text(r.names);
                    }
                });
                flex.add_ui(item().basis(w_size), |ui| {
                    ui.label(RichText::new(size(r.bytes)).color(colour::DIM));
                });
                flex.add_ui(item().basis(w_moves), |ui| {
                    let Some((up, down)) = r.moves else { return };
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.horizontal(|ui| {
                        let earlier = arrow(ui, true, up && !running);
                        if earlier
                            .on_hover_text(tr("launcher.mods.load_earlier"))
                            .clicked()
                        {
                            asked = Some(Did::Move(true));
                        }
                        let later = arrow(ui, false, down && !running);
                        if later
                            .on_hover_text(tr("launcher.mods.load_later"))
                            .clicked()
                        {
                            asked = Some(Did::Move(false));
                        }
                    });
                });
                flex.add_ui(item().basis(w_switch).enabled(!running), |ui| {
                    let Some(mut to) = r.switch else { return };
                    // (a mod put in the folder is on)
                    if switch(ui, &mut to, true, r.name) {
                        asked = Some(Did::Switch(to));
                    }
                });
            });
    });
    ui.add_space(foot);
    asked
}

/// The rows of the files of the `n`th mod, those of each of its folders, under the mod's own: each
/// with its switch, and dim while the mod (`on`) is off.
fn under<'a>(
    ui: &mut egui::Ui,
    n: usize,
    folders: &[&'a [Mod]],
    on: bool,
    running: bool,
    asked: &mut Option<Asked<'a>>,
) {
    let several: usize = folders.iter().map(|files| files.len()).sum();
    let files = folders
        .iter()
        .flat_map(|files| files.iter().map(|m| (m, mods::host(files))));
    for (i, (m, host)) in files.enumerate() {
        let (about, said) = (m.path.display().to_string(), part(m, host));
        let r = Row {
            name: &m.name,
            about: &about,
            said: &said,
            names: "",
            bytes: m.size,
            lit: on && m.on,
            switch: Some(m.on),
            place: None,
            moves: None,
            open: None,
            child: Some((i == 0, i + 1 == several)),
        };
        if let Some(Did::Switch(to)) = line(ui, n, &r, running) {
            *asked = Some(Asked::File(m, to));
        }
    }
}

/// The rows of the list; what was asked in one of them, and the row whose files are to be shown
/// or no longer.
fn rows<'a>(
    ui: &mut egui::Ui,
    folder: &Path,
    packages: &'a [Package],
    loose: &'a [Mod],
    open_ones: &BTreeSet<String>,
    running: bool,
) -> (Option<Asked<'a>>, Option<String>) {
    let (mut asked, mut fold) = (None, None);
    // The loose files load first, and stand under one row; then the mods from the top down. One
    // turned off keeps its place, so turning it on moves no other's.
    // A row opens to its files where it has more than one, or one that is off in a mod that
    // is on.
    if let [first, ..] = loose {
        let several = loose.len() > 1;
        let open = several.then(|| open_ones.contains(""));
        let about = folder.display().to_string();
        let (said, names) = named(loose.iter());
        let r = Row {
            name: tr("launcher.mods.loose_files"),
            about: &about,
            said: &said,
            names: &names,
            bytes: loose.iter().map(|m| m.size).sum(),
            lit: loose.iter().any(|m| m.on),
            switch: (!several).then_some(first.on),
            place: Some(1),
            moves: None,
            open,
            child: None,
        };
        match line(ui, 1, &r, running) {
            Some(Did::Switch(to)) => asked = Some(Asked::File(first, to)),
            Some(Did::Fold) => fold = Some(String::new()),
            _ => {}
        }
        if open == Some(true) {
            under(ui, 1, &[loose], true, running, &mut asked);
        }
    }
    let before = 1 + usize::from(!loose.is_empty());
    for (at, p) in packages.iter().enumerate() {
        let key = p.name.to_lowercase();
        let opens = p.files().count() > 1 || p.files().any(|m| !m.on);
        let open = opens.then(|| open_ones.contains(&key));
        let about = p.path.display().to_string();
        let (said, names) = named(p.files());
        let r = Row {
            name: &p.name,
            about: &about,
            said: &said,
            names: &names,
            bytes: p.files().map(|m| m.size).sum(),
            lit: p.on,
            switch: Some(p.on),
            place: Some(before + at),
            moves: Some((at > 0, at + 1 < packages.len())),
            open,
            child: None,
        };
        let n = before + at;
        match line(ui, n, &r, running) {
            Some(Did::Switch(to)) => asked = Some(Asked::Folder(p, to)),
            Some(Did::Move(up)) => asked = Some(Asked::Move(p, up)),
            Some(Did::Fold) => fold = Some(key),
            None => {}
        }
        if open == Some(true) {
            let folders: Vec<&[Mod]> = p.folders.iter().map(Vec::as_slice).collect();
            under(ui, n, &folders, p.on, running, &mut asked);
        }
    }
    (asked, fold)
}

/// The folder's mods: a row for the loose files, then one for each mod in a folder of its own,
/// each with its switch and, where it is opened, a row for each of its files.
fn files(
    app: &mut App,
    ui: &mut egui::Ui,
    folder: &Path,
    found: &Result<(Vec<Package>, Vec<Mod>), String>,
) {
    caption(ui, tr("launcher.mods.in_the_folder"));
    ui.add_space(8.0);
    let (packages, loose) = match found {
        Ok(found) => found,
        Err(e) => {
            ui.colored_label(colour::ERROR, format!("{}: {e}", folder.display()));
            return;
        }
    };
    if packages.is_empty() && loose.is_empty() {
        dim(ui, tr("launcher.mods.no_dll_or_asi_file_in"));
    }
    let running = app.game.running();
    if running && !(packages.is_empty() && loose.is_empty()) {
        dim(ui, tr("launcher.mods.the_game_is_running_a_mod"));
        ui.add_space(6.0);
    }
    let with_hosts = hosts(packages, loose);
    if with_hosts.len() > 1 {
        let said = trf(
            "launcher.mods.more_than_one_of_the_mods",
            &[&with_hosts.join(", ")],
        );
        ui.add(egui::Label::new(RichText::new(said).color(colour::ERROR)).wrap());
        ui.add_space(6.0);
    }
    let (mut asked, mut fold) = (None, None);
    if !(packages.is_empty() && loose.is_empty()) {
        egui::Frame::new()
            .stroke(egui::Stroke::new(1.0_f32, colour::LINE))
            .corner_radius(tempo_theme::RADIUS)
            .show(ui, |ui| {
                // (one piece: each stripe meets the next, and the line down a mod's files is
                // whole)
                ui.spacing_mut().item_spacing.y = 0.0;
                header(ui);
                let open = &app.mods.open;
                (asked, fold) = rows(ui, folder, packages, loose, open, running);
            });
    }
    if let Some(key) = fold
        && !app.mods.open.remove(&key)
    {
        app.mods.open.insert(key);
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
    if usize::from(!loose.is_empty()) + packages.len() > 1 {
        ui.add_space(14.0);
        dim(ui, tr("launcher.mods.the_mods_load_from_the_top"));
    }
    ui.add_space(8.0);
    dim(ui, tr("launcher.mods.listed_a_mod_for_each_folder"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_row_the_page_reads_is_on_or_off_in_the_settings() {
        let s = option("mods");
        assert!(
            ["on", "off"]
                .iter()
                .all(|t| s.choices.iter().any(|c| c.text == *t))
        );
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
    fn a_mod_s_files_are_named_up_to_two_and_counted_past_them() {
        let two = folder("a", true, &["a.dll", "b.asi"]);
        assert_eq!(
            named(two.files()),
            ("a.dll, b.asi".to_owned(), String::new())
        );
        let many = folder("a", true, &["a.dll", "b.asi", "c.asi"]);
        let said = trf("common.files", &[&3]);
        assert_eq!(
            named(many.files()),
            (said, "a.dll\nb.asi\nc.asi".to_owned())
        );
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
        assert_eq!(part(&host, Some(&host)), tr("launcher.mods.plugin_host"));
        assert_eq!(
            part(&named("menu.asi", true), Some(&host)),
            trf("launcher.mods.loaded_by", &[&"ViceHook.dll"])
        );
        assert_eq!(part(&named("menu.asi", false), Some(&host)), "");
        assert_eq!(part(&named("menu.asi", true), None), "");
        assert_eq!(part(&named("other.dll", true), Some(&host)), "");
    }
}
