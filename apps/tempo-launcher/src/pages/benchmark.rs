//! The Benchmark page: a run of `tempo benchmark` with the settings the player has, and the
//! results kept of such runs (`tempo_core::benchmark`): the figures, the frame rate along the
//! scenes, what each scene came to, the computer and the options it was run with, and another
//! run beside it to compare with.

use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::text::LayoutJob;
use egui::{Align2, FontId, Pos2, Rect, RichText, Stroke, pos2, vec2};
use tempo_core::benchmark::{Figures, Limit, Report, Scene};
use tempo_theme::controls::{self, figures};
use tempo_theme::text::{Moment, tr, trf, when};
use tempo_theme::{bold, colour, semibold};

use super::{caption, card, cell, dim, link, options, prose, row, title};
use crate::App;
use crate::jobs::{self, Launch, State};

/// What the page keeps between frames.
#[derive(Default)]
pub struct BenchmarkPage {
    /// The results, the newest first, as last read; read again as the page opens and as a run
    /// ends.
    kept: Option<Vec<Report>>,
    /// The one shown and the one beside it, by when they were taken; the newest and none at
    /// first.
    shown: Option<String>,
    beside: Option<String>,
    /// The one the player is asked about before it is removed.
    removing: Option<String>,
    copied: Option<Instant>,
}

impl BenchmarkPage {
    /// The next frame reads the results anew, and shows the newest.
    pub fn look_again(&mut self) {
        let before = self.kept.take().unwrap_or_default();
        *self = BenchmarkPage {
            // (the one shown until now goes beside it: a run is often made to compare with the
            // one before)
            beside: self
                .shown
                .take()
                .or_else(|| before.first().map(|r| r.taken.clone())),
            ..Default::default()
        };
    }
}

/// A time a player reads: from [`Report::taken`].
fn taken_at(taken: &str) -> String {
    let number = |from: usize, to: usize| taken.get(from..to)?.parse::<u16>().ok();
    let moment = || {
        Some(Moment {
            year: number(0, 4)?,
            month: number(5, 7)? as u8,
            day: number(8, 10)? as u8,
            hour: number(11, 13)? as u8,
            minute: number(14, 16)? as u8,
        })
    };
    match (moment(), Moment::now()) {
        (Some(then), Some(now)) => when(then, now),
        _ => taken.to_owned(),
    }
}

/// A scene's name in the player's words; one of a file of the player's own is said by its id.
fn scene_name(id: &str) -> &str {
    let text = format!("benchmark.scenes.{id}");
    if tempo_theme::text::known(&text) {
        tempo_theme::text::tr_or(&text, id)
    } else {
        id
    }
}

/// A frame rate as the page writes it.
fn rate(v: f32) -> String {
    format!("{v:.1}")
}

/// The frames of a second in the text.
const FPS: &str = "fps";
/// A change smaller than this is within what two runs alike differ by
/// (docs/notes/benchmark.md): the whole run's rate and its two lows, and one scene's rate.
const NOISE: f32 = 0.04;
const LOW_NOISE: f32 = 0.2;
const LOWEST_NOISE: f32 = 0.45;
const SCENE_NOISE: f32 = 0.08;

/// How `now` stands to `then`, and its colour: dim where two runs alike differ by as much.
fn change(now: f32, then: f32, noise: f32) -> (String, egui::Color32) {
    if then <= 0.0 {
        return (String::new(), colour::DIM);
    }
    let part = now / then - 1.0;
    let ink = if part.abs() < noise {
        colour::DIM
    } else if part > 0.0 {
        colour::OK
    } else {
        colour::ERROR
    };
    (format!("{:+.1}%", part * 100.0), ink)
}

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let Ok(data) = app.data.clone() else { return };
    let kept = app
        .benchmark
        .kept
        .get_or_insert_with(|| Report::all(&data))
        .clone();
    head(app, ui);
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            said(app, ui);
            let shown = app
                .benchmark
                .shown
                .as_ref()
                .and_then(|t| kept.iter().find(|r| r.taken == *t))
                .or(kept.first());
            let Some(shown) = shown else {
                if !app.game.running() {
                    card(ui, |ui| dim(ui, tr("benchmark.none_yet")));
                }
                return;
            };
            let others: Vec<&Report> = kept
                .iter()
                .filter(|r| r.set == shown.set && r.taken != shown.taken)
                .collect();
            let beside = app
                .benchmark
                .beside
                .as_ref()
                .and_then(|t| others.iter().find(|r| r.taken == *t))
                .copied();
            card(ui, |ui| result(app, ui, shown, beside, &others));
            ui.add_space(16.0);
            card(ui, |ui| with(ui, shown));
            if kept.len() > 1 {
                ui.add_space(16.0);
                card(ui, |ui| earlier(app, ui, &kept, &shown.taken));
            }
        });
    removing(app, ui.ctx(), &data);
}

