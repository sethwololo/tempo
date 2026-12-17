//! Play: the game, the player and the button that starts the run, in one
//! card, and under it what the run starts with where it is not the usual
//! (the Launch tab of Settings holds it); beside them what this computer
//! lacks of what the layer needs, when it lacks anything, and how the
//! shaders stand. The game's build is checked against the builds the layer
//! knows (`tempo_game::KNOWN_BUILDS`) as soon as it is chosen.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use eframe::egui;
use egui::{RichText, Stroke};
use tempo_game::settings::{Page, SETTINGS, file};
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};

use crate::App;
use crate::jobs::{self, Launch, State};
use crate::pages::{caption, card, choice};

/// The build check of the game chosen.
#[derive(Default)]
pub struct Play {
    check: Option<Check>,
    /// The easter egg's loop, made once it is first shown.
    clip: Option<crate::clip::Clip>,
}

struct Check {
    game: PathBuf,
    /// Its build's label, or what keeps it from being known.
    build: Arc<OnceLock<Result<String, String>>>,
}

/// Starts the check of `game` on a thread: hashing it takes a moment.
fn check(game: &Path, ctx: &egui::Context) -> Check {
    let build = Arc::new(OnceLock::new());
    let (path, out, ctx) = (game.to_owned(), build.clone(), ctx.clone());
    std::thread::spawn(move || {
        let found = match std::fs::read(&path) {
            Ok(bytes) => {
                let hash = blake3::hash(&bytes).to_hex();
                match tempo_game::identify(&hash) {
                    Some(build) => Ok(build.label.to_owned()),
                    None => Err(trf(
                        "This build is not one tempo knows (BLAKE3 {0}…); it knows {1}.",
                        &[&&hash[..16], &known()],
                    )),
                }
            }
            Err(e) => Err(trf("The game's file cannot be read: {0}", &[&e])),
        };
        let _ = out.set(found);
        ctx.request_repaint();
    });
    Check {
        game: game.to_owned(),
        build,
    }
}

fn known() -> String {
    let labels: Vec<&str> = tempo_game::KNOWN_BUILDS.iter().map(|b| b.label).collect();
    labels.join(", ")
}

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            const GAP: f32 = 18.0;
            // Two columns where each has the room for its lines, one under the other where
            // the window is narrower.
            const TWO: f32 = 800.0;
            let width = ui.available_width();
            if width < TWO {
                card(ui, |ui| run(app, ui, &ctx));
                ui.add_space(GAP);
                side(app, ui, &ctx, GAP);
                ui.add_space(GAP);
                card(ui, |ui| launch(app, ui));
                return;
            }
            let left = ((width - GAP) * 0.6).floor();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                ui.vertical(|ui| {
                    ui.set_width(left);
                    card(ui, |ui| run(app, ui, &ctx));
                    ui.add_space(GAP);
                    card(ui, |ui| launch(app, ui));
                });
                ui.vertical(|ui| {
                    ui.set_width(width - GAP - left);
                    side(app, ui, &ctx, GAP);
                });
            });
        });
}

/// The cards beside the run's: what this computer lacks, where it lacks something, how the
/// shaders stand, and how this version stands against the latest release.
fn side(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context, gap: f32) {
    if crate::pages::system::has_problems(app) {
        card(ui, |ui| {
            crate::pages::system::computer(app, ui, ctx, true);
            ui.add_space(6.0);
            if ui.link(tr("This computer, on the System page")).clicked() {
                app.open_system(crate::pages::system::Tab::Computer);
            }
        });
        ui.add_space(gap);
    }
    card(ui, |ui| shaders(app, ui, ctx));
    ui.add_space(gap);
    card(ui, |ui| super::updates::brief(app, ui));
}

/// The title's settings file as it stands, for the game chosen: nothing written where there is
/// none yet.
fn settings(app: &App) -> Option<file::File> {
    let path = jobs::settings_file(app.data.as_ref().ok()?, app.choices.game.as_ref()?)?;
    Some(file::File::parse(
        &std::fs::read_to_string(path).unwrap_or_default(),
    ))
}

