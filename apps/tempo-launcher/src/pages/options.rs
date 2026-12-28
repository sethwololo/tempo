//! The settings of the title chosen, as the pages show and change them: its settings file
//! (`<data>/<title>/settings.ini`), edited line by line through the code the runtime reads it
//! with (`tempo_game::settings::file`), so its comments stay; and the row of an option, its name
//! and the control its value is chosen with (`tempo_theme::controls`), used by Settings, by the
//! few options on Play and by Mods.
//!
//! A preset (`super::presets`) is taken here too. The choices it takes the place of, where they
//! were no preset's, are kept beside the settings file (`settings-own.ini`), and brought back
//! from there.
//!
//! The runtime reads the file once, at its start: a change made here while the game runs reaches
//! it at the next start, while its own menu (F10) changes most options at once.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Align2, FontId, Pos2, Rect, Stroke, pos2, vec2};
use tempo_core::vendor::Lack;
use tempo_game::settings::presets::{self, Preset};
use tempo_game::settings::{
    Console, Control, Here, Now, Placed, SAFE_MODE, SETTINGS, Said, Setting, file,
    from_the_display, shown_in, size_of,
};
use tempo_theme::colour;
use tempo_theme::controls::{self, Ends, Stands, WINDOW};
use tempo_theme::text::{tr, tr_or, trf};

use crate::{App, components, system};

/// A choice of an option, by its place among them; none for its default.
pub type Pick = Option<usize>;

/// An option's value as the file has it: its choice, none at default; `Err` with the text of a
/// value it does not list.
pub type Current = Result<Pick, String>;

/// A choice's text as the controls show it, in the language in use: a name as it is written,
/// a word in the language.
pub fn choice(text: &str) -> String {
    shown_in(text, tr_or)
}

/// The option of `key`, which the table has.
pub fn option(key: &str) -> &'static Setting {
    SETTINGS
        .iter()
        .find(|s| s.key == key)
        .unwrap_or_else(|| panic!("the settings have no option {key}"))
}

/// The option's value as it is written in the file, if it is there.
fn written<'a>(parsed: &'a file::File, s: &Setting) -> Option<&'a str> {
    let of = parsed.entries().filter(|e| e.key == s.key);
    of.last().map(|e| e.value)
}

pub fn current(parsed: &file::File, s: &Setting) -> Current {
    match written(parsed, s) {
        None => Ok(None),
        Some(text) => file::pick(s, text).ok_or(text.to_owned()),
    }
}

/// What this computer has that some options go by, looked at again now and then.
#[derive(Default)]
pub struct Around {
    pad: Option<(Instant, bool)>,
    /// Which of [`system::UPSCALERS`] had all its files at the last look.
    whole: Option<[bool; 3]>,
}

impl Around {
    /// Whether a PlayStation controller is connected, as looked at within the last two seconds.
    pub fn playstation_pad(&mut self) -> bool {
        const EVERY: Duration = Duration::from_secs(2);
        match self.pad {
            Some((when, there)) if when.elapsed() < EVERY => there,
            _ => {
                let there = crate::pads::playstation();
                self.pad = Some((Instant::now(), there));
                there
            }
        }
    }

    /// Looks at which upscalers' files are all there, beside the program `tempo`: true where that
    /// is no longer as it was at the last look, whoever put them in or took them out.
    pub fn files_changed(&mut self, tempo: &Path) -> bool {
        let dir = tempo.parent().unwrap_or(tempo);
        let whole = system::UPSCALERS.map(|folder| components::whole(folder, dir));
        let before = self.whole.replace(whole);
        before.is_some_and(|before| before != whole)
    }
}

/// What can run here of the upscalers and what goes with them.
pub fn here(app: &App) -> Here {
    let answer = app.system.as_ref().and_then(|asked| asked.get());
    let system = answer.and_then(|answer| answer.as_ref().ok());
    system::here(system, app.around.whole.unwrap_or([true; 3]))
}

/// The settings of the title chosen.
pub struct Options {
    path: PathBuf,
    file: file::File,
    pub console: Console,
    /// The size of the picture: the one chosen, else the main display's.
    pub output: (u32, u32),
    ultrawide: bool,
    playstation_pad: bool,
    here: Here,
    safe_mode: bool,
}

