//! Play: whether the game can start, said large, with the button that starts it; beside it the
//! presets and the few options changed most often, the same rows Settings has; along the foot the
//! game, its shaders and the mods, each with the way to it; and over it all, where a component
//! needs an update or a choice waits for one, the card that says so and installs it
//! ([`super::components::notice`]). The game's build is checked
//! against the builds the layer knows (`tempo_game::KNOWN_BUILDS`) as soon as it is chosen.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use eframe::egui;
use egui::{FontId, Rect, RichText, Stroke, pos2, vec2};
use tempo_theme::text::{tr, trf};
use tempo_theme::{bold, colour, semibold};

use super::options::{self, Look, Options, Pick, choice, option};
use super::settings::row_link;
use super::{SIDE, link, presets, prose};
use crate::App;
use crate::jobs::{self, Launch, State};

/// The options beside the button, those of them that are listed as the others stand.
const QUICK: [&str; 7] = [
    "resolution",
    "frame_rate",
    "upscaler",
    "scaling_mode",
    "upscaler_mode",
    "ray_reconstruction",
    "frame_generation",
];

/// What the page keeps between frames.
#[derive(Default)]
pub struct Play {
    check: Option<Check>,
    /// How high the two halves were when last laid out: each stands in the middle.
    heights: [f32; 2],
    /// Play was pressed with the player to be asked who plays: the question is open.
    asking: bool,
}

impl Play {
    /// The page with `game` known to be the build `label`.
    #[cfg(test)]
    pub fn known(game: &Path, label: &str) -> Play {
        Play {
            check: Some(Check {
                game: game.to_owned(),
                build: Arc::new(OnceLock::from(Ok(label.to_owned()))),
            }),
            ..Default::default()
        }
    }

    /// Opens the question of who plays, as Play does when the player is asked (tests).
    #[cfg(test)]
    pub fn ask(&mut self) {
        self.asking = true;
    }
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
                        "launcher.play.this_build_is_not_one_tempo",
                        &[&&hash[..16], &known()],
                    )),
                }
            }
            Err(e) => Err(trf("launcher.play.the_games_file_cannot_be_read", &[&e])),
        };
        let _ = out.set(found);
        ctx.request_repaint();
    });
    Check {
        game: game.to_owned(),
        build,
    }
}

/// The build of the game chosen: its label, or what keeps it from being known; nothing until its
/// check, started here where it was not, has ended.
pub fn build(app: &mut App, ctx: &egui::Context) -> Option<Result<String, String>> {
    let game = app.choices.game.clone().filter(|game| game.is_file())?;
    if app.play.check.as_ref().is_none_or(|c| c.game != game) {
        app.play.check = Some(check(&game, ctx));
    }
    app.play.check.as_ref()?.build.get().cloned()
}

fn known() -> String {
    let labels: Vec<&str> = tempo_game::KNOWN_BUILDS.iter().map(|b| b.label).collect();
    labels.join(", ")
}

/// The quick settings' width, and the strip's height along the foot.
const QUICK_WIDTH: f32 = 490.0;
const FACTS: f32 = 88.0;
/// The least room over a half of the page.
const OVER: f32 = 16.0;

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let all = ui.max_rect();
    build(app, ui.ctx());
    let above = all.with_max_y(all.bottom() - FACTS);
    let above = above.with_min_y(notice(app, ui, above));
    let options = Options::read(app);
    let right = pos2(all.right() - SIDE, above.top());
    let quick = Rect::from_min_max(
        pos2(right.x - QUICK_WIDTH, right.y),
        pos2(right.x, above.bottom()),
    );
    let left = match options {
        Some(_) => above.with_max_x(quick.left() - 36.0),
        None => above.with_max_x(all.right() - SIDE),
    };
    let left = left.with_min_x(all.left() + SIDE);
    middle(app, ui, 0, left, |app, ui| run(app, ui, options.as_ref()));
    if let Some(options) = options {
        middle(app, ui, 1, quick, |app, ui| {
            quick_settings(app, ui, options, quick.height() - 2.0 * OVER)
        });
    }
    facts(app, ui, all.with_min_y(above.bottom()));
    if app.play.asking {
        asking(app, ui.ctx());
    }
}

