//! Profiles: the players the game can see (`tempo_core::profiles`), each with its own saves,
//! kept under its XUID. The list at the left; at the right the profile chosen there, its picture
//! (its initials), its saves, and what can be done with it: made the one the game opens with,
//! renamed, removed (its saves kept, so that it can be brought back, or deleted with it), given the
//! saves of another project ([`super::import`]). Under
//! the list, where there is more than one profile, the switch that has the launcher ask who plays
//! each time Play is pressed.

use std::path::Path;

use eframe::egui;
use egui::{Color32, FontId, Rect, Response, RichText, Sense, Stroke, StrokeKind, pos2, vec2};
use tempo_core::profiles::{self, Profile, Refused};
use tempo_theme::text::{Moment, tr, trf, when};
use tempo_theme::{bold, colour, controls, semibold};

use crate::App;
use crate::pages::import::{self, Asking};
use crate::pages::{link, text_width};

/// What the right side does.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Doing {
    #[default]
    Seeing,
    Renaming,
    Making,
}

#[derive(Default)]
pub struct ProfilesPage {
    /// The profile shown at the right, by its XUID: the one in use until another is chosen.
    shown: Option<u64>,
    doing: Doing,
    /// The name being typed: a new profile's, or a new one for the profile shown.
    name: String,
    /// The field takes the keys at its next frame.
    focus: bool,
    /// Why the name typed was refused.
    refused: Option<String>,
    /// The profile asked to be removed, and whether its saves go with it.
    removing: Option<(Profile, bool)>,
    /// The question of which saves are brought into a profile, while it is open.
    pub importing: Option<Asking>,
}

impl ProfilesPage {
    /// Shows the profile `xuid`.
    pub fn show(&mut self, xuid: u64) {
        self.shown = Some(xuid);
        self.doing = Doing::Seeing;
    }
}

#[cfg(test)]
impl ProfilesPage {
    /// The page showing the profile `shown` (tests' pictures).
    pub fn at(shown: u64) -> ProfilesPage {
        ProfilesPage {
            shown: Some(shown),
            ..Default::default()
        }
    }

    /// The page renaming the profile `shown` to `name`, refused for `refused`.
    pub fn renaming(shown: u64, name: &str, refused: Option<String>) -> ProfilesPage {
        ProfilesPage {
            shown: Some(shown),
            doing: Doing::Renaming,
            name: name.to_owned(),
            refused,
            ..Default::default()
        }
    }

    /// The page making a profile named `name`, refused for `refused`.
    pub fn making(name: &str, refused: Option<String>) -> ProfilesPage {
        ProfilesPage {
            doing: Doing::Making,
            name: name.to_owned(),
            refused,
            ..Default::default()
        }
    }

    /// The page asking whether `p` is removed, its saves going with it for `delete`.
    pub fn removing(p: Profile, delete: bool) -> ProfilesPage {
        ProfilesPage {
            shown: Some(p.xuid),
            removing: Some((p, delete)),
            ..Default::default()
        }
    }
}

/// The list's width, and a row's height in it.
const LIST: f32 = 312.0;
const ROW: f32 = 56.0;
/// The picture at the right, and the room after it.
const PICTURE: f32 = 96.0;
const PICTURE_GAP: f32 = 22.0;
/// Around the right side.
const PAD: f32 = 32.0;
/// The facts' first column.
const FACT: f32 = 130.0;
/// Work Sans stands this much of its size above its baseline: texts of two sizes on one line.
const ASCENT: f32 = 0.93;

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let Ok(data) = app.data.clone() else { return };
    let all = ui.max_rect();
    let left = all.with_max_x(all.left() + LIST);
    let right = all.with_min_x(left.right());
    ui.painter().vline(
        left.right() - 0.5,
        all.y_range(),
        Stroke::new(1.0_f32, colour::LINE),
    );
    let mut changed = false;
    let shown = shown(app);
    let builder = egui::UiBuilder::new()
        .max_rect(left)
        .id_salt("profiles list");
    ui.scope_builder(builder, |ui| column(app, ui, &data, shown, &mut changed));
    let inner = Rect::from_min_max(right.min + vec2(PAD, PAD), right.max - vec2(PAD, 0.0));
    let builder = egui::UiBuilder::new()
        .max_rect(inner)
        .id_salt("profile shown");
    ui.scope_builder(builder, |ui| {
        ui.set_clip_rect(right.intersect(ui.clip_rect()));
        if app.profiles_page.doing == Doing::Making {
            making(app, ui, &data, &mut changed);
        } else if let Some(p) = app.profiles.iter().find(|p| p.xuid == shown).cloned() {
            profile(app, ui, &data, &p, &mut changed);
        }
    });
    if let Some((p, delete)) = app.profiles_page.removing.clone() {
        remove(app, ui.ctx(), &data, &p, delete, &mut changed);
    }
    import::over(app, ui.ctx());
    if changed {
        app.reload_profiles();
    }
}