/// The page's title with the button that starts a run, or stops the one that goes.
fn head(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let top = ui.cursor().min;
    let right = ui.max_rect().right();
    let running = app.game.running();
    let measuring = running && app.measuring;
    let label = if measuring {
        tr("common.stop")
    } else {
        tr("benchmark.run")
    };
    let wide = super::button_width(ui, label).max(150.0) + 34.0;
    ui.scope(|ui| {
        ui.set_max_width(right - top.x - wide - 24.0);
        title(ui, tr("benchmark.name"), tr("benchmark.about"));
    });
    let place = Rect::from_min_size(pos2(right - wide, top.y + 6.0), vec2(wide, 40.0));
    let ready = measuring
        || !running
            && !app.precompile.running()
            && app.choices.game.is_some()
            && app.tempo.is_file();
    let button = if measuring {
        egui::Button::new(label)
    } else {
        egui::Button::new(
            RichText::new(label)
                .font(semibold(16.0))
                .color(colour::GROUND),
        )
        .fill(colour::AMBER)
    };
    let button = ui
        .add_enabled_ui(ready, |ui| ui.put(place, button))
        .inner
        .on_disabled_hover_text(if app.choices.game.is_none() {
            tr("common.choose_the_game_on_the_play")
        } else {
            tr("common.not_while_the_game_the_precompile")
        });
    if button.clicked() {
        if measuring {
            app.game.stop();
        } else {
            start(app, &ctx);
        }
    }
}

/// Starts the game as a benchmark.
fn start(app: &mut App, ctx: &egui::Context) {
    app.move_launch_options();
    let (Ok(data), Some(game)) = (&app.data, &app.choices.game) else {
        return;
    };
    let launch = Launch {
        tempo: &app.tempo,
        game,
        data,
    };
    app.game
        .start(jobs::benchmark(&launch), data, " benchmark", ctx);
    app.measuring = true;
}

/// How the run that goes stands, or what went wrong with the last one.
fn said(app: &mut App, ui: &mut egui::Ui) {
    if !app.measuring {
        return;
    }
    let failed = match &app.game.state {
        State::Running { .. } => {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.add_space(4.0);
                    prose(ui, tr("benchmark.running"), 15.0, colour::TEXT);
                });
            });
            ui.add_space(16.0);
            return;
        }
        State::Failed(why) => why.clone(),
        // (1: ended by the player's own key)
        State::Ended { code: Some(c), .. } if *c > 1 || *c < 0 => {
            tr("benchmark.no_result").to_owned()
        }
        _ => return,
    };
    prose(ui, &failed, 14.5, colour::ERROR);
    ui.add_space(4.0);
    if link(ui, tr("launcher.play.show_the_log"), 14.5).clicked() {
        app.page = crate::Page::Logs;
    }
    ui.add_space(16.0);
}

