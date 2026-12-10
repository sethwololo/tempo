//! Play: the game, the player, the console and the run's options, and the
//! button that starts it, in one card; this computer against what the layer
//! needs in another beside it, and how the shaders stand under that. The game's build is checked against the
//! builds the layer knows (`tempo_game::KNOWN_BUILDS`) as soon as it is
//! chosen.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use eframe::egui;
use egui::{RichText, Stroke};
use tempo_theme::colour;

use crate::App;
use crate::choices::Console;
use crate::jobs::{self, Launch, State};
use crate::pages::{caption, card};

/// The build check of the game chosen.
#[derive(Default)]
pub struct Play {
    check: Option<Check>,
    /// `tempo nv-profile` run as administrator, while it runs
    /// (`crate::system::set_shader_heap`).
    shader_heap: Option<Arc<OnceLock<Result<(), String>>>>,
    /// Why the last one did not set the heap.
    shader_heap_failed: Option<String>,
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
                    None => Err(format!(
                        "this build is not one the layer knows (BLAKE3 {}…); it knows {}",
                        &hash[..16],
                        known()
                    )),
                }
            }
            Err(e) => Err(format!("cannot read it: {e}")),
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
            let width = ui.available_width();
            let left = ((width - GAP) * 0.6).floor();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                ui.vertical(|ui| {
                    ui.set_width(left);
                    card(ui, |ui| run(app, ui, &ctx));
                    ui.add_space(GAP);
                    card(ui, |ui| options(app, ui));
                });
                ui.vertical(|ui| {
                    ui.set_width(width - GAP - left);
                    card(ui, |ui| computer(app, ui, &ctx));
                    ui.add_space(GAP);
                    card(ui, |ui| shaders(app, ui, &ctx));
                });
            });
        });
}

/// A fact in a small box.
fn chip(ui: &mut egui::Ui, text: impl Into<String>, tone: egui::Color32) {
    egui::Frame::new()
        .fill(colour::RAISED)
        .corner_radius(tempo_theme::RADIUS)
        .inner_margin(egui::Margin::symmetric(9, 4))
        .show(ui, |ui| {
            ui.label(RichText::new(text.into()).size(13.0).color(tone))
        });
}

/// Whether the game can start now.
fn ready(app: &App) -> bool {
    app.tempo.is_file()
        && !app.precompile.running()
        && app.choices.game.as_deref().is_some_and(Path::is_file)
}

