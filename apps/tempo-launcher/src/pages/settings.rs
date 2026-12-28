//! Settings: every option of the title's settings file and of tempo's own, by page
//! (`tempo_game::settings::Page`), as the menu over the game (F10) has them. The pages stand at
//! the left, under a search over all of them, with how many of each one's options are away from
//! their default, and the preset in use (`super::presets`); the options of the one shown in the middle, each with its control
//! (`super::options`); and at the right what the option under the pointer does, what it is at
//! by default and when a change takes effect.
//!
//! An option of another one's choice comes with that choice and goes with it, set in under it.
//! The further options of a page come when they are asked for, or changed. An upscaler that cannot
//! run here is the one kind of choice that is shown and cannot be pressed
//! (`tempo_game::settings::Here`); where it was chosen all the same, what the game runs with is
//! said under the option.
//!
//! Two more lists stand under the pages: what this computer speaks for beside what is chosen
//! (`tempo_game::settings::advice`), each with why and a button that takes it, and every option
//! away from its default.

use eframe::egui;
use egui::{Align2, FontId, Rect, RichText, Stroke, pos2, vec2};
use tempo_game::settings::advice::{Advice, advice};
use tempo_game::settings::{Page, Placed, Setting, When, laid_out, placed};
use tempo_theme::text::{tr, tr_or, trf};
use tempo_theme::{colour, controls, semibold};

use super::options::{self, Held, Look, Options, PAD, Pick};
use super::{link, presets, prose, text_width};
use crate::App;

/// What the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Page(Page),
    /// The options this computer speaks for another choice of.
    ThisPc,
    /// Every option away from its default, under its page's name.
    Changed,
}

/// What the page keeps between frames.
pub struct SettingsPage {
    view: View,
    /// What is searched for: while there is any, the list is what was found.
    search: String,
    /// The pages whose further options were asked for.
    more: Vec<Page>,
    /// The option spoken of at the right, by its key.
    at: Option<&'static str>,
    /// The way to the components was pressed.
    to_components: bool,
    /// Counts the lists shown: the rows of a list just opened stand there at once, and the ones
    /// that come and go in it move.
    visit: u32,
    /// Everything's reset was asked for once.
    asked: bool,
}

impl Default for SettingsPage {
    fn default() -> SettingsPage {
        SettingsPage {
            view: View::Page(Page::Display),
            search: String::new(),
            more: Vec::new(),
            at: None,
            to_components: false,
            visit: 0,
            asked: false,
        }
    }
}

impl SettingsPage {
    fn turn(&mut self, to: View) {
        self.search.clear();
        self.view = to;
        self.at = None;
        self.visit += 1;
    }
}

/// Shows the Settings page at the options away from their default.
pub fn open_changed(app: &mut App) {
    app.page = crate::Page::Settings;
    app.settings.turn(View::Changed);
}

/// The columns at the sides, and how long a row takes to come or go, in seconds.
const PAGES: f32 = 216.0;
const INFO: f32 = 270.0;
const COMES: f32 = 0.18;
/// A page's place in the column of them.
const ITEM: f32 = 36.0;
/// A heading, the room over it, and the room in place of one.
const HEADING: f32 = 26.0;
const OVER_HEADING: f32 = 18.0;
const GAP: f32 = 14.0;

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let all = ui.max_rect();
    let Some(mut o) = Options::read(app) else {
        let inner = all.shrink2(vec2(super::SIDE, 24.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            super::title(ui, tr("common.settings"), "");
            ui.label(tr("common.choose_the_game_on_the_play"));
            ui.add_space(8.0);
            if link(ui, tr("common.play"), 15.0).clicked() {
                app.page = crate::Page::Play;
            }
        });
        return;
    };
    let info = all.with_min_x(all.right() - INFO);
    ui.painter().rect_filled(info, 0.0, colour::PANEL);
    ui.painter().vline(
        info.left(),
        info.y_range(),
        Stroke::new(1.0_f32, colour::LINE),
    );
    let column = Rect::from_min_max(all.min, pos2(all.left() + PAGES, all.bottom()));
    let list = Rect::from_min_max(column.right_top(), info.left_bottom());
    let mut changes: Vec<(&'static Setting, Pick)> = Vec::new();
    // Each in a part of the window of its own.
    let mut part = |place: Rect, name: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
        let part = egui::UiBuilder::new().max_rect(place).id_salt(name);
        ui.scope_builder(part, |ui| {
            ui.set_clip_rect(place.intersect(ui.clip_rect()));
            add(ui);
        });
    };
    let mut preset = None;
    part(column, "pages", &mut |ui| preset = pages(app, ui, &o));
    part(list, "options", &mut |ui| {
        changes.extend(options_shown(app, ui, &o));
    });
    part(info.shrink2(vec2(22.0, 22.0)), "info", &mut |ui| {
        changes.extend(about(app, ui, &o));
    });
    if std::mem::take(&mut app.settings.to_components) {
        app.open_system(super::system::Tab::Components);
    }
    let ctx = ui.ctx().clone();
    if !changes.is_empty() {
        o.set(app, &ctx, changes);
    }
    presets::settle(app, &ctx, &mut o, preset);
}