/// A result: its figures, its graph and its scenes, beside another's where one is chosen.
fn result(
    app: &mut App,
    ui: &mut egui::Ui,
    shown: &Report,
    beside: Option<&Report>,
    others: &[&Report],
) {
    ui.horizontal(|ui| {
        caption(ui, &taken_at(&shown.taken));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            if link(ui, tr("common.remove"), 14.0).clicked() {
                app.benchmark.removing = Some(shown.taken.clone());
            }
            let copied = app
                .benchmark
                .copied
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2));
            let label = if copied {
                tr("benchmark.copied")
            } else {
                tr("benchmark.copy")
            };
            if link(ui, label, 14.0).clicked() {
                ui.ctx().copy_text(words(shown));
                app.benchmark.copied = Some(Instant::now());
                ui.ctx().request_repaint_after(Duration::from_secs(2));
            }
            if !others.is_empty() {
                compare(app, ui, beside, others);
            }
        });
    });
    ui.add_space(14.0);
    let (now, then) = (shown.figures(), beside.map(Report::figures));
    headline(ui, shown, now, then);
    ui.add_space(18.0);
    graph(ui, shown, beside);
    ui.add_space(14.0);
    scenes(ui, shown, beside);
    if shown.compiled() > 0 {
        ui.add_space(10.0);
        let said = trf("benchmark.compiled", &[&shown.compiled()]);
        prose(ui, &said, 14.0, colour::AMBER);
    }
    if let Some((scenes, least, most)) = shown.slowed() {
        ui.add_space(10.0);
        let said = trf("benchmark.slowed", &[&scenes, &least, &most]);
        prose(ui, &said, 14.0, colour::DIM);
    }
}

/// The run beside the one shown, chosen from those of the same scenes.
fn compare(app: &mut App, ui: &mut egui::Ui, beside: Option<&Report>, others: &[&Report]) {
    let named = |r: &Report| {
        format!(
            "{} · {} {FPS}",
            taken_at(&r.taken),
            rate(r.figures().average)
        )
    };
    let now = beside.map_or_else(|| tr("benchmark.nothing").to_owned(), named);
    egui::ComboBox::from_id_salt("beside")
        .width(230.0)
        .selected_text(RichText::new(now).size(14.0))
        .show_ui(ui, |ui| {
            let none = ui.selectable_label(beside.is_none(), tr("benchmark.nothing"));
            if none.clicked() {
                app.benchmark.beside = None;
            }
            for r in others {
                let on = beside.is_some_and(|b| b.taken == r.taken);
                if ui.selectable_label(on, named(r)).clicked() {
                    app.benchmark.beside = Some(r.taken.clone());
                }
            }
        });
    ui.label(
        RichText::new(tr("benchmark.compare_with"))
            .size(14.0)
            .color(colour::DIM),
    );
}

/// The run's figures in a row: the average large, then the lows and the longest frame.
fn headline(ui: &mut egui::Ui, shown: &Report, now: Figures, then: Option<Figures>) {
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), egui::Sense::hover());
    let painter = ui.painter();
    let foot = all.bottom() - 6.0;
    // The average, at the card's left.
    let label = |x: f32, text: &str| {
        painter.text(
            pos2(x, all.top()),
            Align2::LEFT_TOP,
            text,
            FontId::proportional(13.5),
            colour::DIM,
        );
    };
    let delta = |x: f32, (text, ink): (String, egui::Color32)| {
        painter.text(
            pos2(x, foot),
            Align2::LEFT_BOTTOM,
            text,
            FontId::proportional(14.0),
            ink,
        );
    };
    label(all.left(), tr("benchmark.average"));
    let big = painter.text(
        pos2(all.left(), foot + 9.0),
        Align2::LEFT_BOTTOM,
        rate(now.average),
        bold(54.0),
        colour::IVORY,
    );
    let unit = painter.text(
        pos2(big.right() + 8.0, foot),
        Align2::LEFT_BOTTOM,
        FPS,
        FontId::proportional(16.0),
        colour::DIM,
    );
    if let Some(then) = then {
        let at = unit.right() + 12.0;
        delta(at, change(now.average, then.average, NOISE));
    }
    let shown_rate = {
        let seen: Vec<f32> = shown.scenes.iter().filter_map(|s| s.shown).collect();
        (!seen.is_empty()).then(|| seen.iter().sum::<f32>() / seen.len() as f32)
    };
    if let Some(seen) = shown_rate {
        painter.text(
            pos2(unit.left(), foot - 24.0),
            Align2::LEFT_BOTTOM,
            trf("overlay.perf.on_screen", &[&rate(seen)]),
            FontId::proportional(14.0),
            colour::TEXT,
        );
    }
    // The others, each in a column.
    let columns: [(&str, String, Option<(String, egui::Color32)>); 3] = [
        (
            tr("overlay.perf.1_low"),
            rate(now.low),
            then.map(|t| change(now.low, t.low, LOW_NOISE)),
        ),
        (
            tr("overlay.perf.0_1_low"),
            rate(now.lowest),
            then.map(|t| change(now.lowest, t.lowest, LOWEST_NOISE)),
        ),
        (
            tr("overlay.perf.longest_frame"),
            format!("{:.1} ms", now.longest_ms),
            None,
        ),
    ];
    let from = all.left() + (all.width() * 0.42).max(330.0);
    let each = (all.right() - from) / columns.len() as f32;
    for (n, (name, value, against)) in columns.into_iter().enumerate() {
        let x = from + n as f32 * each;
        painter.vline(
            x - 18.0,
            all.top() + 2.0..=foot,
            Stroke::new(1.0_f32, colour::LINE),
        );
        label(x, name);
        let value = painter.text(
            pos2(x, foot + 4.0),
            Align2::LEFT_BOTTOM,
            value,
            semibold(28.0),
            colour::IVORY,
        );
        if let Some(against) = against {
            delta(value.right() + 10.0, against);
        }
    }
}