/// What the components ask of the player, across the head of `place`; where what is under it
/// starts. The game has the page to itself while it runs.
fn notice(app: &mut App, ui: &mut egui::Ui, place: Rect) -> f32 {
    if app.game.running() {
        return place.top();
    }
    let place = place.shrink2(vec2(SIDE, OVER));
    let builder = egui::UiBuilder::new().max_rect(place).id_salt("components");
    let said = ui.scope_builder(builder, |ui| super::components::notice(app, ui, true));
    match said.inner {
        true => said.response.rect.bottom(),
        false => place.top() - OVER,
    }
}

/// `add` in the middle of `place`, top to bottom, by the height it had when last laid out.
fn middle(
    app: &mut App,
    ui: &mut egui::Ui,
    which: usize,
    place: Rect,
    add: impl FnOnce(&mut App, &mut egui::Ui),
) {
    let was = app.play.heights[which];
    let top = place.top() + ((place.height() - was) / 2.0).max(OVER).round();
    let place = place.with_min_y(top.min(place.bottom()));
    let builder = egui::UiBuilder::new().max_rect(place).id_salt(which);
    let now = ui.scope_builder(builder, |ui| {
        ui.set_clip_rect(place.expand(8.0).intersect(ui.clip_rect()));
        add(app, ui);
        ui.min_rect().height()
    });
    if (now.inner - was).abs() > 0.5 {
        app.play.heights[which] = now.inner;
        ui.ctx()
            .request_discard("the page's halves stand in the middle");
    }
}

/// How the run stands, the button, and what the player should know before pressing it.
fn run(app: &mut App, ui: &mut egui::Ui, o: Option<&Options>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let game = app.choices.game.clone();
    let there = game.as_deref().is_some_and(Path::is_file);
    let running = app.game.running();
    let compiling = app.precompile.running() && !running;
    let packing = app.textures.running() && !running;
    let installing = app.components.installing();
    let headline = if running {
        tr("launcher.main.the_game_is_running")
    } else if !app.tempo.is_file() {
        tr("common.no_tempo_exe_beside_the_launcher")
    } else if compiling {
        tr("launcher.play.compiling_shaders")
    } else if packing {
        tr("launcher.textures.packing")
    } else if app.updates.running() {
        tr("launcher.play.updating_tempo")
    } else if installing {
        tr("launcher.play.installing_components")
    } else if game.is_none() {
        tr("launcher.play.choose_the_game_to_play")
    } else if !there {
        tr("launcher.play.the_game_chosen_is_not_there")
    } else {
        tr("launcher.play.ready_to_play")
    };
    let words = RichText::new(headline)
        .font(bold(42.0))
        .line_height(Some(46.0))
        .color(colour::IVORY);
    ui.add(egui::Label::new(words).wrap());
    ui.add_space(12.0);
    if running {
        let since = match app.game.state {
            State::Running { since } => crate::clock(since.elapsed()),
            _ => String::new(),
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.label(RichText::new(since).monospace().size(17.0));
            if link(ui, tr("launcher.play.show_the_log"), 17.0).clicked() {
                app.page = crate::Page::Logs;
            }
        });
    } else if !app.tempo.is_file() {
        prose(ui, &app.tempo.display().to_string(), 15.0, colour::DIM);
    } else if compiling || packing || app.updates.running() || installing {
        prose(
            ui,
            tr("launcher.play.play_comes_back_when_it_ends"),
            17.0,
            colour::TEXT,
        );
    } else if !there {
        let said = match &game {
            Some(game) => game.display().to_string(),
            None => tr("launcher.play.it_is_the_program_in_the").to_owned(),
        };
        prose(ui, &said, 17.0, colour::TEXT);
    } else {
        who(app, ui, o);
    }
    if compiling || packing {
        ui.add_space(26.0);
        progress(app, ui, packing);
    }
    ui.add_space(30.0);
    button(app, ui, there, running);
    notes(app, ui, o, there && !running);
}

/// Who plays, with the profile's picture, and on which console, with the way to the profiles;
/// or that the player is asked who plays when Play is pressed.
fn who(app: &mut App, ui: &mut egui::Ui, o: Option<&Options>) {
    let row = option("console");
    let console = match o {
        Some(o) => match o.current(row) {
            Ok(pick) => o.said(row, pick),
            Err(written) => written,
        },
        None => choice(row.choices[0].text),
    };
    let player = app.player();
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        if !app.asks {
            let (place, _) = ui.allocate_exact_size(vec2(52.0, 52.0), egui::Sense::hover());
            let initials = tempo_core::profiles::initials(&player.gamertag);
            tempo_theme::controls::initials(ui.painter(), place, &initials, false);
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let head = match app.asks {
                true => tr("launcher.play.you_choose_who_plays"),
                false => &player.gamertag,
            };
            ui.label(RichText::new(head).font(bold(20.0)).color(colour::IVORY));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let said = trf("launcher.play.on_console", &[&console]);
                ui.label(RichText::new(said).size(16.0).color(colour::TEXT));
                let to = if app.asks {
                    tr("launcher.play.see_the_profiles")
                } else if app.profiles.len() > 1 {
                    tr("launcher.play.change_profile")
                } else {
                    tr("launcher.play.see_the_profile")
                };
                if link(ui, to, 16.0).clicked() {
                    app.page = crate::Page::Profiles;
                }
            });
        });
    });
}

