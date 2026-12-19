//! `tempo-launcher`: a window to pick the game, the player and the options,
//! and to run tempo (`tempo.exe` beside it) with its log in view.
//!
//! It keeps its choices in the data directory (`choices`), next to what
//! the runtime keeps there (the profiles, each title's folder), and runs
//! the game as a child process (`jobs`). It reads and writes the same
//! files the runtime does, through the same code (`tempo_core::profiles`,
//! `tempo_core::title`), and never the title's own files.

#![windows_subsystem = "windows"]

mod choices;
mod clip;
mod components;
mod jobs;
mod pages;
mod precompiled;
mod shortcut;
mod system;
mod update;

use std::path::PathBuf;

use eframe::egui;
use tempo_core::profiles::Profile;
use tempo_theme::text::{self, tr, trf};

use crate::choices::Choices;
use crate::jobs::{Job, State};

/// Libraries loaded by name from here on come from the system's folder
/// alone, never from the launcher's own, where a mod's `winmm.dll` or
/// `dxgi.dll` may lie for the game (the build does the same for the
/// libraries the executable imports, `build.rs`). A load by full path, as
/// the card's driver is loaded, goes on as before. The limit is this
/// process's: the game started from here searches as it always did, and
/// loads its mods.
///
/// From funk-larp v1.8.0 (its 269de6f, `launcher/src-tauri/src/main.rs`),
/// which has it from VODKA v0.8.1 (its 1b58668).
fn only_system_libraries() {
    // SAFETY: a plain call with a documented flag; if it fails the search
    // stays as it was.
    unsafe {
        windows_sys::Win32::System::LibraryLoader::SetDefaultDllDirectories(
            windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
    }
}

fn main() -> eframe::Result {
    // First: before anything loads a library.
    only_system_libraries();
    keep_panics();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("tempo")
            .with_icon(std::sync::Arc::new(
                eframe::icon_data::from_png_bytes(tempo_theme::ICON_PNG)
                    .expect("the launcher's icon is a PNG"),
            ))
            .with_inner_size([1040.0, 680.0])
            .with_min_inner_size([760.0, 480.0])
            // Wider, the cards and rows only stretch: past this the window
            // does not grow.
            .with_max_inner_size([1360.0, 8192.0]),
        ..Default::default()
    };
    eframe::run_native(
        "tempo",
        options,
        Box::new(|cc| {
            // (the language first: the look's fonts go by it)
            let app = App::new();
            tempo_theme::install(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}

/// A panic is written to `<data>/logs/launcher-crash.log` and shown in a
/// message box before the launcher ends: with no console, it would
/// otherwise end with nothing said.
fn keep_panics() {
    let file = tempo_core::Config::load()
        .map(|cfg| cfg.data_dir.join("logs"))
        .or_else(|_| std::env::current_exe().map(|exe| exe.with_file_name("logs")))
        .map(|dir| dir.join("launcher-crash.log"))
        .ok();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        let thread = std::thread::current();
        let text = format!(
            "{} launcher: panic on thread {:?}: {info}\n{}\n",
            jobs::stamp(),
            thread.name().unwrap_or("?"),
            std::backtrace::Backtrace::force_capture()
        );
        if let Some(file) = &file {
            use std::io::Write;
            let _ = std::fs::create_dir_all(file.parent().unwrap_or(file));
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file)
                .and_then(|mut f| f.write_all(text.as_bytes()));
        }
        let shown = format!(
            "{info}\n\nWritten to {}",
            file.as_deref()
                .map_or("no file".into(), |f| f.display().to_string())
        );
        message_box(&shown);
    }));
}

fn message_box(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, caption) = (wide(text), wide("tempo launcher stopped"));
    // SAFETY: two NUL-terminated strings that outlive the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONERROR,
        )
    };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Play,
    Settings,
    Mods,
    System,
    Logs,
    /// Not in the bar: opened from the profile on Play.
    Profiles,
}