impl Options {
    /// Those of the game chosen; `None` with no game chosen.
    pub fn read(app: &mut App) -> Option<Options> {
        let path = app.title_folder()?.join("settings.ini");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|_| file::default_text());
        let pad = app.around.playstation_pad();
        Some(Options::of(path, file::File::parse(&text), pad, here(app)))
    }

    fn of(path: PathBuf, file: file::File, playstation_pad: bool, here: Here) -> Options {
        let text = |key: &str| {
            let s = option(key);
            match current(&file, s) {
                Ok(Some(i)) => Some(s.choices[i].text),
                _ => None,
            }
        };
        let console = Console::of_choice(text("console").unwrap_or_default());
        let safe_mode = text("safe_mode") == Some("on");
        let size = option("resolution");
        let output = match current(&file, size) {
            Ok(Some(i)) => size_of(size.choices[i].value),
            _ => display_size(),
        };
        Options {
            path,
            console,
            output,
            ultrawide: u64::from(output.0) * 9 > u64::from(output.1) * 16,
            playstation_pad,
            here,
            safe_mode,
            file,
        }
    }

    /// The settings file, which need not be there yet.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn current(&self, s: &Setting) -> Current {
        current(&self.file, s)
    }

    /// The choice of `s` as its text in the file: `default` for none, nothing for a value it
    /// does not list.
    fn chosen(&self, s: &Setting) -> &'static str {
        match self.current(s) {
            Ok(Some(i)) => s.choices[i].text,
            Ok(None) => "default",
            Err(_) => "",
        }
    }

    /// `f` of how the options stand: which are shown and which are changed.
    pub fn with_now<R>(&self, f: impl FnOnce(&Now) -> R) -> R {
        f(&Now {
            chosen: &|s| self.chosen(s),
            console: self.console,
            ultrawide: self.ultrawide,
            playstation_pad: self.playstation_pad,
            here: self.here,
        })
    }

    /// The choice `pick` is of `s`, by its text in the file; nothing for a default that is no
    /// choice of it.
    fn text_of(&self, s: &Setting, pick: Pick) -> &'static str {
        pick.or(s.default_choice(self.console))
            .map_or("", |i| s.choices[i].text)
    }

    /// Why `s` cannot be at `pick`, for the player; nothing where it can.
    fn why(&self, s: &Setting, pick: Pick) -> Option<String> {
        let why = self.here.why(s.key, self.text_of(s, pick))?;
        Some(why.text(trf))
    }

    /// Why each choice of `s` that cannot be chosen cannot, for the player, and whether files are
    /// all that some of them lack: those that [`Options::told_apart`] does not tell of.
    pub fn whys(&self, s: &'static Setting) -> (Vec<String>, bool) {
        let told = self.told_apart(s).and_then(|_| self.current(s).ok());
        let whys = self
            .here
            .whys(s, told.map_or("", |pick| self.text_of(s, pick)));
        let files = whys.iter().any(Said::files);
        (whys.iter().map(|why| why.text(trf)).collect(), files)
    }

    /// What the player is to know under `s`: that what is chosen is not what the game runs with,
    /// and why; and whether files are all it lacks. Nothing where the two are the same, or
    /// something else holds the option.
    pub fn told_apart(&self, s: &'static Setting) -> Option<(String, bool)> {
        let chosen = self.text_of(s, self.current(s).ok()?);
        let told = self.here.told_apart(s.key, chosen)?.text(trf);
        let why = self.here.why(s.key, chosen)?.text(trf);
        let files = self.here.lack(s.key, chosen) == Some(Lack::Files);
        let free = self.held(s).is_none();
        free.then(|| (format!("{told} {why}"), files))
    }

    pub fn changed(&self, s: &Setting) -> bool {
        self.with_now(|now| now.changed(s))
    }

    pub fn safe_mode(&self) -> bool {
        self.safe_mode
    }

    /// What `s` is at with `pick`, as its control shows it.
    pub fn said(&self, s: &Setting, pick: Pick) -> String {
        match pick.or(s.default_choice(self.console)) {
            Some(i) => choice(s.choices[i].text),
            None => s
                .default_value(self.console)
                .map_or_else(|| tr("choices.auto").to_owned(), choice),
        }
    }

    /// What holds `s` over the file for a run started from here.
    pub fn held(&self, s: &Setting) -> Option<Held> {
        let var = s.env?;
        if self.safe_mode && SAFE_MODE.iter().any(|(held, _)| *held == var) {
            return Some(Held::SafeMode);
        }
        let set = std::env::var(var).ok()?;
        Some(Held::Environment(format!("{var}={set}")))
    }

    /// Puts each of `changes` in the file and writes it. The language of the launcher follows
    /// its option.
    pub fn set(
        &mut self,
        app: &mut App,
        ctx: &egui::Context,
        changes: impl IntoIterator<Item = (&'static Setting, Pick)>,
    ) {
        for (s, to) in changes {
            let to = s.kept(to, self.console);
            if self.current(s) == Ok(to) {
                continue;
            }
            let Some(place) = s.place() else { continue };
            let text = to.map_or("default", |i| s.choices[i].text);
            self.file.set(s.key, text, place.section.page);
        }
        self.save(app, ctx);
    }

    fn save(&self, app: &mut App, ctx: &egui::Context) {
        if let Err(e) = write(&self.path, &self.file.text()) {
            app.note = Some(format!("{}: {e}", self.path.display()));
        }
        app.follow_language(ctx);
    }

    /// The preset the options stand at; none where they are the player's own.
    pub fn preset(&self) -> Option<Preset> {
        self.with_now(presets::in_use)
    }

    /// Where the player's own choices are kept while a preset stands in their place.
    fn own(&self) -> PathBuf {
        self.path.with_file_name("settings-own.ini")
    }

    /// Whether the player's own choices are kept, to be brought back.
    pub fn own_kept(&self) -> bool {
        self.own().is_file()
    }

    /// Puts the options a preset goes by at those of `preset`, `card` the card's own upscaler;
    /// the player's own choices, where they stand, are kept first.
    pub fn take_preset(
        &mut self,
        app: &mut App,
        ctx: &egui::Context,
        preset: Preset,
        card: Option<&'static str>,
    ) {
        if self.preset().is_none() {
            let own = self.own();
            if let Err(e) = write(&own, &own_choices(&self.file).text()) {
                app.note = Some(format!("{}: {e}", own.display()));
                return;
            }
        }
        self.console = preset.console();
        self.set(app, ctx, preset.choices(card));
    }

    /// Brings the player's own choices back.
    pub fn take_own(&mut self, app: &mut App, ctx: &egui::Context) {
        let own = self.own();
        match std::fs::read_to_string(&own) {
            Ok(text) => {
                put_own(&mut self.file, &file::File::parse(&text));
                self.save(app, ctx);
            }
            Err(e) => app.note = Some(format!("{}: {e}", own.display())),
        }
    }
}

