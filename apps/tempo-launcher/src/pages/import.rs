//! Bringing saves from another project (`crate::saves`): what was found on this computer and in
//! the folders the player picks, which of it is asked for, and what came of it ([`Import`], which
//! the first start's step shows too); and the question Profiles puts over its page, for one
//! profile ([`over`]).

use std::path::Path;
use std::sync::{Arc, OnceLock};

use eframe::egui;
use egui::RichText;
use tempo_core::profiles::{self, Profile, Saves};
use tempo_theme::text::{tr, trf};
use tempo_theme::{bold, colour};

use super::profiles::{VEIL, choice, plain, question_frame, size_and_last};
use super::{link, prose};
use crate::App;
use crate::saves::{self, Found, Outcome, To};

/// Saves that can be brought, those asked for, and what came of the ones that were.
#[derive(Clone, Default)]
pub struct Import {
    pub found: Vec<Found>,
    /// The ones asked for, by their places in `found`, in the order they were chosen.
    pub chosen: Vec<usize>,
    /// The folder last picked has no saves: why, in words.
    pub refused: Option<String>,
    going: Option<Arc<OnceLock<Vec<Outcome>>>>,
    pub came: Vec<Outcome>,
}

/// The name of the folder the chosen game's saves are under, if one is chosen.
fn title(app: &App) -> Option<String> {
    let folder = app.title_folder()?;
    Some(folder.file_name()?.to_str()?.to_owned())
}

/// The title to look for: any, where none is chosen or the one chosen does not say which it is.
fn wanted(app: &App) -> Option<String> {
    title(app).filter(|t| t.bytes().any(|b| b != b'0'))
}

impl Import {
    /// What the other projects on this computer have for the game chosen.
    pub fn look(app: &App) -> Import {
        Import {
            found: saves::find(wanted(app).as_deref()),
            ..Default::default()
        }
    }

    /// Has the player pick a folder to look in.
    pub fn pick(&mut self, app: &App) {
        let dialog = rfd::FileDialog::new().set_title(tr("launcher.profiles.folder_with_saves"));
        if let Some(folder) = dialog.pick_folder() {
            self.look_in(app, &folder);
        }
    }

    /// Adds the saves in `folder` to those found, chosen where they are of one player alone.
    pub fn look_in(&mut self, app: &App, folder: &Path) {
        let more = saves::picked(folder, wanted(app).as_deref());
        self.refused = more
            .is_empty()
            .then(|| trf("launcher.profiles.no_saves_in", &[&folder.display()]));
        let one = more.len() == 1;
        for found in more {
            let at = self.found.iter().position(|f| f.folder == found.folder);
            let at = at.unwrap_or_else(|| {
                self.found.push(found);
                self.found.len() - 1
            });
            if one && !self.chosen.contains(&at) && self.came_of(at).is_none() {
                self.chosen.push(at);
            }
        }
    }

    /// Brings the ones chosen, each to where `to` says, by its place in `found`.
    pub fn start(&mut self, app: &App, ctx: &egui::Context, to: Vec<(usize, To)>) {
        let Ok(data) = app.data.clone() else { return };
        let wanted = to.into_iter().map(|(i, to)| (self.found[i].clone(), to));
        let ctx = ctx.clone();
        let repaint = move || ctx.request_repaint();
        self.going = Some(saves::start(data, title(app), wanted.collect(), repaint));
    }

    pub fn going(&self) -> bool {
        self.going.is_some()
    }

    /// Takes what came of the saves once they all have been brought.
    pub fn poll(&mut self, app: &mut App) {
        let Some(came) = self.going.as_ref().and_then(|g| g.get()).cloned() else {
            return;
        };
        self.going = None;
        self.chosen.clear();
        for (found, came) in came {
            self.came.retain(|(f, _)| f.folder != found.folder);
            self.came.push((found, came));
        }
        app.reload_profiles();
    }

    /// What came of the `i`th of those found, if it was asked for.
    pub fn came_of(&self, i: usize) -> Option<&Result<saves::Brought, String>> {
        let folder = &self.found[i].folder;
        let came = self.came.iter().find(|(f, _)| f.folder == *folder);
        came.map(|(_, came)| came)
    }
}

/// A name for the profile made for saves of `project`, which no profile of `app`'s nor one of
/// `others` has.
pub fn new_name(app: &App, project: &str, others: &[String]) -> String {
    let mut taken: Vec<String> = app.profiles.iter().map(|p| p.gamertag.clone()).collect();
    taken.extend_from_slice(others);
    saves::profile_name(project, &taken)
}

/// The question of which saves are brought into a profile.
pub struct Asking {
    import: Import,
    into: Profile,
    /// The saves it has.
    has: Saves,
    /// Its saves give way to the ones brought; else those go into a profile made for them.
    replace: bool,
}

impl Asking {
    pub fn new(app: &App, into: Profile) -> Asking {
        Asking::with(app, into, Import::look(app))
    }

    /// The question with what `import` found.
    pub fn with(app: &App, into: Profile, import: Import) -> Asking {
        Asking {
            has: app.saves_of(into.xuid).unwrap_or_default(),
            import,
            into,
            replace: false,
        }
    }
}

#[cfg(test)]
impl Asking {
    /// Whether something came of what was asked for.
    pub fn answered(&self) -> bool {
        !self.import.came.is_empty()
    }

    /// Chooses the profile's own saves to give way.
    pub fn over_its_own(&mut self) {
        self.replace = true;
    }
}

