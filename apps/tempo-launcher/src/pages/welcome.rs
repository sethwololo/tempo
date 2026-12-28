//! The first start: what a new player is asked, one thing at a time, in the pages' place. The
//! language; where the game is, where it was not found beside tempo; the player's name; the saves
//! of other projects; and the components that suit the computer. Every step can be passed by, a
//! press on the strip along the foot goes back to one, and the last leads to Play.
//!
//! Whether it is shown is told by what tempo has kept ([`first_start`]): who has used tempo
//! before never sees it, and one who closes the launcher half way finds it again.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use eframe::egui;
use egui::{Align2, FontId, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};
use tempo_core::folders::Folder;
use tempo_core::profiles;
use tempo_core::vendor;
use tempo_game::settings::advice::Machine;
use tempo_theme::text::{self, Language, tr, trf};
use tempo_theme::{bold, colour, controls, semibold};

use super::import::{Import, has_saves, new_name};
use super::options::{Options, option};
use super::profiles::{name_field, refusal, size_and_last};
use super::{SIDE, link, play, prose, shaders, text_width};
use crate::choices::Choices;
use crate::components::{self, ALL, Found};
use crate::saves::{self, To};
use crate::{App, Page};

/// Whether the launcher opens with the steps: the player has not been through them, and nothing
/// says tempo was used before they existed. `data` is tempo's data directory, which holds
/// `choices`.
pub fn first_start(data: &Path, choices: &Choices) -> bool {
    match choices.welcomed {
        Some(done) => !done,
        None => {
            let title = |folder: &PathBuf| {
                let name = folder.file_name().unwrap_or_default().to_string_lossy();
                name.len() == 8 && name.bytes().all(|b| b.is_ascii_hexdigit())
            };
            !Folder::Data.used(data) && !saves::folders_in(data).iter().any(title)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Language,
    Game,
    Name,
    Saves,
    Components,
}

impl Step {
    pub const ALL: [Step; 5] = [
        Step::Language,
        Step::Game,
        Step::Name,
        Step::Saves,
        Step::Components,
    ];

    fn label(self) -> &'static str {
        match self {
            Step::Language => tr("launcher.welcome.language"),
            Step::Game => tr("launcher.play.game"),
            Step::Name => tr("launcher.welcome.your_name"),
            Step::Saves => tr("launcher.profiles.saves"),
            Step::Components => tr("launcher.system.components"),
        }
    }
}

/// What each of the components asked about holds, by their places in [`ALL`].
type Held = Vec<(usize, Found)>;

/// The steps as they stand.
#[derive(Default)]
pub struct Welcome {
    step: Step,
    /// The steps gone through to this one, for the way back.
    walked: Vec<Step>,
    /// How high the left half was when last laid out: it stands in the middle.
    height: f32,
    /// The game looked for beside tempo.
    search: Option<Arc<OnceLock<Option<PathBuf>>>>,
    /// The name being typed, whether its field takes the keys, and why it was refused.
    name: String,
    focus: bool,
    refused: Option<String>,
    /// The saves found, once the step was reached.
    import: Option<Import>,
    /// The profile in use has saves already: none is brought over them.
    has_saves: bool,
    /// What the components that suit this computer hold, being read or read.
    held: Option<Arc<OnceLock<Held>>>,
    /// A component was being installed at the last frame.
    installing: bool,
}

/// What a step's left half says and offers.
struct Said<'a> {
    headline: &'a str,
    /// Under it, in lines of their own.
    about: Vec<(String, egui::Color32)>,
    /// The amber button's words; none while something must end first.
    button: Option<String>,
    /// The words of the link beside the way back.
    other: Option<&'a str>,
}

/// What was pressed there.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pressed {
    Button,
    Other,
    Back,
}

/// The panel's width, and the strip's height along the foot, as Play has them.
const PANEL: f32 = 490.0;
const STRIP: f32 = 88.0;

/// The way past all the steps, at the bar's right.
pub fn skip(app: &mut App, ui: &mut egui::Ui) {
    let going = |w: &Welcome| w.import.as_ref().is_some_and(Import::going);
    if app.welcome.as_ref().is_some_and(going) {
        return;
    }
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    let skip = |ui: &mut egui::Ui| link(ui, tr("launcher.welcome.skip"), 14.0).clicked();
    if ui.with_layout(layout, skip).inner {
        app.welcome = None;
        done(app);
    }
}

/// The steps are done with: the launcher opens on Play from now on.
fn done(app: &mut App) {
    app.choices.welcomed = Some(true);
    app.page = Page::Play;
    app.reload_profiles();
}

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let Some(mut w) = app.welcome.take() else {
        return;
    };
    app.choices.welcomed = Some(false);
    if w.ui(app, ui) {
        app.welcome = Some(w);
    } else {
        done(app);
    }
}

impl Welcome {
    /// The steps with `step` open, those before it gone through (tests).
    #[cfg(test)]
    pub fn at(step: Step) -> Welcome {
        let before = Step::ALL.into_iter().take_while(|s| *s != step);
        Welcome {
            step,
            walked: before.collect(),
            search: Some(Arc::new(OnceLock::from(None))),
            ..Default::default()
        }
    }

    /// The step of the saves with `import` as what was found (tests).
    #[cfg(test)]
    pub fn with_saves(import: Import) -> Welcome {
        Welcome {
            import: Some(import),
            ..Welcome::at(Step::Saves)
        }
    }

