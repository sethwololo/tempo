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
mod components;
mod folders;
mod jobs;
mod pads;
mod pages;
mod precompiled;
#[cfg(test)]
mod samples;
mod saves;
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
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([980.0, 600.0])
            // Wider, the rows only stretch: past this the window does not grow.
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
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        // (looked for now: the player may have moved it)
        let file = tempo_core::Config::load()
            .map(|cfg| cfg.data_dir.join("logs"))
            .or_else(|_| std::env::current_exe().map(|exe| exe.with_file_name("logs")))
            .map(|dir| dir.join("launcher-crash.log"))
            .ok();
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

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Page {
    Play,
    Settings,
    Profiles,
    Mods,
    Benchmark,
    System,
    Logs,
}

impl Page {
    /// The pages of the bar, in its order.
    const BAR: [Page; 7] = [
        Page::Play,
        Page::Settings,
        Page::Profiles,
        Page::Mods,
        Page::Benchmark,
        Page::System,
        Page::Logs,
    ];

    fn label(self) -> &'static str {
        match self {
            Page::Play => tr("common.play"),
            Page::Profiles => tr("common.profiles"),
            Page::Settings => tr("common.settings"),
            Page::Mods => tr("common.mods"),
            Page::Benchmark => tr("benchmark.name"),
            Page::System => tr("common.system"),
            Page::Logs => tr("common.logs"),
        }
    }
}

/// The launcher's version, as the bar and the System page show it.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct App {
    /// The data directory, or why there is none.
    data: Result<PathBuf, String>,
    /// `tempo.exe`, beside the launcher.
    tempo: PathBuf,
    choices: Choices,
    game: Job,
    /// The last run of the game, or the one that goes, is a benchmark's.
    measuring: bool,
    /// `tempo precompile`, from the System page's Shaders tab.
    precompile: Job,
    /// The precompile ran at the last frame: its end is seen once.
    precompiling: bool,
    /// `tempo textures`, from the same tab.
    textures: Job,
    page: Page,
    /// The page shown at the last frame: the profiles are read again as Play or Profiles opens.
    shown: Page,
    /// The game ran at the last frame: the profiles are read again as it ends (its picker may
    /// have changed them).
    ran: bool,
    /// Every profile, the default first, as last read.
    profiles: Vec<Profile>,
    /// The XUID of the profile in use, which the game opens with.
    in_use: u64,
    /// The player is asked who plays as Play is pressed.
    asks: bool,
    /// The profiles removed with their saves kept, which can be brought back.
    removed: Vec<Profile>,
    /// Each profile's saves (its XUID's) for the game chosen, as last read.
    saves: Vec<(u64, tempo_core::profiles::Saves)>,
    play: pages::play::Play,
    profiles_page: pages::profiles::ProfilesPage,
    settings: pages::settings::SettingsPage,
    /// The preset pressed, until this computer has been looked at: it goes by the card.
    preset: Option<tempo_game::settings::presets::Preset>,
    /// What this computer has that some options go by.
    around: pages::options::Around,
    logs: pages::logs::LogsPage,
    mods: pages::mods::ModsPage,
    benchmark: pages::benchmark::BenchmarkPage,
    /// The System page's tab, and what its tabs keep.
    system_tab: pages::system::Tab,
    system_page: pages::system::SystemPage,
    shaders: pages::shaders::ShadersPage,
    components: pages::components::ComponentsPage,
    folders: pages::folders::FoldersPage,
    updates: pages::updates::UpdatesPage,
    /// The cache directory, if there is one.
    cache: Option<PathBuf>,
    /// `tempo check`'s answer, once asked.
    system: Option<std::sync::Arc<std::sync::OnceLock<Result<system::System, String>>>>,
    /// The window was asked to close while the game runs.
    closing: bool,
    /// The last thing that went wrong outside a page, shown under every page until put away.
    note: Option<String>,
    /// The first start's steps, in the pages' place until they are done with.
    welcome: Option<pages::welcome::Welcome>,
}

impl App {
    fn new() -> App {
        let config = tempo_core::Config::load().map_err(|e| format!("{e:#}"));
        let cache = config.as_ref().ok().map(|cfg| cfg.cache_dir.clone());
        let tempo = std::env::current_exe()
            .map(|exe| exe.with_file_name("tempo.exe"))
            .unwrap_or_else(|_| PathBuf::from("tempo.exe"));
        let mut app = App::at(config.map(|cfg| cfg.data_dir), cache, tempo);
        // What an update renamed away, this launcher's earlier program among it.
        if let Some(install) = app.tempo.parent() {
            update::clear_old(install.to_owned());
        }
        app.move_launch_options();
        app.read_language();
        if let Ok(data) = &app.data {
            saves::mend_all(data);
            let said = tempo_core::folders::find(tempo_core::folders::Folder::Data);
            let moved = said.is_ok_and(|(_, said)| said == tempo_core::folders::Said::Player);
            let first = pages::welcome::first_start(data, moved, &app.choices);
            app.welcome = first.then(Default::default);
        }
        app
    }