/// Asks who plays before the game starts (the profiles' switch): a press on a profile makes it the
/// one in use, which the game opens with, and starts the game.
fn asking(app: &mut App, ctx: &egui::Context) {
    use super::profiles::{VEIL, person, question_frame, saved};
    let mut picked = None;
    let mut cancelled = false;
    let modal = egui::Modal::new(egui::Id::new("who plays"))
        .frame(question_frame())
        .backdrop_color(VEIL)
        .show(ctx, |ui| {
            ui.set_width(380.0);
            let title = RichText::new(tr("common.who_plays")).font(bold(22.0));
            ui.label(title.color(colour::IVORY));
            ui.add_space(12.0);
            let now = tempo_theme::text::Moment::now();
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for p in app.profiles.clone() {
                        let under = saved(app, p.xuid, now);
                        if person(ui, &p, None, &under, false, colour::RAISED).clicked() {
                            picked = Some(p.xuid);
                        }
                    }
                });
            ui.add_space(16.0);
            cancelled = link(ui, tr("common.cancel"), 15.0).clicked();
        });
    if let Some(xuid) = picked {
        app.play.asking = false;
        if let Ok(data) = &app.data
            && let Err(e) = tempo_core::profiles::use_profile(data, xuid)
        {
            app.note = Some(format!("{e:#}"));
            return;
        }
        app.reload_profiles();
        start(app, ctx);
    } else if cancelled || modal.should_close() {
        app.play.asking = false;
    }
}

/// The precompile under way, or the textures' `packing`: the metronome, how much is made of how
/// much, and the way to stop it.
fn progress(app: &mut App, ui: &mut egui::Ui, packing: bool) {
    let ctx = ui.ctx().clone();
    let made = match packing {
        true => super::textures::progress(app),
        false => super::shaders::progress_now(app),
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 20.0;
        let (place, _) = ui.allocate_exact_size(vec2(74.0, 88.0), egui::Sense::hover());
        tempo_theme::metronome(ui.painter(), place, ui.input(|i| i.time));
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
        ui.vertical(|ui| {
            ui.set_width(ui.available_width().min(336.0));
            ui.spacing_mut().item_spacing.y = 9.0;
            let said = match made {
                Some(made) if packing => super::textures::gigabytes(made),
                None if packing => tr("launcher.textures.looking").to_owned(),
                Some((made, of)) => trf(
                    "common.of",
                    &[
                        &super::shaders::thousands(made),
                        &super::shaders::thousands(of),
                    ],
                ),
                None => tr("launcher.play.reading_the_list_of_shaders").to_owned(),
            };
            ui.label(RichText::new(said).monospace().size(15.0));
            super::shaders::progress_bar(made, ui);
            if link(ui, tr("common.stop"), 15.0).clicked() {
                match packing {
                    true => app.textures.stop(),
                    false => app.precompile.stop(),
                }
            }
        });
    });
}