/// The console the run is for, as the settings file's row says it.
fn console(file: Option<&file::File>) -> String {
    let row = SETTINGS
        .iter()
        .find(|s| s.key == "console")
        .expect("the console is a row of the settings");
    let chosen = file.and_then(|f| crate::pages::settings::current(f, row).ok().flatten());
    let at = chosen.or(row.as_default()).unwrap_or(0);
    choice(row.choices[at].text)
}

/// What the run starts with: the rows of the settings' Launch tab that are not at their
/// defaults, in chips, and the way to the tab.
fn launch(app: &mut App, ui: &mut egui::Ui) {
    caption(ui, tr("Launch options"), colour::DIM);
    ui.add_space(8.0);
    let file = settings(app);
    let mut any = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
        for row in SETTINGS.iter().filter(|s| s.page == Page::Launch) {
            let now = file
                .as_ref()
                .map_or(Ok(None), |f| crate::pages::settings::current(f, row));
            let value = match now {
                Ok(Some(i)) if Some(i) != row.as_default() => choice(row.choices[i].text),
                Ok(_) => continue,
                Err(written) => written,
            };
            let tone = if row.key == "safe_mode" {
                colour::AMBER
            } else {
                colour::TEXT
            };
            chip(ui, format!("{}: {value}", tr(row.label)), tone);
            any = true;
        }
        if !any {
            ui.label(RichText::new(tr("All as usual.")).color(colour::DIM));
        }
    });
    ui.add_space(8.0);
    if ui
        .link(tr(
            "Language, console, safe mode, intro movies, memory limits…",
        ))
        .clicked()
    {
        crate::pages::settings::open(app, Page::Launch);
    }
}

/// A fact in a small box, whole on one line: where a wrapped row has no room left for it, it
/// starts the next.
fn chip(ui: &mut egui::Ui, text: impl Into<String>, tone: egui::Color32) {
    const MARGIN: i8 = 9;
    let text = ui
        .painter()
        .layout_no_wrap(text.into(), egui::FontId::proportional(13.0), tone);
    if text.size().x + 2.0 * f32::from(MARGIN) > ui.available_size_before_wrap().x {
        ui.end_row();
    }
    egui::Frame::new()
        .fill(colour::RAISED)
        .corner_radius(tempo_theme::RADIUS)
        .inner_margin(egui::Margin::symmetric(MARGIN, 4))
        .show(ui, |ui| ui.label(text));
}

/// Whether the game can start now.
fn ready(app: &App) -> bool {
    app.tempo.is_file()
        && !app.precompile.running()
        && !app.updates.running()
        && app.choices.game.as_deref().is_some_and(Path::is_file)
}

/// The run: who plays on which console, how it stands, the game, and the
/// buttons.
fn run(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    caption(ui, tr("Play"), colour::DIM);
    ui.add_space(2.0);
    let console = console(settings(app).as_ref());
    ui.label(
        RichText::new(format!("{} · {console}", player(app)))
            .font(tempo_theme::bold(30.0))
            .color(colour::IVORY),
    );
    ui.add_space(4.0);
    let (said, tone, about) = standing(app);
    let line = ui
        .horizontal_wrapped(|ui| {
            let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 5.0, tone);
            ui.label(
                RichText::new(said)
                    .font(tempo_theme::semibold(16.0))
                    .color(tone),
            );
        })
        .response;
    if let Some(about) = about {
        line.on_hover_text(about);
    }
    ui.add_space(8.0);
    game(app, ui, ctx);
    ui.add_space(18.0);
    start(app, ui, ctx);
}