    /// The step of the components with what they hold (tests).
    #[cfg(test)]
    pub fn with_components(held: Held) -> Welcome {
        Welcome {
            held: Some(Arc::new(OnceLock::from(held))),
            ..Welcome::at(Step::Components)
        }
    }

    #[cfg(test)]
    pub fn step(&self) -> Step {
        self.step
    }

    #[cfg(test)]
    pub fn import(&self) -> Option<&Import> {
        self.import.as_ref()
    }

    /// The step open; false once the last is done with.
    fn ui(&mut self, app: &mut App, ui: &mut egui::Ui) -> bool {
        let ctx = ui.ctx().clone();
        self.watch(app, &ctx);
        let all = ui.max_rect();
        let above = all.with_max_y(all.bottom() - STRIP);
        let panel = Rect::from_min_max(
            pos2(all.right() - SIDE - PANEL, above.top()),
            pos2(all.right() - SIDE, above.bottom()),
        );
        let paneled = match self.step {
            Step::Game => false,
            Step::Saves => (self.import.as_ref()).is_some_and(|i| !i.found.is_empty()),
            _ => true,
        };
        let right = match paneled {
            true => panel.left() - 36.0,
            false => all.right() - SIDE,
        };
        let left = Rect::from_min_max(
            pos2(all.left() + SIDE, above.top()),
            pos2(right, above.bottom()),
        );
        // The panel first: Enter in the name's field is a press on the button.
        let entered = paneled && self.panel(app, ui, panel);
        let said = self.said(app, &ctx);
        let pressed = self.left(ui, left, &said).or(match entered {
            true => Some(Pressed::Button),
            false => None,
        });
        if let Some(to) = self.strip(app, ui, all.with_min_y(above.bottom())) {
            self.go(app, to);
        }
        match pressed {
            Some(Pressed::Back) => {
                if let Some(step) = self.walked.pop() {
                    self.open(app, step);
                }
                true
            }
            Some(pressed) => self.act(app, &ctx, pressed),
            None => true,
        }
    }

    /// Takes what was being looked for or made when the last frame was laid out.
    fn watch(&mut self, app: &mut App, ctx: &egui::Context) {
        let search = self.search.get_or_insert_with(|| look(&app.tempo, ctx));
        if app.choices.game.is_none()
            && let Some(Some(game)) = search.get()
        {
            app.choices.game = Some(game.clone());
            // (found once: a game the player takes away is not put back)
            self.search = Some(Arc::new(OnceLock::from(None)));
        }
        if let Some(import) = &mut self.import
            && import.going()
        {
            import.poll(app);
            self.has_saves = has_saves_now(app);
        }
        let installing = app.components.installing();
        if std::mem::replace(&mut self.installing, installing) && !installing {
            self.held = None;
        }
        if self.step == Step::Components
            && self.held.is_none()
            && !installing
            && let Some(which) = recommended(app)
        {
            self.held = Some(look_at(&app.tempo, which, ctx));
        }
    }

    /// Goes on to `step`, this one kept for the way back.
    fn go(&mut self, app: &App, step: Step) {
        self.walked.push(self.step);
        self.open(app, step);
    }

    fn open(&mut self, app: &App, step: Step) {
        self.step = step;
        self.refused = None;
        if step == Step::Name {
            let name = app.player().gamertag;
            let own = name != profiles::default_profile().gamertag;
            self.name = if own { name } else { String::new() };
            self.focus = true;
        }
        if step == Step::Saves && self.import.is_none() {
            self.import = Some(Import::look(app));
            self.has_saves = has_saves_now(app);
        }
    }

    /// The step after this one; the game's is passed by where the game is known.
    fn next(&mut self, app: &App) {
        let after = Step::ALL.into_iter().skip_while(|s| *s != self.step);
        let mut after = after
            .skip(1)
            .filter(|s| *s != Step::Game || !game_there(app));
        if let Some(step) = after.next() {
            self.go(app, step);
        }
    }

