//! Settings: the layer's settings file for the title chosen
//! (`<data>/<title>/settings.ini`), edited line by line through the code the
//! runtime reads it with (`tempo_game::settings::file`), so its comments
//! stay; and the options read only at the start, which the launcher gives
//! the run in their variables.
//!
//! The runtime reads the file once, at its start: a change made here while
//! the game runs reaches it at the next start, while its own menu (F10)
//! changes most options at once. Each option says which of the two a
//! change in that menu does (`tempo_game::settings::When`).
//!
//! The tabs are bandaid's launcher's groups (`tempo_game::settings::Page`)
//! and Launch (how the run starts), then the title's other graphics fields
//! under Advanced. Each option says what it does under its name, and is
//! shown with the control its values call for ([`Control`]): the switch for
//! what is on or off, a row of buttons for a few, a slider for a scale of
//! numbers, a list for the rest. An option that does something only with
//! another one's choice is shown held, with what it needs.

use std::path::Path;

use eframe::egui;
use egui::{RichText, Stroke};
use tempo_game::settings::{Control, Page, SAFE_MODE, SETTINGS, Setting, When, file, laid_out};
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};

use crate::App;
use crate::pages::{
    button_width, caption, card, cell, choice, default_said, row, rows, switch, tabs, text_width,
    title,
};

/// The tabs before Advanced, in their order.
const MAIN: [Page; 5] = [
    Page::Display,
    Page::Upscaling,
    Page::Effects,
    Page::Controls,
    Page::Launch,
];

/// A row's least height, and its cells' shares of its width: the option,
/// what it does and its default; its value; and when a change reaches the
/// game.
const ROW: f32 = 50.0;
const SHARES: [f32; 3] = [0.46, 0.36, 0.18];

/// The size of the line under an option's name that says what it does.
const ABOUT: f32 = 12.5;

