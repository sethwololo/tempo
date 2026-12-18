//! Components, a tab of the System page: the vendors' runtimes beside `tempo.exe`, whether each is
//! there in the version pinned, and its install or removal. Downloads
//! happen only on the player's click; nothing changes while the game or
//! the precompile runs, which load these files.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use eframe::egui;
use egui::RichText;
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};

use crate::App;
use crate::components::{self, ALL, Component, Found, Install};
use crate::pages::{card, dim};

#[derive(Default)]
pub struct ComponentsPage {
    /// What each folder holds, being read or read, in [`ALL`]'s order.
    found: Option<Arc<OnceLock<Vec<Found>>>>,
    /// Each component's install, under way or done.
    installs: [Option<Arc<Install>>; ALL.len()],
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
        self.installs
            .iter()
            .flatten()
            .any(|i| i.outcome.get().is_none())
    }
}

/// Reads the folders on a thread: hashing them reads some 250 MB.
fn look(tempo_dir: &Path, ctx: &egui::Context) -> Arc<OnceLock<Vec<Found>>> {
    let out = Arc::new(OnceLock::new());
    let (dir, found, ctx) = (tempo_dir.to_owned(), out.clone(), ctx.clone());
    std::thread::spawn(move || {
        let _ = found.set(
            ALL.iter()
                .map(|c| components::found(c, &c.folder.beside(&dir)))
                .collect(),
        );
        ctx.request_repaint();
    });
    out
}

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let Some(tempo_dir) = app.tempo.parent().map(Path::to_owned) else {
        return;
    };
    dim(
        ui,
        tr("launcher.components.runtimes_from_microsoft_nvidia_amd_and"),
    );
    ui.add_space(10.0);
    let installing = app.components.installing();
    if app.components.was_installing && !installing {
        app.components.found = None;
        // What a run finds has changed: `tempo check` is asked again.
        app.system = None;
    }
    app.components.was_installing = installing;
    if app.components.found.is_none() && !installing {
        app.components.found = Some(look(&tempo_dir, &ctx));
    }
    let found = app.components.found.as_ref().and_then(|f| f.get()).cloned();
    let busy = app.game.running() || app.precompile.running() || app.updates.running();
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            for (i, c) in ALL.iter().enumerate() {
                let state = found.as_ref().map(|f| &f[i]);
                card(ui, |ui| {
                    component(app, ui, &ctx, i, c, state, &tempo_dir, busy || installing);
                });
                ui.add_space(10.0);
            }
            if let Some(why) = &app.components.failed_remove {
                ui.colored_label(colour::ERROR, why);
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(tempo_dir.display().to_string())
                        .monospace()
                        .color(colour::DIM),
                );
                if ui.small_button(tr("common.open_its_folder")).clicked() {
                    crate::open_folder(&tempo_dir);
                }
                if ui
                    .add_enabled(
                        !installing,
                        egui::Button::new(tr("launcher.components.look_again")).small(),
                    )
                    .clicked()
                {
                    app.components.found = None;
                }
            });
        });
    if let Some(i) = app.components.asked_remove {
        confirm_remove(app, &ctx, i, &ALL[i].folder.beside(&tempo_dir));
    }
}

#[allow(clippy::too_many_arguments)]
fn component(
    app: &mut App,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    i: usize,
    c: &'static Component,
    state: Option<&Found>,
    tempo_dir: &Path,
    busy: bool,
) {
    let folder = c.folder.beside(tempo_dir);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(c.label)
                .font(tempo_theme::semibold(16.0))
                .color(colour::IVORY),
        );
        ui.label(RichText::new(c.version).color(colour::DIM));
        ui.with_layout(
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| match state {
                None => {
                    ui.spinner();
                }
                Some(Found::Installed) => {
                    ui.colored_label(colour::OK, tr("launcher.components.installed"));
                }
                Some(Found::Missing) => {
                    ui.label(
                        RichText::new(tr("launcher.components.not_installed")).color(colour::DIM),
                    );
                }
                Some(Found::Other { .. }) => {
                    ui.colored_label(colour::AMBER, tr("launcher.components.another_version"));
                }
            },
        );
    });
    ui.add_space(2.0);
    ui.add(egui::Label::new(RichText::new(tr(c.about)).color(colour::TEXT)).wrap());
    if let Some(Found::Other { missing, changed }) = state {
        let mut parts = Vec::new();
        if !changed.is_empty() {
            parts.push(trf(
                "launcher.components.not_the_version_pinned",
                &[&changed.join(", ")],
            ));
        }
        if !missing.is_empty() {
            parts.push(trf("launcher.components.missing", &[&missing.join(", ")]));
        }
        ui.colored_label(colour::AMBER, parts.join("; "));
    }
    if let Some(var) = c.folder.variable
        && let Some(named) = std::env::var_os(var).filter(|v| !v.is_empty())
    {
        ui.colored_label(
            colour::AMBER,
            trf(
                "launcher.components.names_the_game_uses_that_folder",
                &[&var, &PathBuf::from(named).display()],
            ),
        );
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(trf(
                "launcher.components.from_mb",
                &[
                    &c.host(),
                    &format!("{:.0}", c.download_bytes() as f64 / 1e6),
                ],
            ))
            .color(colour::DIM),
        );
        ui.hyperlink_to(tr("launcher.components.licence"), c.licence);
    });
    ui.add_space(4.0);
    let install = app.components.installs[i].clone();
    let under_way = install.as_ref().is_some_and(|j| j.outcome.get().is_none());
    ui.horizontal_wrapped(|ui| {
        if let Some(job) = install.as_ref().filter(|_| under_way) {
            if ui.button(tr("common.cancel")).clicked() {
                job.cancel.store(true, Ordering::Relaxed);
            }
            let p = job.progress.lock().unwrap();
            let bar = egui::ProgressBar::new(p.done as f32 / p.total.max(1) as f32)
                .text(trf(
                    "common.of_mb",
                    &[
                        &p.step,
                        &format!("{:.0}", p.done as f64 / 1e6),
                        &format!("{:.0}", p.total as f64 / 1e6),
                    ],
                ))
                .desired_width(420.0);
            ui.add(bar);
            return;
        }
        let ready = !busy && state.is_some();
        let label = match state {
            Some(Found::Other { .. }) => trf("launcher.components.install_named", &[&c.version]),
            _ => tr("launcher.components.install").to_owned(),
        };
        if state != Some(&Found::Installed) {
            let button = ui
                .add_enabled(ready, egui::Button::new(label))
                .on_disabled_hover_text(tr("common.not_while_the_game_the_precompile"));
            if button.clicked() {
                let ctx = ctx.clone();
                app.components.installs[i] =
                    Some(components::install(c, folder.clone(), move || {
                        ctx.request_repaint()
                    }));
                app.components.failed_remove = None;
            }
        }
        if matches!(state, Some(Found::Installed | Found::Other { .. })) {
            let button = ui
                .add_enabled(ready, egui::Button::new(tr("common.remove")))
                .on_disabled_hover_text(tr("common.not_while_the_game_the_precompile"));
            if button.clicked() {
                app.components.asked_remove = Some(i);
            }
            if ui.small_button(tr("common.open_its_folder")).clicked() {
                crate::open_folder(&folder);
            }
        }
        match install.as_ref().and_then(|j| j.outcome.get()) {
            Some(Err(why)) if why == components::CANCELLED => {
                ui.label(RichText::new(tr(why)).color(colour::DIM));
            }
            Some(Err(why)) => {
                ui.colored_label(colour::ERROR, why);
            }
            _ => {}
        }
    });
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
                app.components.found = None;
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