impl Page {
    /// The pages of the bar, in its order.
    const BAR: [Page; 5] = [
        Page::Play,
        Page::Settings,
        Page::Mods,
        Page::System,
        Page::Logs,
    ];

    fn label(self) -> &'static str {
        match self {
            Page::Play => tr("common.play"),
            Page::Profiles => tr("common.profiles"),
            Page::Settings => tr("common.settings"),
            Page::Mods => tr("common.mods"),
            Page::System => tr("common.system"),
            Page::Logs => tr("common.logs"),
        }
    }
}

/// The launcher's version, as the bar and the System page show it.
pub const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));

pub struct App {
    /// The data directory, or why there is none.
    data: Result<PathBuf, String>,
    /// `tempo.exe`, beside the launcher.
    tempo: PathBuf,
    choices: Choices,
    game: Job,
    /// `tempo precompile`, from the System page's Shaders tab.
    precompile: Job,
    /// The precompile ran at the last frame: its end is seen once.
    precompiling: bool,
    page: Page,
    /// Every profile, the default first, as last read.
    profiles: Vec<Profile>,
    play: pages::play::Play,
    profiles_page: pages::profiles::ProfilesPage,
    /// The Settings page's tab, and the tab of its Advanced tab.
    settings_tab: usize,
    settings_advanced: usize,
    logs: pages::logs::LogsPage,
    mods: pages::mods::ModsPage,
    /// The System page's tab, and what its tabs keep.
    system_tab: pages::system::Tab,
    system_page: pages::system::SystemPage,
    shaders: pages::shaders::ShadersPage,
    components: pages::components::ComponentsPage,
    updates: pages::updates::UpdatesPage,
    /// The cache directory, if there is one.
    cache: Option<PathBuf>,
    /// `tempo check`'s answer, once asked.
    system: Option<std::sync::Arc<std::sync::OnceLock<Result<system::System, String>>>>,
    /// The window was asked to close while the game runs.
    closing: bool,
    /// The last thing that went wrong outside a page, shown under the pages.
    note: Option<String>,
}

impl App {
    fn new() -> App {
        let config = tempo_core::Config::load().map_err(|e| format!("{e:#}"));
        let cache = config.as_ref().ok().map(|cfg| cfg.cache_dir.clone());
        let data = config.map(|cfg| cfg.data_dir);
        let choices = data.as_deref().map(Choices::load).unwrap_or_default();
        let tempo = std::env::current_exe()
            .map(|exe| exe.with_file_name("tempo.exe"))
            .unwrap_or_else(|_| PathBuf::from("tempo.exe"));
        let mut app = App {
            data,
            tempo,
            choices,
            game: Job::default(),
            precompile: Job::default(),
            precompiling: false,
            page: Page::Play,
            profiles: Vec::new(),
            play: Default::default(),
            profiles_page: Default::default(),
            settings_tab: 0,
            settings_advanced: 0,
            logs: Default::default(),
            mods: Default::default(),
            system_tab: pages::system::Tab::Shaders,
            system_page: Default::default(),
            shaders: Default::default(),
            components: Default::default(),
            updates: pages::updates::UpdatesPage::started_with(std::env::args()),
            cache,
            system: None,
            closing: false,
            note: None,
        };
        // What an update renamed away, this launcher's earlier program among it.
        if let Some(install) = app.tempo.parent() {
            update::clear_old(install.to_owned());
        }
        app.reload_profiles();
        app.move_launch_options();
        app.read_language();
        app
    }

    /// Takes the language of the texts from the `language` option of the chosen title's
    /// settings file; the launcher's environment wins over it, as for a run, and Windows' own
    /// language stands where neither names one. True when the language changed.
    fn read_language(&mut self) -> bool {
        let named = |code: String| text::Language::from_code(&code);
        let file = || {
            let path = jobs::settings_file(self.data.as_ref().ok()?, self.choices.game.as_ref()?)?;
            let parsed =
                tempo_game::settings::file::File::parse(&std::fs::read_to_string(path).ok()?);
            let written = parsed.entries().filter(|e| e.key == "language").last()?;
            named(written.value.to_owned())
        };
        let language = std::env::var(text::VARIABLE)
            .ok()
            .and_then(named)
            .or_else(file)
            .unwrap_or_else(text::Language::system);
        let changed = language != text::language();
        text::set(language);
        changed
    }