/// What this computer speaks for beside what is chosen, but of an option something holds over
/// the file; `None` while the computer is being looked at, `Err` with why it could not be.
fn advised(app: &App, o: &Options) -> Option<Result<Vec<Advice>, String>> {
    let system = match app.system.as_ref()?.get()? {
        Ok(system) => system,
        Err(why) => return Some(Err(why.clone())),
    };
    let machine = system.machine(o.output);
    let mut all = o.with_now(|now| advice(now, &machine, None));
    all.retain(|a| o.held(a.placed.setting).is_none());
    Some(Ok(all))
}

/// The pages, under the field that searches them all and the one of the presets; the preset
/// chosen.
fn pages(app: &mut App, ui: &mut egui::Ui, o: &Options) -> Option<presets::Pick> {
    let advised = advised(app, o).and_then(Result::ok).map_or(0, |a| a.len());
    let inner = ui
        .max_rect()
        .with_min_x(ui.max_rect().left() + 16.0)
        .with_min_y(ui.max_rect().top() + 20.0);
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    let ui = &mut ui;
    ui.spacing_mut().item_spacing.y = 2.0;
    let page = &mut app.settings;
    let field = egui::TextEdit::singleline(&mut page.search)
        .hint_text(RichText::new(tr("launcher.settings.search")).color(colour::DIM))
        .font(FontId::proportional(15.0))
        .background_color(colour::PANEL)
        .margin(egui::Margin::symmetric(12, 8))
        .desired_width(f32::INFINITY);
    let field = ui.add(field);
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
        field.request_focus();
    }
    if field.changed() {
        page.at = None;
        page.visit += 1;
    }
    ui.add_space(8.0);
    let preset = presets::field(app, ui, o);
    ui.add_space(10.0);
    let page = &mut app.settings;
    let searching = !page.search.trim().is_empty();
    let mut turned = None;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            let mut item = |ui: &mut egui::Ui, view: View, name: &str, changed: usize| {
                let shown = !searching && page.view == view;
                if listed(ui, name, shown, changed) {
                    turned = Some(view);
                }
            };
            let counts: Vec<usize> =
                o.with_now(|now| Page::ALL.iter().map(|&p| now.changed_on(p)).collect());
            for (&p, &changed) in Page::ALL.iter().zip(&counts) {
                item(ui, View::Page(p), p.name_in(tr_or), changed);
            }
            let (line, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 15.0), egui::Sense::hover());
            ui.painter().hline(
                line.left() + 12.0..=line.right() - 12.0,
                line.center().y,
                Stroke::new(1.0_f32, colour::LINE),
            );
            item(ui, View::ThisPc, tr("common.for_this_pc"), advised);
            let all = counts.iter().sum();
            item(ui, View::Changed, tr("common.changed"), all);
        });
    if let Some(view) = turned {
        page.turn(view);
    }
    preset
}

