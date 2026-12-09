//! Logs: the output of the current or the last run, as it comes, and its
//! file. Every run's file stays in `<data>/logs`.

use eframe::egui;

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
            for line in log.lines.range(rows) {
                ui.add(egui::Label::new(egui::RichText::new(line).monospace()).extend());
            }
        });
}