    /// What this step says at the left.
    fn said(&self, app: &mut App, ctx: &egui::Context) -> Said<'static> {
        let go_on = || Some(tr("launcher.welcome.continue").to_owned());
        let line = |id: &'static str| vec![(tr(id).to_owned(), colour::TEXT)];
        match self.step {
            Step::Language => Said {
                headline: tr("launcher.welcome.welcome"),
                about: line("launcher.welcome.about"),
                button: go_on(),
                other: None,
            },
            Step::Game if game_there(app) => {
                let build = match play::build(app, ctx) {
                    None => (tr("common.checking").to_owned(), colour::TEXT),
                    Some(Ok(label)) => (version(&label), colour::TEXT),
                    Some(Err(why)) => (why, colour::ERROR),
                };
                let path = app.choices.game.as_ref().map(|g| g.display().to_string());
                Said {
                    headline: tr("launcher.welcome.the_game_is_here"),
                    about: vec![build, (path.unwrap_or_default(), colour::DIM)],
                    button: go_on(),
                    other: Some(tr("launcher.play.change")),
                }
            }
            Step::Game => {
                let mut about = line("launcher.play.it_is_the_program_in_the");
                if self.search.as_ref().is_some_and(|s| s.get().is_none()) {
                    let looking = tr("launcher.welcome.looking_beside_tempo");
                    about.push((looking.to_owned(), colour::DIM));
                }
                Said {
                    headline: tr("launcher.welcome.where_is_the_game"),
                    about,
                    button: Some(tr("launcher.play.browse").to_owned()),
                    other: Some(tr("launcher.welcome.not_now")),
                }
            }
            Step::Name => Said {
                headline: tr("launcher.welcome.what_are_you_called"),
                about: line("launcher.welcome.about_the_name"),
                button: go_on(),
                other: None,
            },
            Step::Saves => self.said_of_saves(app),
            Step::Components => self.said_of_components(app),
        }
    }

    fn said_of_saves(&self, app: &App) -> Said<'static> {
        let import = self.import.as_ref();
        if import.is_none_or(|i| i.found.is_empty()) {
            let mut about = vec![(tr("launcher.profiles.none_found").to_owned(), colour::TEXT)];
            let refused = import.and_then(|i| i.refused.clone());
            about.extend(refused.map(|why| (why, colour::ERROR)));
            return Said {
                headline: tr("launcher.welcome.no_saves_found"),
                about,
                button: Some(tr("launcher.welcome.continue").to_owned()),
                other: Some(tr("launcher.profiles.choose_a_folder")),
            };
        }
        let import = import.expect("some were found");
        let running = app.game.running();
        let button = match import.chosen.is_empty() {
            true => tr("launcher.welcome.continue"),
            false => tr("launcher.profiles.import"),
        };
        let about = if import.going() {
            tr("launcher.profiles.copying")
        } else if running {
            tr("launcher.profiles.close_the_game_first")
        } else {
            tr("launcher.profiles.import_about")
        };
        Said {
            headline: tr("launcher.welcome.bring_your_saves"),
            about: vec![(about.to_owned(), colour::TEXT)],
            button: (!import.going() && !running).then(|| button.to_owned()),
            other: None,
        }
    }

    fn said_of_components(&self, app: &App) -> Said<'static> {
        let to_play = Some(tr("launcher.welcome.go_to_play").to_owned());
        let said = |headline, about: &str, button, other| Said {
            headline,
            about: vec![(about.to_owned(), colour::TEXT)],
            button,
            other,
        };
        let headline = tr("launcher.welcome.for_your_computer");
        if app.components.installing() {
            let about = tr("launcher.welcome.the_installs_end_by_themselves");
            return said(headline, about, to_play, Some(tr("common.cancel")));
        }
        let Some(held) = self.held.as_ref().and_then(|h| h.get()) else {
            return said(headline, tr("common.looking_at_this_pc"), to_play, None);
        };
        let lacking = lacking(held);
        if lacking.is_empty() {
            let headline = tr("launcher.welcome.everything_is_ready");
            let about = tr("launcher.welcome.nothing_is_missing");
            return said(headline, about, to_play, None);
        }
        let bytes: u64 = lacking.iter().map(|&i| ALL[i].download_bytes()).sum();
        let button = trf("launcher.welcome.install_mb", &[&megabytes(bytes)]);
        let about = tr("launcher.welcome.about_the_components");
        let not_now = tr("launcher.welcome.not_now");
        said(headline, about, Some(button), Some(not_now))
    }

    /// Does what was `pressed` at the left; false once the last step is done with.
    fn act(&mut self, app: &mut App, ctx: &egui::Context, pressed: Pressed) -> bool {
        let button = pressed == Pressed::Button;
        match self.step {
            // (the button goes on where there is a game, and the link is then the way to another)
            Step::Game if button != game_there(app) => play::browse(app),
            Step::Name => self.take_name(app),
            Step::Saves if !button => {
                if let Some(import) = &mut self.import {
                    import.pick(app);
                }
            }
            Step::Saves if self.import.as_ref().is_some_and(|i| !i.chosen.is_empty()) => {
                let to = self.places(app);
                if let Some(import) = &mut self.import {
                    import.start(app, ctx, to);
                }
            }
            Step::Components if app.components.installing() => {
                if button {
                    return false;
                }
                for job in app.components.installs.iter().flatten() {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            }
            Step::Components => {
                let held = self.held.as_ref().and_then(|h| h.get());
                let lacking = held.map(lacking).unwrap_or_default();
                if !button || lacking.is_empty() {
                    return false;
                }
                install(app, ctx, &lacking);
            }
            _ => self.next(app),
        }
        true
    }

    /// Gives the player the name typed, if one was, and goes on.
    fn take_name(&mut self, app: &mut App) {
        let Ok(data) = app.data.clone() else { return };
        if !self.name.trim().is_empty() {
            if let Err(e) = profiles::rename(&data, app.in_use, &self.name) {
                self.refused = Some(refusal(&e));
                return;
            }
            app.reload_profiles();
        }
        self.next(app);
    }

    /// Where each of the saves chosen goes: the first into the player's profile, while it has
    /// none, and every other into one of its own.
    fn places(&self, app: &App) -> Vec<(usize, To)> {
        let Some(import) = &self.import else {
            return Vec::new();
        };
        let mut own = (!self.has_saves).then(|| app.player());
        let mut names: Vec<String> = Vec::new();
        let place = |&i: &usize| {
            let to = match own.take() {
                Some(player) => To::Profile(player),
                None => {
                    let name = new_name(app, &import.found[i].project, &names);
                    names.push(name.clone());
                    To::New(name)
                }
            };
            (i, to)
        };
        import.chosen.iter().map(place).collect()
    }

    /// The left half in `place`, in its middle by the height it had when last laid out.
    fn left(&mut self, ui: &mut egui::Ui, place: Rect, said: &Said) -> Option<Pressed> {
        let top = ((place.height() - self.height) / 2.0).max(16.0).round();
        let inner = place.with_min_y((place.top() + top).min(place.bottom()));
        let builder = egui::UiBuilder::new()
            .max_rect(inner)
            .id_salt(self.step.label());
        let laid = ui.scope_builder(builder, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let words = RichText::new(said.headline).font(bold(42.0));
            let words = words.line_height(Some(46.0)).color(colour::IVORY);
            ui.add(egui::Label::new(words).wrap());
            for (line, ink) in &said.about {
                ui.add_space(12.0);
                prose(ui, line, 17.0, *ink);
            }
            ui.add_space(30.0);
            let mut pressed = None;
            if let Some(text) = &said.button {
                if big_button(ui, text) {
                    pressed = Some(Pressed::Button);
                }
                ui.add_space(20.0);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 26.0;
                let back = !self.walked.is_empty() && said.button.is_some();
                if back && link(ui, tr("launcher.welcome.back"), 16.0).clicked() {
                    pressed = Some(Pressed::Back);
                }
                if let Some(other) = said.other
                    && link(ui, other, 16.0).clicked()
                {
                    pressed = Some(Pressed::Other);
                }
            });
            (ui.min_rect().height(), pressed)
        });
        let (height, pressed) = laid.inner;
        if (height - self.height).abs() > 0.5 {
            self.height = height;
            ui.ctx()
                .request_discard("the first start's words stand in the middle");
        }
        pressed
    }

    /// The step's own thing at the right, in the middle of `room`; whether Enter was pressed in it.
    fn panel(&mut self, app: &mut App, ui: &mut egui::Ui, room: Rect) -> bool {
        // (as high as it was at the last frame, which the first of a step has no say of)
        let id = ui.id().with(("panel", self.step.label()));
        let was: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
        let top = ((room.height() - was) / 2.0).max(16.0).round();
        let place = room.with_min_y(room.top() + top);
        let frame = egui::Frame::new()
            .fill(colour::PANEL)
            .stroke(Stroke::new(1.0_f32, colour::LINE))
            .corner_radius(4.0)
            .inner_margin(egui::Margin::same(10));
        let most = room.height() - 32.0 - 22.0;
        let builder = egui::UiBuilder::new().max_rect(place).id_salt(id);
        let laid = ui.scope_builder(builder, |ui| {
            let inside = |ui: &mut egui::Ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                match self.step {
                    Step::Language => languages(app, ui),
                    Step::Game => {}
                    Step::Name => return self.name_ui(app, ui),
                    Step::Saves => self.saves_ui(app, ui, most),
                    Step::Components => self.components_ui(app, ui),
                }
                false
            };
            frame.show(ui, inside).inner
        });
        let height = laid.response.rect.height();
        if (height - was).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(id, height));
            ui.ctx()
                .request_discard("the first start's panel stands in the middle");
        }
        laid.inner
    }

    /// The player's picture and the box their name is typed in; whether Enter was pressed there.
    fn name_ui(&mut self, app: &App, ui: &mut egui::Ui) -> bool {
        const PICTURE: f32 = 96.0;
        let size = vec2(ui.available_width(), PICTURE + 2.0 * 18.0);
        let (all, _) = ui.allocate_exact_size(size, Sense::hover());
        let all = all.shrink(18.0);
        let picture = Rect::from_min_size(all.min, vec2(PICTURE, PICTURE));
        let player = app.player().gamertag;
        let shown = match self.name.trim() {
            "" => player.as_str(),
            typed => typed,
        };
        controls::initials(ui.painter(), picture, &profiles::initials(shown), false);
        let left = picture.right() + 22.0;
        let top = all.top() + (PICTURE - (46.0 + 4.0 + 18.0)) / 2.0;
        let boxed = Rect::from_min_max(pos2(left, top), pos2(all.right(), top + 46.0));
        let refused = self.refused.is_some();
        let (name, focus) = (&mut self.name, &mut self.focus);
        let typed = name_field(ui, boxed, name, &player, focus, refused);
        if typed.changed {
            self.refused = None;
        }
        let (said, ink) = match &self.refused {
            Some(why) => (why.as_str(), colour::ERROR),
            None => (tr("common.profile_name_rule"), colour::DIM),
        };
        let font = FontId::proportional(14.0);
        let words = controls::lines(ui.painter(), said, font, ink, boxed.width(), 2);
        let at = pos2(left, boxed.bottom() + 4.0);
        ui.painter().galley(at, words, ink);
        typed.entered
    }

    /// The saves found, each with its switch and, chosen, where it goes; and the way to a folder
    /// of the player's.
    fn saves_ui(&mut self, app: &App, ui: &mut egui::Ui, most: f32) {
        let places = self.places(app);
        let Some(import) = &mut self.import else {
            return;
        };
        let still = import.going() || app.game.running();
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .max_height(most - 40.0)
            .show(ui, |ui| {
                for i in 0..import.found.len() {
                    let to = places.iter().find(|(of, _)| *of == i).map(|(_, to)| to);
                    if save_row(ui, import, i, to, still) {
                        match import.chosen.iter().position(|c| *c == i) {
                            Some(at) => _ = import.chosen.remove(at),
                            None => import.chosen.push(i),
                        }
                    }
                }
            });
        if still {
            return;
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            if link(ui, tr("launcher.profiles.choose_a_folder"), 15.0).clicked() {
                import.pick(app);
            }
        });
        if let Some(why) = &import.refused {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.vertical(|ui| prose(ui, why, 14.0, colour::ERROR));
            });
        }
        ui.add_space(6.0);
    }

    /// The components that suit this computer, each with what it is for and how it stands.
    fn components_ui(&self, app: &App, ui: &mut egui::Ui) {
        let held = self.held.as_ref().and_then(|h| h.get());
        let which: Vec<usize> = match held {
            Some(held) => held.iter().map(|(i, _)| *i).collect(),
            None => recommended(app).unwrap_or_default(),
        };
        if which.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                prose(ui, tr("common.looking_at_this_pc"), 15.0, colour::DIM);
            });
        }
        for i in which {
            let found = held.and_then(|h| h.iter().find(|(of, _)| *of == i));
            component_row(app, ui, i, found.map(|(_, found)| found));
        }
    }

    /// The steps along the foot, those gone through with what was chosen: a press on one goes
    /// back to it. The step pressed.
    fn strip(&self, app: &mut App, ui: &mut egui::Ui, place: Rect) -> Option<Step> {
        let edge = Stroke::new(1.0_f32, colour::LINE);
        ui.painter().hline(place.x_range(), place.top(), edge);
        let wide = place.width() / Step::ALL.len() as f32;
        let going = self.import.as_ref().is_some_and(Import::going);
        let mut pressed = None;
        for (n, step) in Step::ALL.into_iter().enumerate() {
            let left = place.left() + wide * n as f32;
            let cell =
                Rect::from_min_max(pos2(left, place.top()), pos2(left + wide, place.bottom()));
            if n > 0 {
                ui.painter().vline(left, place.y_range(), edge);
            }
            let here = step == self.step;
            let been = self.walked.contains(&step);
            let sense = match been && !here && !going {
                true => Sense::click(),
                false => Sense::hover(),
            };
            let press = ui.interact(cell, ui.id().with(("step", n)), sense);
            press.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::Button, been, here, step.label())
            });
            if press.clicked() {
                pressed = Some(step);
            }
            let lit = been && !here && (press.hovered() || press.has_focus());
            if lit {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if press.has_focus() {
                let line = Stroke::new(2.0_f32, colour::IVORY);
                let inside = StrokeKind::Inside;
                ui.painter().rect_stroke(cell, 0.0, line, inside);
            }
            if here {
                let line = cell.with_max_y(cell.top() + 2.0);
                ui.painter().rect_filled(line, 0.0, colour::AMBER);
            }
            let stands = match been || here {
                true => self.stands(app, ui.ctx(), step),
                false => String::new(),
            };
            let inner = cell.with_min_x(cell.left() + if n == 0 { SIDE } else { 20.0 });
            let room = inner.width() - 12.0;
            let middle = inner.center().y;
            let ink = if here || lit {
                colour::IVORY
            } else {
                colour::DIM
            };
            let font = match here {
                true => semibold(13.5),
                false => FontId::proportional(13.5),
            };
            let name = controls::cut(ui.painter(), step.label(), font, ink, room);
            let high = name.size().y;
            let top = match stands.is_empty() {
                true => middle - high / 2.0,
                false => middle - 3.0 - high,
            };
            ui.painter().galley(pos2(inner.left(), top), name, ink);
            let font = FontId::proportional(15.0);
            let words = controls::cut(ui.painter(), &stands, font, colour::IVORY, room);
            let at = pos2(inner.left(), middle + 1.0);
            ui.painter().galley(at, words, colour::IVORY);
        }
        pressed
    }

    /// What was chosen at `step`, in a few words; nothing where there is nothing to say yet.
    fn stands(&self, app: &mut App, ctx: &egui::Context, step: Step) -> String {
        match step {
            Step::Language => text::language().name().to_owned(),
            Step::Game if !game_there(app) => tr("launcher.play.no_game_chosen").to_owned(),
            Step::Game => match play::build(app, ctx) {
                None => tr("common.checking").to_owned(),
                Some(Ok(label)) => version(&label),
                Some(Err(_)) => tr("launcher.play.unknown_version").to_owned(),
            },
            Step::Name => match self.step == Step::Name {
                true => String::new(),
                false => app.player().gamertag,
            },
            Step::Saves => {
                let came = self.import.iter().flat_map(|i| &i.came);
                let brought = came.filter(|(_, came)| came.is_ok());
                let names: Vec<&str> = brought.map(|(f, _)| f.project.as_str()).collect();
                match names.is_empty() && self.step != Step::Saves {
                    true => tr("launcher.welcome.none_imported").to_owned(),
                    false => names.join(", "),
                }
            }
            Step::Components => String::new(),
        }
    }
}