/// A page in the column of them, with how many of its options are changed. True when pressed.
fn listed(ui: &mut egui::Ui, name: &str, shown: bool, changed: usize) -> bool {
    let (place, item) =
        ui.allocate_exact_size(vec2(ui.available_width(), ITEM), egui::Sense::click());
    item.widget_info(|| {
        let kind = egui::WidgetType::SelectableLabel;
        egui::WidgetInfo::selected(kind, ui.is_enabled(), shown, name)
    });
    let painter = ui.painter();
    if shown {
        painter.rect_filled(place, 4.0, colour::RAISED);
    }
    if item.has_focus() {
        let line = Stroke::new(2.0_f32, colour::IVORY);
        painter.rect_stroke(place, 4.0, line, egui::StrokeKind::Inside);
    }
    let mut room = place.width() - 24.0;
    if changed > 0 {
        let count = painter.text(
            pos2(place.right() - 12.0, place.center().y),
            Align2::RIGHT_CENTER,
            changed.to_string(),
            FontId::monospace(14.0),
            colour::AMBER,
        );
        room -= count.width() + 10.0;
    }
    let (font, ink) = match shown {
        true => (semibold(15.0), colour::IVORY),
        false if item.hovered() => (FontId::proportional(15.0), colour::IVORY),
        false => (FontId::proportional(15.0), colour::DIM),
    };
    let name = controls::cut(painter, name, font, ink, room);
    let at = pos2(place.left() + 12.0, place.center().y - name.size().y / 2.0);
    painter.galley(at, name, ink);
    if item.hovered() && !shown {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    item.clicked()
}

/// The options the list has: those of the page shown, those found, those this computer speaks
/// for, or those changed; and the values chosen.
fn options_shown(app: &mut App, ui: &mut egui::Ui, o: &Options) -> Vec<(&'static Setting, Pick)> {
    let running = app.game.running();
    let advised = match app.settings.view {
        View::ThisPc => advised(app, o),
        _ => None,
    };
    let page = &mut app.settings;
    let search = page.search.trim().to_lowercase();
    let mut chosen = Vec::new();
    let list = match page.view {
        _ if !search.is_empty() => "found",
        View::Page(page) => page.section(),
        View::ThisPc => "advised",
        View::Changed => "changed",
    };
    egui::ScrollArea::vertical()
        .id_salt(list)
        .auto_shrink(false)
        .show(ui, |ui| {
            let inner = egui::Margin {
                left: 18,
                right: 14,
                top: 20,
                bottom: 20,
            };
            egui::Frame::new().inner_margin(inner).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if running {
                    let said = tr("launcher.settings.the_game_is_running_what_changes");
                    ui.horizontal(|ui| {
                        ui.add_space(PAD);
                        prose(ui, said, 14.5, colour::DIM);
                    });
                    ui.add_space(14.0);
                }
                let one = match page.view {
                    View::ThisPc if search.is_empty() => {
                        chosen = this_pc(page, ui, o, advised);
                        None
                    }
                    _ if !search.is_empty() => {
                        let found = |p: &&'static Placed| matches(p, &search);
                        let rows = o.with_now(|now| {
                            let rows = placed().iter().filter(|p| now.listed(p));
                            rows.filter(found).collect()
                        });
                        by_page(page, ui, o, rows, tr("launcher.settings.nothing_found"))
                    }
                    View::Page(shown) => of_page(page, ui, o, shown),
                    View::ThisPc | View::Changed => {
                        let rows = o.with_now(|now| now.all_changed());
                        by_page(
                            page,
                            ui,
                            o,
                            rows,
                            tr("common.every_option_is_at_its_default"),
                        )
                    }
                };
                chosen.extend(one);
            });
        });
    chosen
}

/// What this computer speaks for, each with why and a button that takes it, and one that takes
/// them all; the values taken.
fn this_pc(
    page: &mut SettingsPage,
    ui: &mut egui::Ui,
    o: &Options,
    advised: Option<Result<Vec<Advice>, String>>,
) -> Vec<(&'static Setting, Pick)> {
    let mut taken = Vec::new();
    let said = |ui: &mut egui::Ui, text: &str, ink| {
        let inner = egui::Margin::symmetric(PAD as i8, 0);
        egui::Frame::new()
            .inner_margin(inner)
            .show(ui, |ui| prose(ui, text, 14.5, ink));
    };
    let all = match advised {
        None => {
            said(ui, tr("common.looking_at_this_pc"), colour::DIM);
            return taken;
        }
        Some(Err(why)) => {
            said(ui, &trf("common.not_checked", &[&why]), colour::ERROR);
            return taken;
        }
        Some(Ok(all)) => all,
    };
    if all.is_empty() {
        said(ui, tr("common.nothing_to_suggest"), colour::TEXT);
    } else {
        said(ui, tr("advice.about"), colour::DIM);
        ui.add_space(GAP);
    }
    for (i, a) in all.iter().enumerate() {
        // (said once where the one before has it too)
        let why = i == 0 || all[i - 1].why != a.why;
        if suggestion(page, ui, o, a, why) {
            taken.push((a.placed.setting, Some(a.to)));
        }
    }
    ui.add_space(GAP);
    if all.len() > 1 {
        ui.horizontal(|ui| {
            ui.add_space(PAD);
            if ui.button(tr("advice.use_all")).clicked() {
                taken.extend(all.iter().map(|a| (a.placed.setting, Some(a.to))));
            }
        });
        ui.add_space(GAP);
    }
    said(ui, tr("advice.in_the_game"), colour::DIM);
    taken
}

