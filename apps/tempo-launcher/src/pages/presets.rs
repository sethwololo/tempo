//! The presets (`tempo_game::settings::presets`), as the pages show them: two rows of buttons over
//! Play's quick settings, with a line on the one in use or under the pointer, and a field over the pages of Settings.
//!
//! What the player chose one option at a time is a choice beside them, `Custom`: it is lit while
//! the options are no preset's, and once a preset takes their place it brings them back
//! (`super::options::Options::take_own`).

use eframe::egui;
use egui::{FontId, pos2, vec2};
use tempo_game::settings::advice::card_upscaler;
use tempo_game::settings::presets::Preset;
use tempo_theme::colour;
use tempo_theme::controls::{self, Ends, WINDOW};
use tempo_theme::text::{tr, trf};

use super::options::{self, Options, PAD};
use super::{prose, prose_height, text_width};
use crate::App;

/// A preset, or the player's own choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Preset(Preset),
    Own,
}

impl Pick {
    fn name(self) -> &'static str {
        match self {
            Pick::Preset(preset) => tr(preset.name_id()),
            Pick::Own => tr("presets.custom.name"),
        }
    }

    fn about(self) -> &'static str {
        match self {
            Pick::Preset(preset) => tr(preset.about_id()),
            Pick::Own => tr("presets.custom.about"),
        }
    }
}

/// How things stand: what is in use, and what is offered.
struct Stand {
    now: Pick,
    /// Whether the player's own choices are there to be taken.
    own: bool,
}

impl Stand {
    /// As `o` has it; a preset pressed that waits for the computer to be looked at counts as in
    /// use.
    fn of(app: &App, o: &Options) -> Stand {
        let there = o.preset();
        Stand {
            now: app.preset.or(there).map_or(Pick::Own, Pick::Preset),
            own: there.is_none() || o.own_kept(),
        }
    }

    fn pc(&self) -> Vec<Pick> {
        let mut all: Vec<Pick> = Preset::PC.into_iter().map(Pick::Preset).collect();
        all.extend(self.own.then_some(Pick::Own));
        all
    }

    /// Whether what is in use is not what an untouched settings file has.
    fn changed(&self) -> bool {
        self.now != Pick::Preset(Preset::SeriesXPlus)
    }
}

/// The two rows across the width there is, and under them what the one under the pointer is, else
/// the one in use. The one pressed.
pub fn rows(app: &App, ui: &mut egui::Ui, o: &Options) -> Option<Pick> {
    let stand = Stand::of(app, o);
    let consoles = Preset::CONSOLES.into_iter().map(Pick::Preset).collect();
    let (mut pressed, mut over) = (None, None);
    for (id, label, picks) in [
        ("consoles", tr("presets.consoles"), consoles),
        ("pc", tr("presets.pc"), stand.pc()),
    ] {
        let did = row(ui, id, label, &picks, &stand);
        pressed = did.0.or(pressed);
        over = did.1.or(over);
    }
    ui.add_space(6.0);
    let inner = egui::Margin::symmetric(PAD as i8, 0);
    egui::Frame::new().inner_margin(inner).show(ui, |ui| {
        // As high as the longest of them, so that nothing under it moves.
        let all = Preset::CONSOLES.into_iter().chain(Preset::PC);
        let all = all.map(Pick::Preset).chain([Pick::Own]);
        let height = all
            .map(|pick| prose_height(ui, pick.about(), SAID))
            .fold(0.0, f32::max);
        let (place, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
        let said = match app.preset {
            Some(_) => tr("common.looking_at_this_pc"),
            None => over.unwrap_or(stand.now).about(),
        };
        ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
            prose(ui, said, SAID, colour::DIM);
        });
    });
    pressed
}

/// The size of what is said of them.
const SAID: f32 = 14.0;