/// The XUID of the profile shown at the right: the one chosen in the list while it is there, else
/// the one in use.
fn shown(app: &App) -> u64 {
    app.profiles_page
        .shown
        .filter(|x| app.profiles.iter().any(|p| p.xuid == *x))
        .unwrap_or(app.in_use)
}

/// When the profile `xuid` last saved, in the player's words; nothing where no game is chosen.
pub fn saved(app: &App, xuid: u64, now: Option<Moment>) -> String {
    let Some(saves) = app.saves_of(xuid) else {
        return String::new();
    };
    match (saves.last.and_then(Moment::local), now) {
        (Some(last), Some(now)) => trf("common.last_save", &[&when(last, now)]),
        _ => tr("common.no_saves_yet").to_owned(),
    }
}

/// Why a name was refused, in the player's words.
pub fn refusal(e: &anyhow::Error) -> String {
    match e.downcast_ref::<Refused>() {
        Some(Refused::Taken(name)) => trf("common.profile_name_taken", &[name]),
        Some(Refused::StartsWithDigit) => tr("common.profile_name_starts_with_a_letter").to_owned(),
        Some(Refused::Unfit) => tr("common.profile_name_rule").to_owned(),
        None => format!("{e:#}"),
    }
}

/// The list: the profiles, "New profile", those that can be brought back, and the switch at the
/// foot.
fn column(app: &mut App, ui: &mut egui::Ui, data: &Path, shown: u64, changed: &mut bool) {
    let all = ui.max_rect();
    let many = app.profiles.len() > 1;
    let foot = if many {
        ask(app, ui, data, all, changed)
    } else {
        all.bottom()
    };
    let list = Rect::from_min_max(
        all.min + vec2(12.0, 16.0),
        pos2(all.right() - 12.0, foot - 8.0),
    );
    let builder = egui::UiBuilder::new().max_rect(list);
    ui.scope_builder(builder, |ui| {
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let now = Moment::now();
                let making = app.profiles_page.doing == Doing::Making;
                for p in app.profiles.clone() {
                    let tag = (p.xuid == app.in_use && many && !app.asks)
                        .then(|| tr("launcher.profiles.in_use"));
                    let under = saved(app, p.xuid, now);
                    let on = !making && p.xuid == shown;
                    if person(ui, &p, tag, &under, on, colour::PANEL).clicked() {
                        let page = &mut app.profiles_page;
                        page.shown = Some(p.xuid);
                        page.doing = Doing::Seeing;
                        page.refused = None;
                    }
                }
                ui.add_space(2.0);
                if new_row(ui, making).clicked() {
                    let page = &mut app.profiles_page;
                    page.doing = Doing::Making;
                    page.name.clear();
                    page.focus = true;
                    page.refused = None;
                }
                for p in app.removed.clone() {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        let said = trf("launcher.profiles.bring_back", &[&p.gamertag]);
                        if link(ui, &said, 14.5).clicked() {
                            match profiles::restore(data, p.xuid) {
                                Ok(_) => {
                                    app.profiles_page.shown = Some(p.xuid);
                                    *changed = true;
                                }
                                Err(e) => app.note = Some(refusal(&e)),
                            }
                        }
                    });
                }
            });
    });
}