/// One option this computer speaks for: its name and what it is at, with `why` the reason, and
/// the button that takes the other choice. True when pressed.
fn suggestion(
    page: &mut SettingsPage,
    ui: &mut egui::Ui,
    o: &Options,
    a: &Advice,
    why: bool,
) -> bool {
    let s = a.placed.setting;
    let text = match s.choices[a.to].text {
        "on" => tr("advice.turn_on").to_owned(),
        _ => trf("advice.use", &[&o.said(s, Some(a.to))]),
    };
    let ground = match page.at == Some(s.key) {
        true => colour::RAISED,
        false => egui::Color32::TRANSPARENT,
    };
    let frame = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(PAD as i8, 12))
        .corner_radius(4.0)
        .fill(ground);
    let shown = frame.show(ui, |ui| {
        let whole = ui.available_width();
        let button = super::button_width(ui, &text).ceil();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let words = whole - button - 24.0;
            ui.allocate_ui_with_layout(
                vec2(words, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(words);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let now = match o.current(s) {
                        Ok(pick) => o.said(s, pick),
                        Err(text) => text,
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let name = RichText::new(s.label_in(tr_or));
                        ui.label(name.font(semibold(15.0)).color(colour::IVORY));
                        let now = RichText::new(trf("advice.now", &[&now]));
                        ui.label(now.size(14.5).color(colour::DIM));
                    });
                    if !why {
                        return;
                    }
                    let figures: Vec<&dyn std::fmt::Display> = a
                        .figures
                        .iter()
                        .map(|f| f as &dyn std::fmt::Display)
                        .collect();
                    prose(ui, &trf(a.why, &figures), 14.5, colour::TEXT);
                },
            );
            ui.add_space(24.0);
            ui.button(text)
        })
        .inner
    });
    let button = shown.inner;
    if ui.rect_contains_pointer(shown.response.rect) || button.has_focus() {
        page.at = Some(s.key);
    }
    button.clicked()
}

/// Whether the option `p` is one searched for: by its name, its heading or its page's, what it
/// does, or its key in the file. `search` is in lower case.
fn matches(p: &Placed, search: &str) -> bool {
    let s = p.setting;
    let words = [
        s.label_in(tr_or),
        p.section.title_in(tr_or),
        p.section.page.name_in(tr_or),
        s.about_in(tr_or),
        s.key,
    ];
    words.iter().any(|w| w.to_lowercase().contains(search))
}

/// A heading over options, `part` of it there.
fn heading(ui: &mut egui::Ui, title: &str, first: bool, part: f32) {
    if !first {
        ui.add_space(OVER_HEADING * part);
    }
    let (place, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), HEADING * part),
        egui::Sense::hover(),
    );
    ui.painter().with_clip_rect(place.expand(2.0)).text(
        pos2(place.left() + PAD, place.top()),
        Align2::LEFT_TOP,
        title,
        semibold(15.0),
        colour::IVORY.gamma_multiply(part),
    );
}

/// One row, and what was done to it.
fn one(
    page: &mut SettingsPage,
    ui: &mut egui::Ui,
    o: &Options,
    p: &'static Placed,
    child: bool,
    part: f32,
) -> Option<(&'static Setting, Pick)> {
    let look = Look {
        child,
        at: page.at == Some(p.setting.key),
        lit: true,
        part,
    };
    let did = options::row(ui, o, p, look);
    if did.visited {
        page.at = Some(p.setting.key);
    }
    if part == 1.0
        && let Some((said, files)) = o.told_apart(p.setting)
        && told_apart(ui, &said, files, child)
    {
        page.to_components = true;
    }
    did.to.map(|to| (p.setting, to))
}

