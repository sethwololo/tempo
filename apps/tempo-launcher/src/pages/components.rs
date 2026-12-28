//! Components: the vendors' runtimes beside `tempo.exe`, how each stands ([`crate::components`]),
//! and their installs. The folders are read when the launcher opens ([`poll`]), so the first page
//! can say what needs an update: the card that says so, installs it and shows how far the install
//! is ([`notice`]) is the same on Play, on the Updates tab after tempo itself was updated, and at
//! the head of the System page's tab, where each component has a card of its own. The first
//! start's step of the components ([`super::welcome`]) says and does the same by the same means.
//!
//! Downloads happen only on the player's click; nothing changes while the game or the precompile
//! runs, which load these files.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{RichText, Stroke, vec2};
use tempo_game::settings::Here;
use tempo_theme::text::{tr, trf};
use tempo_theme::{bold, colour, semibold};

use super::options::{self, Options, option};
use super::{card, dim, link, prose, text_width};
use crate::App;
use crate::components::{self, ALL, Component, Found, Install, Need, Setup};

/// What a component's folder was found to hold, and the bytes an install that was stopped has
/// downloaded of it.
#[derive(Clone)]
struct Look {
    found: Found,
    kept: u64,
}

/// A component is named by its place in [`ALL`].
#[derive(Default)]
pub struct ComponentsPage {
    /// What each folder holds, as last read; nothing until then.
    looks: Vec<Look>,
    /// The folders being read.
    looking: Option<Arc<OnceLock<Vec<Look>>>>,
    /// The folders have changed since they were read.
    changed: bool,
    /// This computer and the player's choices, as the components go by them.
    setup: Setup,
    /// Each component's install, under way or done.
    installs: [Option<Arc<Install>>; ALL.len()],
    /// The components asked for together last, until their end has been seen ([`Self::seen`]).
    together: Vec<usize>,
    /// How they ended has been on the screen.
    end_shown: bool,
    /// An install ran at the last frame.
    was_installing: bool,
    /// The component the player asked to remove, until it is confirmed.
    asked_remove: Option<usize>,
    /// The last removal's failure.
    failed_remove: Option<String>,
}

impl ComponentsPage {
    /// An install is under way.
    pub fn installing(&self) -> bool {
        self.installs.iter().flatten().any(|i| i.running())
    }

    /// The components that ask for the player's hand: those a choice of theirs waits for first,
    /// then those that suit this computer.
    pub fn asking(&self) -> Vec<usize> {
        let mut asking: Vec<usize> = (0..self.looks.len())
            .filter(|&i| components::named_elsewhere(ALL[i].folder).is_none())
            .filter(|&i| components::asks(&self.looks[i].found, self.need(i)))
            .collect();
        asking.sort_by_key(|&i| self.need(i));
        asking
    }

    /// The components that suit this computer and are not installed, though no choice waits for
    /// them.
    pub fn recommended_and_missing(&self) -> Vec<usize> {
        let missing = |i: usize| self.looks.get(i).map(|l| &l.found) == Some(&Found::Missing);
        let recommended = self.setup.recommended().into_iter();
        recommended
            .filter(|&i| missing(i) && self.need(i) == Need::Recommended)
            .collect()
    }

    /// The components that suit this computer or that a choice needs; none until the folders have
    /// been read.
    pub fn suiting(&self) -> Vec<usize> {
        let mut suiting = self.setup.recommended();
        suiting.retain(|&i| i < self.looks.len());
        suiting
    }

    /// Those of [`Self::suiting`] whose files are not all there in the versions tempo uses.
    pub fn lacking(&self) -> Vec<usize> {
        let mut lacking = self.suiting();
        lacking.retain(|&i| {
            matches!(self.looks[i].found, Found::Missing | Found::Other { .. })
                && components::named_elsewhere(ALL[i].folder).is_none()
        });
        lacking
    }

    /// The card this computer has is known, and has a component of its own.
    pub fn card_known(&self) -> bool {
        self.setup.card.is_some()
    }

    fn need(&self, i: usize) -> Need {
        self.setup.need(&ALL[i])
    }