/// The switch that has the launcher ask who plays, at the foot of `all`; the top of its block.
fn ask(app: &mut App, ui: &mut egui::Ui, data: &Path, all: Rect, changed: &mut bool) -> f32 {
    let inner = all.shrink2(vec2(22.0, 0.0));
    let label_width = inner.width() - controls::SWITCH.x - 14.0;
    let painter = ui.painter().clone();
    let label = painter.layout(
        tr("common.ask_who_plays").to_owned(),
        FontId::proportional(15.0),
        colour::TEXT,
        label_width,
    );
    let sub = if app.asks {
        tr("common.ask_who_plays_on").to_owned()
    } else {
        trf("common.ask_who_plays_off", &[&app.player().gamertag])
    };
    let sub = painter.layout(sub, FontId::proportional(13.0), colour::DIM, inner.width());
    let top = all.bottom() - (16.0 + label.size().y + 4.0 + sub.size().y + 18.0);
    painter.hline(
        all.left() + 12.0..=all.right() - 12.0,
        top,
        Stroke::new(1.0_f32, colour::LINE),
    );
    let label_height = label.size().y;
    painter.galley(pos2(inner.left(), top + 16.0), label, colour::TEXT);
    painter.galley(
        pos2(inner.left(), top + 16.0 + label_height + 4.0),
        sub,
        colour::DIM,
    );
    let place = Rect::from_min_size(
        pos2(inner.right() - controls::SWITCH.x, top + 16.0),
        controls::SWITCH,
    );
    let rail = ui.interact(place, ui.id().with("asks"), Sense::click());
    rail.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            true,
            app.asks,
            tr("common.ask_who_plays"),
        )
    });
    controls::switch(&painter, place.right_center(), app.asks, app.asks);
    if rail.has_focus() {
        let line = Stroke::new(2.0_f32, colour::IVORY);
        painter.rect_stroke(place.expand(2.0), 13.0, line, StrokeKind::Outside);
    }
    if rail.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if rail.clicked() {
        match profiles::set_asks(data, !app.asks) {
            Ok(()) => *changed = true,
            Err(e) => app.note = Some(format!("{e:#}")),
        }
    }
    top
}

/// A profile's row in a list: its picture, its name with `tag` beside it, and `under` under it;
/// lit when `on`, `hover` under the pointer.
pub fn person(
    ui: &mut egui::Ui,
    p: &Profile,
    tag: Option<&str>,
    under: &str,
    on: bool,
    hover: Color32,
) -> Response {
    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    row.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, &p.gamertag)
    });
    let painter = ui.painter();
    let fill = if on {
        colour::RAISED
    } else if row.hovered() {
        hover
    } else {
        Color32::TRANSPARENT
    };
    painter.rect_filled(rect, 4.0, fill);
    if row.has_focus() {
        let line = Stroke::new(2.0_f32, colour::IVORY);
        painter.rect_stroke(rect, 4.0, line, StrokeKind::Inside);
    }
    let picture = Rect::from_min_size(
        pos2(rect.left() + 10.0, rect.center().y - 19.0),
        vec2(38.0, 38.0),
    );
    controls::initials(painter, picture, &profiles::initials(&p.gamertag), on);
    let left = picture.right() + 12.0;
    let room = rect.right() - 12.0 - left;
    let tag =
        tag.map(|t| painter.layout_no_wrap(t.to_owned(), FontId::proportional(13.0), colour::DIM));
    let beside = tag.as_ref().map_or(0.0, |t| t.size().x + 9.0);
    let ink = if on { colour::IVORY } else { colour::TEXT };
    let name = controls::cut(painter, &p.gamertag, semibold(16.0), ink, room - beside);
    let under = (!under.is_empty()).then(|| {
        controls::cut(
            painter,
            under,
            FontId::proportional(13.0),
            colour::DIM,
            room,
        )
    });
    let (name_wide, name_high) = (name.size().x, name.size().y);
    let top = rect.center().y - (name_high + under.as_ref().map_or(0.0, |u| u.size().y)) / 2.0;
    painter.galley(pos2(left, top), name, ink);
    if let Some(tag) = tag {
        let at = pos2(left + name_wide + 9.0, top + ASCENT * (16.0 - 13.0));
        painter.galley(at, tag, colour::DIM);
    }
    if let Some(under) = under {
        painter.galley(pos2(left, top + name_high), under, colour::DIM);
    }
    if row.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    row
}

/// The row that makes a profile, lit while one is being made.
fn new_row(ui: &mut egui::Ui, on: bool) -> Response {
    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let label = tr("common.new_profile");
    row.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, label));
    let painter = ui.painter();
    let fill = if on {
        colour::RAISED
    } else if row.hovered() {
        colour::PANEL
    } else {
        Color32::TRANSPARENT
    };
    painter.rect_filled(rect, 4.0, fill);
    if row.has_focus() {
        let line = Stroke::new(2.0_f32, colour::IVORY);
        painter.rect_stroke(rect, 4.0, line, StrokeKind::Inside);
    }
    let ink = if on || row.hovered() {
        colour::IVORY
    } else {
        colour::DIM
    };
    let picture = Rect::from_min_size(
        pos2(rect.left() + 10.0, rect.center().y - 19.0),
        vec2(38.0, 38.0),
    );
    controls::plus(painter, picture, ink);
    painter.text(
        pos2(picture.right() + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(16.0),
        ink,
    );
    if row.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    row
}