/// The options a preset goes by as they are written in `from`, in a file of their own.
fn own_choices(from: &file::File) -> file::File {
    let mut own = file::File::parse(
        "; Your own choices, kept by the launcher while a preset is in use. `Custom` brings them back.",
    );
    for p in presets::governed() {
        let text = written(from, p.setting).unwrap_or("default");
        own.set(p.setting.key, text, p.section.page);
    }
    own
}

/// Writes the choices kept in `own` to `to`; one that is not there goes to its default.
fn put_own(to: &mut file::File, own: &file::File) {
    for p in presets::governed() {
        let text = written(own, p.setting).unwrap_or("default");
        if written(to, p.setting).unwrap_or("default") != text {
            to.set(p.setting.key, text, p.section.page);
        }
    }
}

/// What wins over the settings file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    /// Safe mode is on, and keeps the option off.
    SafeMode,
    /// The launcher's environment, which the game inherits, sets it: the variable and its value.
    Environment(String),
}

/// The main display's size, which the output is by default.
fn display_size() -> (u32, u32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    // SAFETY: plain calls with documented indices; 0 where there is no display.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    (
        u32::try_from(w).unwrap_or(0),
        u32::try_from(h).unwrap_or(0).max(1),
    )
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    file::write(path, text)
}

/// An option's row is as high as this, in points.
pub const ROW: f32 = 44.0;
/// Between a row's edge and what is in it.
pub const PAD: f32 = 14.0;

/// How a row is shown.
#[derive(Clone, Copy)]
pub struct Look {
    /// Set in under the option it hangs on, tied to it by a line.
    pub child: bool,
    /// The option the page speaks of.
    pub at: bool,
    /// The pointer lights the row it is over.
    pub lit: bool,
    /// How much of it is there, 0 to 1: under 1 while it comes or goes.
    pub part: f32,
}

/// What was done to a row.
#[derive(Default)]
pub struct Did {
    /// The pointer or the keyboard came to it.
    pub visited: bool,
    /// The value chosen.
    pub to: Option<Pick>,
}