    /// How far the installs asked for together are, in parts of a hundred, while they run.
    pub fn percent(&self) -> Option<u64> {
        let far = self.installing().then(|| self.far())?;
        Some(far.done * 100 / far.total.max(1))
    }

    fn far(&self) -> Far {
        let mut far = Far::default();
        for job in self.together.iter().filter_map(|&i| self.job(i)) {
            let progress = job.progress.lock().unwrap();
            far.total += progress.total;
            far.done += match job.running() {
                true => progress.done.min(progress.total),
                false => progress.total,
            };
            if job.running() && !progress.step.is_empty() {
                far.speed = progress.speed(Instant::now());
                far.from = progress.from.clone();
                far.step = progress.step.clone();
            }
        }
        far
    }

    fn job(&self, i: usize) -> Option<&Arc<Install>> {
        self.installs[i].as_ref()
    }

    /// Why the last install of `i` failed, unless the player cancelled it.
    pub fn failure(&self, i: usize) -> Option<&str> {
        let ended = self.job(i)?.outcome.get()?.as_ref().err()?;
        (ended != components::CANCELLED).then_some(ended)
    }

    /// The bytes that installing `which` would download.
    fn to_download(&self, which: &[usize]) -> u64 {
        let kept = |i: usize| self.looks.get(i).map_or(0, |look| look.kept);
        let left = |&i: &usize| ALL[i].download_bytes().saturating_sub(kept(i));
        which.iter().map(left).sum()
    }

    /// The last installs are on the screen, or how they ended.
    pub fn shown(&mut self) {
        self.end_shown = !self.installing();
    }

    /// Another page was opened: how the last installs ended is not told again, once it has been.
    /// Installs that end while a page without the card is shown wait for one that has it.
    pub fn seen(&mut self) {
        if self.end_shown && !self.installing() {
            self.together.clear();
        }
    }

    /// The last installs, or how they ended, are still to be told (tests).
    #[cfg(test)]
    pub fn to_tell(&self) -> bool {
        !self.together.is_empty()
    }

    /// The page with each folder found to hold what `found` says, in [`ALL`]'s order.
    #[cfg(test)]
    pub fn at(found: [Found; ALL.len()]) -> ComponentsPage {
        let look = |found| Look { found, kept: 0 };
        ComponentsPage {
            looks: found.map(look).to_vec(),
            ..Default::default()
        }
    }

    /// `bytes` of `i` were downloaded by an install that was stopped (tests).
    #[cfg(test)]
    pub fn kept(mut self, i: usize, bytes: u64) -> ComponentsPage {
        self.looks[i].kept = bytes;
        self
    }

    /// Puts `installs` under way or ended, asked for together (tests).
    #[cfg(test)]
    pub fn with(mut self, installs: Vec<(usize, Install)>) -> ComponentsPage {
        self.together = installs.iter().map(|(i, _)| *i).collect();
        for (i, install) in installs {
            self.installs[i] = Some(Arc::new(install));
        }
        self.was_installing = self.installing();
        self
    }
}

/// How far installs are, all together.
#[derive(Default)]
struct Far {
    done: u64,
    total: u64,
    /// Bytes a second, and the host they come from.
    speed: Option<f64>,
    from: Option<String>,
    /// What the one whose turn it is does, in words.
    step: String,
}

impl Far {
    /// What it is doing and how far it is, in a line: `120 of 276 MB · 12.0 MB/s · 0:13 left`.
    fn line(&self) -> String {
        let Some(host) = &self.from else {
            return self.step.clone();
        };
        let mb = |bytes: u64| format!("{:.0}", bytes as f64 / 1e6);
        let mut said = vec![trf(
            "launcher.components.mb_of_mb",
            &[&mb(self.done), &mb(self.total)],
        )];
        match self.speed {
            Some(speed) => {
                let left = (self.total - self.done) as f64 / speed;
                let left = Duration::from_secs_f64(left.min(360_000.0).ceil());
                let speed = match speed / 1e6 {
                    slow if slow < 1.0 => format!("{slow:.2}"),
                    fast => format!("{fast:.1}"),
                };
                said.push(trf("launcher.components.mb_a_second", &[&speed]));
                said.push(trf("launcher.components.left", &[&crate::clock(left)]));
            }
            None => said.push(trf("launcher.components.waiting_for", &[host])),
        }
        said.join(" · ")
    }
}