/// The profile `p` at the right: its picture, its name with the ways to rename and remove it,
/// whether the game opens with it, and its facts.
fn profile(app: &mut App, ui: &mut egui::Ui, data: &Path, p: &Profile, changed: &mut bool) {
    let all = ui.max_rect();
    let first = p.xuid == profiles::default_profile().xuid;
    let renaming = app.profiles_page.doing == Doing::Renaming;
    let painter = ui.painter().clone();
    let picture = Rect::from_min_size(all.min, vec2(PICTURE, PICTURE));
    let shown_name = match renaming && !app.profiles_page.name.trim().is_empty() {
        true => app.profiles_page.name.clone(),
        false => p.gamertag.clone(),
    };
    controls::initials(&painter, picture, &profiles::initials(&shown_name), false);
    let beside = Rect::from_min_max(pos2(picture.right() + PICTURE_GAP, all.top()), all.max);
    let bottom = if renaming {
        renaming_ui(app, ui, data, p, beside, changed)
    } else {
        seeing(app, ui, data, p, first, beside, changed)
    };
    // The facts, under the picture.
    let mut y = bottom.max(picture.bottom()) + 26.0;
    painter.hline(all.x_range(), y, Stroke::new(1.0_f32, colour::LINE));
    let fact = |y: f32, what: &str, stands: &str, ink: Color32| {
        let middle = y + 23.0;
        painter.text(
            pos2(all.left(), middle),
            egui::Align2::LEFT_CENTER,
            what,
            FontId::proportional(15.0),
            colour::DIM,
        );
        let room = all.width() - FACT - 14.0 - 160.0;
        let words = controls::cut(&painter, stands, FontId::proportional(15.0), ink, room);
        let at = pos2(all.left() + FACT + 14.0, middle - words.size().y / 2.0);
        painter.galley(at, words, ink);
    };
    fact(
        y,
        tr("launcher.profiles.image"),
        tr("launcher.profiles.initials"),
        colour::IVORY,
    );
    y += 46.0;
    let saves_said = match app.saves_of(p.xuid) {
        None => (
            tr("launcher.profiles.choose_the_game_to_see_its").to_owned(),
            colour::DIM,
            false,
        ),
        Some(s) if s.bytes == 0 && s.last.is_none() => {
            (tr("common.no_saves_yet").to_owned(), colour::IVORY, false)
        }
        Some(s) => (size_and_last(s), colour::IVORY, true),
    };
    fact(
        y,
        tr("launcher.profiles.saves"),
        &saves_said.0,
        saves_said.1,
    );
    if saves_said.2
        && let Some(title) = app.title_folder()
    {
        let folder = profiles::saves_folder(&title.join("saves"), p.xuid);
        let to = tr("common.open_its_folder");
        let wide = text_width(ui, to, FontId::proportional(15.0));
        let at = Rect::from_min_size(pos2(all.right() - wide, y + 12.0), vec2(wide + 1.0, 24.0));
        let builder = egui::UiBuilder::new().max_rect(at).id_salt("saves folder");
        let open = ui.scope_builder(builder, |ui| link(ui, to, 15.0)).inner;
        if open.on_hover_text(folder.display().to_string()).clicked() {
            crate::open_folder(&folder);
        }
    }
    y += 46.0;
    let at = Rect::from_min_max(
        pos2(all.left() + FACT + 14.0, y),
        pos2(all.right(), y + 24.0),
    );
    let builder = egui::UiBuilder::new().max_rect(at).id_salt("import saves");
    let import = tr("launcher.profiles.import_from_another");
    if ui
        .scope_builder(builder, |ui| link(ui, import, 15.0).clicked())
        .inner
    {
        app.profiles_page.importing = Some(Asking::new(app, p.clone()));
    }
}

/// How large saves are and when they were last written, in the player's words.
pub fn size_and_last(s: profiles::Saves) -> String {
    let size = megabytes(s.bytes);
    match (s.last.and_then(Moment::local), Moment::now()) {
        (Some(last), Some(now)) => trf(
            "launcher.profiles.size_and_last",
            &[&size, &when(last, now)],
        ),
        _ => size,
    }
}