/// The question over the Profiles page, while it is open.
pub fn over(app: &mut App, ctx: &egui::Context) {
    let Some(mut asking) = app.profiles_page.importing.take() else {
        return;
    };
    asking.import.poll(app);
    if let [(_, Ok(brought))] = &asking.import.came[..] {
        app.profiles_page.show(brought.to.xuid);
    }
    let modal = egui::Modal::new(egui::Id::new("import saves"))
        .frame(question_frame())
        .backdrop_color(VEIL)
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            let title = RichText::new(tr("launcher.profiles.import_saves"));
            ui.label(title.font(bold(22.0)).color(colour::IVORY));
            ui.add_space(6.0);
            asking.ui(app, ui)
        });
    if (modal.inner && !modal.should_close()) || asking.import.going() {
        app.profiles_page.importing = Some(asking);
    }
}

impl Asking {
    /// What is asked, or what came of it; false once it is answered.
    fn ui(&mut self, app: &mut App, ui: &mut egui::Ui) -> bool {
        if let Some((found, came)) = self.import.came.first() {
            return !came_ui(ui, found, came);
        }
        if self.import.going() {
            prose(ui, tr("launcher.profiles.copying"), 15.0, colour::TEXT);
            return true;
        }
        if app.game.running() {
            let said = tr("launcher.profiles.close_the_game_first");
            prose(ui, said, 15.0, colour::TEXT);
            ui.add_space(16.0);
            return !link(ui, tr("common.cancel"), 15.0).clicked();
        }
        let about = match self.import.found.is_empty() {
            true => tr("launcher.profiles.none_found"),
            false => tr("launcher.profiles.import_about"),
        };
        prose(ui, about, 15.0, colour::TEXT);
        ui.add_space(10.0);
        egui::ScrollArea::vertical()
            .max_height(220.0)
            .show(ui, |ui| {
                for (i, f) in self.import.found.iter().enumerate() {
                    let on = self.import.chosen == [i];
                    let title = trf("launcher.profiles.whose_saves", &[&f.project, &f.player()]);
                    if choice(ui, on, &title, &size_and_last(f.saves), false).clicked() {
                        self.import.chosen = vec![i];
                    }
                }
            });
        // (one of several players in the folder picked is still to be chosen)
        self.import
            .chosen
            .drain(..self.import.chosen.len().max(1) - 1);
        ui.add_space(6.0);
        if link(ui, tr("launcher.profiles.choose_a_folder"), 15.0).clicked() {
            self.import.pick(app);
        }
        if let Some(why) = &self.import.refused {
            prose(ui, why, 14.0, colour::ERROR);
        }
        let to = self.import.chosen.first().copied().map(|i| {
            let project = self.import.found[i].project.clone();
            (i, self.to(app, ui, &project))
        });
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            if let Some(to) = to
                && plain(ui, tr("launcher.profiles.import"), false).clicked()
            {
                self.import.start(app, ui.ctx(), vec![to]);
            }
            !link(ui, tr("common.cancel"), 15.0).clicked()
        })
        .inner
    }

    /// Where the saves of `project` go: into the profile asked for, or, where it has saves of its
    /// own, as the player says.
    fn to(&mut self, app: &App, ui: &mut egui::Ui, project: &str) -> To {
        if self.has.last.is_none() {
            return To::Profile(self.into.clone());
        }
        let name = &self.into.gamertag;
        let new = new_name(app, project, &[]);
        ui.add_space(10.0);
        let title = trf("launcher.profiles.into_a_new_profile", &[&new]);
        let about = trf("launcher.profiles.keeps_its_own_saves", &[name]);
        if choice(ui, !self.replace, &title, &about, false).clicked() {
            self.replace = false;
        }
        let title = trf("launcher.profiles.into_this_profile", &[name]);
        let about = tr("launcher.profiles.its_saves_go_to_a_backup");
        if choice(ui, self.replace, &title, about, false).clicked() {
            self.replace = true;
        }
        match self.replace {
            true => To::Profile(self.into.clone()),
            false => To::New(new),
        }
    }
}

/// What came of the saves `found`, and where the ones the profile had are; true once it is read.
fn came_ui(ui: &mut egui::Ui, found: &Found, came: &Result<saves::Brought, String>) -> bool {
    match came {
        Ok(brought) => {
            let said = trf(
                "launcher.profiles.imported",
                &[&found.project, &brought.to.gamertag],
            );
            prose(ui, &said, 15.0, colour::TEXT);
            if let Some(backup) = &brought.backup {
                ui.add_space(8.0);
                backup_ui(ui, &brought.to, backup);
            }
        }
        Err(why) => {
            let said = trf("launcher.profiles.not_imported", &[why]);
            prose(ui, &said, 15.0, colour::ERROR);
        }
    }
    ui.add_space(16.0);
    plain(ui, tr("launcher.profiles.close"), false).clicked()
}

/// Where the saves the profile `of` had are kept, with the way there.
fn backup_ui(ui: &mut egui::Ui, of: &Profile, backup: &Path) {
    let said = trf(
        "launcher.profiles.the_earlier_saves_are_in",
        &[&of.gamertag],
    );
    prose(ui, &said, 15.0, colour::TEXT);
    let path = RichText::new(backup.display().to_string());
    ui.add(egui::Label::new(path.monospace().size(13.0).color(colour::DIM)).wrap());
    if link(ui, tr("common.open_its_folder"), 15.0).clicked() {
        crate::open_folder(backup);
    }
}

/// Whether the profile `xuid` has saves of any title under tempo's `data`.
pub fn has_saves(data: &Path, xuid: u64) -> bool {
    let titles = saves::folders_in(data);
    let mut folders = titles
        .iter()
        .map(|t| profiles::saves_folder(&t.join("saves"), xuid));
    folders.any(|folder| profiles::saves(&folder).last.is_some())
}
