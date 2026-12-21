//! Logs: the output of the current or the last run, as it comes, and its
//! file. The last six runs' files, and the last six precompiles', stay in `<data>/logs`
//! (`jobs::KEPT_LOGS`). A line's level (`WARN`,
//! `ERROR`, ...) is drawn in its colour, and the rest of the line plain.
//! The lines shown can be narrowed to some levels and to those holding a
//! text, and the view can follow the run's last line or stay put.

use std::ops::Range;
use std::path::PathBuf;

use eframe::egui;
use egui::RichText;
use egui::text::{LayoutJob, TextFormat};
use tempo_theme::colour;
use tempo_theme::text::{tr, trf};

use crate::App;
use crate::pages::{button_width, filter, text_width, title, trailing};

/// What a line is, by its level; [`Kind::Other`] for the lines the
/// program writes itself, with none.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Error,
    Warn,
    Info,
    Debug,
    Other,
}

impl Kind {
    const ALL: [Kind; 5] = [
        Kind::Error,
        Kind::Warn,
        Kind::Info,
        Kind::Debug,
        Kind::Other,
    ];

    fn label(self) -> &'static str {
        match self {
            Kind::Error => tr("launcher.logs.errors"),
            Kind::Warn => tr("launcher.logs.warnings"),
            Kind::Info => tr("launcher.logs.info"),
            Kind::Debug => tr("launcher.logs.debug"),
            Kind::Other => tr("common.other"),
        }
    }

    fn colour(self) -> egui::Color32 {
        match self {
            Kind::Error => colour::ERROR,
            Kind::Warn => colour::AMBER,
            Kind::Info => colour::OK,
            Kind::Debug => colour::DIM,
            Kind::Other => colour::TEXT,
        }
    }
}

/// The page's choices, and the lines they let through as last worked out.
pub struct LogsPage {
    /// Shown only lines holding this, any case.
    filter: String,
    /// The kinds shown, in [`Kind::ALL`]'s order.
    kinds: [bool; 5],
    /// The view keeps to the last line.
    follow: bool,
    /// The numbers of the lines shown, counted from the run's first.
    shown: Vec<usize>,
    /// What `shown` was worked out for: the run's file, the filter and
    /// kinds, and the number of the first line not yet looked at.
    made_for: (Option<PathBuf>, String, [bool; 5]),
    seen: usize,
}

impl Default for LogsPage {
    fn default() -> LogsPage {
        LogsPage {
            filter: String::new(),
            kinds: [true; 5],
            follow: true,
            shown: Vec::new(),
            made_for: (None, String::new(), [true; 5]),
            seen: 0,
        }
    }
}