/// The row of the option `p` across the width there is: its name, and at the right the control
/// its value is chosen with.
pub fn row(ui: &mut egui::Ui, o: &Options, p: &Placed, look: Look) -> Did {
    let s = p.setting;
    let height = (ROW * look.part).round();
    let (band, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    let mut did = Did::default();
    if !ui.is_rect_visible(band) {
        return did;
    }
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(band)
            .id_salt(("option", s.key)),
    );
    if look.part < 1.0 {
        ui.disable();
        ui.set_opacity(look.part);
        ui.set_clip_rect(band.intersect(ui.clip_rect()));
    }
    let row = band.with_min_x(band.left() + if look.child { PAD } else { 0.0 });
    let over = ui.rect_contains_pointer(row);
    // (at rest, the pointer leaves the word to the keyboard)
    did.visited = over
        && ui.input(|i| {
            let moved = |e: &egui::Event| matches!(e, egui::Event::PointerMoved(_));
            i.events.iter().any(moved) || i.smooth_scroll_delta() != egui::Vec2::ZERO
        });
    if look.child {
        ui.painter().vline(
            row.left(),
            row.y_range(),
            Stroke::new(2.0_f32, colour::LINE_STRONG),
        );
    }
    let ground = match (look.at, over && look.lit) {
        (true, _) => Some(colour::RAISED),
        (false, true) => Some(colour::PANEL),
        _ => None,
    };
    if let Some(ground) = ground {
        let ground_of = row.with_min_x(row.left() + if look.child { 2.0 } else { 0.0 });
        ui.painter().rect_filled(ground_of, 4.0, ground);
    }
    let ink = if look.at { colour::IVORY } else { colour::TEXT };
    let font = egui::TextStyle::Body.resolve(ui.style());
    let label = s.label_in(tr_or);
    let wide = super::text_width(&ui, label, font.clone());
    let right = pos2(row.right() - PAD, row.center().y);
    let from = row.left() + PAD;
    let left = control(&mut ui, o, s, right, right.x - from - 16.0 - wide, &mut did);
    let name = controls::cut(ui.painter(), label, font, ink, left - 16.0 - from);
    let at = pos2(from, row.center().y - name.size().y / 2.0);
    ui.painter().galley(at, name, ink);
    did
}

/// The choices of `s` as its control goes through them, a slider's by their numbers; first none
/// of them, for one whose default is the display's and is no choice.
fn stops(s: &Setting) -> Vec<Pick> {
    let order: Vec<Pick> = match s.control() {
        Control::Slider(order) => return order.into_iter().map(Some).collect(),
        Control::Switch(off, on) => vec![Some(off), Some(on)],
        Control::Segments | Control::List => (0..s.choices.len()).map(Some).collect(),
    };
    let first = from_the_display(s).then_some(None);
    first.into_iter().chain(order).collect()
}