/// The profile's name, the links that rename and remove it (not the first's remove), and under
/// them whether the game opens with it or the button that makes it the one it opens with, beside
/// the picture in `place`; where they end.
fn seeing(
    app: &mut App,
    ui: &mut egui::Ui,
    data: &Path,
    p: &Profile,
    first: bool,
    place: Rect,
    changed: &mut bool,
) -> f32 {
    let painter = ui.painter().clone();
    let link_font = FontId::proportional(15.0);
    let rename = tr("launcher.profiles.rename");
    let remove = tr("common.remove");
    let rename_wide = text_width(ui, rename, link_font.clone());
    let remove_wide = text_width(ui, remove, link_font);
    let links = 16.0 + rename_wide + if first { 0.0 } else { 20.0 + remove_wide };
    let name = controls::cut(
        &painter,
        &p.gamertag,
        bold(36.0),
        colour::IVORY,
        place.width() - links,
    );
    let name_high = name.size().y;
    // Under the name: whether the game opens with it, the button that makes it so, or nothing.
    let in_use = p.xuid == app.in_use;
    let under = if app.asks || (in_use && app.profiles.len() == 1) {
        0.0
    } else if in_use {
        5.0 + 22.0
    } else {
        10.0 + 38.0
    };
    let high = name_high + under;
    let top = place.top() + ((PICTURE - high) / 2.0).max(0.0);
    let name_end = place.left() + name.size().x;
    painter.galley(pos2(place.left(), top), name, colour::IVORY);
    let link_top = top + ASCENT * (36.0 - 15.0);
    let mut at = name_end + 16.0;
    let mut link_at = |ui: &mut egui::Ui, text: &str, wide: f32| {
        let rect = Rect::from_min_size(pos2(at, link_top), vec2(wide + 1.0, 24.0));
        at += wide + 20.0;
        let builder = egui::UiBuilder::new().max_rect(rect).id_salt(text);
        ui.scope_builder(builder, |ui| link(ui, text, 15.0).clicked())
            .inner
    };
    if link_at(ui, rename, rename_wide) {
        let page = &mut app.profiles_page;
        page.doing = Doing::Renaming;
        page.name = p.gamertag.clone();
        page.focus = true;
        page.refused = None;
    }
    if !first && link_at(ui, remove, remove_wide) {
        app.profiles_page.removing = Some((p.clone(), false));
    }
    let below = top + name_high;
    if under > 0.0 && in_use {
        painter.text(
            pos2(place.left(), below + 5.0),
            egui::Align2::LEFT_TOP,
            tr("launcher.profiles.the_game_starts_with_this_profile"),
            FontId::proportional(16.0),
            colour::TEXT,
        );
    } else if under > 0.0 {
        let text = tr("launcher.profiles.use_this_profile");
        let wide = text_width(ui, text, bold(15.0)) + 36.0;
        let rect = Rect::from_min_size(pos2(place.left(), below + 10.0), vec2(wide, 38.0));
        if primary(ui, rect, text).clicked() {
            match profiles::use_profile(data, p.xuid) {
                Ok(()) => *changed = true,
                Err(e) => app.note = Some(format!("{e:#}")),
            }
        }
    }
    top + high
}

/// The box a new name is typed in, the refusal under it, and Save and Cancel, beside the picture
/// in `place`; where they end.
fn renaming_ui(
    app: &mut App,
    ui: &mut egui::Ui,
    data: &Path,
    p: &Profile,
    place: Rect,
    changed: &mut bool,
) -> f32 {
    let page = &mut app.profiles_page;
    let refused = page.refused.clone();
    let high = 46.0 + refused.as_ref().map_or(0.0, |_| 22.0) + 14.0 + 36.0;
    let top = place.top() + ((PICTURE - high) / 2.0).max(0.0);
    let boxed = Rect::from_min_size(
        pos2(place.left(), top),
        vec2(place.width().min(400.0), 46.0),
    );
    let typed = name_field(
        ui,
        boxed,
        &mut page.name,
        "",
        &mut page.focus,
        refused.is_some(),
    );
    if typed.changed {
        page.refused = None;
    }
    let mut y = boxed.bottom();
    if let Some(why) = &refused {
        ui.painter().text(
            pos2(place.left(), y + 4.0),
            egui::Align2::LEFT_TOP,
            why,
            FontId::proportional(14.0),
            colour::ERROR,
        );
        y += 22.0;
    }
    y += 14.0;
    let text = tr("launcher.profiles.save");
    let wide = text_width(ui, text, bold(15.0)) + 36.0;
    let save = Rect::from_min_size(pos2(place.left(), y), vec2(wide, 36.0));
    let saved = primary(ui, save, text).clicked() || typed.entered;
    let cancel = tr("common.cancel");
    let cancel_wide = text_width(ui, cancel, FontId::proportional(15.0));
    let at = Rect::from_min_size(
        pos2(save.right() + 18.0, save.center().y - 10.0),
        vec2(cancel_wide + 1.0, 24.0),
    );
    let builder = egui::UiBuilder::new().max_rect(at).id_salt("cancel rename");
    let cancelled = ui
        .scope_builder(builder, |ui| link(ui, cancel, 15.0).clicked())
        .inner
        || typed.escaped;
    let page = &mut app.profiles_page;
    if saved {
        match profiles::rename(data, p.xuid, &page.name) {
            Ok(_) => {
                page.doing = Doing::Seeing;
                page.refused = None;
                *changed = true;
            }
            Err(e) => page.refused = Some(refusal(&e)),
        }
    } else if cancelled {
        page.doing = Doing::Seeing;
        page.refused = None;
    }
    save.bottom()
}