/// Shows the Settings page at `page`'s tab.
pub fn open(app: &mut App, page: Page) {
    app.page = crate::Page::Settings;
    app.settings_tab = MAIN.iter().position(|p| *p == page).unwrap_or(MAIN.len());
}

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let about = if app.game.running() {
        ""
    } else {
        tr(
            "Each change is saved at once and read at the game's next start. In the game, the settings menu (F10) shows the same options and changes most of them at once.",
        )
    };
    title(ui, tr("Settings"), about);
    let Some(folder) = app.title_folder() else {
        ui.label(
            RichText::new(tr(
                "Choose the game on the Play page first: its settings are its own.",
            ))
            .color(colour::DIM),
        );
        return;
    };
    if app.game.running() {
        ui.colored_label(
            colour::AMBER,
            tr(
                "The game is running: what changes here reaches it at its next start. The settings menu in the game (F10) changes these options while it runs.",
            ),
        );
        ui.add_space(8.0);
    }
    let path = folder.join("settings.ini");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| file::default_text());
    let mut parsed = file::File::parse(&text);
    let mut labels: Vec<&str> = MAIN.iter().map(|p| tr(p.name())).collect();
    labels.push(tr("Advanced"));
    tabs(ui, &mut app.settings_tab, &labels);
    app.settings_tab = app.settings_tab.min(labels.len() - 1);
    let page = match MAIN.get(app.settings_tab) {
        Some(&page) => page,
        None => {
            let pages: Vec<Page> = Page::ALL.into_iter().filter(|p| p.advanced()).collect();
            let names: Vec<&str> = pages.iter().map(|p| tr(p.name())).collect();
            ui.add_space(8.0);
            subtabs(ui, &mut app.settings_advanced, &names);
            app.settings_advanced = app.settings_advanced.min(pages.len() - 1);
            pages[app.settings_advanced]
        }
    };
    ui.add_space(6.0);
    ui.label(RichText::new(tr(page.about())).color(colour::DIM));
    ui.add_space(8.0);
    let mut changed = None;
    let mut reset = None;
    // The buttons under the list, on as many rows as the width asks for.
    let buttons = [
        tr("Open settings folder").to_owned(),
        trf("Reset {0} to default", &[&tr(page.name())]),
        tr("Reset all? Click again").to_owned(),
    ]
    .map(|text| button_width(ui, &text));
    let under = rows(&buttons, ui.spacing().item_spacing.x, ui.available_width()) as f32;
    let footer = 16.0 + under * (ui.spacing().interact_size.y + ui.spacing().item_spacing.y);
    let safe = SETTINGS
        .iter()
        .find(|s| s.key == "safe_mode")
        .is_some_and(|s| matches!(current(&parsed, s), Ok(Some(i)) if s.choices[i].text == "on"));
    egui::ScrollArea::vertical()
        .id_salt(page.section())
        .auto_shrink(false)
        .max_height(ui.available_height() - footer)
        .show(ui, |ui| {
            let chosen = |s: &Setting| match current(&parsed, s) {
                Ok(Some(i)) => s.choices[i].text,
                _ => "default",
            };
            // The page's headings, each over its options; the stripes start anew under one.
            let (mut under, mut n) = ("", 0);
            for (heading, s) in laid_out(page) {
                if heading != under {
                    ui.add_space(if under.is_empty() { 2.0 } else { 16.0 });
                    caption(ui, tr(heading), colour::SAND);
                    ui.add_space(6.0);
                    (under, n) = (heading, 0);
                }
                n += 1;
                let now = current(&parsed, s);
                // An option of another one's choice is held without it.
                let needs = unmet(s, &chosen);
                // Its cells' widths, as `row` lays them out in what it leaves of the width.
                let gaps = 2.0 * ui.spacing().item_spacing.x;
                let [w_name, w_value, w_when] =
                    SHARES.map(|share| ((ui.available_width() - 20.0 - gaps) * share).floor());
                let about = ui
                    .painter()
                    .layout(
                        tr(s.about).to_owned(),
                        egui::FontId::proportional(ABOUT),
                        colour::DIM,
                        w_name,
                    )
                    .size()
                    .y;
                let marks = Marks::of(s, &now, safe);
                let stacked = marks.stacked(ui, w_when);
                let height = (about + 50.0).max(stacked.unwrap_or(0.0) + 16.0).max(ROW);
                row(ui, n - 1, height, |ui| {
                    name(ui, w_name, s, needs);
                    let asked = cell(ui, w_value, |ui| {
                        ui.add_enabled_ui(needs.is_none(), |ui| value(ui, w_value, s, &now))
                            .inner
                    });
                    if let Some(to) = asked {
                        changed = Some((s, to));
                    }
                    let back = cell(ui, w_when, |ui| marks.show(ui, w_when, stacked, s));
                    if back {
                        changed = Some((s, None));
                    }
                });
            }
            if page == Page::Controls {
                ui.add_space(14.0);
                card(ui, keys);
            }
        });
    ui.add_space(6.0);
    // The file's folder and the resets, one row of buttons that wraps
    // when the window is narrow (none laid over another).
    ui.horizontal_wrapped(|ui| {
        if ui
            .button(tr("Open settings folder"))
            .on_hover_text(path.display().to_string())
            .clicked()
        {
            crate::open_folder(&folder);
        }
        reset = reset_buttons(ui, page);
    });
    if let Some(all) = reset {
        let back = SETTINGS.iter().filter(|s| all || s.page == page);
        for s in back {
            if current(&parsed, s) != Ok(None) {
                parsed.set(s.key, "default", s.page);
            }
        }
        if let Err(e) = write(&path, &parsed.text()) {
            app.note = Some(format!("{}: {e}", path.display()));
        }
        app.follow_language(ui.ctx());
        return;
    }
    let Some((s, to)) = changed else { return };
    let text = to.map_or("default", |i| s.choices[i].text);
    parsed.set(s.key, text, s.page);
    if let Err(e) = write(&path, &parsed.text()) {
        app.note = Some(format!("{}: {e}", path.display()));
    }
    if s.key == "language" {
        app.follow_language(ui.ctx());
    }
}