/// The frame rate over each half second of a scene: the second it is at the middle of, and the
/// rate.
fn along(scene: &Scene) -> Vec<(f32, f32)> {
    const EACH: f64 = 0.5e6;
    let mut points = Vec::new();
    let (mut from, mut time, mut frames) = (0.0f64, 0.0f64, 0u32);
    for &t in &scene.frames {
        time += f64::from(t);
        frames += 1;
        if time >= EACH {
            let middle = (from + time / 2.0) / 1e6;
            points.push((middle as f32, (f64::from(frames) * 1e6 / time) as f32));
            (from, time, frames) = (from + time, 0.0, 0);
        }
    }
    points
}

fn seconds(scene: &Scene) -> f32 {
    (scene.frames.iter().map(|&t| f64::from(t)).sum::<f64>() / 1e6) as f32
}

/// The step between the graph's lines for a highest rate of `most`: four or five of them.
fn step(most: f32) -> f32 {
    [5.0, 10.0, 15.0, 20.0, 30.0, 50.0, 60.0, 100.0]
        .into_iter()
        .find(|s| most / s <= 5.0)
        .unwrap_or(200.0)
}

/// The frame rate along the run, scene after scene, and the other run's under it. Under the
/// pointer: the scene, and each run's rate there.
fn graph(ui: &mut egui::Ui, shown: &Report, beside: Option<&Report>) {
    const HIGH: f32 = 190.0;
    const LEFT: f32 = 34.0;
    /// Two lines of a scene's name.
    const FOOT: f32 = 42.0;
    /// Between two scenes.
    const GAP: f32 = 10.0;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr("benchmark.graph"))
                .size(13.5)
                .color(colour::DIM),
        );
        if let Some(beside) = beside {
            // Which line is which.
            ui.add_space(14.0);
            for (ink, taken) in [(colour::AMBER, &shown.taken), (colour::DIM, &beside.taken)] {
                let (key, _) = ui.allocate_exact_size(vec2(16.0, 14.0), egui::Sense::hover());
                ui.painter()
                    .hline(key.x_range(), key.center().y, Stroke::new(2.0_f32, ink));
                ui.label(
                    RichText::new(taken_at(taken))
                        .size(13.5)
                        .color(colour::TEXT),
                );
                ui.add_space(8.0);
            }
        }
    });
    ui.add_space(6.0);
    let (all, over) = ui.allocate_exact_size(
        vec2(ui.available_width(), HIGH + FOOT),
        egui::Sense::hover(),
    );
    let plot = Rect::from_min_max(
        pos2(all.left() + LEFT, all.top() + 6.0),
        pos2(all.right(), all.bottom() - FOOT),
    );
    let lines: Vec<Vec<(f32, f32)>> = shown.scenes.iter().map(along).collect();
    let other =
        |scene: &Scene| -> Option<&Scene> { beside?.scenes.iter().find(|s| s.id == scene.id) };
    let others: Vec<Vec<(f32, f32)>> = shown
        .scenes
        .iter()
        .map(|s| other(s).map(along).unwrap_or_default())
        .collect();
    let most = lines
        .iter()
        .chain(&others)
        .flatten()
        .map(|p| p.1)
        .fold(10.0f32, f32::max);
    let step = step(most);
    let top = (most / step).ceil() * step;
    let y = |v: f32| plot.bottom() - v / top * plot.height();
    let painter = ui.painter();
    for n in 0..=(top / step) as u32 {
        let v = n as f32 * step;
        let ink = if n == 0 {
            colour::LINE_STRONG
        } else {
            colour::LINE
        };
        painter.hline(plot.x_range(), y(v), Stroke::new(1.0_f32, ink));
        painter.text(
            pos2(plot.left() - 8.0, y(v)),
            Align2::RIGHT_CENTER,
            format!("{v:.0}"),
            FontId::proportional(12.5),
            colour::DIM,
        );
    }
    let whole: f32 = shown.scenes.iter().map(seconds).sum::<f32>().max(0.001);
    let across = plot.width() - GAP * shown.scenes.len().saturating_sub(1) as f32;
    let pointer = over.hover_pos().filter(|p| plot.expand(4.0).contains(*p));
    let mut x = plot.left();
    for (n, scene) in shown.scenes.iter().enumerate() {
        let long = seconds(scene).max(0.001);
        let wide = across * long / whole;
        let place = Rect::from_min_max(pos2(x, plot.top()), pos2(x + wide, plot.bottom()));
        x += wide + GAP;
        if n > 0 {
            painter.vline(
                place.left() - GAP / 2.0,
                plot.y_range(),
                Stroke::new(1.0_f32, colour::LINE),
            );
        }
        let at = |(second, v): (f32, f32)| -> Pos2 {
            pos2(place.left() + (second / long).min(1.0) * wide, y(v))
        };
        for (points, ink) in [(&others[n], colour::DIM), (&lines[n], colour::AMBER)] {
            painter.add(egui::Shape::line(
                points.iter().map(|p| at(*p)).collect(),
                Stroke::new(2.0_f32, ink),
            ));
        }
        let mut name = LayoutJob::simple(
            scene_name(&scene.id).to_owned(),
            FontId::proportional(12.5),
            colour::DIM,
            wide,
        );
        name.wrap.max_rows = 2;
        name.halign = egui::Align::Center;
        let name = painter.layout_job(name);
        painter.galley(
            pos2(place.center().x, plot.bottom() + 8.0),
            name,
            colour::DIM,
        );
        let Some(p) = pointer.filter(|p| place.expand2(vec2(GAP / 2.0, 8.0)).contains(*p)) else {
            continue;
        };
        let second = ((p.x - place.left()) / wide).clamp(0.0, 1.0) * long;
        let near = |points: &[(f32, f32)]| {
            points
                .iter()
                .copied()
                .min_by(|a, b| (a.0 - second).abs().total_cmp(&(b.0 - second).abs()))
        };
        let Some(here) = near(&lines[n]) else {
            continue;
        };
        painter.vline(
            at(here).x,
            plot.y_range(),
            Stroke::new(1.0_f32, colour::LINE_STRONG),
        );
        let dot = |p: (f32, f32), ink| {
            painter.circle(at(p), 4.5, ink, Stroke::new(2.0_f32, colour::PANEL));
        };
        let there = near(&others[n]);
        if let Some(there) = there {
            dot(there, colour::DIM);
        }
        dot(here, colour::AMBER);
        over.clone().on_hover_ui_at_pointer(|ui| {
            ui.label(
                RichText::new(scene_name(&scene.id))
                    .font(semibold(14.0))
                    .color(colour::IVORY),
            );
            ui.label(format!(
                "{} {FPS} · {:.1} ms",
                rate(here.1),
                1000.0 / here.1
            ));
            if let (Some(there), Some(beside)) = (there, beside) {
                let said = format!("{}: {} {FPS}", taken_at(&beside.taken), rate(there.1));
                ui.label(RichText::new(said).color(colour::DIM));
            }
        });
    }
}

