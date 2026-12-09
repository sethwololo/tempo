//! Logs: the output of the current or the last run, as it comes, and its
//! file. Every run's file stays in `<data>/logs`. A line's level (`WARN`,
//! `ERROR`, ...) is drawn in its colour, and the rest of the line plain.

use std::ops::Range;

use eframe::egui;
use egui::text::{LayoutJob, TextFormat};
use tempo_theme::colour;

use crate::App;

pub fn ui(app: &mut App, ui: &mut egui::Ui) {
    let Ok(data) = app.data.clone() else { return };
    ui.heading("Logs");
    ui.add_space(6.0);
    let log = app.game.log.clone();
    let log = log.lock().unwrap();
    ui.horizontal(|ui| {
        if ui.button("Open the logs folder").clicked() {
            let folder = data.join("logs");
            let _ = std::fs::create_dir_all(&folder);
            crate::open_folder(&folder);
        }
        if ui
            .add_enabled(!log.lines.is_empty(), egui::Button::new("Copy"))
            .clicked()
        {
            let text: Vec<&str> = log.lines.iter().map(String::as_str).collect();
            ui.ctx().copy_text(text.join("\n"));
        }
        if let Some(path) = &log.path {
            ui.weak(path.display().to_string());
        }
    });
    if log.dropped > 0 {
        ui.weak(format!(
            "The first {} lines are only in the file.",
            log.dropped
        ));
    }
    ui.add_space(6.0);
    if log.lines.is_empty() {
        ui.weak("No run yet.");
        return;
    }
    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    egui::ScrollArea::both()
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show_rows(ui, row, log.lines.len(), |ui, rows| {
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            for line in log.lines.range(rows) {
                ui.add(egui::Label::new(coloured(line, &font)).extend());
            }
        });
}

/// `line` in the monospaced font, its level in the level's colour.
fn coloured(line: &str, font: &egui::FontId) -> LayoutJob {
    let plain = TextFormat::simple(font.clone(), colour::TEXT);
    let mut job = LayoutJob::default();
    match level(line) {
        Some((at, tone)) => {
            job.append(&line[..at.start], 0.0, plain.clone());
            job.append(
                &line[at.clone()],
                0.0,
                TextFormat::simple(font.clone(), tone),
            );
            job.append(&line[at.end..], 0.0, plain);
        }
        None => job.append(line, 0.0, plain),
    }
    job
}

/// Where a line's level is, and its colour: the word after the time a
/// line of the log starts with (`2026-12-09T17:47:18.951104Z  INFO
/// target: ...`). Lines the program writes itself have none.
fn level(line: &str) -> Option<(Range<usize>, egui::Color32)> {
    if !line.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let time = line.find(' ')?;
    let start = time + line[time..].find(|c: char| c != ' ')?;
    let end = start + line[start..].find(' ').unwrap_or(line.len() - start);
    let tone = match &line[start..end] {
        "ERROR" => colour::ERROR,
        "WARN" => colour::AMBER,
        "INFO" => colour::OK,
        "DEBUG" | "TRACE" => colour::DIM,
        _ => return None,
    };
    Some((start..end, tone))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_level_after_the_time_is_coloured() {
        let warn = "2026-12-09T17:47:18.951104Z  WARN tempo_gpu: a WARN in the text";
        let (at, tone) = level(warn).unwrap();
        assert_eq!(&warn[at], "WARN");
        assert_eq!(tone, colour::AMBER);
        let error = "2026-12-09T17:47:18.951104Z ERROR tempo_hle: x";
        assert_eq!(level(error).unwrap().1, colour::ERROR);
        assert_eq!(level("settings       WARN is not a level here"), None);
        assert_eq!(level("2026-12-09T17:47:18.951104Z"), None);
    }
}