/// The buttons that put options back to their defaults: the tab's, or,
/// asked twice, all of them. `Some(true)` resets all, `Some(false)` the tab.
fn reset_buttons(ui: &mut egui::Ui, page: Page) -> Option<bool> {
    let id = egui::Id::new("settings-reset-all");
    let asked = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    let mut reset = None;
    let tab = trf("Reset {0} to default", &[&tr(page.name())]);
    if ui
        .button(tab)
        .on_hover_text(tr("This tab's options back to their defaults."))
        .clicked()
    {
        reset = Some(false);
    }
    let all = if asked {
        egui::Button::new(RichText::new(tr("Reset all? Click again")).color(colour::AMBER))
    } else {
        egui::Button::new(tr("Reset all to default"))
    };
    let all = ui
        .add(all)
        .on_hover_text(tr("Every option on every tab back to its default."));
    if all.clicked() {
        if asked {
            reset = Some(true);
        }
        ui.data_mut(|d| d.insert_temp(id, !asked));
    } else if asked && all.clicked_elsewhere() {
        ui.data_mut(|d| d.insert_temp(id, false));
    }
    reset
}

/// The second row of tabs, under Advanced: smaller, the one shown in amber.
fn subtabs(ui: &mut egui::Ui, shown: &mut usize, labels: &[&str]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        for (i, label) in labels.iter().enumerate() {
            if segment(ui, label, *shown == i).clicked() {
                *shown = i;
            }
        }
    });
}

/// An option's value as it stands: its choice, `None` at default; `Err`
/// with the text of a value it does not take.
type Current = Result<Option<usize>, String>;

pub fn current(parsed: &file::File, s: &Setting) -> Current {
    let written = parsed
        .entries()
        .filter(|e| e.key == s.key)
        .last()
        .map(|e| e.value.to_owned());
    match written {
        None => Ok(None),
        Some(text) => file::pick(s, &text).ok_or(text),
    }
}

/// What `s` needs that is not chosen, said for the player: its own need, or that of the option
/// it needs. `chosen` gives an option's choice as its text, `default` for none.
fn unmet(s: &Setting, chosen: &dyn Fn(&Setting) -> &'static str) -> Option<&'static str> {
    let needs = s.needs()?;
    let other = SETTINGS.iter().find(|o| o.key == needs.key)?;
    if needs.any_of.contains(&chosen(other)) {
        unmet(other, chosen)
    } else {
        Some(needs.reason)
    }
}

/// The keys the layer takes in the game, on the Controls tab.
fn keys(ui: &mut egui::Ui) {
    let keys: [(&str, &str); 5] = [
        (
            "F10",
            tr("The settings menu over the game: these options, changed while it runs."),
        ),
        ("F9", tr("The performance overlay.")),
        ("F7", tr("First-person view.")),
        (
            "F2",
            tr("Lets the mouse cursor go; a click in the window takes it back."),
        ),
        (
            "Alt+Enter",
            tr("Window or borderless over the whole monitor."),
        ),
    ];
    caption(ui, tr("Keys in the game"), colour::DIM);
    ui.add_space(8.0);
    for (key, does) in keys {
        ui.horizontal(|ui| {
            cell(ui, 90.0, |ui| {
                ui.label(
                    RichText::new(key)
                        .font(tempo_theme::semibold(13.5))
                        .color(colour::IVORY),
                );
            });
            ui.add(egui::Label::new(RichText::new(does).color(colour::TEXT)).wrap());
        });
    }
}

/// The option's name, what it does under it, and then its default, or what it needs where it
/// is held (`needs`).
fn name(ui: &mut egui::Ui, width: f32, s: &Setting, needs: Option<&'static str>) {
    cell(ui, width, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let tone = if needs.is_some() {
                colour::DIM
            } else {
                colour::IVORY
            };
            ui.add(egui::Label::new(RichText::new(tr(s.label)).color(tone)).truncate());
            let about = RichText::new(tr(s.about)).size(ABOUT).color(colour::DIM);
            ui.add(egui::Label::new(about).wrap());
            let (under, tone) = match needs {
                Some(needs) => (tr(needs).to_owned(), colour::SAND),
                None => (default_said(s), colour::DIM),
            };
            ui.add(egui::Label::new(RichText::new(under).size(12.0).color(tone)).truncate());
        });
    });
}