/// The control of `s`, its right side's middle at `right`, in `room` points where it can be a
/// row of buttons or a field; where its left side is.
fn control(
    ui: &mut egui::Ui,
    o: &Options,
    s: &'static Setting,
    right: Pos2,
    room: f32,
    did: &mut Did,
) -> f32 {
    let said = |ui: &egui::Ui, text: &str, font: FontId, ink| {
        let place = ui
            .painter()
            .text(right, Align2::RIGHT_CENTER, text, font, ink);
        place.left()
    };
    match o.held(s) {
        Some(Held::SafeMode) => {
            let text = tr("launcher.settings.off_in_safe_mode");
            return said(ui, text, FontId::proportional(WINDOW.text), colour::DIM);
        }
        Some(Held::Environment(set)) => {
            return said(ui, &set, FontId::monospace(13.0), colour::ERROR);
        }
        None => {}
    }
    let current = o.current(s);
    let changed = o.changed(s);
    let id = ui.id().with("control");
    let label = s.label_in(tr_or);
    let stops = stops(s);
    let default = s.default_choice(o.console);
    let now = current.clone().ok().map(|pick| pick.or(default));
    let at = now.and_then(|now| stops.iter().position(|&p| p == now));
    let whys: Vec<Option<String>> = stops.iter().map(|&p| o.why(s, p)).collect();
    match (s.control(), &current) {
        (Control::Switch(off, on), Ok(_)) => {
            let is_on = at == Some(1);
            let why = whys[1].as_ref();
            // (one that is on and cannot be is still there to be turned off)
            let can = is_on || why.is_none();
            let place = match why {
                Some(_) => controls::switch_lacking(ui.painter(), right, is_on, changed),
                None => controls::switch(ui.painter(), right, is_on, changed),
            };
            let pressed = ui.interact(place.expand(4.0), id, sense(can));
            pressed.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Checkbox,
                    ui.is_enabled() && can,
                    is_on,
                    label,
                )
            });
            if can {
                hand(ui, &pressed, place, 11.0, did);
            }
            if pressed.clicked() {
                did.to = Some(Some(if is_on { off } else { on }));
            }
            if let Some(why) = why {
                pressed.on_hover_text(why);
            }
            place.left()
        }
        (Control::Slider(_), Ok(pick)) => {
            let marks = (
                stops.len(),
                at,
                default.and_then(|d| stops.iter().position(|&p| p == Some(d))),
            );
            let text = o.said(s, *pick);
            let place = controls::slider(ui.painter(), WINDOW, right, marks, &text, changed);
            let rail = ui.interact(place, id, egui::Sense::click_and_drag());
            rail.widget_info(|| {
                let value = at.unwrap_or(0) as f64;
                egui::WidgetInfo::slider(ui.is_enabled(), value, format!("{label}: {text}"))
            });
            hand(ui, &rail, place, 4.0, did);
            let mut to = at;
            if rail.is_pointer_button_down_on()
                && let Some(p) = rail.interact_pointer_pos()
            {
                to = Some(controls::stop_at(place, stops.len(), p.x));
            }
            if rail.has_focus() {
                // The arrows move the slider, not the focus.
                let filter = egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                };
                ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
                let pressed = |key| ui.input(|i| i.key_pressed(key));
                let from = at.or(marks.2).unwrap_or(0);
                if pressed(egui::Key::ArrowLeft) {
                    to = Some(from.saturating_sub(1));
                } else if pressed(egui::Key::ArrowRight) {
                    to = Some((from + 1).min(stops.len() - 1));
                }
            }
            if to != at {
                did.to = to.map(|i| stops[i]);
            }
            place.left()
        }
        (kind, _) => {
            let mut texts: Vec<String> = stops.iter().map(|&p| o.said(s, p)).collect();
            if kind == Control::Segments
                && current.is_ok()
                && controls::segments_width(ui.painter(), WINDOW, &texts) <= room
            {
                let lacking: Vec<bool> = whys.iter().map(Option::is_some).collect();
                let runs = o.with_now(|now| now.runs(s));
                let stands = Stands {
                    on: at,
                    changed,
                    lacking: &lacking,
                    instead: stops
                        .iter()
                        .position(|&p| Some(o.text_of(s, p)) == runs)
                        .filter(|&i| Some(i) != at),
                };
                let row = buttons(ui, right, label, &texts, stands, did);
                did.to = row.pressed.map(|i| stops[i]).or(did.to);
                for (part, why) in row.parts.into_iter().zip(whys) {
                    if let Some(why) = why {
                        part.on_hover_text(why);
                    }
                }
                return row.left;
            }
            // The run takes an option given at its start as it is written; another's is ignored.
            let text = match &current {
                Ok(_) => at.map_or_else(String::new, |i| texts[i].clone()),
                Err(text) if s.at_launch() => trf("launcher.settings.custom", &[text]),
                Err(text) => trf("launcher.settings.not_a_value_it_takes", &[text]),
            };
            texts.push(text.clone());
            let words = texts.iter().map(String::as_str);
            let width = controls::field_width(ui.painter(), WINDOW, words, Ends::Opens);
            texts.pop();
            let place = controls::field(
                ui.painter(),
                WINDOW,
                right,
                width,
                &text,
                changed,
                Ends::Opens,
            );
            let field = ui.interact(place, id, egui::Sense::click());
            field.widget_info(|| {
                let mut info =
                    egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, ui.is_enabled(), label);
                info.current_text_value = Some(text.clone());
                info
            });
            hand(ui, &field, place, 4.0, did);
            if let Some(i) = list(&field, width, &texts, at, &whys) {
                did.to = Some(stops[i]);
                did.visited = true;
            }
            place.left()
        }
    }
}

/// A row of buttons as it was laid out.
pub struct Buttons {
    /// Where its left side is.
    pub left: f32,
    /// The one pressed, and the one under the pointer or with the keyboard on it.
    pub pressed: Option<usize>,
    pub over: Option<usize>,
    pub parts: Vec<egui::Response>,
}