    /// Reads the language again after a change of the settings file or of the game chosen:
    /// the fonts go by it.
    pub(crate) fn follow_language(&mut self, ctx: &egui::Context) {
        if self.read_language() {
            ctx.set_fonts(tempo_theme::fonts());
        }
    }

    /// The options read at the start that an earlier launcher kept in its own file, moved
    /// into the chosen title's settings file, where the game's menu shows them too.
    pub(crate) fn move_launch_options(&mut self) {
        let (Ok(data), Some(game)) = (&self.data, &self.choices.game) else {
            return;
        };
        let Some(path) = jobs::settings_file(data, game) else {
            return;
        };
        match self.choices.move_launch_options(&path) {
            Ok(false) => {}
            Ok(true) => {
                if let Err(e) = self.choices.save(data) {
                    self.note = Some(format!("{}: {e}", data.display()));
                }
            }
            Err(e) => self.note = Some(format!("{}: {e}", path.display())),
        }
    }

    /// Reads the profiles again; the profile chosen falls back to the
    /// default if it is gone.
    fn reload_profiles(&mut self) {
        let Ok(data) = &self.data else { return };
        match tempo_core::profiles::list(data) {
            Ok(list) => self.profiles = list,
            Err(e) => {
                self.profiles = vec![tempo_core::profiles::default_profile()];
                self.note = Some(format!("{e:#}"));
            }
        }
        if let Some(name) = &self.choices.profile
            && !self
                .profiles
                .iter()
                .any(|p| p.gamertag.eq_ignore_ascii_case(name))
        {
            self.choices.profile = None;
        }
    }

    /// Shows the System page at `tab`.
    fn open_system(&mut self, tab: pages::system::Tab) {
        self.page = Page::System;
        self.system_tab = tab;
    }

    /// The title's folder under the data directory, if a game is chosen.
    fn title_folder(&self) -> Option<PathBuf> {
        let data = self.data.as_ref().ok()?;
        let game = self.choices.game.as_ref()?;
        let title = tempo_core::title::Title::beside(game.parent()?);
        Some(data.join(title.folder_name()))
    }

    /// The display driver's version, once the system check has it.
    fn driver(&self) -> Option<String> {
        let system = self.system.as_ref()?.get()?.as_ref().ok()?;
        system.driver().map(str::to_owned)
    }

    /// Keeps the record of a precompile that has just ended well, so the
    /// pages can say the shaders are made in later sessions too.
    fn precompile_ended(&mut self) {
        let running = self.precompile.running();
        let ended = std::mem::replace(&mut self.precompiling, running) && !running;
        if !ended || !matches!(self.precompile.state, State::Ended { code: Some(0), .. }) {
            return;
        }
        let made = pages::shaders::last_line(self).and_then(|l| precompiled::made(&l));
        if let (Some(pipelines), Ok(data), Some(cache)) = (made, &self.data, &self.cache) {
            let facts = precompiled::facts(&self.tempo, cache, self.driver().as_deref());
            let _ = precompiled::save(data, &precompiled::record(&facts, pipelines));
        }
    }