/// The option's control; the new value if it was changed (`None` for
/// default).
fn value(ui: &mut egui::Ui, width: f32, s: &Setting, now: &Current) -> Option<Option<usize>> {
    // A value the option does not take is shown, and changed, in the list.
    let control = if now.is_err() {
        Control::List
    } else {
        s.control()
    };
    if let (Ok(now), Some((off, on))) = (now, on_off(s)) {
        return switched(ui, s, *now, off, on);
    }
    match control {
        // A row of buttons the cell has no room for is a list: one line, whatever the
        // language's words and the window's width.
        Control::Segments if segments_width(ui, s) > width => list(ui, width, s, now),
        Control::Segments => segments(ui, s, now),
        Control::Slider(order) => slider(ui, width, s, now, &order),
        Control::List => list(ui, width, s, now),
    }
}

/// The choices of an option that is on or off and whose default is one of the two: `off`'s and
/// `on`'s. Such an option is shown as the switch.
pub(super) fn on_off(s: &Setting) -> Option<(usize, usize)> {
    let at = |text: &str| s.choices.iter().position(|c| c.text == text);
    let pair = (at("off")?, at("on")?);
    (s.choices.len() == 2 && s.default_choice().is_some()).then_some(pair)
}

/// The switch of an option that is on or off; the new value if it was pressed, default where
/// that is what was chosen.
pub(super) fn switched(
    ui: &mut egui::Ui,
    s: &Setting,
    now: Option<usize>,
    off: usize,
    on: usize,
) -> Option<Option<usize>> {
    let stands = s.default_choice();
    let mut is_on = now.or(stands) == Some(on);
    if !switch(ui, &mut is_on) {
        return None;
    }
    let to = Some(if is_on { on } else { off });
    Some(if to == stands { None } else { to })
}

/// A button of a row of them: lit in amber when it is the one chosen.
fn segment(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    let text = RichText::new(label).size(13.5);
    let button = if on {
        egui::Button::new(text.color(colour::AMBER))
            .fill(colour::RAISED)
            .stroke(Stroke::new(1.0_f32, colour::AMBER))
    } else {
        egui::Button::new(text.color(colour::TEXT))
            .fill(egui::Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0_f32, colour::LINE_STRONG))
    };
    ui.add(button.min_size(egui::vec2(0.0, 26.0)))
}

/// How wide `s`'s row of buttons is: "Default" where its default is none of its choices, and
/// each choice.
fn segments_width(ui: &egui::Ui, s: &Setting) -> f32 {
    const GAP: f32 = 4.0;
    let font = egui::FontId::proportional(13.5);
    let pad = 2.0 * ui.spacing().button_padding.x;
    let default = s.as_default().is_none().then(|| tr("Default").to_owned());
    let texts = default
        .into_iter()
        .chain(s.choices.iter().map(|c| choice(c.text)));
    texts
        .map(|text| text_width(ui, &text, font.clone()) + pad + GAP)
        .sum::<f32>()
        - GAP
}