    /// The launcher of the program `tempo`, with what is kept in `data`.
    fn at(data: Result<PathBuf, String>, cache: Option<PathBuf>, tempo: PathBuf) -> App {
        let choices = data.as_deref().map(Choices::load).unwrap_or_default();
        let mut app = App {
            data,
            tempo,
            choices,
            game: Job::default(),
            measuring: false,
            precompile: Job::default(),
            precompiling: false,
            textures: Job::default(),
            page: Page::Play,
            shown: Page::Play,
            ran: false,
            profiles: Vec::new(),
            in_use: tempo_core::profiles::default_profile().xuid,
            asks: false,
            removed: Vec::new(),
            saves: Vec::new(),
            play: Default::default(),
            profiles_page: Default::default(),
            settings: Default::default(),
            preset: None,
            around: Default::default(),
            logs: Default::default(),
            mods: Default::default(),
            benchmark: Default::default(),
            system_tab: pages::system::Tab::Shaders,
            system_page: Default::default(),
            shaders: Default::default(),
            components: Default::default(),
            folders: Default::default(),
            updates: pages::updates::UpdatesPage::started_with(std::env::args()),
            cache,
            system: None,
            closing: false,
            note: None,
            welcome: None,
        };
        app.reload_profiles();
        app
    }

    /// Takes the language of the texts from the `language` option of the chosen title's
    /// settings file, or as it was chosen before any game was; the launcher's environment wins
    /// over it, as for a run, and Windows' own language stands where none names one. True when
    /// the language changed.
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
            .or_else(|| named(self.choices.at_launch.get("language")?.clone()))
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

    /// Reads the profiles again: the list, the one in use, whether the player is asked who plays,
    /// those that can be brought back, and each one's saves for the game chosen. The profile an
    /// earlier launcher kept in its own file is made the one in use first.
    pub(crate) fn reload_profiles(&mut self) {
        use tempo_core::profiles;
        let Ok(data) = self.data.clone() else { return };
        if let Some(name) = self.choices.profile.take() {
            let earlier = profiles::list(&data).ok().and_then(|list| {
                list.into_iter()
                    .find(|p| p.gamertag.eq_ignore_ascii_case(&name))
            });
            if let Some(p) = earlier
                && let Err(e) = profiles::use_profile(&data, p.xuid)
            {
                self.note = Some(format!("{e:#}"));
            }
            if let Err(e) = self.choices.save(&data) {
                self.note = Some(format!("{}: {e}", choices::FILE));
            }
        }
        let read = || -> anyhow::Result<_> {
            Ok((
                profiles::list(&data)?,
                profiles::in_use(&data)?.xuid,
                profiles::asks(&data)?,
                profiles::removed(&data)?,
            ))
        };
        (self.profiles, self.in_use, self.asks, self.removed) = match read() {
            Ok(read) => read,
            Err(e) => {
                self.note = Some(format!("{e:#}"));
                let first = profiles::default_profile();
                let xuid = first.xuid;
                (vec![first], xuid, false, Vec::new())
            }
        };
        self.saves = match self.title_folder() {
            Some(title) => self
                .profiles
                .iter()
                .chain(&self.removed)
                .map(|p| {
                    let folder = profiles::saves_folder(&title.join("saves"), p.xuid);
                    (p.xuid, profiles::saves(&folder))
                })
                .collect(),
            None => Vec::new(),
        };
    }

    /// The saves of the profile `xuid` for the game chosen, as last read; `None` with no game
    /// chosen.
    fn saves_of(&self, xuid: u64) -> Option<tempo_core::profiles::Saves> {
        self.title_folder()?;
        Some(
            self.saves
                .iter()
                .find(|(x, _)| *x == xuid)
                .map(|(_, s)| *s)
                .unwrap_or_default(),
        )
    }