/// What the components go by, now; the card is the last one known while the computer is looked
/// at again.
fn setup(app: &mut App) -> Setup {
    let system = app.system.as_ref().and_then(|answer| answer.get());
    let card = system
        .and_then(|answer| answer.as_ref().ok())
        .map(|system| system.machine((0, 0)))
        .and_then(|machine| components::of_the_card(machine.vendor, &machine.card));
    let mut setup = Setup {
        card: card.or(app.components.setup.card),
        playstation_pad: app.around.playstation_pad(),
        ..Default::default()
    };
    let Some(options) = Options::read(app) else {
        return setup;
    };
    // An option the settings do not show, for another it hangs on, is not in use.
    let at = |key: &str| {
        options.with_now(|now| match option(key).place() {
            Some(p) if now.listed(p) => now.choice(p.setting),
            _ => "",
        })
    };
    if !options.safe_mode() {
        setup.upscaler = at("upscaler");
        setup.generator = match (at("frame_generation"), at("frame_generator")) {
            ("" | "off" | "default", _) => "",
            (_, "default") => "auto",
            (_, generator) => generator,
        };
    }
    setup.texture_packs = at("texture_packs") == "on";
    setup
}

/// What goes on whatever page is shown: the folders are read as the launcher opens and after an
/// install, and what the player chose is followed.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    let (Some(tempo_dir), Some(cache)) = (app.tempo.parent(), &app.cache) else {
        return;
    };
    let (tempo_dir, cache) = (tempo_dir.to_owned(), cache.clone());
    app.components.setup = setup(app);
    let page = &mut app.components;
    let installing = page.installing();
    if std::mem::replace(&mut page.was_installing, installing) && !installing {
        for &i in &page.together {
            let ended = page.installs[i].as_ref().and_then(|job| job.outcome.get());
            if let (Some(Ok(())), Some(look)) = (ended, page.looks.get_mut(i)) {
                look.found = Found::Installed;
            }
        }
        page.changed = true;
        // What a run finds has changed: `tempo check` is asked again.
        app.system = None;
    }
    if let Some(looks) = page.looking.as_ref().and_then(|looking| looking.get()) {
        page.looks = looks.clone();
        page.looking = None;
    }
    let unread = page.looks.is_empty() || page.changed;
    if unread && page.looking.is_none() && !installing {
        page.looking = Some(look(&tempo_dir, &cache, ctx));
        page.changed = false;
    }
    if installing {
        // (the line goes on where nothing arrives)
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

/// Reads the folders on a thread, what stopped installs left in them put away first: hashing them
/// reads some 250 MB.
fn look(tempo_dir: &Path, cache: &Path, ctx: &egui::Context) -> Arc<OnceLock<Vec<Look>>> {
    let out = Arc::new(OnceLock::new());
    let (dir, cache) = (tempo_dir.to_owned(), cache.to_owned());
    let (looks, ctx) = (out.clone(), ctx.clone());
    std::thread::spawn(move || {
        components::clear_left(&dir, &cache);
        let look = |c: &Component| Look {
            found: components::found(c, &c.folder.beside(&dir)),
            kept: c.kept(&cache),
        };
        let _ = looks.set(ALL.iter().map(look).collect());
        ctx.request_repaint();
    });
    out
}

/// What keeps the components' files from being changed now, if anything.
pub fn busy(app: &App) -> Option<&'static str> {
    let busy = app.game.running()
        || app.making()
        || app.updates.running()
        || app.components.installing()
        || app.components.looking.is_some();
    busy.then(|| tr("common.not_while_the_game_the_precompile"))
}

/// Installs the components `which`, one after the other.
pub fn start(app: &mut App, ctx: &egui::Context, which: Vec<usize>) {
    if busy(app).is_some() {
        return;
    }
    let (Some(tempo_dir), Some(cache)) = (app.tempo.parent(), &app.cache) else {
        return;
    };
    let wanted: Vec<&'static Component> = which.iter().map(|&i| &ALL[i]).collect();
    let ctx = ctx.clone();
    let jobs = components::install(&wanted, tempo_dir, cache, move || ctx.request_repaint());
    let page = &mut app.components;
    page.failed_remove = None;
    for (&i, job) in which.iter().zip(jobs) {
        page.installs[i] = Some(job);
    }
    page.together = which;
    page.end_shown = false;
}