/// One row: `label` at the left, a button for each of `picks` at the right. The one pressed and
/// the one under the pointer.
fn row(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    picks: &[Pick],
    stand: &Stand,
) -> (Option<Pick>, Option<Pick>) {
    const HIGH: f32 = 38.0;
    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), HIGH), egui::Sense::hover());
    let ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(band)
            .id_salt(("presets", id)),
    );
    let right = pos2(band.right() - PAD, band.center().y);
    let texts: Vec<String> = picks.iter().map(|p| p.name().to_owned()).collect();
    let stands = controls::Stands {
        on: picks.iter().position(|p| *p == stand.now),
        changed: stand.changed(),
        ..Default::default()
    };
    let mut did = options::Did::default();
    let row = options::buttons(&ui, right, label, &texts, stands, &mut did);
    let from = band.left() + PAD;
    let font = egui::TextStyle::Body.resolve(ui.style());
    let name = controls::cut(
        ui.painter(),
        label,
        font,
        colour::TEXT,
        row.left - 12.0 - from,
    );
    let place = pos2(from, band.center().y - name.size().y / 2.0);
    ui.painter().galley(place, name, colour::TEXT);
    (row.pressed.map(|i| picks[i]), row.over.map(|i| picks[i]))
}

/// A field across the width there is with the one in use, all of them in its list. The one chosen.
pub fn field(app: &App, ui: &mut egui::Ui, o: &Options) -> Option<Pick> {
    let stand = Stand::of(app, o);
    let mut picks: Vec<Pick> = Preset::CONSOLES.into_iter().map(Pick::Preset).collect();
    picks.extend(stand.pc());
    let width = ui.available_width();
    let (band, _) = ui.allocate_exact_size(vec2(width, WINDOW.field), egui::Sense::hover());
    // (the name alone where the two do not fit)
    let name = stand.now.name();
    let mut said = trf("presets.now", &[&name]);
    let font = FontId::proportional(WINDOW.text);
    if text_width(ui, &said, font) > width - controls::ARROW - 12.0 {
        said = name.to_owned();
    }
    let place = controls::field(
        ui.painter(),
        WINDOW,
        band.right_center(),
        width,
        &said,
        stand.changed(),
        Ends::Opens,
    );
    let field = ui.interact(place, ui.id().with("preset"), egui::Sense::click());
    field.widget_info(|| {
        let kind = egui::WidgetType::ComboBox;
        let mut info = egui::WidgetInfo::labeled(kind, ui.is_enabled(), tr("presets.name"));
        info.current_text_value = Some(stand.now.name().to_owned());
        info
    });
    options::hand(ui, &field, place, 4.0, &mut Default::default());
    let texts: Vec<String> = picks.iter().map(|p| p.name().to_owned()).collect();
    let at = picks.iter().position(|p| *p == stand.now);
    let chosen = options::list(&field, width, &texts, at, &[]).map(|i| picks[i]);
    field.on_hover_text(format!("{}\n\n{}", stand.now.about(), tr("presets.leaves")));
    chosen
}

/// Puts `pick`, just pressed, in the settings file; or the preset pressed before, once the
/// computer it goes by has been looked at.
pub fn settle(app: &mut App, ctx: &egui::Context, o: &mut Options, pick: Option<Pick>) {
    match pick {
        Some(Pick::Own) => {
            app.preset = None;
            o.take_own(app, ctx);
        }
        Some(Pick::Preset(preset)) => app.preset = Some(preset),
        None => {}
    }
    let Some(preset) = app.preset else { return };
    let card = if preset.by_the_card() {
        match app.system.as_ref().map(|asked| asked.get()) {
            // (nothing to ask, or no answer: the card is taken to have none)
            None | Some(Some(Err(_))) => None,
            Some(Some(Ok(system))) => card_upscaler(&system.machine(o.output)),
            // The answer has the window painted again.
            Some(None) => return,
        }
    } else {
        None
    };
    app.preset = None;
    o.take_preset(app, ctx, preset, card);
}