/// The game is chosen, and is where it was.
fn game_there(app: &App) -> bool {
    app.choices.game.as_deref().is_some_and(Path::is_file)
}

/// A build's version, without the console it is for.
fn version(label: &str) -> String {
    let version = label.split(" (").next().unwrap_or(label);
    trf("launcher.play.version", &[&version])
}

fn megabytes(bytes: u64) -> String {
    match bytes as f64 / 1e6 {
        few if few < 10.0 => format!("{few:.1}"),
        many => format!("{many:.0}"),
    }
}

fn has_saves_now(app: &App) -> bool {
    let data = app.data.as_ref();
    data.is_ok_and(|data| has_saves(data, app.in_use))
}

/// The amber button, as large as Play's, and wider where its words are.
fn big_button(ui: &mut egui::Ui, text: &str) -> bool {
    let room = ui.available_width();
    let wide = (text_width(ui, text, bold(22.0)) + 56.0).clamp(250.0, room.max(250.0));
    let (place, button) = ui.allocate_exact_size(vec2(wide, 64.0), Sense::click());
    button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    let fill = match button.hovered() {
        true => colour::AMBER_LIT,
        false => colour::AMBER,
    };
    ui.painter().rect_filled(place, 4.0, fill);
    let words = controls::cut(ui.painter(), text, bold(22.0), colour::GROUND, wide - 24.0);
    let at = place.center() - words.size() / 2.0;
    ui.painter().galley(at, words, colour::GROUND);
    if button.has_focus() {
        let around = Stroke::new(2.0_f32, colour::IVORY);
        ui.painter()
            .rect_stroke(place.expand(4.0), 6.0, around, StrokeKind::Inside);
    }
    if button.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    button.clicked()
}