    /// The bar across the top: the mark, the name, the version and how the run
    /// stands on the left, the pages on the right, the one shown in ivory.
    fn bar(&mut self, ui: &mut egui::Ui) {
        use tempo_theme::colour;
        ui.horizontal_centered(|ui| {
            let (mark, _) = ui.allocate_exact_size(egui::vec2(22.0, 26.0), egui::Sense::hover());
            tempo_theme::mark(ui.painter(), mark);
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("tempo")
                    .font(tempo_theme::bold(19.0))
                    .color(colour::IVORY),
            );
            ui.label(egui::RichText::new(VERSION).size(12.5).color(colour::DIM));
            ui.add_space(10.0);
            let tone = if self.game.running() {
                colour::AMBER
            } else {
                colour::DIM
            };
            // The pages' names keep their room at the right: what stands before them is cut
            // short where a narrow window, or a language's longer words, leave it less.
            let pages: f32 = Page::BAR
                .iter()
                .map(|p| pages::text_width(ui, p.label(), tempo_theme::semibold(15.0)) + 22.0)
                .sum();
            let cut = |ui: &mut egui::Ui, label: egui::Label| {
                let room = ui.available_width() - pages;
                (room > 30.0).then(|| {
                    ui.scope(|ui| {
                        ui.set_max_width(room);
                        ui.add(label.truncate())
                    })
                    .inner
                })
            };
            let notice = pages::updates::notice(self);
            let stands = status(&self.game.state);
            // Where there is no room for both, that nothing runs gives its place to the notice.
            let both = |(said, _): &(String, egui::Color32)| {
                let body = egui::TextStyle::Body.resolve(ui.style());
                let gap = ui.spacing().item_spacing.x;
                pages::text_width(ui, &stands, body.clone())
                    + pages::text_width(ui, said, body)
                    + 6.0
                    + 2.0 * gap
            };
            let idle = matches!(self.game.state, State::Idle);
            let room = ui.available_width() - pages;
            if !(idle && notice.as_ref().is_some_and(|n| both(n) > room)) {
                cut(
                    ui,
                    egui::Label::new(egui::RichText::new(stands).color(tone)),
                );
            }
            // The precompile holds Play back: said on every page.
            if self.precompile.running() && !self.game.running() {
                let shown = match pages::shaders::progress_now(self) {
                    Some((made, of)) => trf(
                        "launcher.main.precompiling_shaders_percent",
                        &[&(made * 100 / of.max(1))],
                    ),
                    None => tr("launcher.main.precompiling_shaders").to_owned(),
                };
                ui.add_space(6.0);
                let (dot, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.0, colour::AMBER);
                let link = egui::Label::new(egui::RichText::new(shown).color(colour::AMBER))
                    .sense(egui::Sense::click());
                if let Some(link) = cut(ui, link) {
                    if link.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if link.clicked() {
                        self.open_system(pages::system::Tab::Shaders);
                    }
                }
            }
            // A newer version, or the one an update has just put in: its tab says the rest.
            if let Some((said, tone)) = notice {
                ui.add_space(6.0);
                let link = egui::Label::new(egui::RichText::new(said).color(tone))
                    .sense(egui::Sense::click());
                if let Some(link) = cut(ui, link) {
                    if link.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if link.clicked() {
                        self.open_system(pages::system::Tab::Updates);
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 22.0;
                for page in Page::BAR.into_iter().rev() {
                    // The profiles are Play's.
                    let shown =
                        self.page == page || (page == Page::Play && self.page == Page::Profiles);
                    let text = egui::RichText::new(page.label());
                    let text = if shown {
                        text.font(tempo_theme::semibold(15.0)).color(colour::IVORY)
                    } else {
                        text.size(15.0).color(colour::DIM)
                    };
                    let tab = ui.add(egui::Label::new(text).sense(egui::Sense::click()));
                    if tab.hovered() && self.page != page {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if tab.clicked() {
                        self.page = page;
                    }
                }
            });
        });
    }

    /// Asks before the window closes while the game runs: its output goes
    /// to the launcher, and a closed launcher would leave it nowhere to go.
    fn closing(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && self.game.running() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.closing = true;
        }
        if !self.closing {
            return;
        }
        let modal = egui::Modal::new(egui::Id::new("closing")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading(tr("launcher.main.the_game_is_running"));
            ui.add_space(6.0);
            ui.label(tr("launcher.main.closing_the_launcher_stops_it_as"));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui
                    .button(tr("launcher.main.stop_the_game_and_close"))
                    .clicked()
                {
                    self.game.stop();
                    self.closing = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if ui.button(tr("common.cancel")).clicked() {
                    self.closing = false;
                }
            });
        });
        if modal.should_close() {
            self.closing = false;
        }
    }
}