/// What a part that `can` be pressed is asked for; one that cannot is passed over by the keyboard.
fn sense(can: bool) -> egui::Sense {
    if can {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    }
}

/// A row of buttons, `texts` on them and standing as `stands` says, its right side's middle at
/// `right`.
pub fn buttons(
    ui: &egui::Ui,
    right: Pos2,
    label: &str,
    texts: &[String],
    stands: Stands,
    did: &mut Did,
) -> Buttons {
    let id = ui.id().with("control");
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let pointer = pointer.filter(|_| ui.rect_contains_pointer(ui.max_rect()));
    let places = controls::segments(ui.painter(), WINDOW, right, texts, stands, pointer);
    let (mut pressed, mut over, mut parts) = (None, None, Vec::new());
    for (i, place) in places.iter().enumerate() {
        let can = !stands.lacking.get(i).is_some_and(|&l| l);
        let button = ui.interact(*place, id.with(i), sense(can));
        button.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::RadioButton,
                ui.is_enabled() && can,
                stands.on == Some(i),
                format!("{label}: {}", texts[i]),
            )
        });
        if can {
            hand(ui, &button, *place, 3.0, did);
        }
        if button.clicked() && stands.on != Some(i) {
            pressed = Some(i);
        }
        if button.hovered() || button.has_focus() {
            over = Some(i);
        }
        parts.push(button);
    }
    Buttons {
        left: places.first().map_or(right.x, Rect::left),
        pressed,
        over,
        parts,
    }
}

/// What every part that can be pressed does: the pointer a hand over it, a line around it while
/// the keyboard is on it, and its option the one the page speaks of.
pub fn hand(ui: &egui::Ui, part: &egui::Response, place: Rect, radius: f32, did: &mut Did) {
    if part.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if part.has_focus() {
        if part.gained_focus() {
            did.visited = true;
            part.scroll_to_me(None);
        }
        ui.painter().rect_stroke(
            place.expand(2.0),
            radius,
            Stroke::new(2.0_f32, colour::IVORY),
            egui::StrokeKind::Outside,
        );
    }
}