/// The button: it starts the game, stops it, or chooses it where none is.
fn button(app: &mut App, ui: &mut egui::Ui, there: bool, running: bool) {
    let busy = app.making()
        || app.updates.running()
        || app.components.installing()
        || !app.tempo.is_file();
    let (text, fill, ink, line) = if running {
        let stop = tr("common.stop");
        (stop, colour::RAISED, colour::IVORY, colour::LINE_STRONG)
    } else if busy {
        (
            tr("common.play"),
            colour::RAISED,
            colour::DIM,
            colour::RAISED,
        )
    } else if there {
        (
            tr("common.play"),
            colour::AMBER,
            colour::GROUND,
            colour::AMBER,
        )
    } else {
        let browse = tr("launcher.play.browse");
        (browse, colour::AMBER, colour::GROUND, colour::AMBER)
    };
    let on = running || !busy;
    let sense = if on {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (place, button) = ui.allocate_exact_size(vec2(250.0, 64.0), sense);
    button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, on, text));
    let (fill, line) = match on && button.hovered() {
        true if running => (colour::LINE, colour::DIM),
        true => (colour::AMBER_LIT, colour::AMBER_LIT),
        false => (fill, line),
    };
    let inside = egui::StrokeKind::Inside;
    ui.painter()
        .rect(place, 4.0, fill, Stroke::new(1.0_f32, line), inside);
    ui.painter().text(
        place.center(),
        egui::Align2::CENTER_CENTER,
        text,
        bold(22.0),
        ink,
    );
    if button.has_focus() {
        let around = Stroke::new(2.0_f32, colour::IVORY);
        ui.painter()
            .rect_stroke(place.expand(4.0), 6.0, around, inside);
    }
    if on && button.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if running {
        button
            .clone()
            .on_hover_text(tr("launcher.play.ends_the_game_at_once_as"));
    }
    if !button.clicked() {
        return;
    }
    if running {
        app.game.stop();
    } else if there && app.asks {
        app.play.asking = true;
    } else if there {
        start(app, ui.ctx());
    } else {
        browse(app);
    }
}

/// Starts the game with what is chosen.
pub fn start(app: &mut App, ctx: &egui::Context) {
    // A game chosen since the launcher started: its options of an earlier launcher.
    app.move_launch_options();
    let (Ok(data), Some(game)) = (&app.data, &app.choices.game) else {
        return;
    };
    if let Err(e) = std::fs::create_dir_all(data) {
        app.note = Some(format!("{}: {e}", data.display()));
        return;
    }
    let launch = Launch {
        tempo: &app.tempo,
        game,
        data,
    };
    // The page stays: the run's output is on the Logs page.
    app.game.start(jobs::command(&launch), data, "", ctx);
    app.measuring = false;
}

/// Asks for the game's executable.
pub fn browse(app: &mut App) {
    let mut dialog = rfd::FileDialog::new()
        .set_title(tr("launcher.play.the_games_executable"))
        .add_filter(tr("launcher.play.program"), &["exe"]);
    if let Some(dir) = app.choices.game.as_deref().and_then(Path::parent) {
        dialog = dialog.set_directory(dir);
    }
    if let Some(path) = dialog.pick_file() {
        app.choices.game = Some(path);
    }
}

/// Under the button: what went wrong with the last run, and what stands in the way of the next
/// or is out of the usual, each with the way to it.
fn notes(app: &mut App, ui: &mut egui::Ui, o: Option<&Options>, next: bool) {
    let note = |ui: &mut egui::Ui, said: &str, ink, to: Option<&str>| {
        ui.add_space(14.0);
        prose(ui, said, 14.5, ink);
        to.is_some_and(|to| {
            ui.add_space(4.0);
            link(ui, to, 14.5).clicked()
        })
    };
    let log = Some(tr("launcher.play.show_the_log"));
    let ended = match &app.game.state {
        // (a benchmark's end is said on its own page)
        _ if app.measuring => None,
        State::Failed(why) => Some(why.clone()),
        State::Ended { code: Some(c), .. } if *c != 0 => {
            Some(tr("launcher.play.the_game_did_not_end_cleanly").to_owned())
        }
        _ => None,
    };
    if let Some(ended) = ended
        && note(ui, &ended, colour::ERROR, log)
    {
        app.page = crate::Page::Logs;
    }
    if !next {
        return;
    }
    if let Some(o) = o
        && o.safe_mode()
    {
        let said = tr("launcher.play.safe_mode_is_on_no_upscaler");
        let off = tr("launcher.play.turn_safe_mode_off");
        if note(ui, said, colour::TEXT, Some(off)) {
            let ctx = ui.ctx().clone();
            if let Some(mut o) = Options::read(app) {
                o.set(app, &ctx, [(option("safe_mode"), None)]);
            }
        }
    }
    let suits = app.components.recommended_and_missing();
    if !suits.is_empty() && !app.components.installing() {
        let names = super::components::labels(&suits);
        let said = trf("launcher.play.recommended_and_missing", &[&names]);
        let see = Some(tr("launcher.components.see_them"));
        if note(ui, &said, colour::DIM, see) {
            app.open_system(super::system::Tab::Components);
        }
    }
    if super::system::has_problems(app) {
        let said = tr("launcher.play.this_computer_lacks_something_tempo_asks");
        if note(ui, said, colour::ERROR, Some(tr("launcher.play.see_what"))) {
            app.open_system(super::system::Tab::Computer);
        }
    }
    let build = app.play.check.as_ref().and_then(|c| c.build.get());
    if let Some(Err(why)) = build {
        note(ui, why, colour::ERROR, None);
    }
    let folder = app.choices.game.as_deref().and_then(Path::parent);
    if folder.is_some_and(|f| tempo_core::title::Title::beside(f).id == 0) {
        let said = tr("launcher.play.no_microsoftgame_config_beside_it_the");
        note(ui, said, colour::TEXT, None);
    }
}

