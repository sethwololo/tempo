//! Play: the game, the player, the console and the run's options, and the
//! button that starts it. The game's build is checked against the builds
//! the layer knows (`tempo_game::KNOWN_BUILDS`) as soon as it is chosen.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use eframe::egui;

use crate::App;
use crate::choices::Console;
use crate::jobs::{self, Launch, State};

/// The build check of the game chosen.
#[derive(Default)]
pub struct Play {
    check: Option<Check>,
    /// `tempo nv-profile` run as administrator, while it runs
    /// (`crate::system::set_shader_heap`).
    shader_heap: Option<Arc<OnceLock<Result<(), String>>>>,
    /// Why the last one did not set the heap.
    shader_heap_failed: Option<String>,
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
    ui.heading("Play");
    ui.add_space(10.0);
    egui::Grid::new("play")
        .num_columns(2)
        .spacing([16.0, 10.0])
        .show(ui, |ui| {
            ui.label("Game");
            ui.vertical(|ui| game(app, ui, &ctx));
            ui.end_row();

            ui.label("Profile");
            let current = app
                .choices
                .profile
                .clone()
                .unwrap_or_else(|| tempo_core::profiles::default_profile().gamertag);
            egui::ComboBox::from_id_salt("profile")
                .selected_text(&current)
                .width(220.0)
                .show_ui(ui, |ui| {
                    for (i, p) in app.profiles.iter().enumerate() {
                        let chosen = p.gamertag.eq_ignore_ascii_case(&current);
                        if ui.selectable_label(chosen, &p.gamertag).clicked() {
                            // The first is the default, named by nothing.
                            app.choices.profile = (i > 0).then(|| p.gamertag.clone());
                        }
                    }
                });
            ui.end_row();

            ui.label("Console");
            ui.horizontal(|ui| {
                for console in [Console::SeriesX, Console::SeriesS] {
                    ui.radio_value(&mut app.choices.console, console, console.label());
                }
            });
            ui.end_row();

            ui.label("Safe mode");
            ui.checkbox(
                &mut app.choices.safe_mode,
                "Upscaler, frame generation and Reflex off for this run, whatever the settings say",
            );
            ui.end_row();
        });
    ui.add_space(6.0);
    egui::CollapsingHeader::new("Memory budgets")
        .default_open(app.choices.stream_budget.is_some() || app.choices.card_budget.is_some())
        .show(ui, |ui| {
            budget(
                ui,
                &mut app.choices.stream_budget,
                "Streaming budget",
                "The title's budget for streamed textures and geometry, lower than the console's: for a card with less memory.",
                6_000,
            );
            budget(
                ui,
                &mut app.choices.card_budget,
                "Card budget",
                "The part of the card's memory the layer goes by, where it is lower than the system's: for a card other programs share.",
                8_000,
            );
        });
    ui.add_space(16.0);
    start(app, ui, &ctx);
    ui.add_space(20.0);
    computer(app, ui, &ctx);
}

/// This computer against what the layer needs (`crate::system`).
fn computer(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    use crate::system::Weight;
    ui.strong("This computer");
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
    egui::Grid::new("computer")
        .num_columns(2)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            ui.label("Card");
            ui.label(system.card());
            ui.end_row();
            ui.label("Processor");
            ui.label(system.processor());
            ui.end_row();
        });
    let findings = system.findings();
    let small = system.shader_heap_small();
    if findings.is_empty() {
        ui.colored_label(
            egui::Color32::from_rgb(110, 190, 120),
            "Everything the layer needs is here.",
        );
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

/// The game's path, the button to choose it, and what is known of it.
fn game(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    ui.horizontal(|ui| {
        match &app.choices.game {
            Some(game) => ui.label(game.display().to_string()),
            None => ui.weak("none chosen"),
        };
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
    });
    let Some(path) = app.choices.game.clone() else {
        return;
    };
    if !path.is_file() {
        ui.colored_label(ui.visuals().error_fg_color, "There is no file there.");
        return;
    }
    if app.play.check.as_ref().is_none_or(|c| c.game != path) {
        app.play.check = Some(check(&path, ctx));
    }
    let title = tempo_core::title::Title::beside(path.parent().unwrap_or(Path::new(".")));
    if title.id == 0 {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "No MicrosoftGame.config beside it: the title runs with id 0 and no storage quota.",
        );
    } else {
        ui.weak(format!("Title {:08X}", title.id));
    }
    match app.play.check.as_ref().and_then(|c| c.build.get()) {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("checking the build…");
            });
        }
        Some(Ok(label)) => {
            ui.colored_label(
                egui::Color32::from_rgb(110, 190, 120),
                format!("Build {label}"),
            );
        }
        Some(Err(why)) => {
            ui.colored_label(ui.visuals().warn_fg_color, why);
        }
    }
}

/// An optional number of MB: off, or the value.
fn budget(ui: &mut egui::Ui, value: &mut Option<u64>, label: &str, about: &str, first: u64) {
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
        }
    });
    ui.weak(about);
    ui.add_space(4.0);
}

/// The button that starts or stops the run, and how it stands.
fn start(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let tempo_there = app.tempo.is_file();
    let ready = tempo_there
        && !app.precompile.running()
        && app.choices.game.as_deref().is_some_and(Path::is_file);
    ui.horizontal(|ui| {
        if app.game.running() {
            let stop = egui::Button::new(egui::RichText::new("Stop").size(20.0));
            if ui
                .add_sized([150.0, 42.0], stop)
                .on_hover_text("Ends the game at once, as a crash would.")
                .clicked()
            {
                app.game.stop();
            }
        } else {
            let play = egui::Button::new(
                egui::RichText::new("Play")
                    .size(20.0)
                    .color(egui::Color32::WHITE),
            )
            .fill(ui.visuals().selection.bg_fill);
            let clicked = ui
                .add_enabled_ui(ready, |ui| ui.add_sized([150.0, 42.0], play))
                .inner
                .clicked();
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
                }
            }
        }
        ui.add_space(12.0);
        ui.label(crate::status(&app.game.state));
    });
    if !tempo_there {
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!(
                "No tempo.exe beside the launcher ({}).",
                app.tempo.display()
            ),
        );
    }
    if let State::Failed(why) = &app.game.state {
        ui.colored_label(ui.visuals().error_fg_color, why);
    }
    if let State::Ended {
        code: Some(code), ..
    } = app.game.state
        && code != 0
    {
        ui.horizontal(|ui| {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "The game did not end cleanly: its log says why.",
            );
            if ui.link("Show the log").clicked() {
                app.page = crate::Page::Logs;
            }
        });
    }
}