/// Under an option's row, that what is chosen is not what the game runs with; `files` are all it
/// lacks, and the way to them stands there. True when that is pressed.
fn told_apart(ui: &mut egui::Ui, said: &str, files: bool, child: bool) -> bool {
    let left = if child { 2.0 * PAD } else { PAD };
    let around = egui::Margin {
        left: left as i8,
        right: PAD as i8,
        top: 2,
        bottom: 10,
    };
    let inner = egui::Margin::symmetric(14, 10);
    egui::Frame::new()
        .outer_margin(around)
        .show(ui, |ui| {
            let shown = egui::Frame::new()
                .fill(colour::PANEL)
                .inner_margin(inner)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 6.0;
                    prose(ui, said, 14.5, colour::AMBER);
                    files && link(ui, tr("launcher.system.components"), 14.5).clicked()
                });
            let place = shown.response.rect;
            let bar = place.with_max_x(place.left() + 3.0);
            ui.painter().rect_filled(bar, 0.0, colour::AMBER);
            shown.inner
        })
        .inner
}

/// The options of `shown` under their headings, one named as its only option left out; then the
/// way to its further options.
fn of_page(
    page: &mut SettingsPage,
    ui: &mut egui::Ui,
    o: &Options,
    shown: Page,
) -> Option<(&'static Setting, Pick)> {
    let all = page.more.contains(&shown);
    let mut chosen = None;
    // Each row and how much of it is there: one that comes or goes takes a moment to.
    let (there, further) = o.with_now(|now| (now.page(shown, all), now.further(shown)));
    let rows: Vec<(&'static Placed, f32)> = laid_out(shown)
        .map(|p| {
            let listed = there.iter().any(|t| t.setting.key == p.setting.key);
            let id = egui::Id::new(("comes", p.setting.key, page.visit));
            (p, ui.ctx().animate_bool_with_time(id, listed, COMES))
        })
        .filter(|(_, part)| *part > 0.0)
        .collect();
    let mut under = "";
    for (i, &(p, part)) in rows.iter().enumerate() {
        if p.section.id != under {
            under = p.section.id;
            let title = p.section.title_in(tr_or);
            let most = |most: f32, (q, part): &(&Placed, f32)| {
                if q.section.id == under {
                    most.max(*part)
                } else {
                    most
                }
            };
            let part = rows.iter().fold(0.0, most);
            if title != p.setting.label_in(tr_or) {
                heading(ui, title, i == 0, part);
            } else if i > 0 {
                ui.add_space(GAP * part);
            }
        }
        chosen = one(page, ui, o, p, p.child, part).or(chosen);
    }
    if further > 0 {
        ui.add_space(GAP);
        if more(ui, further, all) {
            if all {
                page.more.retain(|p| *p != shown);
            } else {
                page.more.push(shown);
            }
        }
    }
    if shown == Page::Controls {
        keys(ui);
    }
    chosen
}

/// `rows` under their pages' names; `none` where there are none.
fn by_page(
    page: &mut SettingsPage,
    ui: &mut egui::Ui,
    o: &Options,
    rows: Vec<&'static Placed>,
    none: &str,
) -> Option<(&'static Setting, Pick)> {
    let mut chosen = None;
    if rows.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(PAD);
            ui.label(RichText::new(none).color(colour::TEXT));
        });
    }
    let mut under = None;
    for p in rows {
        let of = p.section.page;
        if under != Some(of) {
            heading(ui, of.name_in(tr_or), under.is_none(), 1.0);
            under = Some(of);
        }
        chosen = one(page, ui, o, p, false, 1.0).or(chosen);
    }
    chosen
}

/// The line that shows a page's further options, or puts them away. True when pressed.
fn more(ui: &mut egui::Ui, count: usize, open: bool) -> bool {
    let text = if open {
        tr("common.fewer_options").to_owned()
    } else {
        trf("common.more_options", &[&count])
    };
    row_link(ui, &text, open)
}

