//! Updates, a tab of the System page: whether a newer tempo is out, what is new in it, and the
//! buttons that put it in the place of this one or put the earlier one back (`crate::update`).
//! The launcher asks GitHub when it starts, unless that is turned off here, and when asked;
//! nothing is downloaded until the player clicks. Nothing changes while the game, the
//! precompile or an install runs, which use the programs.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use eframe::egui;
use egui::RichText;
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};

use crate::App;
use crate::components::{self, Install};
use crate::pages::{caption, card, dim, switch};
use crate::update::{self, Release, Version};

#[derive(Default)]
pub struct UpdatesPage {
    /// The latest release, being asked for or answered.
    latest: Option<update::Asked>,
    /// The check at the start was made, or left out as the player chose.
    started: bool,
    /// An update or a roll back under way.
    job: Option<Arc<Install>>,
    /// Why the last one did not end well.
    failed: Option<String>,
    /// The version this launcher took over from, when an update started it.
    from: Option<Version>,
    /// This tab was shown: the bar says no more that the launcher was updated.
    seen: bool,
    /// The version kept for a roll back, as last looked for.
    previous: Option<Option<Version>>,
    /// The player asked to roll back, until it is confirmed.
    asked_roll_back: bool,
}

impl UpdatesPage {
    /// The page of a launcher started with `args`: one an update started says so.
    pub fn started_with(args: impl IntoIterator<Item = String>) -> UpdatesPage {
        UpdatesPage {
            from: update::updated_from(args),
            ..Default::default()
        }
    }

    /// An update or a roll back is under way.
    pub fn running(&self) -> bool {
        self.job.is_some()
    }

    /// The latest release, where it is newer than this launcher.
    fn newer(&self) -> Option<&Release> {
        let release = self.latest.as_ref()?.get()?.as_ref().ok()?;
        (release.version > Version::current()).then_some(release)
    }
}

/// Where the programs are: the launcher's folder.
fn install(app: &App) -> PathBuf {
    app.tempo.parent().unwrap_or(Path::new(".")).to_owned()
}

/// What goes on whatever page is shown: the check when the launcher starts, and the end of an
/// update, at which the launcher now in place is started and this one closes.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    let install = install(app);
    let page = &mut app.updates;
    if !std::mem::replace(&mut page.started, true) && app.choices.check_updates {
        let ctx = ctx.clone();
        page.latest = Some(update::check(move || ctx.request_repaint()));
    }
    let Some(done) = page.job.as_ref().and_then(|job| job.outcome.get()).cloned() else {
        return;
    };
    page.job = None;
    page.previous = None;
    page.failed = match done {
        Ok(()) => match update::restart(&install, Version::current()) {
            Ok(()) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                None
            }
            Err(e) => Some(trf("launcher.updates.the_other_version_is_in_place", &[&e])),
        },
        Err(why) if why == components::CANCELLED => Some(tr(&why).to_owned()),
        Err(why) => Some(why),
    };
}

/// What the bar says of the updates, and its colour: that this launcher has just been updated,
/// until this tab is shown, or that a newer version is out.
pub fn notice(app: &App) -> Option<(String, egui::Color32)> {
    let page = &app.updates;
    if page.running() {
        return None;
    }
    if let Some(release) = page.newer() {
        let said = trf("launcher.updates.update_available", &[&release.version]);
        return Some((said, colour::OK));
    }
    let current = Version::current();
    page.from
        .filter(|from| !page.seen && *from < current)
        .map(|_| (trf("launcher.updates.updated_to", &[&current]), colour::OK))
}