/// The names of `which`, one after the other.
pub fn labels(which: &[usize]) -> String {
    let labels: Vec<&str> = which.iter().map(|&i| ALL[i].label).collect();
    labels.join(", ")
}

/// A component's size, in whole megabytes.
pub fn megabytes(bytes: u64) -> String {
    format!("{:.0}", (bytes as f64 / 1e6).max(1.0))
}

/// The words of the button that installs `which`, with the megabytes left to download.
pub fn wording(page: &ComponentsPage, which: &[usize]) -> String {
    let mb = megabytes(page.to_download(which));
    let missing = |i: &usize| page.looks[*i].found == Found::Missing;
    let id = match which {
        [i] if page.looks[*i].kept > 0 => "launcher.components.go_on_mb",
        _ if which.iter().all(missing) => "launcher.components.install_mb",
        [_] => "launcher.components.update_mb",
        _ => "launcher.components.update_all_mb",
    };
    trf(id, &[&mb])
}

/// Why `which` ask for the player's hand, in a sentence: a choice of theirs that would not run,
/// and what would in its place, else that the files are another version's.
fn why(
    setup: &Setup,
    here: &Here,
    which: &[usize],
    whole: &dyn Fn(components::Folder) -> bool,
) -> String {
    let waits = |choice| {
        let (folder, name) = setup.runs_on(choice)?;
        (which.iter().any(|&i| ALL[i].folder == folder) && !whole(folder)).then_some(name)
    };
    let without = |name: &str| trf("launcher.play.files_of_the_choice_are_missing", &[&name]);
    for (key, choice) in [
        ("upscaler", setup.upscaler),
        ("frame_generator", setup.generator),
    ] {
        let Some(name) = waits(choice) else { continue };
        // (a run may do with fewer files than an install brings)
        let other = here.runs(key, choice).filter(|&other| other != choice);
        return match other {
            Some("the game's") => {
                let own = tr("launcher.play.the_games_own_upscaler");
                trf("launcher.play.runs_instead", &[&name, &own])
            }
            Some(other) => {
                let other = Here::name(key, other);
                trf("launcher.play.runs_instead", &[&name, &other])
            }
            None => without(name),
        };
    }
    let mut chosen = which.iter().filter(|&&i| !whole(ALL[i].folder));
    let chosen = chosen.find_map(|&i| match setup.need(&ALL[i]) {
        Need::Chosen(name) => Some(name),
        _ => None,
    });
    match (chosen, which) {
        (Some(name), _) => without(name),
        (None, [i]) => trf(
            "launcher.components.tempo_uses_its_version",
            &[&ALL[*i].version],
        ),
        (None, _) => tr("launcher.components.tempo_uses_other_ones").to_owned(),
    }
}

/// The card that says what the components ask of the player: which need an update, why, and the
/// button that installs them; how far that is; and how it ended. Nothing where nothing is asked.
/// With `leads`, a link to the components' own page. Whether there was something to say.
pub fn notice(app: &mut App, ui: &mut egui::Ui, leads: bool) -> bool {
    app.components.shown();
    let page = &app.components;
    let failed: Vec<usize> = (page.together.iter().copied())
        .filter(|&i| page.failure(i).is_some())
        .collect();
    let asking = page.asking();
    if page.installing() {
        framed(ui, colour::AMBER, |ui| under_way(app, ui));
    } else if let Some(&first) = failed.first() {
        let title = trf("launcher.components.did_not_install", &[&labels(&failed)]);
        let said = page.failure(first).unwrap_or_default().to_owned();
        let again = tr("launcher.components.try_again").to_owned();
        framed(ui, colour::ERROR, |ui| {
            asked(app, ui, (&title, &said), &again, failed, leads);
        });
    } else if !asking.is_empty() {
        let missing = |i: &usize| page.looks[*i].found == Found::Missing;
        let named = labels(&asking);
        let title = match asking.iter().all(missing) {
            true => trf("launcher.components.are_not_installed", &[&named]),
            false => trf("launcher.components.update_needed_for", &[&named]),
        };
        let dir = app.tempo.parent().unwrap_or(Path::new("."));
        let whole = |folder| components::whole(folder, dir);
        let mut said = why(&page.setup, &options::here(app), &asking, &whole);
        if let Some(version) = app.updates.updated() {
            let first = trf("launcher.components.after_the_update", &[&version]);
            said = format!("{first} {said}");
        }
        let button = wording(page, &asking);
        framed(ui, colour::AMBER, |ui| {
            asked(app, ui, (&title, &said), &button, asking, leads);
        });
    } else {
        let there = |i: &usize| page.looks.get(*i).map(|l| &l.found) == Some(&Found::Installed);
        let done: Vec<usize> = page.together.iter().copied().filter(there).collect();
        if done.is_empty() {
            return false;
        }
        framed(ui, colour::OK, |ui| {
            let said = trf("launcher.components.are_installed", &[&labels(&done)]);
            heading(ui, &said, colour::OK);
        });
    }
    true
}