/// The languages, each by its own name.
fn languages(app: &mut App, ui: &mut egui::Ui) {
    for language in Language::ALL {
        let on = language == text::language();
        let (place, row) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
        row.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, language.name())
        });
        let lit = on || row.hovered();
        if on {
            ui.painter().rect_filled(place, 4.0, colour::RAISED);
        }
        if row.has_focus() {
            let line = Stroke::new(2.0_f32, colour::IVORY);
            let inside = StrokeKind::Inside;
            ui.painter().rect_stroke(place, 4.0, line, inside);
        }
        ui.painter().text(
            pos2(place.left() + 14.0, place.center().y),
            Align2::LEFT_CENTER,
            language.name(),
            if on {
                semibold(16.0)
            } else {
                FontId::proportional(16.0)
            },
            if lit { colour::IVORY } else { colour::TEXT },
        );
        if row.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if row.clicked() {
            speak(app, ui.ctx(), language);
        }
    }
}

/// Takes `language` for the texts: in the title's settings file, or, until a game is chosen, in
/// the launcher's own, which moves it there.
fn speak(app: &mut App, ctx: &egui::Context, language: Language) {
    let row = option("language");
    let at = row.choices.iter().position(|c| c.text == language.code());
    if let Some(mut options) = Options::read(app) {
        options.set(app, ctx, [(row, at)]);
    } else {
        let code = language.code().to_owned();
        app.choices.at_launch.insert(row.key.to_owned(), code);
        app.follow_language(ctx);
    }
}

