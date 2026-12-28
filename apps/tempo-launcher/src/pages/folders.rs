//! Folders, a tab of the System page: where the cache and the player's saves and settings are
//! (`tempo_core::folders`), and moving them (`crate::folders`). It also stands in every page's
//! place where one of them cannot be had, so the player can choose again.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

use eframe::egui;
use egui::RichText;
use tempo_core::folders::{Folder, Said, choose, find};
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};

use crate::App;
use crate::folders::{Move, refused};
use crate::pages::{caption, card, dim, prose};

/// A folder picked for one of the two, until it is confirmed.
struct Picked {
    folder: Folder,
    from: PathBuf,
    to: PathBuf,
    /// tempo's files are in `to` already: they are used, and none is moved.
    used: bool,
    /// There is something to move: `from` is there, and `to` is not `used`.
    moves: bool,
}

#[derive(Default)]
pub struct FoldersPage {
    picked: Option<Picked>,
    moving: Option<Move>,
    /// What came of the last choice, where there is something to say.
    said: Option<String>,
}

#[cfg(test)]
impl FoldersPage {
    /// The page as `folder` is asked to go from `from` to `to` (tests' pictures).
    pub fn asking(folder: Folder, from: &Path, to: &Path, used: bool) -> FoldersPage {
        FoldersPage {
            picked: Some(Picked {
                folder,
                from: from.to_owned(),
                to: to.to_owned(),
                used,
                moves: !used,
            }),
            ..Default::default()
        }
    }
}

fn name(folder: Folder) -> &'static str {
    match folder {
        Folder::Cache => tr("launcher.folders.cache"),
        Folder::Data => tr("launcher.folders.data"),
    }
}

fn about(folder: Folder) -> &'static str {
    match folder {
        Folder::Cache => tr("launcher.folders.about_the_cache"),
        Folder::Data => tr("launcher.folders.about_the_data"),
    }
}

/// What keeps a folder from being changed now, if anything.
fn busy(app: &App) -> Option<&'static str> {
    (app.game.running()
        || app.making()
        || app.shaders.clearing()
        || app.components.installing()
        || app.updates.running())
    .then(|| tr("launcher.folders.not_while_something_runs"))
}

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    dim(ui, tr("launcher.folders.where_tempo_keeps_its_files"));
    ui.add_space(10.0);
    for folder in Folder::ALL {
        card(ui, |ui| one(app, ui, folder));
        ui.add_space(16.0);
    }
    if let Some(said) = &app.folders.said {
        prose(ui, said, 14.5, colour::ERROR);
    }
}

/// A folder: what is in it, where it is, and the buttons that change that.
fn one(app: &mut App, ui: &mut egui::Ui, folder: Folder) {
    caption(ui, name(folder));
    ui.add_space(4.0);
    dim(ui, about(folder));
    ui.add_space(10.0);
    let (dir, said) = match find(folder) {
        Ok(found) => found,
        Err(why) => {
            prose(ui, &format!("{why:#}"), 14.5, colour::ERROR);
            return;
        }
    };
    ui.add(egui::Label::new(RichText::new(dir.display().to_string()).monospace()).wrap());
    ui.add_space(8.0);
    let blocked = match said {
        Said::Variable => Some(trf(
            "launcher.folders.set_by_a_variable",
            &[&folder.variable()],
        )),
        _ => busy(app).map(str::to_owned),
    };
    let blocked = blocked.as_deref();
    ui.horizontal_wrapped(|ui| {
        let button = |ui: &mut egui::Ui, text: &str| {
            ui.add_enabled(blocked.is_none(), egui::Button::new(text))
                .on_disabled_hover_text(blocked.unwrap_or_default())
                .clicked()
        };
        if button(ui, tr("launcher.folders.change"))
            && let Some(picked) = pick(&dir)
        {
            ask(app, folder, &dir, folder.under(&picked));
        }
        if said == Said::Player
            && button(ui, tr("launcher.folders.back_to_the_default"))
            && let Ok(default) = folder.default()
        {
            ask(app, folder, &dir, default);
        }
        if ui.button(tr("common.open_its_folder")).clicked() {
            crate::open_folder(&dir);
        }
    });
    if said == Said::Variable {
        ui.add_space(6.0);
        dim(ui, blocked.unwrap_or_default());
    }
}

/// Asks for a folder, from where `now` is.
fn pick(now: &Path) -> Option<PathBuf> {
    // The dialog leaves the process in the folder picked, which could then not be moved over.
    let here = std::env::current_dir();
    let picked = rfd::FileDialog::new()
        .set_directory(now.parent().unwrap_or(now))
        .pick_folder();
    if let Ok(here) = here {
        let _ = std::env::set_current_dir(here);
    }
    picked
}