fn segments(ui: &mut egui::Ui, s: &Setting, now: &Current) -> Option<Option<usize>> {
    let now = now.clone().ok().flatten();
    let stands = s.as_default();
    let mut new = None;
    ui.spacing_mut().item_spacing.x = 4.0;
    if stands.is_none()
        && segment(ui, tr("Default"), now.is_none())
            .on_hover_text(default_said(s))
            .clicked()
    {
        new = Some(None);
    }
    for (i, c) in s.choices.iter().enumerate() {
        let lit = now == Some(i) || (now.is_none() && stands == Some(i));
        if segment(ui, &choice(c.text), lit).clicked() {
            new = Some(s.kept(Some(i)));
        }
    }
    new.filter(|&to| to != now)
}

fn slider(
    ui: &mut egui::Ui,
    width: f32,
    s: &Setting,
    now: &Current,
    order: &[usize],
) -> Option<Option<usize>> {
    let now = now.clone().ok().flatten();
    let last = order.len() - 1;
    // At default, the knob stands where the default is, if it is a choice.
    let at = |i: usize| order.iter().position(|&o| o == i);
    let mut place = now
        .or_else(|| s.default_choice())
        .and_then(at)
        .unwrap_or(last / 2);
    let mut new = None;
    ui.spacing_mut().slider_width = (width - 150.0).max(80.0);
    // The rail in the line colour that can be pressed, filled up to the
    // knob in amber when a value is chosen.
    let visuals = ui.visuals_mut();
    visuals.widgets.inactive.bg_fill = colour::LINE_STRONG;
    visuals.selection.bg_fill = if now.is_some() {
        colour::AMBER
    } else {
        colour::DIM
    };
    let moved = ui.add(
        egui::Slider::new(&mut place, 0..=last)
            .show_value(false)
            .trailing_fill(true),
    );
    if moved.changed() {
        new = Some(s.kept(Some(order[place])));
    }
    // (cut short where the cell is narrower than the words)
    match now {
        Some(i) => {
            let said = RichText::new(choice(s.choices[i].text)).color(colour::IVORY);
            ui.add(egui::Label::new(said).truncate());
        }
        None => {
            let said = RichText::new(tr("Default")).color(colour::DIM);
            ui.add(egui::Label::new(said).truncate())
                .on_hover_text(default_said(s));
        }
    }
    new.filter(|&to| to != now)
}

fn list(ui: &mut egui::Ui, width: f32, s: &Setting, now: &Current) -> Option<Option<usize>> {
    let stands = s.as_default();
    let default = default_said(s);
    let text_of = |i: usize| {
        if Some(i) == stands {
            trf("{0} (default)", &[&choice(s.choices[i].text)])
        } else {
            choice(s.choices[i].text)
        }
    };
    let selected = match now {
        Ok(Some(i)) => text_of(*i),
        Ok(None) => stands.map_or_else(|| default.clone(), text_of),
        // The run takes an option read at its start as it is written; another's is ignored.
        Err(text) if s.at_launch() => trf("{0} (custom)", &[text]),
        Err(text) => trf("{0} (not a value it takes)", &[text]),
    };
    let chosen = now.clone().ok();
    let mut new = None;
    // (the text chosen is cut short where it is wider than the cell)
    egui::ComboBox::from_id_salt(s.key)
        .selected_text(selected)
        .width(width - 8.0)
        .truncate()
        .show_ui(ui, |ui| {
            if stands.is_none()
                && ui
                    .selectable_label(chosen == Some(None), &default)
                    .clicked()
            {
                new = Some(None);
            }
            for i in 0..s.choices.len() {
                let lit = chosen == Some(Some(i)) || (chosen == Some(None) && stands == Some(i));
                if ui.selectable_label(lit, text_of(i)).clicked() {
                    new = Some(s.kept(Some(i)));
                }
            }
        });
    new.filter(|&to| Some(to) != chosen)
}

/// What an option's last cell says: whether the option is given only as the game starts, and
/// what fixes it over the file for a run from here. (Where the menu's change waits for the
/// title's frame reset, nothing is said: from here every change waits for the next start
/// alike.) First, when the option is not at its default, a button that puts it back.
struct Marks {
    reset: bool,
    start: bool,
    /// Safe mode holds the option off.
    safe: bool,
    /// The variable of the launcher's environment that wins over the file, as `NAME=value`.
    wins: Option<String>,
}