/// The run: who plays on which console, how it stands, the game, and the
/// buttons.
fn run(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    caption(ui, "Play", colour::DIM);
    ui.add_space(2.0);
    ui.label(
        RichText::new(format!("{} · {}", player(app), app.choices.console.label()))
            .font(tempo_theme::bold(30.0))
            .color(colour::IVORY),
    );
    ui.add_space(4.0);
    let (said, tone, about) = standing(app);
    let line = ui
        .horizontal(|ui| {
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
        let running = format!("Running · {}", crate::clock(since.elapsed()));
        return (running, colour::AMBER, None);
    }
    if !app.tempo.is_file() {
        let path = app.tempo.display().to_string();
        return (
            "No tempo.exe beside the launcher".to_owned(),
            colour::ERROR,
            Some(path),
        );
    }
    if app.precompile.running() {
        let said = match crate::pages::shaders::progress_now(app) {
            Some((made, of)) => format!(
                "Precompiling shaders · {}%: Play waits for it",
                made * 100 / of.max(1)
            ),
            None => "Precompiling shaders: Play waits for it".to_owned(),
        };
        let about = "The precompile and the game would compile the same pipelines: stop it on the Shaders page to play now.";
        return (said, colour::AMBER, Some(about.to_owned()));
    }
    match app.choices.game.as_deref() {
        None => ("Choose the game to play".to_owned(), colour::SAND, None),
        Some(game) if !game.is_file() => (
            "The game chosen is not there".to_owned(),
            colour::ERROR,
            Some(game.display().to_string()),
        ),
        Some(_) => ("Ready to play".to_owned(), colour::OK, None),
    }
}

/// How the shaders stand (`crate::pages::shaders::summary`), with the
/// precompile's button where it would help and the way to its page.
fn shaders(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    caption(ui, "Shaders", colour::DIM);
    ui.add_space(8.0);
    let Some(summary) = crate::pages::shaders::summary(app) else {
        ui.label(RichText::new("No cache directory.").color(colour::DIM));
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
    ui.horizontal(|ui| {
        if running || summary.suggest {
            crate::pages::shaders::precompile_button(app, ui, ctx, [130.0, 32.0]);
            ui.add_space(6.0);
        }
        if ui.link("Shaders page").clicked() {
            app.page = crate::Page::Shaders;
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

/// The run's options: the console, safe mode, and the memory budgets.
fn options(app: &mut App, ui: &mut egui::Ui) {
    caption(ui, "Options", colour::DIM);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Console").color(colour::DIM));
        ui.add_space(8.0);
        // A console, with "(experimental)" beside the ones the title was
        // not made for.
        let text = |console: Console| {
            let mut job = egui::text::LayoutJob::default();
            let plain = egui::TextFormat {
                font_id: egui::FontId::proportional(14.0),
                color: colour::TEXT,
                ..Default::default()
            };
            job.append(console.label(), 0.0, plain.clone());
            if console.experimental() {
                let dim = egui::TextFormat {
                    color: colour::DIM,
                    ..plain
                };
                job.append("(experimental)", 6.0, dim);
            }
            job
        };
        egui::ComboBox::from_id_salt("console")
            .width(200.0)
            .selected_text(text(app.choices.console))
            .show_ui(ui, |ui| {
                for console in Console::ALL {
                    ui.selectable_value(&mut app.choices.console, console, text(console));
                }
            });
    });
    ui.add_space(4.0);
    ui.checkbox(&mut app.choices.safe_mode, "Safe mode");
    ui.label(
        RichText::new(
            "Upscaler, frame generation and Reflex off for this run, whatever the settings say.",
        )
        .color(colour::DIM),
    );
    ui.add_space(4.0);
    ui.checkbox(&mut app.choices.easter_egg, "Easter egg");
    ui.label(
        RichText::new("A short loop beside the shaders' progress, here and over the game.")
            .color(colour::DIM),
    );
    ui.add_space(6.0);
    egui::CollapsingHeader::new("Video memory limits")
        .default_open(app.choices.stream_budget.is_some() || app.choices.card_budget.is_some())
        .show(ui, |ui| {
            ui.label(
                RichText::new(
                    "Both are off by default; a card with memory to spare needs neither. Turn one on when the card's memory fills up: the performance panel's (F9) VRAM line nears its budget, and the game stutters or shows blurry textures for a while.",
                )
                .color(colour::DIM),
            );
            ui.add_space(6.0);
            budget(
                ui,
                &mut app.choices.stream_budget,
                "Limit the game's streaming",
                "The most memory the game fills with the textures and models it loads as you move. It loads less detail to stay under it, as on a smaller console.",
                "For a card with less memory than the game asks for, where the VRAM line reaches its budget.",
                6_000,
            );
            budget(
                ui,
                &mut app.choices.card_budget,
                "Limit the video memory tempo uses",
                "The most of the card's memory tempo lets the game use. Near it, tempo empties its caches and moves what it can to the PC's memory, before Windows does it more slowly.",
                "When other programs use the card at the same time (a browser, a stream, a second game), or to try how the game runs on a smaller card.",
                8_000,
            );
        });
    ui.add_space(8.0);
    shortcut(app, ui);
}

/// The button that puts a shortcut to the launcher on the desktop
/// (`crate::shortcut`), or makes it again where one is.
fn shortcut(app: &mut App, ui: &mut egui::Ui) {
    let there = crate::shortcut::exists();
    ui.horizontal(|ui| {
        let label = if there {
            "Make the desktop shortcut again"
        } else {
            "Add a shortcut to the desktop"
        };
        if ui.button(label).clicked() {
            let made = std::env::current_exe()
                .map_err(|e| format!("the launcher's own path: {e}"))
                .and_then(|exe| crate::shortcut::create(&exe));
            if let Err(e) = made {
                app.note = Some(format!("Desktop shortcut not made: {e}"));
            }
        }
        if there {
            ui.label(RichText::new("On the desktop.").color(colour::DIM));
        }
    });
}

/// This computer against what the layer needs (`crate::system`).
fn computer(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    use crate::system::Weight;
    caption(ui, "This computer", colour::DIM);
    ui.add_space(8.0);
    let Some(answer) = app.system.as_ref() else {
        return;
    };
    let system = match answer.get() {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("checking…");
            });
            return;
        }
        Some(Err(why)) => {
            ui.colored_label(ui.visuals().warn_fg_color, format!("Not checked: {why}"));
            return;
        }
        Some(Ok(system)) => system,
    };
    for (label, value) in [("Card", system.card()), ("Processor", system.processor())] {
        ui.label(RichText::new(label).size(12.5).color(colour::DIM));
        ui.label(RichText::new(value).color(colour::IVORY));
        ui.add_space(6.0);
    }
    ui.add_space(4.0);
    let findings = system.findings();
    let small = system.shader_heap_small();
    if findings.is_empty() {
        ui.colored_label(colour::OK, "Everything the layer needs is here.");
    }
    for (weight, text) in findings {
        match weight {
            Weight::Blocks => ui.colored_label(ui.visuals().error_fg_color, text),
            Weight::Warns => ui.colored_label(ui.visuals().warn_fg_color, text),
            Weight::Notes => ui.weak(text),
        };
    }
    if small || app.play.shader_heap.is_some() {
        shader_heap(app, ui, ctx);
    }
}

/// The button that raises NVIDIA's heap for shaders in the driver's
/// profile for `tempo.exe` (`crate::system::set_shader_heap`), and what
/// came of it: once set, `tempo check` is asked again.
fn shader_heap(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let done = app.play.shader_heap.as_ref().and_then(|d| d.get()).cloned();
    if let Some(done) = done {
        app.play.shader_heap = None;
        match done {
            Ok(()) => app.system = None,
            Err(why) => app.play.shader_heap_failed = Some(why),
        }
    }
    ui.horizontal(|ui| {
        if app.play.shader_heap.is_some() {
            ui.spinner();
            ui.weak("setting the shader heap…");
        } else if ui
            .button("Set shader heap")
            .on_hover_text("Runs `tempo nv-profile` as administrator: Windows asks first.")
            .clicked()
        {
            app.play.shader_heap_failed = None;
            app.play.shader_heap = Some(crate::system::set_shader_heap(&app.tempo, ctx));
        }
    });
    if let Some(why) = &app.play.shader_heap_failed {
        ui.colored_label(ui.visuals().warn_fg_color, why);
    }
}

/// The game's path, the button to choose it, and what is known of it: its
/// title and build, and the options that differ from the usual, in chips.
fn game(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    ui.horizontal(|ui| {
        if ui.button("Browse…").clicked() {
            let mut dialog = rfd::FileDialog::new()
                .set_title("The title's executable")
                .add_filter("Program", &["exe"]);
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
                ui.label(RichText::new("No game chosen").color(colour::DIM));
            }
        }
    });
    let Some(path) = app.choices.game.clone() else {
        return;
    };
    if !path.is_file() {
        ui.colored_label(colour::ERROR, "There is no file there.");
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
                ui.label(RichText::new("checking the build…").color(colour::DIM));
            }
            Some(Ok(label)) => chip(ui, format!("Build {label}"), colour::OK),
            Some(Err(_)) => chip(ui, "Unknown build", colour::AMBER),
        }
        if title.id != 0 {
            chip(ui, format!("Title {:08X}", title.id), colour::TEXT);
        }
        if app.choices.safe_mode {
            chip(ui, "Safe mode on", colour::AMBER);
        } else {
            chip(ui, "Safe mode off", colour::DIM);
        }
        if let Some(mb) = app.choices.stream_budget {
            chip(ui, format!("Streaming {mb} MB"), colour::TEXT);
        }
        if let Some(mb) = app.choices.card_budget {
            chip(ui, format!("Card {mb} MB"), colour::TEXT);
        }
    });
    if title.id == 0 {
        ui.colored_label(
            colour::AMBER,
            "No MicrosoftGame.config beside it: the title runs with id 0 and no storage quota.",
        );
    }
    if let Some(Err(why)) = &build {
        ui.colored_label(colour::AMBER, why);
    }
}