    /// The profile in use.
    fn player(&self) -> Profile {
        self.profiles
            .iter()
            .find(|p| p.xuid == self.in_use)
            .cloned()
            .unwrap_or_else(tempo_core::profiles::default_profile)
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

    /// The shaders or the texture packs are being made: the game and what changes its files wait.
    fn making(&self) -> bool {
        self.precompile.running() || self.textures.running()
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

    /// The bar across the top: the mark and the name, the pages, the one shown on an amber line,
    /// and at the right the version and what goes on whatever page is shown.
    fn bar(&mut self, ui: &mut egui::Ui) {
        use tempo_theme::colour;
        let whole = ui.max_rect();
        let window = whole.expand2(egui::vec2(pages::SIDE, 0.0));
        ui.painter().with_clip_rect(window).hline(
            window.x_range(),
            window.bottom() - 0.5,
            egui::Stroke::new(1.0_f32, colour::LINE),
        );
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let (mark, _) = ui.allocate_exact_size(egui::vec2(23.0, 27.0), egui::Sense::hover());
            tempo_theme::mark(ui.painter(), mark);
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new("tempo")
                    .font(tempo_theme::bold(21.0))
                    .color(colour::IVORY),
            );
            if self.welcome.is_some() {
                pages::welcome::skip(self, ui);
                return;
            }
            ui.add_space(40.0);
            ui.spacing_mut().item_spacing.x = 26.0;
            let waits = !self.components.asking().is_empty();
            for page in Page::BAR {
                let marked = waits && page == Page::System;
                if pages::tab(ui, page.label(), self.page == page, whole.height(), marked) {
                    self.page = page;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                let version = egui::RichText::new(VERSION).monospace().size(13.0);
                ui.label(version.color(colour::DIM));
                self.goes_on(ui);
            });
        });
    }

    /// What goes on, at the bar's right: a newer version or the one just put in, the shaders
    /// being compiled, and how long the game has run.
    fn goes_on(&mut self, ui: &mut egui::Ui) {
        // Where the pages' names leave no room for a whole word it is not said: each page
        // says its own.
        let fits = |ui: &egui::Ui, said: &str| {
            let wide = pages::text_width(ui, said, egui::FontId::proportional(14.0));
            wide + 26.0 < ui.available_width()
        };
        if let Some(said) = pages::updates::notice(self)
            && fits(ui, &said)
            && pages::link(ui, &said, 14.0).clicked()
        {
            self.open_system(pages::system::Tab::Updates);
        }
        if let Some(percent) = self.components.percent() {
            let said = trf("launcher.main.installing_components_percent", &[&percent]);
            if fits(ui, &said) && pages::link(ui, &said, 14.0).clicked() {
                self.open_system(pages::system::Tab::Components);
            }
        }
        if self.precompile.running() {
            let said = match pages::shaders::progress_now(self) {
                Some((made, of)) => trf(
                    "launcher.main.compiling_shaders_percent",
                    &[&(made * 100 / of.max(1))],
                ),
                None => tr("launcher.play.compiling_shaders").to_owned(),
            };
            if fits(ui, &said) && pages::link(ui, &said, 14.0).clicked() {
                self.open_system(pages::system::Tab::Shaders);
            }
        }
        if self.textures.running() {
            let said = match pages::textures::progress(self) {
                Some((read, of)) => trf(
                    "launcher.main.packing_textures_percent",
                    &[&(read * 100 / of.max(1))],
                ),
                None => tr("launcher.textures.packing").to_owned(),
            };
            if fits(ui, &said) && pages::link(ui, &said, 14.0).clicked() {
                self.open_system(pages::system::Tab::Shaders);
            }
        }
        if let State::Running { since } = self.game.state {
            let said = trf("launcher.main.running", &[&clock(since.elapsed())]);
            if fits(ui, &said) {
                ui.label(egui::RichText::new(said).size(14.0));
            }
        }
    }

    /// The last thing that went wrong outside a page, along the foot until it is put away.
    fn noted(&mut self, ui: &mut egui::Ui) {
        let Some(note) = self.note.clone() else {
            return;
        };
        let frame = egui::Frame::new()
            .fill(tempo_theme::colour::PANEL)
            .inner_margin(egui::Margin::symmetric(pages::SIDE as i8, 12));
        let put_away = egui::Panel::bottom("note")
            .resizable(false)
            .frame(frame)
            .show_inside(ui, |ui| {
                let error = tempo_theme::colour::ERROR;
                ui.add(egui::Label::new(egui::RichText::new(note).color(error)).wrap());
                pages::link(ui, tr("launcher.main.put_away"), 14.0).clicked()
            });
        if put_away.inner {
            self.note = None;
        }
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
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.watch(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.whole(ui);
    }
}