/// Has the player confirm that `folder`, now at `from`, goes to `to`; or says why it cannot.
fn ask(app: &mut App, folder: Folder, from: &Path, to: PathBuf) {
    let page = &mut app.folders;
    page.said = None;
    let other = match folder {
        Folder::Cache => Folder::Data,
        Folder::Data => Folder::Cache,
    };
    let refused = match find(other) {
        Ok((other, _)) => refused(&to, from, &other),
        Err(why) => Some(format!("{why:#}")),
    };
    if refused.is_some() {
        page.said = refused;
        return;
    }
    let used = folder.used(&to);
    page.picked = Some(Picked {
        folder,
        from: from.to_owned(),
        moves: !used && from.exists(),
        to,
        used,
    });
}

/// The question on a folder picked, and the move under way: over whatever page is shown, as
/// nothing else may write in the folder meanwhile.
pub fn over(app: &mut App, ctx: &egui::Context) {
    if let Some(moving) = &app.folders.moving {
        // Closed now, the launcher would leave half a copy behind.
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        match moving.done.get().cloned() {
            None => progress(moving, ctx),
            Some(done) => {
                app.folders.moving = None;
                match done {
                    Ok(said) => again(app, ctx, said),
                    Err(why) => app.folders.said = Some(why),
                }
            }
        }
        return;
    }
    let Some(picked) = &app.folders.picked else {
        return;
    };
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("folder picked")).show(ctx, |ui| {
        ui.set_width(520.0);
        ui.heading(name(picked.folder));
        ui.add_space(10.0);
        for (label, dir) in [
            (tr("launcher.folders.from"), &picked.from),
            (tr("launcher.folders.to"), &picked.to),
        ] {
            ui.label(RichText::new(label).size(12.5).color(colour::DIM));
            ui.add(egui::Label::new(RichText::new(dir.display().to_string()).monospace()).wrap());
            ui.add_space(6.0);
        }
        ui.add_space(4.0);
        if picked.used {
            dim(ui, tr("launcher.folders.tempo_s_files_are_there"));
        } else if picked.moves {
            dim(ui, tr("launcher.folders.moving_takes_the_files_along"));
        }
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            if picked.moves && ui.button(tr("launcher.folders.move_the_files")).clicked() {
                answer = Some(true);
            }
            let only = match picked.moves {
                true => tr("launcher.folders.only_change_the_folder"),
                false => tr("launcher.folders.use_this_folder"),
            };
            if ui.button(only).clicked() {
                answer = Some(false);
            }
            if ui.button(tr("common.cancel")).clicked() {
                ui.close();
            }
        });
    });
    if answer.is_none() {
        if modal.should_close() {
            app.folders.picked = None;
        }
        return;
    }
    let Some(picked) = app.folders.picked.take() else {
        return;
    };
    if answer == Some(true) {
        // (a run that ended has its log open still)
        for job in [&app.game, &app.precompile, &app.textures] {
            job.close_log();
        }
        let ctx = ctx.clone();
        let repaint = move || ctx.request_repaint();
        app.folders.moving = Some(Move::start(picked.folder, picked.from, picked.to, repaint));
        return;
    }
    let kept = std::fs::create_dir_all(&picked.to)
        .map_err(|e| format!("{}: {e}", picked.to.display()))
        .and_then(|()| choose(picked.folder, &picked.to).map_err(|e| format!("{e:#}")));
    match kept {
        Ok(()) => again(app, ctx, None),
        Err(why) => app.folders.said = Some(why),
    }
}

fn progress(moving: &Move, ctx: &egui::Context) {
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
    egui::Modal::new(egui::Id::new("folder moving")).show(ctx, |ui| {
        ui.set_width(520.0);
        ui.heading(trf("launcher.folders.moving", &[&name(moving.folder)]));
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(moving.to.display().to_string()).monospace()).wrap());
        ui.add_space(10.0);
        let (copied, of) = (moving.copied.load(Relaxed), moving.of.load(Relaxed));
        // Copied whole, the old folder is being deleted: there is no way back by then.
        let copying = of > 0 && copied < of;
        ui.add(egui::ProgressBar::new(copied as f32 / of.max(1) as f32).show_percentage());
        ui.add_space(10.0);
        let stop = egui::Button::new(tr("common.cancel"));
        if ui
            .add_enabled(copying && !moving.stopping(), stop)
            .clicked()
        {
            moving.stop();
        }
    });
}

/// The launcher as it opens on the folders as they are now, at the page it showed.
fn again(app: &mut App, ctx: &egui::Context, said: Option<String>) {
    let mut new = App::new();
    (new.page, new.system_tab) = (app.page, app.system_tab);
    new.system = app.system.take();
    new.folders.said = said;
    *app = new;
    ctx.set_fonts(tempo_theme::fonts());
}