/// On the Play page: how this version stands against the latest release in a headline and a
/// line, the check, and the way to this tab, where an update is asked for.
pub fn brief(app: &mut App, ui: &mut egui::Ui) {
    use egui_flex::{Flex, item};
    let ctx = ui.ctx().clone();
    caption(ui, tr("common.updates"), colour::DIM);
    ui.add_space(6.0);
    let current = Version::current();
    let this = trf("launcher.updates.this_is_tempo", &[&current]);
    let headline = |ui: &mut egui::Ui, text: String, tone| {
        let text = RichText::new(text)
            .font(tempo_theme::bold(17.0))
            .color(tone);
        ui.add(egui::Label::new(text).wrap());
    };
    let page = &app.updates;
    let asked = page.latest.as_ref().map(|asked| asked.get());
    let checking = matches!(asked, Some(None));
    let newer = page.newer().map(|release| release.version);
    if page.running() {
        headline(
            ui,
            tr("launcher.updates.updating").to_owned(),
            colour::AMBER,
        );
    } else if let Some(version) = newer {
        headline(
            ui,
            trf("launcher.updates.tempo_is_out", &[&version]),
            colour::AMBER,
        );
        dim(ui, &this);
    } else {
        match asked {
            Some(Some(Ok(_))) => {
                headline(
                    ui,
                    tr("launcher.updates.tempo_is_up_to_date").to_owned(),
                    colour::OK,
                );
                dim(ui, &this);
            }
            Some(Some(Err(why))) => {
                headline(ui, this, colour::IVORY);
                let said = trf("common.not_checked", &[why]);
                ui.add(egui::Label::new(RichText::new(said).color(colour::AMBER)).wrap());
            }
            Some(None) => {
                headline(ui, this, colour::IVORY);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak(tr("common.checking"));
                });
            }
            None => {
                headline(ui, this, colour::IVORY);
                dim(ui, tr("launcher.updates.not_checked_for_updates_yet"));
            }
        }
    }
    ui.add_space(10.0);
    // The button for what stands, then the way to the tab: on one row, or wrapped.
    let (mut check, mut open) = (false, false);
    Flex::horizontal()
        .wrap(true)
        .gap(egui::vec2(12.0, 8.0))
        .align_items(egui_flex::FlexAlign::Center)
        .show(ui, |flex| {
            if let Some(version) = newer {
                let label = RichText::new(trf("launcher.updates.update_to", &[&version]))
                    .font(tempo_theme::semibold(14.5))
                    .color(colour::BLACK);
                let button = egui::Button::new(label).fill(colour::AMBER);
                open |= flex.add(item(), button).clicked();
            } else {
                let button = egui::Button::new(tr("launcher.updates.check_for_updates"));
                let item = item().enabled(!checking && !app.updates.running());
                check = flex.add(item, button).clicked();
            }
            let link = egui::Link::new(tr("launcher.updates.updates_on_the_system_page"));
            open |= flex.add(item(), link).clicked();
        });
    if check {
        app.updates.failed = None;
        app.updates.latest = Some(update::check(move || ctx.request_repaint()));
    }
    if open {
        app.open_system(super::system::Tab::Updates);
    }
}

/// What keeps an update from starting now, if anything.
fn busy(app: &App) -> Option<&'static str> {
    (app.game.running() || app.precompile.running() || app.components.installing())
        .then(|| tr("common.not_while_the_game_the_precompile"))
}

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    app.updates.seen = true;
    let current = Version::current();
    if app.updates.previous.is_none() {
        let kept = app.cache.as_deref().and_then(update::previous);
        app.updates.previous = Some(kept.map(|(version, _)| version));
    }
    card(ui, |ui| {
        caption(ui, tr("common.updates"), colour::DIM);
        ui.add_space(6.0);
        state(app, ui, current);
        ui.add_space(10.0);
        if let Some(job) = app.updates.job.clone() {
            progress(ui, &job);
        } else {
            buttons(app, ui, &ctx);
        }
        if let Some(why) = &app.updates.failed {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(why).color(colour::ERROR)).wrap());
        }
        ui.add_space(10.0);
        dim(
            ui,
            tr("launcher.updates.an_update_is_downloaded_from_github"),
        );
    });
    ui.add_space(16.0);
    card(ui, |ui| {
        caption(
            ui,
            tr("launcher.updates.when_the_launcher_starts"),
            colour::DIM,
        );
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            switch(ui, &mut app.choices.check_updates);
            ui.add_space(8.0);
            ui.label(RichText::new(tr("launcher.updates.check_for_updates")).color(colour::TEXT));
        });
        ui.add_space(4.0);
        dim(
            ui,
            tr("launcher.updates.the_launcher_asks_github_com_which"),
        );
    });
    let known = app.updates.latest.as_ref().and_then(|asked| asked.get());
    if let Some(Ok(release)) = known.cloned() {
        ui.add_space(16.0);
        card(ui, |ui| {
            let what = trf("launcher.updates.what_is_new_in", &[&release.version]);
            caption(ui, &what, colour::DIM);
            ui.add_space(8.0);
            notes(ui, &release.notes);
            ui.add_space(8.0);
            ui.hyperlink_to(tr("launcher.updates.the_releases_page"), &release.page);
        });
    }
    if app.updates.asked_roll_back {
        confirm_roll_back(app, &ctx);
    }
}