fn limit_name(limit: Limit) -> &'static str {
    match limit {
        Limit::Card => tr("benchmark.limit_card"),
        Limit::Processor => tr("benchmark.limit_processor"),
        Limit::Both => tr("benchmark.limit_both"),
    }
}

/// The scenes in a table: each one's rate, its low, the milliseconds of a frame the card and the
/// processor worked, the clock the card ran at, and which of the two held it.
fn scenes(ui: &mut egui::Ui, shown: &Report, beside: Option<&Report>) {
    const NUMBER: f32 = 84.0;
    const CLOCK: f32 = 104.0;
    const LIMIT: f32 = 128.0;
    let deltas = if beside.is_some() { 72.0 } else { 0.0 };
    let first = ui.available_width() - 4.0 * NUMBER - CLOCK - LIMIT - deltas - 7.0 * 8.0;
    let right = |ui: &mut egui::Ui, width: f32, text: String, ink| {
        cell(ui, width, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(text).size(14.5).color(ink)));
            });
        });
    };
    let line = |ui: &egui::Ui| {
        let under = ui.cursor().top();
        ui.painter().hline(
            ui.max_rect().x_range(),
            under,
            Stroke::new(1.0_f32, colour::LINE),
        );
    };
    ui.spacing_mut().item_spacing.y = 0.0;
    row(ui, 28.0, |ui| {
        let head = |ui: &mut egui::Ui, width: f32, text: &str| {
            cell(ui, width, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(text).size(13.0).color(colour::DIM))
                            .truncate(),
                    );
                });
            });
        };
        cell(ui, first, |ui| {
            ui.label(
                RichText::new(tr("benchmark.scene"))
                    .size(13.0)
                    .color(colour::DIM),
            );
        });
        head(ui, NUMBER, FPS);
        if beside.is_some() {
            head(ui, deltas, "");
        }
        head(ui, NUMBER, tr("overlay.perf.1_low"));
        head(ui, NUMBER, tr("benchmark.card_ms"));
        head(ui, NUMBER, tr("benchmark.processor_ms"));
        head(ui, CLOCK, tr("benchmark.card_clock"));
        head(ui, LIMIT, tr("benchmark.limit"));
    });
    for scene in &shown.scenes {
        line(ui);
        let f = scene.figures();
        let then = beside.and_then(|b| b.scenes.iter().find(|s| s.id == scene.id));
        row(ui, 34.0, |ui| {
            cell(ui, first, |ui| {
                let name = RichText::new(scene_name(&scene.id))
                    .size(15.0)
                    .color(colour::IVORY);
                ui.add(egui::Label::new(name).truncate());
            });
            right(ui, NUMBER, rate(f.average), colour::IVORY);
            if beside.is_some() {
                let (text, ink) = then.map_or_else(
                    || (String::new(), colour::DIM),
                    |t| change(f.average, t.figures().average, SCENE_NOISE),
                );
                right(ui, deltas, text, ink);
            }
            right(ui, NUMBER, rate(f.low), colour::TEXT);
            let ms = |v: f32| match v > 0.0 {
                true => format!("{v:.1} ms"),
                false => "–".to_owned(),
            };
            right(ui, NUMBER, ms(scene.card_ms), colour::TEXT);
            right(ui, NUMBER, ms(scene.processor_ms), colour::TEXT);
            let clock = match scene.card_clock {
                0 => "–".to_owned(),
                clock => format!("{clock} MHz"),
            };
            right(ui, CLOCK, clock, colour::TEXT);
            let limit = scene.limit().map_or("–", limit_name);
            right(ui, LIMIT, limit.to_owned(), colour::TEXT);
        });
    }
    ui.spacing_mut().item_spacing.y = 8.0;
}