impl LogsPage {
    /// Brings `shown` up to `log`'s lines: from the start when the run,
    /// the filter or the kinds changed, else only the new lines.
    fn update(&mut self, log: &crate::jobs::Log) {
        let key = (log.path.clone(), self.filter.to_lowercase(), self.kinds);
        let total = log.dropped + log.lines.len();
        if key != self.made_for || total < self.seen {
            self.made_for = key;
            self.shown.clear();
            self.seen = log.dropped;
        }
        let needle = &self.made_for.1;
        let from = self.seen.max(log.dropped);
        for (number, line) in (from..total).zip(log.lines.range(from - log.dropped..)) {
            let kind = level(line).map_or(Kind::Other, |(_, kind)| kind);
            let wanted = self.kinds[Kind::ALL.iter().position(|k| *k == kind).unwrap_or(4)];
            if wanted && (needle.is_empty() || line.to_lowercase().contains(needle.as_str())) {
                self.shown.push(number);
            }
        }
        self.seen = total;
        // Lines let go from the front are gone from the view too.
        let gone = self.shown.partition_point(|&n| n < log.dropped);
        self.shown.drain(..gone);
    }
}

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let Ok(data) = app.data.clone() else { return };
    title(ui, tr("common.logs"), "");
    let log = app.game.log.clone();
    let log = log.lock().unwrap();
    let page = &mut app.logs;
    // One row where the window is wide enough for it: the filter and the kinds at the left, the
    // rest at the right. Narrower, the row wraps, and nothing is laid over anything else.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.add(
            egui::TextEdit::singleline(&mut page.filter)
                .hint_text(tr("launcher.logs.filter"))
                .desired_width(220.0)
                .margin(egui::Margin::symmetric(8, 5)),
        );
        if !page.filter.is_empty() && ui.small_button("×").clicked() {
            page.filter.clear();
        }
        ui.add_space(8.0);
        for (i, kind) in Kind::ALL.iter().enumerate() {
            // Debug's own colour is the dim one, which reads as off.
            let tone = match kind {
                Kind::Debug => colour::TEXT,
                _ => kind.colour(),
            };
            filter(ui, &mut page.kinds[i], kind.label(), tone);
        }
        let gap = ui.spacing().item_spacing.x;
        let chip = text_width(
            ui,
            tr("launcher.logs.auto_scroll"),
            egui::FontId::proportional(13.5),
        ) + 2.0 * ui.spacing().button_padding.x;
        let need = chip
            + button_width(ui, tr("launcher.logs.open_the_logs_folder"))
            + button_width(ui, tr("launcher.logs.copy"))
            + 2.0 * gap;
        trailing(ui, need);
        filter(
            ui,
            &mut page.follow,
            tr("launcher.logs.auto_scroll"),
            colour::IVORY,
        );
        if ui
            .button(tr("launcher.logs.open_the_logs_folder"))
            .clicked()
        {
            let folder = data.join("logs");
            let _ = std::fs::create_dir_all(&folder);
            crate::open_folder(&folder);
        }
        if ui
            .add_enabled(
                !page.shown.is_empty(),
                egui::Button::new(tr("launcher.logs.copy")),
            )
            .on_hover_text(tr("launcher.logs.the_lines_shown"))
            .clicked()
        {
            let text: Vec<&str> = page
                .shown
                .iter()
                .filter_map(|&n| log.lines.get(n - log.dropped))
                .map(String::as_str)
                .collect();
            ui.ctx().copy_text(text.join("\n"));
        }
    });
    page.update(&log);
    ui.horizontal_wrapped(|ui| {
        let total = log.dropped + log.lines.len();
        let mut said = trf("launcher.logs.of_lines", &[&page.shown.len(), &total]);
        if log.dropped > 0 {
            said.push_str("; ");
            said.push_str(&trf(
                "launcher.logs.the_first_are_only_in_the",
                &[&log.dropped],
            ));
        }
        ui.label(RichText::new(said).size(12.5).color(colour::DIM));
        if let Some(path) = &log.path {
            ui.label(
                RichText::new(path.display().to_string())
                    .size(12.5)
                    .color(colour::DIM),
            );
        }
    });
    ui.add_space(6.0);
    if log.lines.is_empty() {
        ui.label(RichText::new(tr("launcher.logs.no_run_yet")).color(colour::DIM));
        return;
    }
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    let mut area = egui::ScrollArea::both()
        .auto_shrink(false)
        .stick_to_bottom(page.follow);
    if page.follow {
        // The offset that puts the last line at the view's bottom: the content's height less the
        // view's (the frame's margins and line taken from what is left of the page). An offset of
        // the content's whole height put the view past the last line, every frame, and showed
        // nothing; `f32::MAX` made egui's first row `usize::MAX`.
        let spacing = ui.spacing().item_spacing.y;
        let content = page.shown.len() as f32 * (row + spacing) - spacing;
        let view = ui.available_height() - 2.0 * 10.0 - 2.0;
        area = area.vertical_scroll_offset((content - view).max(0.0));
    }
    // (read before the area shows: the area takes the wheel's delta for itself)
    let wheel_up = ui.input(|i| {
        i.smooth_scroll_delta.y > 0.0
            || i.events
                .iter()
                .any(|e| matches!(e, egui::Event::MouseWheel { delta, .. } if delta.y > 0.0))
    });
    egui::Frame::new()
        .fill(colour::GROUND)
        .stroke(egui::Stroke::new(1.0_f32, colour::LINE))
        .corner_radius(tempo_theme::RADIUS)
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            let out = area.show_rows(ui, row, page.shown.len(), |ui, rows| {
                // The rows asked for, within the lines there are.
                let end = rows.end.min(page.shown.len());
                for &n in &page.shown[rows.start.min(end)..end] {
                    if let Some(line) = log.lines.get(n - log.dropped) {
                        ui.add(egui::Label::new(coloured(line, &font)).extend());
                    }
                }
            });
            // Scrolling up lets go of the last line: the wheel over the view, or the view
            // left above its bottom (the scroll bar dragged).
            let over = out
                .inner_rect
                .contains(ui.ctx().pointer_latest_pos().unwrap_or_default());
            let bottom = out.content_size.y - out.inner_rect.height();
            let held = ui.input(|i| i.pointer.primary_down());
            let moved = held && out.state.offset.y < bottom - 1.0;
            if page.follow && (wheel_up && over || moved) {
                page.follow = false;
            }
        });
}