/// A line that leads on, a chevron before it. True when pressed.
pub fn row_link(ui: &mut egui::Ui, text: &str, open: bool) -> bool {
    let wide = text_width(ui, text, FontId::proportional(15.0)) + 2.0 * PAD + 16.0;
    let size = vec2(wide.min(ui.available_width()), 40.0);
    let (place, line) = ui.allocate_exact_size(size, egui::Sense::click());
    line.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), text));
    let ink = if line.hovered() || line.has_focus() {
        colour::IVORY
    } else {
        colour::DIM
    };
    let d = if open { vec2(0.0, 1.0) } else { vec2(1.0, 0.0) };
    let middle = place.center().y;
    controls::chevron(ui.painter(), pos2(place.left() + PAD + 4.0, middle), d, ink);
    let font = FontId::proportional(15.0);
    let words = controls::cut(ui.painter(), text, font, ink, size.x - 2.0 * PAD - 14.0);
    let at = pos2(place.left() + PAD + 16.0, middle - words.size().y / 2.0);
    ui.painter().galley(at, words, ink);
    if line.has_focus() {
        let around = Stroke::new(2.0_f32, colour::IVORY);
        ui.painter()
            .rect_stroke(place, 4.0, around, egui::StrokeKind::Inside);
    }
    if line.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    line.clicked()
}

/// The keys the layer takes in the game, on the Controls page.
fn keys(ui: &mut egui::Ui) {
    let keys: [(&str, &str); 5] = [
        (
            "F10",
            tr("launcher.settings.the_settings_menu_over_the_game"),
        ),
        ("F9", tr("launcher.settings.the_performance_overlay")),
        ("F7", tr("launcher.settings.first_person_view")),
        ("F2", tr("launcher.settings.lets_the_mouse_cursor_go_a")),
        (
            "Alt+Enter",
            tr("launcher.settings.window_or_borderless_over_the_whole"),
        ),
    ];
    heading(ui, tr("launcher.settings.keys_in_the_game"), false, 1.0);
    ui.add_space(4.0);
    for (key, does) in keys {
        ui.horizontal_top(|ui| {
            ui.add_space(PAD);
            let (place, _) = ui.allocate_exact_size(vec2(86.0, 20.0), egui::Sense::hover());
            ui.painter().text(
                place.left_center(),
                Align2::LEFT_CENTER,
                key,
                semibold(14.0),
                colour::IVORY,
            );
            prose(ui, does, 14.5, colour::TEXT);
        });
        ui.add_space(6.0);
    }
}

/// What the option under the pointer does, its default and when a change takes effect, and at
/// the foot what puts options back; the changes asked for.
fn about(app: &mut App, ui: &mut egui::Ui, o: &Options) -> Vec<(&'static Setting, Pick)> {
    let whole = ui.max_rect();
    let mut changes = Vec::new();
    let foot = whole.with_min_y(whole.bottom() - 110.0);
    let body = whole.with_max_y(foot.top() - 8.0);
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        egui::ScrollArea::vertical()
            .id_salt(("about", app.settings.at))
            .auto_shrink(false)
            .show(ui, |ui| changes.extend(of_the_option(app, ui, o)));
    });
    ui.painter().hline(
        foot.x_range(),
        foot.top(),
        Stroke::new(1.0_f32, colour::LINE),
    );
    let foot = foot.with_min_y(foot.top() + 16.0);
    ui.scope_builder(egui::UiBuilder::new().max_rect(foot), |ui| {
        ui.spacing_mut().item_spacing.y = 9.0;
        let page = &mut app.settings;
        let back = |p: &&'static Placed| (p.setting, None);
        if let View::Page(shown) = page.view
            && page.search.trim().is_empty()
            && link(ui, tr("launcher.settings.reset_this_page"), 14.5).clicked()
        {
            changes.extend(laid_out(shown).collect::<Vec<_>>().iter().map(back));
        }
        let all = if page.asked {
            tr("launcher.settings.reset_everything_click_again")
        } else {
            tr("launcher.settings.reset_everything")
        };
        let all = link(ui, all, 14.5);
        if all.clicked() {
            if page.asked {
                changes.extend(placed().iter().collect::<Vec<_>>().iter().map(back));
            }
            page.asked = !page.asked;
        } else if page.asked && all.clicked_elsewhere() {
            page.asked = false;
        }
        if link(ui, tr("launcher.settings.open_the_settings_folder"), 14.5)
            .on_hover_text(o.path().display().to_string())
            .clicked()
            && let Some(folder) = o.path().parent()
        {
            let _ = std::fs::create_dir_all(folder);
            crate::open_folder(folder);
        }
    });
    changes
}