/// A new profile at the right: its picture with the initials of the name typed, the box it is
/// typed in with the rule (or the refusal) under it, and Create and Cancel.
fn making(app: &mut App, ui: &mut egui::Ui, data: &Path, changed: &mut bool) {
    let all = ui.max_rect();
    let suggested = profiles::suggest(data).unwrap_or_else(|_| "Player 2".to_owned());
    let page = &mut app.profiles_page;
    let picture = Rect::from_min_size(all.min, vec2(PICTURE, PICTURE));
    let shown = match page.name.trim() {
        "" => suggested.as_str(),
        typed => typed,
    };
    controls::initials(ui.painter(), picture, &profiles::initials(shown), false);
    let x = picture.right() + PICTURE_GAP;
    let top = all.top() + (PICTURE - (46.0 + 4.0 + 18.0)) / 2.0;
    let boxed = Rect::from_min_size(pos2(x, top), vec2((all.right() - x).min(400.0), 46.0));
    let refused = page.refused.clone();
    let typed = name_field(
        ui,
        boxed,
        &mut page.name,
        &suggested,
        &mut page.focus,
        refused.is_some(),
    );
    if typed.changed {
        page.refused = None;
    }
    let (said, ink) = match &refused {
        Some(why) => (why.as_str(), colour::ERROR),
        None => (tr("common.profile_name_rule"), colour::DIM),
    };
    ui.painter().text(
        pos2(x, boxed.bottom() + 4.0),
        egui::Align2::LEFT_TOP,
        said,
        FontId::proportional(14.0),
        ink,
    );
    let y = picture.bottom() + 14.0;
    let text = tr("launcher.profiles.create");
    let wide = text_width(ui, text, bold(15.0)) + 44.0;
    let create = Rect::from_min_size(pos2(x, y), vec2(wide, 44.0));
    let made = primary(ui, create, text).clicked() || typed.entered;
    let cancel = tr("common.cancel");
    let cancel_wide = text_width(ui, cancel, FontId::proportional(15.0));
    let at = Rect::from_min_size(
        pos2(create.right() + 18.0, create.center().y - 10.0),
        vec2(cancel_wide + 1.0, 24.0),
    );
    let builder = egui::UiBuilder::new().max_rect(at).id_salt("cancel new");
    let cancelled = ui
        .scope_builder(builder, |ui| link(ui, cancel, 15.0).clicked())
        .inner
        || typed.escaped;
    let page = &mut app.profiles_page;
    if made {
        let name = match page.name.trim() {
            "" => suggested,
            typed => typed.to_owned(),
        };
        match profiles::create(data, &name) {
            Ok(p) => {
                page.shown = Some(p.xuid);
                page.doing = Doing::Seeing;
                page.refused = None;
                *changed = true;
            }
            Err(e) => page.refused = Some(refusal(&e)),
        }
    } else if cancelled {
        page.doing = Doing::Seeing;
        page.refused = None;
    }
}

/// What happened in a name's box at a frame.
pub struct Typed {
    pub changed: bool,
    /// Enter was pressed in it.
    pub entered: bool,
    /// Escape was pressed.
    escaped: bool,
}