/// The presets, the options changed most often, and the way to the others: in `room` points at
/// most, turned with the wheel where they take more, which a chevron at the foot says.
fn quick_settings(app: &mut App, ui: &mut egui::Ui, mut o: Options, room: f32) {
    let mut changes: Vec<(_, Pick)> = Vec::new();
    let mut preset = None;
    let mut all = false;
    let inner = egui::Margin {
        left: 10,
        right: 10,
        top: 16,
        bottom: 8,
    };
    let frame = egui::Frame::new()
        .fill(colour::PANEL)
        .stroke(Stroke::new(1.0_f32, colour::LINE))
        .corner_radius(4.0)
        .inner_margin(inner);
    let panel = |ui: &mut egui::Ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        let turned = egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .max_height(room - inner.sum().y - 2.0);
        let turned = turned.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(options::PAD);
                let title = RichText::new(tr("launcher.play.quick_settings"));
                ui.label(title.font(semibold(17.0)).color(colour::IVORY));
            });
            ui.add_space(8.0);
            preset = presets::rows(app, ui, &o);
            ui.add_space(10.0);
            let (line, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 9.0), egui::Sense::hover());
            ui.painter().hline(
                line.left() + options::PAD..=line.right() - options::PAD,
                line.top(),
                Stroke::new(1.0_f32, colour::LINE),
            );
            let rows: Vec<_> = QUICK.iter().filter_map(|key| option(key).place()).collect();
            for p in rows {
                let listed = o.with_now(|now| now.listed(p));
                let id = egui::Id::new(("quick", p.setting.key));
                let part = ui.ctx().animate_bool_with_time(id, listed, 0.18);
                if part <= 0.0 {
                    continue;
                }
                let look = Look {
                    child: p.child,
                    at: false,
                    lit: false,
                    part,
                };
                let did = options::row(ui, &o, p, look);
                changes.extend(did.to.map(|to| (p.setting, to)));
            }
            ui.add_space(6.0);
            let away = o.with_now(|now| now.all_changed().len());
            let said = match away {
                0 => tr("launcher.play.all_settings").to_owned(),
                n => trf("launcher.play.all_settings_away_from_their_default", &[&n]),
            };
            all = row_link(ui, &said, false);
        });
        let shown = turned.inner_rect;
        if turned.content_size.y - turned.state.offset.y > shown.height() + 1.0 {
            more_below(ui.painter(), shown);
        }
    };
    // The room is its own whatever height it had when last laid out.
    let place = Rect::from_min_size(ui.max_rect().min, vec2(ui.available_width(), room));
    ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
        frame.show(ui, panel);
    });
    let ctx = ui.ctx().clone();
    if !changes.is_empty() {
        o.set(app, &ctx, changes);
    }
    presets::settle(app, &ctx, &mut o, preset);
    if all {
        super::settings::open_changed(app);
    }
}

/// The foot of `shown` fades into the panel, a chevron on it: there is more to turn to.
fn more_below(painter: &egui::Painter, shown: Rect) {
    const HIGH: f32 = 34.0;
    // (what is turned shows a little past its edge)
    let foot = shown
        .with_min_y(shown.bottom() - HIGH)
        .with_max_y(shown.bottom() + 4.0);
    let mut fade = egui::Mesh::default();
    for (at, ink) in [
        (foot.left_top(), colour::PANEL.gamma_multiply(0.0)),
        (foot.right_top(), colour::PANEL.gamma_multiply(0.0)),
        (foot.left_center(), colour::PANEL),
        (foot.right_center(), colour::PANEL),
        (foot.left_bottom(), colour::PANEL),
        (foot.right_bottom(), colour::PANEL),
    ] {
        fade.colored_vertex(at, ink);
    }
    for first in [0, 2] {
        fade.add_triangle(first, first + 1, first + 2);
        fade.add_triangle(first + 1, first + 2, first + 3);
    }
    painter.add(fade);
    let at = pos2(foot.center().x, foot.bottom() - 8.0);
    tempo_theme::controls::chevron(painter, at, vec2(0.0, 1.0), colour::DIM);
}