/// A card whose left edge has the colour of what it says.
fn framed(ui: &mut egui::Ui, tone: egui::Color32, add: impl FnOnce(&mut egui::Ui)) {
    let frame = egui::Frame::new()
        .fill(colour::PANEL)
        .stroke(Stroke::new(1.0_f32, colour::LINE))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(20, 14));
    let shown = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        add(ui);
    });
    let edge = shown.response.rect;
    let edge = edge.with_max_x(edge.left() + 4.0);
    let round = egui::CornerRadius {
        nw: 4,
        sw: 4,
        ne: 0,
        se: 0,
    };
    ui.painter().rect_filled(edge, round, tone);
}

fn heading(ui: &mut egui::Ui, text: &str, ink: egui::Color32) {
    let text = RichText::new(text).font(bold(18.0)).color(ink);
    ui.add(egui::Label::new(text).wrap());
}

/// The card's words at the left, and the button that installs `which` at the right.
fn asked(
    app: &mut App,
    ui: &mut egui::Ui,
    (title, said): (&str, &str),
    button: &str,
    which: Vec<usize>,
    leads: bool,
) {
    let blocked = busy(app);
    let wide = text_width(ui, button, semibold(15.0)) + 40.0;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - wide - 28.0).max(200.0));
            heading(ui, title, colour::IVORY);
            prose(ui, said, 14.5, colour::TEXT);
            if leads && link(ui, tr("launcher.components.see_them"), 14.5).clicked() {
                app.open_system(super::system::Tab::Components);
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if main_button(ui, button, wide, blocked) {
                start(app, ui.ctx(), which);
            }
        });
    });
}

/// The installs under way: which it is, of how many, the bar, how far it is, and the way to
/// cancel them.
pub fn under_way(app: &App, ui: &mut egui::Ui) {
    let page = &app.components;
    let running = || {
        let jobs = page.together.iter().filter_map(|&i| page.job(i));
        jobs.filter(|job| job.running())
    };
    let turn = |i: &usize| page.job(*i).is_some_and(|job| job.running());
    let Some(at) = page.together.iter().position(turn) else {
        return;
    };
    let label = ALL[page.together[at]].label;
    let title = match page.together.len() {
        1 => trf("launcher.components.installing", &[&label]),
        many => trf(
            "launcher.components.installing_of",
            &[&label, &(at + 1), &many],
        ),
    };
    let far = page.far();
    let stopping = running().all(|job| job.cancel.load(Ordering::Relaxed));
    heading(ui, &title, colour::IVORY);
    ui.add_space(4.0);
    super::shaders::progress_bar(Some((far.done, far.total)), ui);
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        let said = match stopping {
            true => tr("launcher.components.stopping").to_owned(),
            false => far.line(),
        };
        ui.label(RichText::new(said).monospace().size(13.5));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !stopping && link(ui, tr("common.cancel"), 14.5).clicked() {
                running().for_each(|job| job.cancel.store(true, Ordering::Relaxed));
            }
        });
    });
}