/// How the run stands, in one line that says what holds Play back, its
/// tone, and more on hover.
fn standing(app: &App) -> (String, egui::Color32, Option<String>) {
    if let State::Running { since } = &app.game.state {
        let running = trf("Running · {0}", &[&crate::clock(since.elapsed())]);
        return (running, colour::AMBER, None);
    }
    if !app.tempo.is_file() {
        let path = app.tempo.display().to_string();
        return (
            tr("No tempo.exe beside the launcher").to_owned(),
            colour::ERROR,
            Some(path),
        );
    }
    if app.precompile.running() {
        let said = match crate::pages::shaders::progress_now(app) {
            Some((made, of)) => trf(
                "Precompiling shaders · {0}%: Play waits for it",
                &[&(made * 100 / of.max(1))],
            ),
            None => tr("Precompiling shaders: Play waits for it").to_owned(),
        };
        let about = tr(
            "The precompile and the game would compile the same shaders: stop it on the System page to play now.",
        );
        return (said, colour::AMBER, Some(about.to_owned()));
    }
    if app.updates.running() {
        let said = tr("Updating tempo: Play waits for it").to_owned();
        return (said, colour::AMBER, None);
    }
    match app.choices.game.as_deref() {
        None => (tr("Choose the game to play").to_owned(), colour::SAND, None),
        Some(game) if !game.is_file() => (
            tr("The game chosen is not there").to_owned(),
            colour::ERROR,
            Some(game.display().to_string()),
        ),
        Some(_) => (tr("Ready to play").to_owned(), colour::OK, None),
    }
}

/// How the shaders stand (`crate::pages::shaders::summary`), with the
/// precompile's button where it would help and the way to its page.
fn shaders(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    caption(ui, tr("Shaders"), colour::DIM);
    ui.add_space(8.0);
    let Some(summary) = crate::pages::shaders::summary(app) else {
        ui.label(RichText::new(tr("No cache directory.")).color(colour::DIM));
        return;
    };
    ui.label(
        RichText::new(&summary.headline)
            .font(tempo_theme::bold(18.0))
            .color(summary.tone),
    );
    ui.add_space(2.0);
    ui.label(RichText::new(&summary.about).color(colour::TEXT));
    let running = app.precompile.running();
    if running {
        if app.choices.easter_egg {
            let clip = app
                .play
                .clip
                .get_or_insert_with(|| crate::clip::Clip::load(ctx));
            ui.add_space(10.0);
            clip.show(ui, 140.0, colour::LINE_STRONG);
        }
        ui.add_space(10.0);
        crate::pages::shaders::progress_bar(app, ui);
    }
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        if running || summary.suggest {
            crate::pages::shaders::precompile_button(app, ui, ctx, [130.0, 32.0]);
            ui.add_space(6.0);
        }
        if ui.link(tr("Shaders and caches")).clicked() {
            app.open_system(crate::pages::system::Tab::Shaders);
        }
    });
}

/// The profile chosen: its gamertag.
fn player(app: &App) -> String {
    app.choices
        .profile
        .clone()
        .unwrap_or_else(|| tempo_core::profiles::default_profile().gamertag)
}

/// The game's path, the button to choose it, and what is known of it: its
/// title and build, in chips.
fn game(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    ui.horizontal(|ui| {
        if ui.button(tr("Browse…")).clicked() {
            let mut dialog = rfd::FileDialog::new()
                .set_title(tr("The game's executable"))
                .add_filter(tr("Program"), &["exe"]);
            if let Some(dir) = app.choices.game.as_deref().and_then(Path::parent) {
                dialog = dialog.set_directory(dir);
            }
            if let Some(path) = dialog.pick_file() {
                app.choices.game = Some(path);
            }
        }
        match &app.choices.game {
            Some(game) => {
                let path = game.display().to_string();
                ui.add(
                    egui::Label::new(RichText::new(&path).monospace().color(colour::DIM))
                        .truncate(),
                )
                .on_hover_text(path);
            }
            None => {
                ui.label(RichText::new(tr("No game chosen")).color(colour::DIM));
            }
        }
    });
    let Some(path) = app.choices.game.clone() else {
        return;
    };
    if !path.is_file() {
        ui.colored_label(colour::ERROR, tr("There is no file there."));
        return;
    }
    if app.play.check.as_ref().is_none_or(|c| c.game != path) {
        app.play.check = Some(check(&path, ctx));
    }
    let title = tempo_core::title::Title::beside(path.parent().unwrap_or(Path::new(".")));
    let build = app.play.check.as_ref().and_then(|c| c.build.get()).cloned();
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
        match &build {
            None => {
                ui.spinner();
                ui.label(RichText::new(tr("Checking the build…")).color(colour::DIM));
            }
            Some(Ok(label)) => chip(ui, trf("Build {0}", &[label]), colour::OK),
            Some(Err(_)) => chip(ui, tr("Unknown build"), colour::AMBER),
        }
        if title.id != 0 {
            let id = format!("{:08X}", title.id);
            chip(ui, trf("Title {0}", &[&id]), colour::TEXT);
        }
    });
    if title.id == 0 {
        ui.colored_label(
            colour::AMBER,
            tr("No MicrosoftGame.config beside it: the game runs with id 0 and no storage quota."),
        );
    }
    if let Some(Err(why)) = &build {
        ui.colored_label(colour::AMBER, why);
    }
}