/// A setting of the report as the settings' pages name it and its choice.
fn setting(key: &str, value: &str) -> (String, String) {
    use tempo_game::settings::SETTINGS;
    match SETTINGS.iter().find(|s| s.key == key) {
        Some(s) => (
            s.label_in(tempo_theme::text::tr_or).to_owned(),
            options::choice(value),
        ),
        None => (key.to_owned(), value.to_owned()),
    }
}

/// What a result was made with: the computer and the options away from their default.
fn with(ui: &mut egui::Ui, r: &Report) {
    let s = &r.system;
    let gb = |bytes: u64| format!("{:.0} GB", bytes as f64 / (1u64 << 30) as f64);
    let used = r.scenes.iter().map(|s| s.card_memory).max().unwrap_or(0);
    let driver = |name: &str| match s.driver.is_empty() {
        true => name.to_owned(),
        false => format!("{name} · {}", s.driver),
    };
    let mut computer = vec![
        (
            tr("launcher.system.graphics_card").to_owned(),
            driver(&s.card),
        ),
        (
            tr("launcher.system.processor").to_owned(),
            s.processor.clone(),
        ),
        (tr("benchmark.memory").to_owned(), gb(s.memory)),
        (
            tr("benchmark.card_memory_used").to_owned(),
            trf(
                "common.of",
                &[
                    &format!("{:.1}", used as f64 / (1u64 << 30) as f64),
                    &gb(s.card_memory),
                ],
            ),
        ),
        ("Windows".to_owned(), s.windows.to_string()),
        ("tempo".to_owned(), r.tempo.clone()),
    ];
    computer.retain(|(_, v)| !v.is_empty());
    let mut chosen = vec![(
        tr("benchmark.picture").to_owned(),
        format!("{} × {}", r.output[0], r.output[1]),
    )];
    chosen.extend(r.settings.iter().map(|(k, v)| setting(k, v)));
    let list = |ui: &mut egui::Ui, head: &str, facts: &[(String, String)]| {
        caption(ui, head);
        ui.add_space(6.0);
        for (name, value) in facts {
            ui.horizontal_top(|ui| {
                let half = (ui.available_width() * 0.42).floor();
                cell_top(ui, half, |ui| dim(ui, name));
                cell_top(ui, ui.available_width(), |ui| {
                    prose(ui, value, 14.5, colour::TEXT);
                });
            });
        }
    };
    ui.columns(2, |sides| {
        list(&mut sides[0], tr("benchmark.computer"), &computer);
        list(&mut sides[1], tr("benchmark.settings"), &chosen);
        if r.settings.is_empty() {
            dim(&mut sides[1], tr("common.every_option_is_at_its_default"));
        }
    });
}