/// How this version stands against the latest release, in a headline and a line under it.
fn state(app: &App, ui: &mut egui::Ui, current: Version) {
    let page = &app.updates;
    if let Some(from) = page.from.filter(|from| *from != current) {
        let said = if from < current {
            trf("launcher.updates.updated_from_to", &[&from, &current])
        } else {
            trf("launcher.updates.rolled_back_from_to", &[&from, &current])
        };
        ui.colored_label(colour::OK, said);
        ui.add_space(4.0);
    }
    let headline = |ui: &mut egui::Ui, text: String, tone| {
        ui.add(
            egui::Label::new(
                RichText::new(text)
                    .font(tempo_theme::bold(20.0))
                    .color(tone),
            )
            .wrap(),
        );
    };
    let this = trf("launcher.updates.this_is_tempo", &[&current]);
    match page.latest.as_ref().map(|asked| asked.get()) {
        None => {
            headline(ui, this, colour::IVORY);
            dim(ui, tr("launcher.updates.not_checked_for_updates_yet"));
        }
        Some(None) => {
            headline(ui, this, colour::IVORY);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr("common.checking"));
            });
        }
        Some(Some(Err(why))) => {
            headline(ui, this, colour::IVORY);
            let said = trf("common.not_checked", &[why]);
            ui.add(egui::Label::new(RichText::new(said).color(colour::AMBER)).wrap());
        }
        Some(Some(Ok(release))) if release.version > current => {
            let out = trf("launcher.updates.tempo_is_out", &[&release.version]);
            headline(ui, out, colour::IVORY);
            let size = format!("{:.0}", release.bytes as f64 / 1e6);
            let said = trf(
                "launcher.updates.published_on_a_download_of_mb",
                &[&release.published, &size, &this],
            );
            ui.add(egui::Label::new(RichText::new(said).color(colour::TEXT)).wrap());
        }
        Some(Some(Ok(_))) => {
            headline(
                ui,
                tr("launcher.updates.tempo_is_up_to_date").to_owned(),
                colour::OK,
            );
            let said = trf("launcher.updates.it_is_the_latest_release", &[&this]);
            ui.add(egui::Label::new(RichText::new(said).color(colour::TEXT)).wrap());
        }
    }
}

/// The update or roll back under way: what it is doing, how far its download is, and the
/// button that cancels it.
fn progress(ui: &mut egui::Ui, job: &Install) {
    ui.horizontal_wrapped(|ui| {
        let p = job.progress.lock().unwrap();
        // Only the download can be cancelled: past it, the swap is made or undone whole.
        if p.done < p.total && ui.button(tr("common.cancel")).clicked() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        let mb = |bytes: u64| format!("{:.0}", bytes as f64 / 1e6);
        let said = if p.total == 0 {
            p.step.clone()
        } else {
            trf("common.of_mb", &[&p.step, &mb(p.done), &mb(p.total)])
        };
        let part = if p.total == 0 {
            1.0
        } else {
            p.done as f32 / p.total as f32
        };
        let width = ui.available_width().min(420.0);
        ui.add(egui::ProgressBar::new(part).text(said).desired_width(width));
    });
}

/// The buttons: the update, where a newer version is out; the check; the roll back, where an
/// earlier version is kept.
fn buttons(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let busy = busy(app);
    let checking = (app.updates.latest.as_ref()).is_some_and(|asked| asked.get().is_none());
    let newer = app.updates.newer().cloned();
    let previous = app.updates.previous.flatten();
    let repaint = {
        let ctx = ctx.clone();
        move || ctx.request_repaint()
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        if let Some(release) = newer {
            let label = trf("launcher.updates.update_to", &[&release.version]);
            let label = RichText::new(label)
                .font(tempo_theme::semibold(14.5))
                .color(colour::BLACK);
            let button = egui::Button::new(label).fill(colour::AMBER);
            let can = busy.is_none() && app.cache.is_some();
            let button = ui
                .add_enabled(can, button)
                .on_disabled_hover_text(busy.unwrap_or(tr("common.no_cache_directory")));
            if let (true, Some(cache)) = (button.clicked(), app.cache.clone()) {
                app.updates.failed = None;
                app.updates.job = Some(update::update(release, install(app), cache, repaint));
                return;
            }
        }
        if ui
            .add_enabled(
                !checking,
                egui::Button::new(tr("launcher.updates.check_for_updates")),
            )
            .clicked()
        {
            app.updates.failed = None;
            let ctx = ctx.clone();
            app.updates.latest = Some(update::check(move || ctx.request_repaint()));
        }
        if let Some(version) = previous {
            let label = trf("launcher.updates.roll_back_to", &[&version]);
            let button = ui
                .add_enabled(busy.is_none(), egui::Button::new(label))
                .on_disabled_hover_text(busy.unwrap_or_default());
            if button.clicked() {
                app.updates.asked_roll_back = true;
            }
        }
    });
}