/// The button that starts or stops the run, the one that changes the
/// profile, and what went wrong with the last run.
fn start(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let ready = ready(app);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
        if app.game.running() {
            let stop = egui::Button::new(
                RichText::new(tr("Stop"))
                    .font(tempo_theme::bold(18.0))
                    .color(colour::ERROR),
            )
            .fill(colour::RAISED)
            .stroke(Stroke::new(1.0_f32, colour::ERROR));
            if ui
                .add_sized([200.0, 52.0], stop)
                .on_hover_text(tr("Ends the game at once, as a crash would."))
                .clicked()
            {
                app.game.stop();
            }
        } else {
            let play = egui::Button::new(
                RichText::new(tr("Play"))
                    .font(tempo_theme::bold(18.0))
                    .color(colour::BLACK),
            )
            .fill(colour::AMBER);
            let clicked = ui
                .add_enabled_ui(ready, |ui| ui.add_sized([200.0, 52.0], play))
                .inner
                .clicked();
            if clicked {
                // A game chosen since the launcher started: its options of an earlier launcher.
                app.move_launch_options();
            }
            if clicked && let (Ok(data), Some(game)) = (&app.data, &app.choices.game) {
                if let Err(e) = std::fs::create_dir_all(data) {
                    app.note = Some(format!("creating {}: {e}", data.display()));
                } else {
                    let launch = Launch {
                        tempo: &app.tempo,
                        game,
                        choices: &app.choices,
                        data,
                    };
                    // The page stays: the run's output is on the Logs page.
                    app.game.start(jobs::command(&launch), data, "", ctx);
                }
            }
        }
        ui.add_enabled_ui(!app.game.running(), |ui| profile(app, ui));
    });
    if app.game.running() {
        ui.add_space(4.0);
        if ui.link(tr("Show the log")).clicked() {
            app.page = crate::Page::Logs;
        }
    }
    if let State::Failed(why) = &app.game.state {
        ui.colored_label(colour::ERROR, why);
    }
    if let State::Ended {
        code: Some(code), ..
    } = app.game.state
        && code != 0
    {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                colour::AMBER,
                tr("The game did not end cleanly: its log says why."),
            );
            if ui.link(tr("Show the log")).clicked() {
                app.page = crate::Page::Logs;
            }
        });
    }
}

/// "Change profile": the profiles, the one chosen marked.
fn profile(app: &mut App, ui: &mut egui::Ui) {
    let current = player(app);
    let button = RichText::new(tr("Change profile")).color(colour::IVORY);
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
        w.inactive.bg_stroke = Stroke::new(1.0_f32, colour::LINE_STRONG);
        ui.spacing_mut().button_padding = egui::vec2(16.0, 0.0);
        ui.spacing_mut().interact_size.y = 52.0;
        ui.menu_button(button, |ui| {
            for (i, p) in app.profiles.iter().enumerate() {
                let chosen = p.gamertag.eq_ignore_ascii_case(&current);
                if ui.selectable_label(chosen, &p.gamertag).clicked() {
                    // The first is the default, named by nothing.
                    app.choices.profile = (i > 0).then(|| p.gamertag.clone());
                    ui.close();
                }
            }
            ui.separator();
            if ui.button(tr("Manage profiles…")).clicked() {
                app.page = crate::Page::Profiles;
                ui.close();
            }
        });
    });
}