/// The list under a field that was pressed, `texts` in it and the one it is `at` lit; one that
/// cannot be chosen says why (`whys`, by their places). The one chosen.
pub fn list(
    field: &egui::Response,
    width: f32,
    texts: &[String],
    at: Option<usize>,
    whys: &[Option<String>],
) -> Option<usize> {
    let mut chosen = None;
    egui::Popup::menu(field)
        .align(egui::RectAlign::BOTTOM_END)
        .gap(3.0)
        .width(width)
        .show(|ui| {
            ui.set_min_width(width - 12.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            let area = egui::ScrollArea::vertical().max_height(330.0);
            area.show(ui, |ui| {
                for (i, text) in texts.iter().enumerate() {
                    let why = whys.get(i).and_then(Option::as_ref);
                    let line = egui::Button::selectable(at == Some(i), text);
                    let line = ui.add_enabled(why.is_none(), line);
                    if line.clicked() && at != Some(i) {
                        chosen = Some(i);
                    }
                    if let Some(why) = why {
                        line.on_disabled_hover_text(why);
                    }
                }
            });
        });
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Options {
        with(text, Here::default())
    }

    fn with(text: &str, here: Here) -> Options {
        Options::of("settings.ini".into(), file::File::parse(text), false, here)
    }

    #[test]
    fn a_value_not_listed_is_changed_and_opens_nothing() {
        let o = read("[display]\nupscaler = sometimes\n[tempo]\nstream_budget = 7000\n");
        let (upscaler, budget) = (option("upscaler"), option("stream_budget"));
        assert_eq!(o.current(upscaler), Err("sometimes".to_owned()));
        assert!(o.changed(upscaler) && o.changed(budget));
        let listed =
            |key: &str| o.with_now(|now| option(key).place().is_some_and(|p| now.listed(p)));
        assert!(!listed("upscaler_mode") && !listed("scaling_mode"));
    }

    #[test]
    fn the_console_s_defaults_are_the_ones_shown() {
        let s = option("local_shadow_quality");
        let (x, on_s) = (read(""), read("console = series s\n"));
        assert_ne!(x.said(s, None), on_s.said(s, None));
        assert!(!on_s.changed(s));
    }

    #[test]
    fn the_output_is_ultrawide_by_the_size_chosen() {
        assert!(read("resolution = 3440x1440\n").ultrawide);
        assert!(!read("resolution = 3840x2160\n").ultrawide);
    }

    #[test]
    fn safe_mode_holds_what_it_turns_off() {
        let o = read("safe_mode = on\nupscaler = dlss\n");
        assert_eq!(o.held(option("reflex")), Some(Held::SafeMode));
        assert_eq!(o.held(option("motion_blur")), None);
    }

    #[test]
    fn a_choice_without_its_files_says_so_and_what_runs_instead() {
        let here = Here {
            dlss: Some(Lack::Files),
            ray_reconstruction: Some(Lack::Files),
            ..Here::default()
        };
        let text = "upscaler = dlss\nray_reconstruction = on\nsharpener = nis\n";
        let (o, whole) = (with(text, here), read(text));
        let s = option("upscaler");
        let dlss = s.choices.iter().position(|c| c.text == "dlss");
        assert!(o.why(s, dlss).is_some() && whole.why(s, dlss).is_none());
        assert!(o.told_apart(s).is_some_and(|(_, files)| files));
        assert_eq!(whole.told_apart(s), None);
        assert_eq!(o.chosen(s), "dlss", "the choice stays");
        let listed =
            |key: &str| o.with_now(|now| option(key).place().is_some_and(|p| now.listed(p)));
        assert!(listed("upscaler_mode"), "FSR's too");
        assert!(!listed("ray_reconstruction") && !listed("sr_model"));
        // What is held over the file is not the player's to act on.
        let safe = with(&format!("safe_mode = on\n{text}"), here);
        assert_eq!(safe.told_apart(s), None);
    }

    /// What the launcher installs for each vendor is what the layer looks for as it says why one of
    /// its runtimes is not there (`Folder::lack`).
    #[test]
    fn the_launcher_and_the_layer_ask_for_the_same_files() {
        for c in &components::ALL {
            let names: Vec<&str> = c.files.iter().map(|f| f.name).collect();
            assert_eq!(names, c.folder.files(), "{}", c.label);
        }
    }

    #[test]
    fn a_preset_is_in_use_whether_or_not_its_upscaler_can_run() {
        let mut o = read("");
        for (s, to) in Preset::Ps5Pro.choices(Some("dlss")) {
            let text = to.map_or("default", |i| s.choices[i].text);
            o.file.set(s.key, text, s.place().unwrap().section.page);
        }
        let here = Here {
            dlss: Some(Lack::Files),
            ..Here::default()
        };
        assert_eq!(with(&o.file.text(), here).preset(), Some(Preset::Ps5Pro));
    }

    #[test]
    fn the_player_s_own_choices_are_kept_as_written_and_brought_back() {
        let mine = "[game]\nconsole = series s\n[display]\nupscaler = sometimes\n\
                    [shadows]\nrt_local_shadows = high\n[picture]\nmotion_blur = off\n";
        let mut o = read(mine);
        assert_eq!(o.preset(), None);
        let kept = own_choices(&o.file);
        assert!(kept.strays().next().is_none());
        assert!(kept.entries().all(|e| e.key != "motion_blur"));
        for (s, to) in Preset::Ps5Pro.choices(Some("dlss")) {
            let text = to.map_or("default", |i| s.choices[i].text);
            o.file.set(s.key, text, s.place().unwrap().section.page);
        }
        o.file
            .set("motion_blur", "on", tempo_game::settings::Page::Picture);
        assert_eq!(read(&o.file.text()).preset(), Some(Preset::Ps5Pro));
        put_own(&mut o.file, &file::File::parse(&kept.text()));
        let back = read(&o.file.text());
        assert_eq!(back.console, Console::SeriesS);
        assert_eq!(
            back.current(option("upscaler")),
            Err("sometimes".to_owned())
        );
        assert_eq!(back.chosen(option("rt_local_shadows")), "high");
        assert_eq!(
            back.current(option("global_illumination_quality")),
            Ok(None)
        );
        // What no preset goes by stays as it was chosen since.
        assert_eq!(back.chosen(option("motion_blur")), "on");
    }

    #[test]
    fn the_display_s_own_value_is_the_first_of_a_list() {
        assert_eq!(stops(option("resolution"))[0], None);
        assert!(stops(option("language"))[0].is_some());
        // A slider has only its numbers.
        assert!(stops(option("hdr_peak")).iter().all(Option::is_some));
    }
}