/// Asks before the earlier version is put back.
fn confirm_roll_back(app: &mut App, ctx: &egui::Context) {
    let (Some(version), Some(cache)) = (app.updates.previous.flatten(), app.cache.clone()) else {
        app.updates.asked_roll_back = false;
        return;
    };
    let modal = egui::Modal::new(egui::Id::new("roll back")).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.heading(trf("launcher.updates.roll_back_to_ask", &[&version]));
        ui.add_space(6.0);
        ui.label(trf(
            "launcher.updates.puts_the_programs_of_back_in",
            &[&version],
        ));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui
                .button(trf("launcher.updates.roll_back_to", &[&version]))
                .clicked()
            {
                let repaint = {
                    let ctx = ctx.clone();
                    move || ctx.request_repaint()
                };
                app.updates.failed = None;
                app.updates.job = Some(update::roll_back(install(app), cache.clone(), repaint));
                app.updates.asked_roll_back = false;
            }
            if ui.button(tr("common.cancel")).clicked() {
                app.updates.asked_roll_back = false;
            }
        });
    });
    if modal.should_close() {
        app.updates.asked_roll_back = false;
    }
}

/// A look of the notes' text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Plain,
    Strong,
    Code,
}

/// A line of the notes' Markdown as runs of text in their looks: `**strong**`, `` `code` ``,
/// and a link as its text. Anything else is plain, its marks left as written.
fn runs(line: &str) -> Vec<(Look, &str)> {
    let mut runs = Vec::new();
    let mut strong = false;
    let mut rest = line;
    while let Some(first) = rest.chars().next() {
        let look = if strong { Look::Strong } else { Look::Plain };
        if let Some(after) = rest.strip_prefix("**") {
            strong = !strong;
            rest = after;
        } else if let Some((code, after)) = rest.strip_prefix('`').and_then(|r| r.split_once('`')) {
            runs.push((Look::Code, code));
            rest = after;
        } else if let Some((text, after)) = link(rest) {
            runs.push((look, text));
            rest = after;
        } else {
            let from = first.len_utf8();
            let end = rest[from..]
                .find(['*', '`', '['])
                .map_or(rest.len(), |at| at + from);
            runs.push((look, &rest[..end]));
            rest = &rest[end..];
        }
    }
    runs
}

/// The text of the link `[text](address)` that `rest` starts with, and what follows it.
fn link(rest: &str) -> Option<(&str, &str)> {
    let (text, after) = rest.strip_prefix('[')?.split_once("](")?;
    let (address, after) = after.split_once(')')?;
    (!text.contains(['[', '\n']) && !address.contains(' ')).then_some((text, after))
}

/// A release's notes: headings, list items, paragraphs and blocks of code, as GitHub's
/// Markdown writes them.
fn notes(ui: &mut egui::Ui, markdown: &str) {
    let body = egui::TextStyle::Body.resolve(ui.style());
    let mono = egui::TextStyle::Monospace.resolve(ui.style());
    let text = |line: &str| {
        let mut job = egui::text::LayoutJob::default();
        for (look, run) in runs(line) {
            let format = match look {
                Look::Plain => egui::TextFormat::simple(body.clone(), colour::TEXT),
                Look::Strong => {
                    egui::TextFormat::simple(tempo_theme::semibold(body.size), colour::IVORY)
                }
                Look::Code => egui::TextFormat::simple(mono.clone(), colour::IVORY),
            };
            job.append(run, 0.0, format);
        }
        egui::Label::new(job).wrap()
    };
    let mut code = false;
    for line in markdown.lines() {
        let line = line.trim_end();
        if line.starts_with("```") {
            code = !code;
        } else if code {
            ui.add(egui::Label::new(RichText::new(line).monospace().color(colour::DIM)).wrap());
        } else if line.is_empty() {
            ui.add_space(6.0);
        } else if let Some(heading) = line.trim_start_matches('#').strip_prefix(' ')
            && line.starts_with('#')
        {
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(heading)
                        .font(tempo_theme::semibold(16.0))
                        .color(colour::IVORY),
                )
                .wrap(),
            );
        } else if let Some(item) = line.strip_prefix("- ").or(line.strip_prefix("* ")) {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new("•").color(colour::DIM));
                ui.add(text(item));
            });
        } else {
            ui.add(text(line));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notes_marks_are_read_as_looks_of_the_text() {
        use Look::{Code, Plain, Strong};
        assert_eq!(
            runs("**Early depth.** A program is `early` now ([#12](https://x.y/12))."),
            [
                (Strong, "Early depth."),
                (Plain, " A program is "),
                (Code, "early"),
                (Plain, " now ("),
                (Plain, "#12"),
                (Plain, ")."),
            ]
        );
        // What is no mark stays as written: a lone star, a bracket, a tick with no pair.
        assert_eq!(
            runs("2 * 3 [sic] it`s"),
            [
                (Plain, "2 "),
                (Plain, "* 3 "),
                (Plain, "[sic] it"),
                (Plain, "`s"),
            ]
        );
        assert_eq!(
            runs("São **José** ü"),
            [(Plain, "São "), (Strong, "José"), (Plain, " ü")]
        );
        assert!(runs("").is_empty());
    }
}