impl Marks {
    /// The button's height, and the gap between two marks one under the other.
    const BUTTON: f32 = 20.0;
    const GAP: f32 = 4.0;

    /// `s`'s marks as its value stands (`safe`: safe mode is on).
    fn of(s: &Setting, now: &Current, safe: bool) -> Marks {
        let safe = safe
            && s.env
                .is_some_and(|var| SAFE_MODE.iter().any(|(v, _)| *v == var));
        let wins = s
            .env
            .filter(|_| !safe)
            .and_then(|var| Some(format!("{var}={}", std::env::var(var).ok()?)));
        Marks {
            reset: *now != Ok(None),
            start: matches!(s.when, When::Start(_)),
            safe,
            wins: wins.map(|set| trf("{0} wins", &[&set])),
        }
    }

    /// What the marks say after the button, in the order shown: each text, its colour, and
    /// what it means, said over it (empty for none).
    fn said(&self) -> Vec<(&str, egui::Color32, &'static str)> {
        let mut said = Vec::new();
        if self.start {
            let about =
                tr("Given to the game as it starts: a change here is taken at the next start.");
            said.push((tr("At the start"), colour::SAND, about));
        }
        if self.safe {
            said.push((tr("Off in safe mode"), colour::DIM, ""));
        }
        if let Some(wins) = &self.wins {
            let about = tr(
                "The launcher's environment sets this; the game inherits it, and it wins over the file.",
            );
            said.push((wins.as_str(), colour::ORANGE, about));
        }
        said
    }

    /// How high the marks are in a cell `width` wide: one line where they fit side by side,
    /// else one under the other, each text wrapped; `None` for the one line.
    fn stacked(&self, ui: &egui::Ui, width: f32) -> Option<f32> {
        let body = egui::TextStyle::Body.resolve(ui.style());
        let gap = ui.spacing().item_spacing.x;
        let said = self.said();
        let button = self.reset.then(|| button_width(ui, tr("Reset")));
        let texts = said
            .iter()
            .map(|(text, _, _)| text_width(ui, text, body.clone()));
        let side_by_side: f32 = button.into_iter().chain(texts).map(|w| w + gap).sum();
        if side_by_side - gap <= width {
            return None;
        }
        let texts = said.iter().map(|(text, tone, _)| {
            let wrapped = ui
                .painter()
                .layout((*text).to_owned(), body.clone(), *tone, width);
            wrapped.size().y + Marks::GAP
        });
        let button = self.reset.then_some(Marks::BUTTON + Marks::GAP);
        Some(button.into_iter().chain(texts).sum::<f32>() - Marks::GAP)
    }

    /// The marks in a cell `width` wide, `stacked` as [`Marks::stacked`] has it; whether the
    /// button that puts the option back was pressed.
    fn show(&self, ui: &mut egui::Ui, width: f32, stacked: Option<f32>, s: &Setting) -> bool {
        let marks = |ui: &mut egui::Ui| {
            let back = self.reset
                && ui
                    .small_button(tr("Reset"))
                    .on_hover_text(default_said(s))
                    .clicked();
            for (text, tone, about) in self.said() {
                let mark = ui.add(egui::Label::new(RichText::new(text).color(tone)).wrap());
                if !about.is_empty() {
                    mark.on_hover_text(about);
                }
            }
            back
        };
        match stacked {
            None => marks(ui),
            Some(height) => {
                let down = egui::Layout::top_down(egui::Align::Min);
                ui.allocate_ui_with_layout(egui::vec2(width, height), down, |ui| {
                    ui.spacing_mut().item_spacing.y = Marks::GAP;
                    marks(ui)
                })
                .inner
            }
        }
    }
}

pub(super) fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    file::write(path, text)
}