/// The box a name is typed in, across `place`: the name in large letters (`placeholder` while
/// none is typed), how many of the most it has, and the line under it (in the error's colour
/// where it was `refused`). It takes the keys where `focus` asks it to.
pub fn name_field(
    ui: &mut egui::Ui,
    place: Rect,
    name: &mut String,
    placeholder: &str,
    focus: &mut bool,
    refused: bool,
) -> Typed {
    let painter = ui.painter().clone();
    let edge = if refused {
        colour::ERROR
    } else {
        colour::LINE_STRONG
    };
    painter.rect_filled(
        Rect::from_min_max(pos2(place.left(), place.bottom() - 2.0), place.max),
        0.0,
        edge,
    );
    let count = controls::figures(
        &painter,
        &trf("common.of", &[&name.chars().count(), &profiles::NAME_MOST]),
        15.0,
        colour::DIM,
    );
    let count_at = pos2(
        place.right() - count.size().x,
        place.center().y - count.size().y / 2.0,
    );
    painter.galley(count_at, count, colour::DIM);
    let room = Rect::from_min_max(place.min, pos2(count_at.x - 12.0, place.bottom() - 2.0));
    let edit = egui::TextEdit::singleline(name)
        .font(bold(32.0))
        .text_color(colour::IVORY)
        .hint_text(
            RichText::new(placeholder)
                .font(bold(32.0))
                .color(colour::DIM),
        )
        .frame(egui::Frame::NONE)
        .margin(egui::Margin::ZERO)
        .char_limit(profiles::NAME_MOST)
        .desired_width(room.width());
    let builder = egui::UiBuilder::new()
        .max_rect(room)
        .layout(egui::Layout::left_to_right(egui::Align::Center));
    let field = ui.scope_builder(builder, |ui| ui.add(edit)).inner;
    if std::mem::take(focus) {
        field.request_focus();
    }
    Typed {
        changed: field.changed(),
        entered: field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)),
        escaped: ui.input(|i| i.key_pressed(egui::Key::Escape)),
    }
}

/// The amber button across `place`.
fn primary(ui: &mut egui::Ui, place: Rect, text: &str) -> Response {
    let button = ui.interact(place, ui.id().with(text), Sense::click());
    button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    let fill = if button.hovered() {
        colour::AMBER_LIT
    } else {
        colour::AMBER
    };
    let painter = ui.painter();
    painter.rect_filled(place, 4.0, fill);
    painter.text(
        place.center(),
        egui::Align2::CENTER_CENTER,
        text,
        bold(15.0),
        colour::GROUND,
    );
    if button.has_focus() {
        let around = Stroke::new(2.0_f32, colour::IVORY);
        painter.rect_stroke(place.expand(3.0), 6.0, around, StrokeKind::Inside);
    }
    if button.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    button
}

/// The plain button, where the cursor is: in the error's colour for what loses something.
pub fn plain(ui: &mut egui::Ui, text: &str, loses: bool) -> Response {
    let font = FontId::proportional(15.0);
    let wide = text_width(ui, text, font.clone()) + 32.0;
    let (place, button) = ui.allocate_exact_size(vec2(wide, 36.0), Sense::click());
    button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    let (ink, edge) = match (loses, button.hovered()) {
        (true, _) => (colour::ERROR, colour::ERROR),
        (false, true) => (colour::IVORY, colour::DIM),
        (false, false) => (colour::IVORY, colour::LINE_STRONG),
    };
    let painter = ui.painter();
    painter.rect(
        place,
        4.0,
        colour::RAISED,
        Stroke::new(1.0_f32, edge),
        StrokeKind::Inside,
    );
    painter.text(place.center(), egui::Align2::CENTER_CENTER, text, font, ink);
    if button.has_focus() {
        let around = Stroke::new(2.0_f32, colour::IVORY);
        painter.rect_stroke(place.expand(3.0), 6.0, around, StrokeKind::Inside);
    }
    if button.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    button
}

/// A choice of a pair, as a radio button with its title and what it does (in the error's colour,
/// chosen, where it `loses` something).
pub fn choice(ui: &mut egui::Ui, on: bool, title: &str, about: &str, loses: bool) -> Response {
    let width = ui.available_width();
    let text_wide = width - 24.0 - 16.0 - 12.0;
    let painter = ui.painter().clone();
    let title = painter.layout(title.to_owned(), semibold(15.0), colour::IVORY, text_wide);
    let ink = if on && loses {
        colour::ERROR
    } else {
        colour::DIM
    };
    let about = painter.layout(about.to_owned(), FontId::proportional(14.0), ink, text_wide);
    let high = 12.0 + title.size().y + 2.0 + about.size().y + 12.0;
    let (place, row) = ui.allocate_exact_size(vec2(width, high), Sense::click());
    row.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, title.text())
    });
    if on {
        painter.rect(
            place,
            4.0,
            colour::RAISED,
            Stroke::new(1.0_f32, colour::LINE_STRONG),
            StrokeKind::Inside,
        );
    }
    let dot = pos2(place.left() + 12.0 + 8.0, place.top() + 12.0 + 11.0);
    if on {
        painter.circle_filled(dot, 8.0, colour::IVORY);
        painter.circle_filled(dot, 3.0, colour::GROUND);
    } else {
        painter.circle(
            dot,
            7.5,
            colour::GROUND,
            Stroke::new(1.0_f32, colour::LINE_STRONG),
        );
    }
    if row.has_focus() {
        let line = Stroke::new(2.0_f32, colour::IVORY);
        painter.rect_stroke(place, 4.0, line, StrokeKind::Inside);
    }
    let left = place.left() + 12.0 + 16.0 + 12.0;
    let title_high = title.size().y;
    painter.galley(pos2(left, place.top() + 12.0), title, colour::IVORY);
    painter.galley(pos2(left, place.top() + 14.0 + title_high), about, ink);
    if row.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    row
}