/// A cell `width` wide whose words wrap in it.
fn cell_top(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        vec2(width, 0.0),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_width(width);
            add(ui);
        },
    );
}

/// Every result kept, each a row that shows it when pressed.
fn earlier(app: &mut App, ui: &mut egui::Ui, kept: &[Report], shown: &str) {
    caption(ui, tr("benchmark.results"));
    ui.add_space(8.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    for r in kept {
        let (place, pressed) =
            ui.allocate_exact_size(vec2(ui.available_width(), 40.0), egui::Sense::click());
        let on = r.taken == shown;
        let said = taken_at(&r.taken);
        pressed.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, &said)
        });
        let painter = ui.painter();
        if on || pressed.hovered() || pressed.has_focus() {
            painter.rect_filled(place, 3.0, colour::RAISED);
        }
        if on {
            painter.rect_filled(place.with_max_x(place.left() + 3.0), 0.0, colour::AMBER);
        }
        if pressed.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let y = place.center().y;
        let text = |x: f32, text: &str, ink, wide: f32| {
            let text = controls::cut(ui.painter(), text, FontId::proportional(14.5), ink, wide);
            let top = y - text.size().y / 2.0;
            ui.painter().galley(pos2(x, top), text, ink);
        };
        let across = place.width();
        text(place.left() + 14.0, &said, colour::IVORY, across * 0.2);
        let f = r.figures();
        let average = figures(
            ui.painter(),
            &format!("{} {FPS}", rate(f.average)),
            14.5,
            colour::IVORY,
        );
        let top = y - average.size().y / 2.0;
        ui.painter().galley(
            pos2(place.left() + across * 0.24, top),
            average,
            colour::IVORY,
        );
        let picture = r
            .settings
            .iter()
            .filter(|(k, _)| k == "upscaler" || k == "upscaler_mode" || k == "frame_generation")
            .map(|(_, v)| options::choice(v))
            .fold(format!("{} × {}", r.output[0], r.output[1]), |all, v| {
                format!("{all} · {v}")
            });
        text(
            place.left() + across * 0.38,
            &picture,
            colour::TEXT,
            across * 0.34,
        );
        text(
            place.left() + across * 0.74,
            &format!("tempo {} · {}", r.tempo, r.system.driver),
            colour::DIM,
            across * 0.25,
        );
        if pressed.clicked() {
            app.benchmark.shown = Some(r.taken.clone());
        }
    }
    ui.spacing_mut().item_spacing.y = 8.0;
}