/// The game, its shaders and the mods, along the foot.
fn facts(app: &mut App, ui: &mut egui::Ui, place: Rect) {
    let edge = Stroke::new(1.0_f32, colour::LINE);
    ui.painter().hline(place.x_range(), place.top(), edge);
    let third = place.width() / 3.0;
    let cell = |n: usize| {
        let left = place.left() + third * n as f32;
        Rect::from_min_max(pos2(left, place.top()), pos2(left + third, place.bottom()))
    };
    for n in 1..3 {
        ui.painter().vline(cell(n).left(), place.y_range(), edge);
    }
    // The game.
    let build = app.play.check.as_ref().and_then(|c| c.build.get());
    let chosen = app.choices.game.is_some();
    let said = match build {
        _ if !chosen => tr("launcher.play.no_game_chosen").to_owned(),
        // (the console it is the build for is said above)
        Some(Ok(label)) => {
            let version = label.split(" (").next().unwrap_or(label);
            trf("launcher.play.version", &[&version])
        }
        Some(Err(_)) => tr("launcher.play.unknown_version").to_owned(),
        None => tr("common.checking").to_owned(),
    };
    let path = app.choices.game.as_ref().map(|p| p.display().to_string());
    let to = if chosen {
        tr("launcher.play.change")
    } else {
        tr("launcher.play.browse")
    };
    let game = tr("launcher.play.game");
    if fact(ui, cell(0), game, &said, path.as_deref(), Some(to)) {
        browse(app);
    }
    // Its shaders.
    let ctx = ui.ctx().clone();
    let shaders = tr("common.shaders");
    match super::shaders::summary(app) {
        None => {
            fact(
                ui,
                cell(1),
                shaders,
                tr("common.no_cache_directory"),
                None,
                None,
            );
        }
        Some(s) => {
            let compile = s.suggest && super::shaders::cannot_precompile(app).is_none();
            let to = if compile {
                tr("launcher.play.compile_now")
            } else {
                tr("launcher.play.see")
            };
            if fact(ui, cell(1), shaders, s.short, Some(&s.about), Some(to)) {
                if compile {
                    super::shaders::start_precompile(app, &ctx);
                } else {
                    app.open_system(super::system::Tab::Shaders);
                }
            }
        }
    }
    // The mods.
    let said = super::mods::standing(app);
    let see = Some(tr("launcher.play.see"));
    if fact(ui, cell(2), tr("common.mods"), &said, None, see) {
        app.page = crate::Page::Mods;
    }
}

/// One of them in `place`: what it is, how it stands (`about` under the pointer), and the link
/// at its right. True when the link was pressed.
fn fact(
    ui: &mut egui::Ui,
    place: Rect,
    what: &str,
    stands: &str,
    about: Option<&str>,
    to: Option<&str>,
) -> bool {
    let inner = place.shrink2(vec2(SIDE, 0.0));
    let middle = inner.center().y;
    let mut pressed = false;
    let mut room = inner.width();
    if let Some(to) = to {
        let wide = super::text_width(ui, to, FontId::proportional(15.0));
        let at = Rect::from_min_size(
            pos2(inner.right() - wide, middle + 1.0),
            vec2(wide + 1.0, 24.0),
        );
        let builder = egui::UiBuilder::new().max_rect(at).id_salt((what, "link"));
        ui.scope_builder(builder, |ui| pressed = link(ui, to, 15.0).clicked());
        room -= wide + 16.0;
    }
    let painter = ui.painter();
    painter.text(
        pos2(inner.left(), middle - 3.0),
        egui::Align2::LEFT_BOTTOM,
        what,
        FontId::proportional(13.5),
        colour::DIM,
    );
    let font = FontId::proportional(15.0);
    let words = tempo_theme::controls::cut(painter, stands, font, colour::IVORY, room);
    let at = Rect::from_min_size(pos2(inner.left(), middle + 1.0), words.size());
    painter.galley(at.min, words, colour::IVORY);
    if let Some(about) = about {
        let id = ui.id().with((what, "stands"));
        ui.interact(at, id, egui::Sense::hover())
            .on_hover_text(about);
    }
    pressed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quick_settings_are_options_of_a_page() {
        for key in QUICK {
            let place = option(key).place();
            assert!(place.is_some_and(|p| !p.more), "{key}");
        }
    }
}