/// The row of the `i`th of the saves found: its project and player, when it was last played and
/// how large it is, and under them where it goes (`to`, where it is chosen) or what came of it.
/// True when its switch was pressed; `still` rows have none.
fn save_row(ui: &mut egui::Ui, import: &Import, i: usize, to: Option<&To>, still: bool) -> bool {
    let found = &import.found[i];
    let came = import.came_of(i);
    let brought = matches!(came, Some(Ok(_)));
    let under = match (came, to) {
        (Some(Ok(b)), _) => Some((
            trf("launcher.profiles.imported_into", &[&b.to.gamertag]),
            colour::OK,
        )),
        (_, Some(To::Profile(p))) => Some((
            trf("launcher.profiles.goes_into", &[&p.gamertag]),
            colour::IVORY,
        )),
        (_, Some(To::New(name))) => Some((
            trf("launcher.profiles.goes_into_a_new_profile", &[name]),
            colour::IVORY,
        )),
        (Some(Err(why)), None) => {
            Some((trf("launcher.profiles.not_imported", &[why]), colour::ERROR))
        }
        (None, None) => None,
    };
    let switched = !brought && !still;
    let wide = ui.available_width();
    let room = wide - 2.0 * 14.0 - controls::SWITCH.x - 14.0;
    let painter = ui.painter().clone();
    let of = trf("launcher.profiles.profile_number", &[&found.player()]);
    let of = painter.layout_no_wrap(of, FontId::proportional(13.0), colour::DIM);
    let name = controls::cut(
        &painter,
        &found.project,
        semibold(16.0),
        colour::IVORY,
        room - of.size().x - 9.0,
    );
    let size = controls::cut(
        &painter,
        &size_and_last(found.saves),
        FontId::proportional(14.0),
        colour::DIM,
        room,
    );
    let under = under.map(|(said, ink)| {
        let font = FontId::proportional(14.0);
        (controls::lines(&painter, &said, font, ink, room, 3), ink)
    });
    let high = name.size().y + 1.0 + size.size().y;
    let more = under.as_ref().map_or(0.0, |(u, _)| 3.0 + u.size().y);
    let sense = match switched {
        true => Sense::click(),
        false => Sense::hover(),
    };
    let (place, row) = ui.allocate_exact_size(vec2(wide, high + more + 2.0 * 10.0), sense);
    row.widget_info(|| {
        let kind = egui::WidgetType::Checkbox;
        egui::WidgetInfo::selected(kind, switched, to.is_some(), &found.project)
    });
    if row.hovered() && switched {
        painter.rect_filled(place, 4.0, colour::STRIPE);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if row.has_focus() {
        let line = Stroke::new(2.0_f32, colour::IVORY);
        painter.rect_stroke(place, 4.0, line, StrokeKind::Inside);
    }
    let left = place.left() + 14.0;
    let mut y = place.top() + 10.0;
    let beside = pos2(left + name.size().x + 9.0, y + 0.93 * (16.0 - 13.0));
    painter.galley(beside, of, colour::DIM);
    let next = y + name.size().y + 1.0;
    painter.galley(pos2(left, y), name, colour::IVORY);
    y = next;
    let next = y + size.size().y + 3.0;
    painter.galley(pos2(left, y), size, colour::DIM);
    y = next;
    if let Some((under, ink)) = under {
        painter.galley(pos2(left, y), under, ink);
    }
    if switched {
        let right = pos2(place.right() - 14.0, place.top() + 10.0 + high / 2.0);
        controls::switch(&painter, right, to.is_some(), to.is_some());
    }
    row.clicked()
}

/// The game beside tempo, looked for on a thread: in the folder of the program `tempo`, the one
/// that is in, and that one's others, a program of a build tempo knows.
fn look(tempo: &Path, ctx: &egui::Context) -> Arc<OnceLock<Option<PathBuf>>> {
    let out = Arc::new(OnceLock::new());
    let (dir, found, ctx) = (tempo.parent().map(Path::to_owned), out.clone(), ctx.clone());
    std::thread::spawn(move || {
        let known = |program: &Path| {
            let read = std::fs::read(program);
            read.is_ok_and(|b| tempo_game::identify(&blake3::hash(&b).to_hex()).is_some())
        };
        let _ = found.set(dir.and_then(|dir| beside(&dir, known)));
        ctx.request_repaint();
    });
    out
}

/// The first program that is `known` in a title's folder: `dir`, the one it is in or another
/// there.
fn beside(dir: &Path, known: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let parent = dir.parent();
    let mut folders = vec![dir.to_owned()];
    folders.extend(parent.map(Path::to_owned));
    folders.extend(parent.into_iter().flat_map(saves::folders_in));
    let titles = folders
        .iter()
        .filter(|f| f.join("MicrosoftGame.config").is_file());
    let files = titles.flat_map(|f| std::fs::read_dir(f).into_iter().flatten().flatten());
    let mut programs = files
        .map(|f| f.path())
        .filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")));
    programs.find(|program| known(program))
}

/// The components that suit this computer, by their places in [`ALL`]; nothing until `tempo
/// check` has said which card it has.
fn recommended(app: &App) -> Option<Vec<usize>> {
    let machine = match &app.system {
        Some(system) => match system.get()? {
            Ok(system) => system.machine((0, 0)),
            Err(_) => Machine::default(),
        },
        None => Machine::default(),
    };
    Some(suited(&machine, crate::pads::playstation()))
}

/// Direct3D's runtime for all, the card maker's own (a GeForce with no RTX has no DLSS, and FSR
/// runs on it), and SDL where a PlayStation controller is connected.
fn suited(machine: &Machine, playstation_pad: bool) -> Vec<usize> {
    let card = match machine.vendor {
        0x10DE if machine.card.contains("RTX") => Some(vendor::STREAMLINE),
        0x10DE | 0x1002 => Some(vendor::FSR),
        0x8086 => Some(vendor::XESS),
        _ => None,
    };
    let suits = |folder: vendor::Folder| {
        folder == vendor::AGILITY
            || Some(folder) == card
            || (folder == vendor::SDL && playstation_pad)
    };
    let all = ALL.iter().enumerate();
    all.filter(|(_, c)| suits(c.folder))
        .map(|(i, _)| i)
        .collect()
}

/// Reads what the folders of `which` hold, beside the program `tempo`, on a thread.
fn look_at(tempo: &Path, which: Vec<usize>, ctx: &egui::Context) -> Arc<OnceLock<Held>> {
    let out = Arc::new(OnceLock::new());
    let (dir, held, ctx) = (tempo.with_file_name(""), out.clone(), ctx.clone());
    std::thread::spawn(move || {
        let found = |i: usize| components::found(&ALL[i], &ALL[i].folder.beside(&dir));
        let _ = held.set(which.into_iter().map(|i| (i, found(i))).collect());
        ctx.request_repaint();
    });
    out
}

/// Those of `held` that are not there as tempo wants them.
fn lacking(held: &Held) -> Vec<usize> {
    let lacking = held.iter().filter(|(_, f)| *f != Found::Installed);
    lacking.map(|(i, _)| *i).collect()
}

/// Installs the components `which`, as their own page does.
fn install(app: &mut App, ctx: &egui::Context, which: &[usize]) {
    let dir = app.tempo.with_file_name("");
    for &i in which {
        let ctx = ctx.clone();
        let folder = ALL[i].folder.beside(&dir);
        let job = components::install(&ALL[i], folder, move || ctx.request_repaint());
        app.components.installs[i] = Some(job);
    }
}

/// What a component is for, in a few words.
fn purpose(folder: vendor::Folder) -> &'static str {
    match folder {
        vendor::STREAMLINE => tr("launcher.welcome.for_dlss"),
        vendor::FSR => tr("launcher.welcome.for_fsr"),
        vendor::XESS => tr("launcher.welcome.for_xess"),
        vendor::SDL => tr("launcher.welcome.for_the_playstation_pad"),
        _ => tr("launcher.welcome.for_direct3d"),
    }
}

