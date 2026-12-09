//! The animation shown while the precompile runs: a GIF the user puts in
//! the data folder as `precompiling.gif`. None ships with the launcher, and
//! with none there nothing is shown.

use std::path::Path;
use std::time::Duration;

use eframe::egui;
use image::AnimationDecoder;
use image::codecs::gif::GifDecoder;

/// The file's name in the data folder.
pub const FILE: &str = "precompiling.gif";

/// A GIF's frames, whole, each with how long it shows.
pub struct Clip {
    frames: Vec<(egui::TextureHandle, f64)>,
    /// The frames' delays added up, in seconds.
    length: f64,
    size: egui::Vec2,
}

impl Clip {
    /// Reads `<data>/precompiling.gif`, if there is one that decodes.
    pub fn load(ctx: &egui::Context, data: &Path) -> Option<Clip> {
        let file = std::fs::File::open(data.join(FILE)).ok()?;
        let decoder = GifDecoder::new(std::io::BufReader::new(file)).ok()?;
        let mut frames = Vec::new();
        let mut size = egui::Vec2::ZERO;
        for (n, frame) in decoder.into_frames().enumerate() {
            let frame = frame.ok()?;
            let delay = Duration::from(frame.delay()).as_secs_f64();
            // Browsers show a delay under 20 ms as 100 ms; so does this.
            let delay = if delay < 0.02 { 0.1 } else { delay };
            let rgba = frame.into_buffer();
            let pixels = [rgba.width() as usize, rgba.height() as usize];
            size = egui::vec2(pixels[0] as f32, pixels[1] as f32);
            let image = egui::ColorImage::from_rgba_unmultiplied(pixels, rgba.as_raw());
            let name = format!("precompiling-{n}");
            let texture = ctx.load_texture(name, image, egui::TextureOptions::LINEAR);
            frames.push((texture, delay));
        }
        let length = frames.iter().map(|(_, d)| d).sum();
        (!frames.is_empty()).then_some(Clip {
            frames,
            length,
            size,
        })
    }

    /// The frame for now, looping, and when the next one is due.
    fn now(&self, time: f64) -> (&egui::TextureHandle, f64) {
        let mut at = time % self.length;
        for (texture, delay) in &self.frames {
            if at < *delay {
                return (texture, delay - at);
            }
            at -= delay;
        }
        let (texture, delay) = self.frames.last().unwrap();
        (texture, *delay)
    }

    /// Shows it across the width there is, framed by a one-pixel line.
    pub fn show(&self, ui: &mut egui::Ui, line: egui::Color32) {
        let (texture, next) = self.now(ui.input(|i| i.time));
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(next.max(0.01)));
        let width = ui.available_width();
        let height = width * self.size.y / self.size.x.max(1.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        let corner = egui::CornerRadius::same(tempo_theme::RADIUS);
        egui::Image::new(texture)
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

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, RgbaImage};

    #[test]
    fn a_gif_loops_by_its_delays() {
        let dir = std::env::temp_dir().join(format!("tempo-launcher-clip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        assert!(Clip::load(&ctx, &dir).is_none());
        {
            let file = std::fs::File::create(dir.join(FILE)).unwrap();
            let mut encoder = GifEncoder::new(file);
            for (shade, ms) in [(0, 70), (255, 30)] {
                let picture = RgbaImage::from_pixel(4, 2, image::Rgba([shade, shade, shade, 255]));
                let delay = Delay::from_numer_denom_ms(ms, 1);
                encoder
                    .encode_frame(Frame::from_parts(picture, 0, 0, delay))
                    .unwrap();
            }
        }
        let clip = Clip::load(&ctx, &dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(clip.size, egui::vec2(4.0, 2.0));
        assert!((clip.length - 0.1).abs() < 1e-9);
        let first = clip.frames[0].0.id();
        let second = clip.frames[1].0.id();
        let (at, next) = clip.now(0.05);
        assert_eq!((at.id(), (next * 1000.0).round()), (first, 20.0));
        assert_eq!(clip.now(0.08).0.id(), second);
        // Past the end it starts again.
        assert_eq!(clip.now(0.12).0.id(), first);
    }
}
