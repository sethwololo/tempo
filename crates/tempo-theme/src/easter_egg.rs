//! The easter egg: a short loop (`assets/easter-egg.gif`) shown while
//! shaders are being made, beside the precompile's progress in the
//! launcher and the pipelines' count over the game. The launcher's toggle
//! turns it on, and gives the run [`VAR`].

use std::sync::OnceLock;
use std::time::Duration;

use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, RgbaImage};

/// The variable the launcher sets for the run when the toggle is on.
pub const VAR: &str = "TEMPO_EASTER_EGG";

const GIF: &[u8] = include_bytes!("../assets/easter-egg.gif");

/// Whether this run was asked for it ([`VAR`] is `1`).
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os(VAR).is_some_and(|v| v == "1"))
}

/// The loop's frames, whole (each GIF frame laid over the ones before as
/// the file says), each with how long it shows.
pub struct Clip {
    pub frames: Vec<(RgbaImage, Duration)>,
    /// The delays added up.
    pub length: Duration,
}

impl Clip {
    /// Decodes a GIF; `None` if it does not decode or has no frames.
    pub fn decode(gif: &[u8]) -> Option<Clip> {
        let decoder = GifDecoder::new(std::io::Cursor::new(gif)).ok()?;
        let mut frames = Vec::new();
        for frame in decoder.into_frames() {
            let frame = frame.ok()?;
            let delay = Duration::from(frame.delay());
            // Browsers show a delay under 20 ms as 100 ms; so does this.
            let delay = if delay < Duration::from_millis(20) {
                Duration::from_millis(100)
            } else {
                delay
            };
            frames.push((frame.into_buffer(), delay));
        }
        let length = frames.iter().map(|(_, d)| *d).sum();
        (!frames.is_empty()).then_some(Clip { frames, length })
    }

    /// The width over the height.
    pub fn aspect(&self) -> f32 {
        let first = &self.frames[0].0;
        first.width() as f32 / first.height().max(1) as f32
    }

    /// The frame shown `at` into the loop, by index, and how long until
    /// the next.
    pub fn at(&self, at: Duration) -> (usize, Duration) {
        let mut left = Duration::from_nanos((at.as_nanos() % self.length.as_nanos().max(1)) as u64);
        for (n, (_, delay)) in self.frames.iter().enumerate() {
            if left < *delay {
                return (n, *delay - left);
            }
            left -= *delay;
        }
        (self.frames.len() - 1, self.frames[self.frames.len() - 1].1)
    }
}

/// The easter egg's loop, decoded once.
pub fn clip() -> &'static Clip {
    static CLIP: OnceLock<Clip> = OnceLock::new();
    CLIP.get_or_init(|| Clip::decode(GIF).expect("the easter egg's GIF decodes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, Rgba};

    #[test]
    fn the_shipped_loop_decodes() {
        let clip = clip();
        assert!(clip.frames.len() > 1);
        assert!(clip.length >= Duration::from_millis(500));
        assert!((clip.aspect() - 16.0 / 9.0).abs() < 0.02);
    }

    #[test]
    fn a_loop_goes_by_its_delays_and_starts_again() {
        let mut gif = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut gif);
            for (shade, ms) in [(0, 70), (255, 30)] {
                let picture = RgbaImage::from_pixel(4, 2, Rgba([shade, shade, shade, 255]));
                let delay = Delay::from_numer_denom_ms(ms, 1);
                encoder
                    .encode_frame(Frame::from_parts(picture, 0, 0, delay))
                    .unwrap();
            }
        }
        let clip = Clip::decode(&gif).unwrap();
        assert_eq!(clip.length, Duration::from_millis(100));
        assert_eq!(clip.aspect(), 2.0);
        assert_eq!(
            clip.at(Duration::from_millis(50)),
            (0, Duration::from_millis(20))
        );
        assert_eq!(clip.at(Duration::from_millis(80)).0, 1);
        assert_eq!(clip.at(Duration::from_millis(120)).0, 0);
    }
}