/// The row of the component `i`: its name, what it is for, and at the right its size or how it
/// stands, `found` as its folder was read; while it is installed, how much has come.
fn component_row(app: &App, ui: &mut egui::Ui, i: usize, found: Option<&Found>) {
    let c = &ALL[i];
    let job = app.components.installs[i].as_ref();
    let ended = job.and_then(|j| j.outcome.get());
    let running = job.filter(|_| ended.is_none());
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        let (stands, ink) = match (running, found) {
            (Some(job), _) => {
                let p = job.progress.lock().unwrap();
                let (done, total) = (megabytes(p.done), megabytes(p.total));
                (trf("common.of", &[&done, &total]) + " MB", colour::TEXT)
            }
            (None, Some(Found::Installed)) => {
                (tr("launcher.components.installed").to_owned(), colour::OK)
            }
            _ => (megabytes(c.download_bytes()) + " MB", colour::DIM),
        };
        let wide = text_width(ui, &stands, FontId::proportional(14.0));
        let room = ui.available_width() - 14.0 - wide - 12.0;
        let font = semibold(16.0);
        let name = controls::cut(ui.painter(), c.label, font, colour::IVORY, room);
        let (at, _) = ui.allocate_exact_size(name.size(), Sense::hover());
        ui.painter().galley(at.min, name, colour::IVORY);
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.with_layout(layout, |ui| {
            ui.add_space(14.0);
            ui.label(RichText::new(stands).size(14.0).color(ink));
        });
    });
    ui.add_space(1.0);
    let inner = egui::Margin::symmetric(14, 0);
    egui::Frame::new().inner_margin(inner).show(ui, |ui| {
        ui.set_width(ui.available_width());
        prose(ui, purpose(c.folder), 14.0, colour::TEXT);
        if let Some(job) = running {
            let made = {
                let p = job.progress.lock().unwrap();
                (p.done, p.total)
            };
            ui.add_space(6.0);
            shaders::progress_bar(Some(made), ui);
        }
        if let Some(Err(why)) = ended
            && why != components::CANCELLED
        {
            prose(ui, why, 14.0, colour::ERROR);
        }
    });
    ui.add_space(12.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tempo-first-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_who_never_used_tempo_is_welcomed() {
        let dir = scratch("start");
        let shown = |data: &Path| first_start(data, &Choices::load(data));
        assert!(shown(&dir) && shown(&dir.join("not there")));
        // Each thing tempo leaves behind, alone, as an older version left it.
        for (name, folder) in [
            ("launcher.ini", false),
            ("profiles.txt", false),
            ("logs", true),
            ("mods", true),
            ("0000ABCD", true),
        ] {
            let data = dir.join(format!("with {name}"));
            std::fs::create_dir_all(&data).unwrap();
            match folder {
                true => std::fs::create_dir(data.join(name)).unwrap(),
                false => std::fs::write(data.join(name), "check_updates = on\n").unwrap(),
            }
            assert!(!shown(&data), "{name}");
        }
        // Left half way it is shown again, whatever was made until then; done with, never.
        let mut choices = Choices {
            welcomed: Some(false),
            ..Default::default()
        };
        choices.save(&dir).unwrap();
        std::fs::create_dir(dir.join("0000ABCD")).unwrap();
        profiles::rename(&dir, profiles::default_profile().xuid, "Ana").unwrap();
        assert!(shown(&dir));
        choices.welcomed = Some(true);
        choices.save(&dir).unwrap();
        assert!(!shown(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_game_is_found_beside_tempo_where_a_title_s_folder_has_a_known_program() {
        let dir = scratch("beside");
        let tempo = dir.join("tempo");
        for folder in ["tempo", "Another", "Notes", "Title"] {
            std::fs::create_dir(dir.join(folder)).unwrap();
            std::fs::write(dir.join(folder).join("one.exe"), folder).unwrap();
        }
        let known = |to: &'static str| {
            move |program: &Path| std::fs::read_to_string(program).is_ok_and(|t| t == to)
        };
        // A known program whose folder is no title's is not looked at.
        assert_eq!(beside(&tempo, known("Title")), None);
        for folder in ["Another", "Title"] {
            std::fs::write(dir.join(folder).join("MicrosoftGame.config"), "<Game/>").unwrap();
        }
        let title = dir.join("Title").join("one.exe");
        assert_eq!(beside(&tempo, known("Title")), Some(title.clone()));
        assert_eq!(beside(&tempo, known("no build")), None);
        // tempo in the title's own folder, or in one under it.
        assert_eq!(
            beside(&dir.join("Title"), known("Title")),
            Some(title.clone())
        );
        assert_eq!(
            beside(&dir.join("Title/tempo"), known("Title")),
            Some(title)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn each_card_is_offered_its_maker_s_component() {
        let of = |vendor: u32, card: &str, pad: bool| -> Vec<&str> {
            let machine = Machine {
                vendor,
                card: card.to_owned(),
                ..Default::default()
            };
            let which = suited(&machine, pad);
            which.into_iter().map(|i| ALL[i].folder.name).collect()
        };
        let rtx = "NVIDIA GeForce RTX 4070";
        assert_eq!(of(0x10DE, rtx, false), ["D3D12", "streamline"]);
        assert_eq!(of(0x10DE, rtx, true), ["D3D12", "streamline", "sdl"]);
        assert_eq!(of(0x10DE, "GeForce GTX 1660", false), ["D3D12", "fsr"]);
        assert_eq!(of(0x1002, "Radeon RX 7800 XT", false), ["D3D12", "fsr"]);
        assert_eq!(of(0x8086, "Intel Arc B580", false), ["D3D12", "xess"]);
        assert_eq!(of(0, "", false), ["D3D12"]);
    }
}