/// `line` in the monospaced font, its level in the level's colour.
fn coloured(line: &str, font: &egui::FontId) -> LayoutJob {
    let plain = TextFormat::simple(font.clone(), colour::TEXT);
    let mut job = LayoutJob::default();
    match level(line) {
        Some((at, kind)) => {
            job.append(&line[..at.start], 0.0, plain.clone());
            job.append(
                &line[at.clone()],
                0.0,
                TextFormat::simple(font.clone(), kind.colour()),
            );
            job.append(&line[at.end..], 0.0, plain);
        }
        None => job.append(line, 0.0, plain),
    }
    job
}

/// Where a line's level is, and which it is: the word after the time a
/// line of the log starts with (`2026-12-09T17:47:18.951104Z  INFO
/// target: ...`). Lines the program writes itself have none.
fn level(line: &str) -> Option<(Range<usize>, Kind)> {
    if !line.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let time = line.find(' ')?;
    let start = time + line[time..].find(|c: char| c != ' ')?;
    let end = start + line[start..].find(' ').unwrap_or(line.len() - start);
    let kind = match &line[start..end] {
        "ERROR" => Kind::Error,
        "WARN" => Kind::Warn,
        "INFO" => Kind::Info,
        "DEBUG" | "TRACE" => Kind::Debug,
        _ => return None,
    };
    Some((start..end, kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::Log;

    #[test]
    fn only_the_level_after_the_time_is_coloured() {
        let warn = "2026-12-09T17:47:18.951104Z  WARN tempo_gpu: a WARN in the text";
        let (at, kind) = level(warn).unwrap();
        assert_eq!(&warn[at], "WARN");
        assert_eq!(kind, Kind::Warn);
        let error = "2026-12-09T17:47:18.951104Z ERROR tempo_hle: x";
        assert_eq!(level(error).unwrap().1, Kind::Error);
        assert_eq!(level("settings       WARN is not a level here"), None);
        assert_eq!(level("2026-12-09T17:47:18.951104Z"), None);
    }

    fn log(lines: &[String], dropped: usize) -> Log {
        let mut log = Log::default();
        log.lines = lines.iter().cloned().collect();
        log.dropped = dropped;
        log
    }

    #[test]
    fn the_filter_and_the_kinds_narrow_the_lines_and_new_ones_are_added() {
        let mut page = LogsPage::default();
        let t = "2026-12-09T17:47:18.951104Z";
        let mut lines = vec![
            format!("{t}  INFO a: pipelines ready"),
            format!("{t}  WARN b: Pipelines late"),
            "settings       pipelines".to_owned(),
        ];
        page.update(&log(&lines, 0));
        assert_eq!(page.shown, [0, 1, 2]);
        page.filter = "PIPELINES".to_owned();
        page.kinds[Kind::ALL.iter().position(|k| *k == Kind::Info).unwrap()] = false;
        page.update(&log(&lines, 0));
        assert_eq!(page.shown, [1, 2]);
        lines.push(format!("{t} ERROR c: no pipelines"));
        lines.push(format!("{t} ERROR c: nothing"));
        page.update(&log(&lines, 0));
        assert_eq!(page.shown, [1, 2, 3]);
        // The first two let go: numbers stay the run's.
        page.update(&log(&lines[2..], 2));
        assert_eq!(page.shown, [2, 3]);
    }
}