impl App {
    /// What runs beside the window, looked at while it is minimized too: the game may ask to be
    /// started again then.
    fn watch(&mut self, ctx: &egui::Context) {
        // (what a run finds is asked again)
        if self.around.files_changed(&self.tempo) {
            self.system = None;
        }
        if self.system.is_none() && self.tempo.is_file() {
            self.system = Some(system::check(&self.tempo, ctx));
        }
        let again = self.game.poll();
        let running = self.game.running();
        if std::mem::replace(&mut self.ran, running) && !running {
            self.reload_profiles();
            if self.measuring {
                self.benchmark.look_again();
            }
        }
        // Asked for in the game's own menu.
        if again {
            pages::play::start(self, ctx);
        }
        self.precompile.poll();
        self.precompile_ended();
        self.textures.poll();
        pages::updates::poll(self, ctx);
        pages::components::poll(self, ctx);
        if self.game.running() || self.making() {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    /// The whole window.
    fn whole(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let before = self.choices.clone();
        egui::Panel::top("pages")
            .resizable(false)
            .show_separator_line(false)
            .exact_size(58.0)
            .frame(
                egui::Frame::new()
                    .fill(tempo_theme::colour::GROUND)
                    .inner_margin(egui::Margin::symmetric(pages::SIDE as i8, 0)),
            )
            .show_inside(ui, |ui| self.bar(ui));
        if self.page != self.shown {
            self.shown = self.page;
            self.components.seen();
            if matches!(self.page, Page::Play | Page::Profiles) {
                self.reload_profiles();
            }
        }
        self.noted(ui);
        // Play, Settings and Profiles lay the whole body out themselves, as the first start does.
        let around = match self.page {
            _ if self.welcome.is_some() => egui::Margin::ZERO,
            Page::Play | Page::Settings | Page::Profiles if self.data.is_ok() => egui::Margin::ZERO,
            _ => egui::Margin::symmetric(pages::SIDE as i8, 24),
        };
        let body = egui::Frame::new()
            .fill(tempo_theme::colour::GROUND)
            .inner_margin(around);
        egui::CentralPanel::default()
            .frame(body)
            .show_inside(ui, |ui| {
                if let Err(why) = &self.data {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        trf("launcher.main.no_data_directory", &[why]),
                    );
                    ui.add_space(12.0);
                    egui::ScrollArea::vertical()
                        .auto_shrink(false)
                        .show(ui, |ui| pages::folders::ui(self, ui));
                    return;
                }
                if self.welcome.is_some() {
                    pages::welcome::ui(self, ui);
                    return;
                }
                // Each under an id of its own: how far one was scrolled is not where another opens.
                ui.push_id(self.page, |ui| match self.page {
                    Page::Play => pages::play::ui(self, ui),
                    Page::Profiles => pages::profiles::ui(self, ui),
                    Page::Settings => pages::settings::ui(self, ui),
                    Page::Mods => pages::mods::ui(self, ui),
                    Page::Benchmark => pages::benchmark::ui(self, ui),
                    Page::System => pages::system::ui(self, ui),
                    Page::Logs => pages::logs::ui(self, ui),
                });
            });
        if self.choices != before {
            if let Ok(data) = &self.data
                && let Err(e) = self.choices.save(data)
            {
                self.note = Some(format!("{}: {e}", choices::FILE));
            }
            // Another game's settings file may name another language, and its saves are others.
            if self.choices.game != before.game {
                self.move_launch_options();
                self.follow_language(&ctx);
                self.reload_profiles();
            }
        }
        pages::folders::over(self, &ctx);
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

    /// Whether a value's text is words to translate: it holds a word of two letters or more
    /// that is not all capitals (an acronym), and is not a name written alike in every
    /// language.
    fn words(text: &str) -> bool {
        const NAMES: [&str; 9] = [
            "DualSense",
            "Series X",
            "Series S",
            "PlayStation",
            "Xbox",
            "XeSS",
            "RenoDRT",
            "Español (México)",
            "Polski",
        ];
        let word = text
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|run| run.len() >= 2 && run.chars().any(|c| c.is_ascii_lowercase()));
        word && !NAMES.contains(&text) && text::Language::ALL.iter().all(|l| l.name() != text)
    }

    /// The texts of the settings, each with its id: the pages' names, the headings and, for the
    /// options a page has, their names, what they do, and their choices and defaults that are
    /// words.
    fn settings_texts() -> Vec<(String, String)> {
        use tempo_game::settings::{Console, Page, SECTIONS, choice_id, placed, shown};
        let mut texts = Vec::new();
        texts.extend(Page::ALL.iter().map(|p| (p.name_id(), p.name().to_owned())));
        for section in SECTIONS.iter().filter(|s| words(s.title)) {
            texts.push((section.title_id(), section.title.to_owned()));
        }
        for s in placed().iter().map(|p| p.setting) {
            texts.push((s.label_id(), s.label.to_owned()));
            texts.push((s.about_id(), s.about.to_owned()));
            let defaults = [Console::SeriesX, Console::SeriesS].map(|c| s.default_value(c));
            let values = s.choices.iter().map(|c| c.text);
            let values = values.chain(defaults.into_iter().flatten());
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
        // And the ids of the settings' kinds are all of some text of theirs, or of one shown in
        // a value's place.
        const MADE: [&str; 4] = ["settings.", "pages.", "sections.", "choices."];
        const IN_PLACE: [&str; 1] = ["choices.auto"];
        for id in text::ids().filter(|id| MADE.iter().any(|made| id.starts_with(made))) {
            if !texts.iter().any(|(made, _)| made == id) && !IN_PLACE.contains(&id) {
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