/// What the option under the pointer does, how it stands and why some of its choices cannot be
/// chosen; the changes asked for.
fn of_the_option(app: &mut App, ui: &mut egui::Ui, o: &Options) -> Vec<(&'static Setting, Pick)> {
    let mut changes = Vec::new();
    ui.spacing_mut().item_spacing.y = 10.0;
    match app.settings.at.map(options::option) {
        Some(s) => {
            let name = RichText::new(s.label_in(tr_or))
                .font(tempo_theme::bold(18.0))
                .color(colour::IVORY);
            ui.add(egui::Label::new(name).wrap());
            prose(ui, s.about_in(tr_or), 14.5, colour::TEXT);
            ui.add_space(2.0);
            facts(ui, o, s);
            match o.held(s) {
                Some(Held::SafeMode) => {
                    let said = tr("launcher.settings.safe_mode_keeps_it_off");
                    prose(ui, said, 14.5, colour::TEXT);
                }
                Some(Held::Environment(_)) => {
                    let said = tr("launcher.settings.the_launchers_environment_sets_this_the");
                    prose(ui, said, 14.5, colour::ERROR);
                }
                None if o.changed(s) => {
                    if link(ui, tr("launcher.settings.back_to_the_default"), 14.5).clicked() {
                        changes.push((s, None));
                    }
                }
                None => {}
            }
            let (whys, files) = o.whys(s);
            for why in &whys {
                prose(ui, why, 14.5, colour::TEXT);
            }
            // (what is told under the option has the way there already)
            let files = files && !o.told_apart(s).is_some_and(|(_, files)| files);
            if files && link(ui, tr("launcher.system.components"), 14.5).clicked() {
                app.settings.to_components = true;
            }
        }
        None => {
            let said = tr("launcher.settings.point_at_an_option_to_see");
            prose(ui, said, 14.5, colour::DIM);
        }
    }
    changes
}

/// An option's default, and when a change made here takes effect.
fn facts(ui: &mut egui::Ui, o: &Options, s: &'static Setting) {
    let when = match s.when {
        When::Start => tr("launcher.settings.at_the_next_start"),
        When::Now | When::Reset => tr("launcher.settings.at_the_next_start_or_at"),
    };
    let facts = [
        (tr("common.default"), o.said(s, None)),
        (tr("launcher.settings.takes_effect"), when.to_owned()),
    ];
    let font = egui::TextStyle::Body.resolve(ui.style());
    let wide = |label: &str| text_width(ui, label, font.clone());
    let label_width = facts
        .iter()
        .map(|(l, _)| wide(l))
        .fold(0.0, f32::max)
        .ceil();
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(14.0, 6.0);
        for (label, value) in facts {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    vec2(label_width, 18.0),
                    egui::Layout::left_to_right(egui::Align::Min),
                    |ui| {
                        ui.set_min_width(label_width);
                        ui.label(RichText::new(label).color(colour::DIM));
                    },
                );
                prose(ui, &value, 14.5, colour::IVORY);
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_option_is_found_by_its_name_its_key_and_what_it_does() {
        let found = |search: &str| -> Vec<&str> {
            let all = placed().iter().filter(|p| matches(p, search));
            all.map(|p| p.setting.key).collect()
        };
        let label = options::option("motion_blur")
            .label_in(tr_or)
            .to_lowercase();
        assert!(found(&label).contains(&"motion_blur"));
        assert!(found("rt_cache").contains(&"rt_cache_cells"));
        assert!(found("no such thing anywhere").is_empty());
        // Every option of a page is found by the page's name.
        let shadows = Page::Shadows.name_in(tr_or).to_lowercase();
        let found = found(&shadows);
        assert!(laid_out(Page::Shadows).all(|p| found.contains(&p.setting.key)));
    }
}