/// The window's frame for a question over a page.
pub fn question_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(colour::PANEL)
        .stroke(Stroke::new(1.0_f32, colour::LINE_STRONG))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::same(24))
}

/// The veil a question puts over the page.
pub const VEIL: Color32 = Color32::from_black_alpha(158);

/// Asks before the profile `p` is removed: with saves, whether they are kept (so that it can be
/// brought back) or deleted with it (`delete`, never chosen at first).
fn remove(
    app: &mut App,
    ctx: &egui::Context,
    data: &Path,
    p: &Profile,
    delete: bool,
    changed: &mut bool,
) {
    let saves = app.saves_of(p.xuid);
    let has = saves.is_some_and(|s| s.bytes > 0 || s.last.is_some());
    let mut go = false;
    let mut cancelled = false;
    let mut chosen = delete;
    let modal = egui::Modal::new(egui::Id::new("remove profile"))
        .frame(question_frame())
        .backdrop_color(VEIL)
        .show(ctx, |ui| {
            ui.set_width(432.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            let title = trf("common.remove_ask", &[&p.gamertag]);
            ui.label(RichText::new(title).font(bold(22.0)).color(colour::IVORY));
            ui.add_space(12.0);
            match saves {
                Some(s) if has => {
                    let keep_about = trf(
                        "launcher.profiles.keep_the_saves_about",
                        &[&megabytes(s.bytes)],
                    );
                    let keep = tr("launcher.profiles.keep_the_saves");
                    if choice(ui, !chosen, keep, &keep_about, false).clicked() {
                        chosen = false;
                    }
                    let also = tr("launcher.profiles.delete_the_saves_too");
                    let lost = tr("launcher.profiles.this_cannot_be_undone");
                    if choice(ui, chosen, also, lost, true).clicked() {
                        chosen = true;
                    }
                }
                Some(_) => {
                    ui.label(RichText::new(tr("common.no_saves_yet")).size(15.0));
                }
                None => {
                    let said = tr("launcher.profiles.choose_the_game_to_see_its");
                    ui.label(RichText::new(said).size(15.0));
                }
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                let deletes = chosen && has;
                let text = if deletes {
                    tr("launcher.profiles.remove_and_delete")
                } else {
                    tr("common.remove")
                };
                go = plain(ui, text, deletes).clicked();
                cancelled = link(ui, tr("common.cancel"), 15.0).clicked();
            });
        });
    if modal.should_close() {
        cancelled = true;
    }
    if go {
        let deletes = chosen && has;
        if deletes && let Some(title) = app.title_folder() {
            let folder = profiles::saves_folder(&title.join("saves"), p.xuid);
            if let Err(e) = std::fs::remove_dir_all(&folder) {
                app.note = Some(format!("{}: {e}", folder.display()));
                app.profiles_page.removing = None;
                return;
            }
        }
        // Brought back only with its saves (or where they cannot be seen: no game chosen).
        let restorable = !deletes && (has || saves.is_none());
        if let Err(e) = profiles::remove(data, p.xuid, restorable) {
            app.note = Some(format!("{e:#}"));
        }
        let page = &mut app.profiles_page;
        page.removing = None;
        page.shown = None;
        page.doing = Doing::Seeing;
        *changed = true;
    } else if cancelled {
        app.profiles_page.removing = None;
    } else if let Some(removing) = &mut app.profiles_page.removing {
        removing.1 = chosen;
    }
}

/// `12.3 MB`, `0.4 MB`.
/// Kilobytes where megabytes would read "0.0".
fn megabytes(bytes: u64) -> String {
    match bytes as f64 / 1_048_576.0 {
        few if few < 0.1 => format!("{} KB", bytes.div_ceil(1024)),
        many => format!("{many:.1} MB"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_is_said_in_the_player_s_words() {
        // (in the language of the run: the tests share it, and none changes it)
        let taken = anyhow::Error::from(Refused::Taken("Ana".to_owned()));
        assert_eq!(refusal(&taken), trf("common.profile_name_taken", &[&"Ana"]));
        assert_eq!(megabytes(13_002_342), "12.4 MB");
        assert_eq!(megabytes(41_300), "41 KB");
    }
}