/// The card's action, `wide` points: amber, unless something keeps it from being pressed.
fn main_button(ui: &mut egui::Ui, text: &str, wide: f32, blocked: Option<&str>) -> bool {
    let (ink, fill) = match blocked {
        None => (colour::GROUND, colour::AMBER),
        Some(_) => (colour::DIM, colour::RAISED),
    };
    let words = RichText::new(text).font(semibold(15.0)).color(ink);
    let button = egui::Button::new(words)
        .fill(fill)
        .min_size(vec2(wide, 38.0));
    ui.add_enabled(blocked.is_none(), button)
        .on_disabled_hover_text(blocked.unwrap_or_default())
        .clicked()
}

/// The System page's tab: what needs an update first, then the components by what they are to
/// the player.
pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let Some(tempo_dir) = app.tempo.parent().map(Path::to_owned) else {
        return;
    };
    let asking = app.components.asking();
    let of = |group: fn(Need) -> bool| -> Vec<usize> {
        (0..ALL.len())
            .filter(|&i| group(app.components.need(i)) && !asking.contains(&i))
            .collect()
    };
    let chosen = of(|need| matches!(need, Need::Chosen(_)));
    let recommended = of(|need| need == Need::Recommended);
    let optional = of(|need| need == Need::Optional);
    let groups = [
        (tr("launcher.components.to_update"), asking),
        (tr("launcher.components.for_your_choices"), chosen),
        (tr("launcher.components.recommended"), recommended),
        (tr("launcher.components.optional"), optional),
    ];
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            if notice(app, ui, false) {
                ui.add_space(14.0);
            }
            dim(
                ui,
                tr("launcher.components.runtimes_from_microsoft_nvidia_amd_and"),
            );
            for (heading, components) in groups {
                if components.is_empty() {
                    continue;
                }
                ui.add_space(16.0);
                super::caption(ui, heading);
                ui.add_space(4.0);
                for i in components {
                    card(ui, |ui| component(app, ui, &ctx, i, &tempo_dir));
                    ui.add_space(4.0);
                }
            }
            if let Some(why) = &app.components.failed_remove {
                prose(ui, why, 14.5, colour::ERROR);
            }
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let folder = RichText::new(tempo_dir.display().to_string()).monospace();
                ui.label(folder.color(colour::DIM));
                if link(ui, tr("common.open_its_folder"), 14.5).clicked() {
                    crate::open_folder(&tempo_dir);
                }
                if busy(app).is_none()
                    && link(ui, tr("launcher.components.look_again"), 14.5).clicked()
                {
                    app.components.changed = true;
                }
            });
        });
    if let Some(i) = app.components.asked_remove {
        confirm_remove(app, &ctx, i, &ALL[i].folder.beside(&tempo_dir));
    }
}

/// How the component `i` stands, in a word or two and their colour; nothing while it is looked
/// at.
pub fn stands(page: &ComponentsPage, i: usize) -> Option<(String, egui::Color32)> {
    if let Some(job) = page.job(i).filter(|job| job.running()) {
        let progress = job.progress.lock().unwrap();
        let said = if progress.step.is_empty() {
            tr("launcher.components.waiting").to_owned()
        } else if progress.from.is_some() {
            let percent = progress.done * 100 / progress.total.max(1);
            trf("launcher.components.downloading_percent", &[&percent])
        } else {
            progress.step.clone()
        };
        return Some((said, colour::IVORY));
    }
    let (said, tone) = match page.looks.get(i)?.found {
        Found::Installed => (tr("launcher.components.installed"), colour::OK),
        _ if page.failure(i).is_some() => (tr("launcher.components.failed"), colour::ERROR),
        Found::Missing => (tr("launcher.components.not_installed"), colour::DIM),
        Found::Other { .. } => (tr("launcher.components.update_needed"), colour::AMBER),
        Found::Newer(_) => (tr("launcher.components.another_version"), colour::DIM),
    };
    Some((said.to_owned(), tone))
}

/// What is said of the files found, beside how they stand: which are another version's, which
/// are not there and which are the player's own.
fn files(found: &Found) -> Vec<String> {
    let of = |id, names: &[&str]| (!names.is_empty()).then(|| trf(id, &[&names.join(", ")]));
    match found {
        Found::Missing | Found::Installed => Vec::new(),
        Found::Other { missing, changed } => {
            let changed = of("launcher.components.not_the_version_pinned", changed);
            let missing = of("launcher.components.missing", missing);
            changed.into_iter().chain(missing).collect()
        }
        Found::Newer(names) => Vec::from_iter(of("launcher.components.newer_and_left", names)),
    }
}