/// One line on how the run stands.
fn status(state: &State) -> String {
    match state {
        State::Idle => tr("launcher.main.not_running").to_owned(),
        State::Running { since } => trf("launcher.main.running", &[&clock(since.elapsed())]),
        State::Ended {
            code: Some(0) | None,
            after,
        } => trf("launcher.main.ended_after", &[&clock(*after)]),
        State::Ended {
            code: Some(code),
            after,
        } => trf(
            "launcher.main.ended_after_with_code",
            &[&clock(*after), &format!("{code:#X}")],
        ),
        State::Stopped { after } => trf("launcher.main.stopped_after", &[&clock(*after)]),
        State::Failed(_) => tr("launcher.main.did_not_start").to_owned(),
    }
}

/// `m:ss`, or `h:mm:ss` past an hour.
fn clock(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Opens `path` in Explorer.
fn open_folder(path: &std::path::Path) {
    let _ = std::process::Command::new("explorer").arg(path).spawn();
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.system.is_none() && self.tempo.is_file() {
            self.system = Some(system::check(&self.tempo, &ctx));
        }
        self.game.poll();
        self.precompile.poll();
        self.precompile_ended();
        pages::updates::poll(self, &ctx);
        if self.game.running() || self.precompile.running() {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        let before = self.choices.clone();
        egui::Panel::top("pages")
            .resizable(false)
            .exact_size(56.0)
            .frame(
                egui::Frame::new()
                    .fill(tempo_theme::colour::BLACK)
                    .inner_margin(egui::Margin::symmetric(22, 0)),
            )
            .show_inside(ui, |ui| self.bar(ui));
        let body = egui::Frame::new()
            .fill(tempo_theme::colour::BODY)
            .inner_margin(egui::Margin::same(22));
        egui::CentralPanel::default()
            .frame(body)
            .show_inside(ui, |ui| {
                if let Err(why) = &self.data {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        trf("launcher.main.no_data_directory", &[why]),
                    );
                    return;
                }
                match self.page {
                    Page::Play => pages::play::ui(self, ui),
                    Page::Profiles => pages::profiles::ui(self, ui),
                    Page::Settings => pages::settings::ui(self, ui),
                    Page::Mods => pages::mods::ui(self, ui),
                    Page::System => pages::system::ui(self, ui),
                    Page::Logs => pages::logs::ui(self, ui),
                }
                if let Some(note) = &self.note {
                    ui.add_space(12.0);
                    ui.colored_label(ui.visuals().warn_fg_color, note);
                }
            });
        if self.choices != before {
            if let Ok(data) = &self.data
                && let Err(e) = self.choices.save(data)
            {
                self.note = Some(format!("{}: {e}", choices::FILE));
            }
            // Another game's settings file may name another language.
            if self.choices.game != before.game {
                self.follow_language(&ctx);
            }
        }
        self.closing(&ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_id_the_launcher_shows_is_a_text_s() {
        fn sources(dir: &std::path::Path, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    sources(&path, out);
                } else if path.extension().is_some_and(|x| x == "rs") {
                    out.push(std::fs::read_to_string(path).unwrap());
                }
            }
        }
        let mut files = Vec::new();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        sources(&src, &mut files);
        let mut lacking: Vec<String> = files
            .iter()
            .flat_map(|f| text::literals(f))
            .filter(|id| !text::known(id))
            .map(|id| format!("lacks {id:?}"))
            .collect();
        lacking.sort();
        lacking.dedup();
        assert!(
            lacking.is_empty(),
            "the files of tempo_theme::text:\n{}",
            lacking.join("\n")
        );
    }

    /// Whether a value's text is words to translate: it holds a word of three letters or more
    /// that is not all capitals (an acronym), and is not a name written alike in every
    /// language.
    fn words(text: &str) -> bool {
        const NAMES: [&str; 12] = [
            "tempo",
            "DualSense",
            "Series X",
            "Series S",
            "PlayStation",
            "Xbox",
            "Streamline",
            "DittoSR",
            "XeSS",
            "Ditto",
            "Skodar",
            "RenoDRT",
        ];
        let word = text
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|run| run.len() >= 3 && run.chars().any(|c| c.is_ascii_lowercase()));
        word && !NAMES.contains(&text) && text::Language::ALL.iter().all(|l| l.name() != text)
    }

    /// The settings' texts that are shown in the player's language, each with its id: the
    /// pages' names and the lines under them, the headings and, for the options of the pages
    /// that are not advanced (those keep their texts in English), their names, what they do,
    /// what they need and their choices that are words.
    fn settings_texts() -> Vec<(String, String)> {
        use tempo_game::settings::{Page, SECTIONS, SETTINGS, choice_id, shown};
        let mut texts = Vec::new();
        for page in Page::ALL {
            texts.push((page.name_id(), page.name().to_owned()));
            texts.push((page.about_id(), page.about().to_owned()));
        }
        for section in SECTIONS.iter().filter(|s| words(s.title)) {
            texts.push((section.title_id(), section.title.to_owned()));
        }
        for s in SETTINGS.iter().filter(|s| !s.page.advanced()) {
            texts.push((s.label_id(), s.label.to_owned()));
            texts.push((s.about_id(), s.about.to_owned()));
            texts.extend(s.needs().map(|n| (n.reason_id(), n.reason.to_owned())));
            let values = s.choices.iter().map(|c| c.text).chain(s.default_value());
            let values = values.filter(|v| words(&shown(v)));
            texts.extend(values.map(|v| (choice_id(v), shown(v))));
        }
        texts
    }

    #[test]
    fn the_settings_texts_are_in_the_files_as_the_settings_write_them() {
        let texts = settings_texts();
        let mut wrong = Vec::new();
        for (id, english) in &texts {
            match text::english(id) {
                Some(file) if file == english => {}
                Some(file) => wrong.push(format!(
                    "{id}: en.json has {file:?}, the settings {english:?}"
                )),
                None => wrong.push(format!("lacks {id} ({english:?})")),
            }
        }
        // And the ids of the settings' kinds are all of some text of theirs.
        const MADE: [&str; 5] = ["settings.", "pages.", "sections.", "needs.", "choices."];
        for id in text::ids().filter(|id| MADE.iter().any(|made| id.starts_with(made))) {
            if !texts.iter().any(|(made, _)| made == id) {
                wrong.push(format!("{id} is no text of the settings"));
            }
        }
        wrong.sort();
        wrong.dedup();
        assert!(
            wrong.is_empty(),
            "the files of tempo_theme::text:\n{}",
            wrong.join("\n")
        );
    }

    #[test]
    fn a_language_s_name_is_its_choice_s_text() {
        let row = tempo_game::settings::SETTINGS
            .iter()
            .find(|s| s.key == "language")
            .expect("the language is a row of the settings");
        let codes: Vec<&str> = row.choices.iter().skip(1).map(|c| c.text).collect();
        let ours: Vec<&str> = text::Language::ALL.iter().map(|l| l.code()).collect();
        assert_eq!(codes, ours);
        for language in text::Language::ALL {
            assert_eq!(
                tempo_game::settings::shown(language.code()),
                language.name()
            );
        }
    }

    #[test]
    fn the_clock_shows_hours_only_past_one() {
        assert_eq!(clock(std::time::Duration::from_secs(75)), "1:15");
        assert_eq!(clock(std::time::Duration::from_secs(3_725)), "1:02:05");
    }
}
