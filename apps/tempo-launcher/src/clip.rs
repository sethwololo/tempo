//! The easter egg's loop (`tempo_theme::easter_egg`) as the window's
//! textures, shown while the precompile runs when the toggle is on.

use std::time::Duration;

use eframe::egui;

/// The loop's frames as textures, made once.
pub struct Clip {
    frames: Vec<egui::TextureHandle>,
}

impl Clip {
    pub fn load(ctx: &egui::Context) -> Clip {
        let clip = tempo_theme::easter_egg::clip();
        let frames = clip
            .frames
            .iter()
            .enumerate()
            .map(|(n, (rgba, _))| {
                let size = [rgba.width() as usize, rgba.height() as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                ctx.load_texture(
                    format!("easter-egg-{n}"),
                    image,
                    egui::TextureOptions::LINEAR,
                )
            })
            .collect();
        Clip { frames }
    }

    /// Shows the frame for now, `height` points high (less where the width
    /// there is would not hold it) and in the middle of that width, framed
    /// by a one-pixel line, and asks for a repaint when the next is due.
    pub fn show(&self, ui: &mut egui::Ui, height: f32, line: egui::Color32) {
        let clip = tempo_theme::easter_egg::clip();
        let now = Duration::from_secs_f64(ui.input(|i| i.time));
        let (n, next) = clip.at(now);
        ui.ctx().request_repaint_after(next);
        let room = ui.available_width();
        let width = (height * clip.aspect()).min(room);
        let size = egui::vec2(width, width / clip.aspect());
        let (row, _) = ui.allocate_exact_size(egui::vec2(room, size.y), egui::Sense::hover());
        let rect = egui::Rect::from_center_size(row.center(), size);
        let corner = egui::CornerRadius::same(tempo_theme::RADIUS);
        egui::Image::new(&self.frames[n])
            .corner_radius(corner)
            .paint_at(ui, rect);
        let pixel = 1.0 / ui.ctx().pixels_per_point();
        ui.painter().rect_stroke(
            rect,
            corner,
            egui::Stroke::new(pixel, line),
            egui::StrokeKind::Outside,
        );
    }
}