/// Asks before a result is removed.
fn removing(app: &mut App, ctx: &egui::Context, data: &Path) {
    let Some(taken) = app.benchmark.removing.clone() else {
        return;
    };
    let modal = egui::Modal::new(egui::Id::new("remove-benchmark")).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.heading(tr("benchmark.remove_ask"));
        ui.add_space(6.0);
        ui.label(taken_at(&taken));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button(tr("common.remove")).clicked() {
                if let Err(e) = Report::delete(data, &taken) {
                    app.note = Some(e.to_string());
                }
                app.benchmark = BenchmarkPage::default();
            }
            if ui.button(tr("common.cancel")).clicked() {
                app.benchmark.removing = None;
            }
        });
    });
    if modal.should_close() {
        app.benchmark.removing = None;
    }
}

/// A result in words, to be put in a message.
fn words(r: &Report) -> String {
    use std::fmt::Write;
    let (f, s) = (r.figures(), &r.system);
    let mut out = format!(
        "tempo {} · {} · {}\n",
        r.tempo,
        tr("benchmark.name"),
        r.taken
    );
    let gb = |bytes: u64| (bytes as f64 / (1u64 << 30) as f64).round();
    let _ = writeln!(
        out,
        "{} ({}) · {} · {} GB · Windows {}",
        s.card,
        s.driver,
        s.processor,
        gb(s.memory),
        s.windows
    );
    let _ = write!(out, "{} × {}", r.output[0], r.output[1]);
    for (key, value) in &r.settings {
        let (name, value) = setting(key, value);
        let _ = write!(out, " · {name}: {value}");
    }
    let _ = writeln!(
        out,
        "\n\n{}: {} {FPS} · {}: {} · {}: {}",
        tr("benchmark.average"),
        rate(f.average),
        tr("overlay.perf.1_low"),
        rate(f.low),
        tr("overlay.perf.0_1_low"),
        rate(f.lowest)
    );
    for scene in &r.scenes {
        let f = scene.figures();
        let _ = writeln!(
            out,
            "{}: {} {FPS} · {}: {}",
            scene_name(&scene.id),
            rate(f.average),
            tr("overlay.perf.1_low"),
            rate(f.low)
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_within_the_noise_is_dim() {
        assert_eq!(change(61.0, 60.0, 0.02), ("+1.7%".to_owned(), colour::DIM));
        assert_eq!(change(66.0, 60.0, 0.02), ("+10.0%".to_owned(), colour::OK));
        assert_eq!(
            change(54.0, 60.0, 0.02),
            ("-10.0%".to_owned(), colour::ERROR)
        );
        assert_eq!(change(54.0, 0.0, 0.02).0, "");
    }

    #[test]
    fn the_graph_s_points_are_half_seconds() {
        let scene = Scene {
            frames: vec![10_000; 200],
            ..Scene::default()
        };
        let points = along(&scene);
        assert_eq!(points.len(), 4);
        assert!((points[0].0 - 0.25).abs() < 1e-3 && (points[3].0 - 1.75).abs() < 1e-3);
        assert!(points.iter().all(|p| (p.1 - 100.0).abs() < 0.01));
        for (most, lines) in [(48.0, 10.0), (72.0, 15.0), (143.0, 30.0), (240.0, 50.0)] {
            assert_eq!(step(most), lines);
        }
    }
}