/// A component's card: what it is, how it stands and what can be done with it.
fn component(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, i: usize, tempo_dir: &Path) {
    let c = &ALL[i];
    let page = &app.components;
    let look = page.looks.get(i).cloned();
    ui.horizontal(|ui| {
        super::caption(ui, c.label);
        ui.label(RichText::new(c.version).color(colour::DIM));
        ui.with_layout(
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| match stands(page, i) {
                Some((said, tone)) => ui.colored_label(tone, said),
                None => ui.spinner(),
            },
        );
    });
    ui.add_space(2.0);
    prose(ui, tr(c.about), 14.5, colour::TEXT);
    for said in look.iter().flat_map(|look| files(&look.found)) {
        dim(ui, &said);
    }
    if let Some(var) = c.folder.variable
        && let Some(named) = components::named_elsewhere(c.folder)
    {
        let id = "launcher.components.names_the_game_uses_that_folder";
        prose(ui, &trf(id, &[&var, &named.display()]), 14.5, colour::AMBER);
    }
    if let Some(why) = page.failure(i) {
        prose(ui, why, 14.5, colour::ERROR);
    }
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        let running = app.components.job(i).filter(|job| job.running());
        if let Some(job) = running {
            let stopping = job.cancel.load(Ordering::Relaxed);
            if !stopping && link(ui, tr("common.cancel"), 14.5).clicked() {
                job.cancel.store(true, Ordering::Relaxed);
            }
        } else if let Some(look) = &look {
            actions(app, ui, ctx, i, &look.found, &c.folder.beside(tempo_dir));
        }
        let mb = megabytes(c.download_bytes());
        let from = trf("launcher.components.from_mb", &[&c.host(), &mb]);
        ui.label(RichText::new(from).color(colour::DIM));
        ui.hyperlink_to(tr("launcher.components.licence"), c.licence);
    });
}

/// What can be done with the component `i`, whose `folder` was `found` so: its install, where
/// the card at the page's head is not about it alone, its removal, and a look at its folder.
fn actions(
    app: &mut App,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    i: usize,
    found: &Found,
    folder: &Path,
) {
    let blocked = busy(app);
    if *found != Found::Installed && app.components.asking() != [i] {
        let label = match found {
            Found::Newer(_) => trf("launcher.components.install_named", &[&ALL[i].version]),
            _ => wording(&app.components, &[i]),
        };
        let button = ui.add_enabled(blocked.is_none(), egui::Button::new(label));
        let button = button.on_disabled_hover_text(blocked.unwrap_or_default());
        if button.clicked() {
            start(app, ctx, vec![i]);
        }
    }
    if *found == Found::Missing {
        return;
    }
    if blocked.is_none() && link(ui, tr("common.remove"), 14.5).clicked() {
        app.components.asked_remove = Some(i);
    }
    if link(ui, tr("common.open_its_folder"), 14.5).clicked() {
        crate::open_folder(folder);
    }
}

/// Asks before a component's files are removed.
fn confirm_remove(app: &mut App, ctx: &egui::Context, i: usize, folder: &Path) {
    let c = &ALL[i];
    let modal = egui::Modal::new(egui::Id::new("remove component")).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.heading(trf("common.remove_ask", &[&c.label]));
        ui.add_space(6.0);
        let names: Vec<_> = c.files.iter().map(|f| f.name).collect();
        ui.label(trf(
            "launcher.components.deletes_from",
            &[&names.join(", "), &folder.display()],
        ));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button(tr("common.remove")).clicked() {
                app.components.failed_remove = components::remove(c, folder).err();
                app.components.installs[i] = None;
                app.components.changed = true;
                app.system = None;
                app.components.asked_remove = None;
            }
            if ui.button(tr("common.cancel")).clicked() {
                app.components.asked_remove = None;
            }
        });
    });
    if modal.should_close() {
        app.components.asked_remove = None;
    }
}