/// An optional number of MB: off, or the value.
fn budget(
    ui: &mut egui::Ui,
    value: &mut Option<u64>,
    label: &str,
    does: &str,
    when: &str,
    first: u64,
) {
    ui.horizontal(|ui| {
        let mut on = value.is_some();
        if ui.checkbox(&mut on, label).changed() {
            *value = on.then_some(value.unwrap_or(first));
        }
        if let Some(mb) = value {
            ui.add(
                egui::DragValue::new(mb)
                    .range(512..=65_536)
                    .speed(64)
                    .suffix(" MB"),
            );
            ui.label(RichText::new(format!("{:.1} GB", *mb as f64 / 1024.0)).color(colour::DIM));
        }
    });
    ui.label(RichText::new(does).color(colour::TEXT));
    ui.label(RichText::new(format!("When: {when}")).color(colour::DIM));
    ui.add_space(6.0);
}

/// The button that starts or stops the run, the one that changes the
/// profile, and what went wrong with the last run.
fn start(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let ready = ready(app);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        if app.game.running() {
            let stop = egui::Button::new(
                RichText::new("Stop")
                    .font(tempo_theme::bold(18.0))
                    .color(colour::ERROR),
            )
            .fill(colour::RAISED)
            .stroke(Stroke::new(1.0_f32, colour::ERROR));
            if ui
                .add_sized([200.0, 52.0], stop)
                .on_hover_text("Ends the game at once, as a crash would.")
                .clicked()
            {
                app.game.stop();
            }
        } else {
            let play = egui::Button::new(
                RichText::new("Play")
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
                    app.game.start(jobs::command(&launch), data, "", ctx);
                    // The run's output, as it comes, while the game's window takes the front.
                    app.page = crate::Page::Logs;
                }
            }
        }
        ui.add_enabled_ui(!app.game.running(), |ui| profile(app, ui));
    });
    if let State::Failed(why) = &app.game.state {
        ui.colored_label(colour::ERROR, why);
    }
    if let State::Ended {
        code: Some(code), ..
    } = app.game.state
        && code != 0
    {
        ui.horizontal(|ui| {
            ui.colored_label(
                colour::AMBER,
                "The game did not end cleanly: its log says why.",
            );
            if ui.link("Show the log").clicked() {
                app.page = crate::Page::Logs;
            }
        });
    }
}

/// "Change profile": the profiles, the one chosen marked.
fn profile(app: &mut App, ui: &mut egui::Ui) {
    let current = player(app);
    let button = RichText::new("Change profile").color(colour::IVORY);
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
        });
    });
}
