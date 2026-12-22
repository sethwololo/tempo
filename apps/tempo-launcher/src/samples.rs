//! The window's pages painted without a window, by the software renderer the layer's overlay uses
//! (tests only): each page laid out and pressed as a player would, and pictures to look at.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use tempo_theme::text;

use crate::jobs::State;
use crate::{App, Page};

/// The launcher in a data directory of its own, and the painter of its window.
struct Window {
    app: App,
    ctx: egui::Context,
    render: EguiSoftwareRender,
    size: (u32, u32),
    data: PathBuf,
    time: f64,
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.data);
    }
}

impl Window {
    /// A window on a game whose settings file holds `settings`.
    fn new(name: &str, settings: &str) -> Window {
        let data =
            std::env::temp_dir().join(format!("tempo-launcher-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let game = data.join("game").join("game.exe");
        std::fs::create_dir_all(game.parent().unwrap()).unwrap();
        std::fs::write(&game, "a program").unwrap();
        // The manifest a game's folder holds, so Play does not say it is missing.
        let manifest = "<Game><TitleId>0000ABCD</TitleId></Game>";
        std::fs::write(game.with_file_name("MicrosoftGame.config"), manifest).unwrap();
        let tempo = data.join("tempo.exe");
        std::fs::write(&tempo, "tempo").unwrap();
        let mut app = App::at(Ok(data.clone()), Some(data.join("cache")), tempo);
        app.choices.game = Some(game.clone());
        app.choices.check_updates = false;
        // (this computer is not asked about)
        app.system = Some(Arc::new(OnceLock::new()));
        app.play = crate::pages::play::Play::known(&game, "1.0.2.1 (Series X)");
        let path = app.title_folder().unwrap().join("settings.ini");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, settings).unwrap();
        let ctx = egui::Context::default();
        tempo_theme::install(&ctx);
        Window {
            app,
            ctx,
            render: EguiSoftwareRender::new(ColorFieldOrder::Rgba),
            size: (1120, 720),
            data,
            time: 0.0,
        }
    }

    fn settings(&self) -> String {
        std::fs::read_to_string(self.app.title_folder().unwrap().join("settings.ini")).unwrap()
    }

    /// One frame with `events`, a quarter of a second after the last; its pixels.
    fn frame(&mut self, events: Vec<Event>) -> Vec<[u8; 4]> {
        self.time += 0.25;
        let (width, height) = self.size;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                vec2(width as f32, height as f32),
            )),
            time: Some(self.time),
            focused: true,
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        let out = self.ctx.run_ui(input, |ui| app.whole(ui));
        let primitives = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let mut pixels = vec![[0, 0, 0, 255]; (width * height) as usize];
        self.render.render(
            &mut BufferMutRef::new(&mut pixels, width as usize, height as usize),
            &primitives,
            &out.textures_delta,
            out.pixels_per_point,
        );
        pixels
    }

    fn point(&mut self, at: Pos2) {
        self.frame(vec![Event::PointerMoved(at)]);
    }

    fn press(&mut self, at: Pos2) {
        self.point(at);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
    }

    /// The frame as it stands, once what moves has come to rest.
    fn rest(&mut self) -> Vec<[u8; 4]> {
        self.frame(Vec::new());
        self.frame(Vec::new())
    }

    /// Writes the frame as it stands to `target/launcher-samples/<name>.ppm`.
    fn picture(&mut self, name: &str) {
        let to =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/launcher-samples");
        std::fs::create_dir_all(&to).unwrap();
        let pixels = self.rest();
        let mut ppm = format!("P6 {} {} 255\n", self.size.0, self.size.1).into_bytes();
        ppm.extend(pixels.iter().flat_map(|p| p[..3].to_vec()));
        std::fs::write(to.join(format!("{name}.ppm")), ppm).unwrap();
    }
}

/// A few options away from their defaults.
const CHANGED: &str = "[display]\nframe_rate = 60\n[upscaling]\nupscaler = dlss\n\
    upscaler_mode = balanced\nray_reconstruction = on\n[picture]\nmotion_blur = off\n\
    [light]\nrt_reflection_rays = 1 in 4 pixels\n";

#[test]
fn a_press_on_a_control_is_written_to_the_settings_file() {
    let mut w = Window::new("press", "[upscaling]\nupscaler = dlss\n");
    w.app.page = Page::Settings;
    w.rest();
    // The pages stand at the left from under the search field, 38 apart: the second is
    // Upscaling.
    w.press(pos2(80.0, 58.0 + 20.0 + 38.0 + 10.0 + 38.0 + 18.0));
    // Its first row's buttons end at the list's right; the last one is another upscaler.
    let row = 58.0 + 20.0 + 22.0;
    w.press(pos2(1120.0 - 270.0 - 28.0 - 20.0, row));
    let file = tempo_game::settings::file::File::parse(&w.settings());
    let chosen = file.entries().find(|e| e.key == "upscaler").unwrap().value;
    let last = tempo_game::settings::SETTINGS
        .iter()
        .find(|s| s.key == "upscaler")
        .and_then(|s| s.choices.last())
        .unwrap();
    assert_eq!(chosen, last.text);
}

#[test]
fn every_page_is_laid_out_in_the_least_window() {
    let mut w = Window::new("least", CHANGED);
    w.size = (980, 600);
    for page in [
        Page::Play,
        Page::Settings,
        Page::Mods,
        Page::System,
        Page::Logs,
        Page::Profiles,
    ] {
        w.app.page = page;
        let pixels = w.rest();
        let ground = tempo_theme::colour::GROUND.to_array();
        let painted = pixels.iter().filter(|p| **p != ground).count();
        assert!(painted > 5_000, "{} shows nothing", page.label());
    }
}

/// A computer that speaks for HDR, fewer people and fewer cars beside [`CHANGED`].
fn this_pc() -> crate::system::System {
    crate::system::System::parse(
        "adapter        NVIDIA GeForce RTX 4070\nvendor         10DE\nmemory         12000 MB\n\
         dlss           yes\nhdr            yes\ncores          6\ndevice         yes\n",
    )
}

/// Opens the list of what this computer speaks for, which must hold something.
#[test]
fn what_this_computer_speaks_for_is_taken_with_a_press() {
    let mut w = Window::new("this-pc", CHANGED);
    w.app.system = Some(Arc::new(OnceLock::from(Ok(this_pc()))));
    w.app.page = Page::Settings;
    w.rest();
    let pages = tempo_game::settings::Page::ALL.len() as f32;
    w.press(pos2(80.0, 144.0 + 38.0 * pages + 17.0));
    // The button that takes them all stands under the last one: found by pressing down the list.
    let chosen = |w: &Window, key: &str| -> Option<String> {
        let file = tempo_game::settings::file::File::parse(&w.settings());
        file.entries()
            .find(|e| e.key == key)
            .map(|e| e.value.to_owned())
    };
    assert_eq!(chosen(&w, "hdr"), None);
    for y in (100..700).step_by(12) {
        w.press(pos2(260.0, y as f32));
    }
    assert_eq!(chosen(&w, "hdr").as_deref(), Some("on"));
    assert_eq!(chosen(&w, "crowd_density").as_deref(), Some("50%"));
    assert_eq!(chosen(&w, "traffic_density").as_deref(), Some("50%"));
}

/// The pages in the language of `TEMPO_LANGUAGE`, written to `target/launcher-samples` to be
/// looked at: `cargo test -p tempo-launcher launcher_samples -- --ignored`.
#[test]
#[ignore = "writes pictures to look at"]
fn launcher_samples() {
    let language = std::env::var(text::VARIABLE)
        .ok()
        .and_then(|code| text::Language::from_code(&code));
    if let Some(language) = language {
        text::set(language);
    }
    let mut w = Window::new("samples", CHANGED);
    w.picture("play");
    w.app.precompile.state = State::Running {
        since: Instant::now(),
    };
    let line = "precompile     1950 of 5012 made".to_owned();
    w.app.precompile.log.lock().unwrap().lines.push_back(line);
    w.picture("play-compiling");
    w.app.precompile = Default::default();
    w.app.game.state = State::Running {
        since: Instant::now() - Duration::from_secs(754),
    };
    w.picture("play-running");
    w.app.game.state = State::Ended {
        code: Some(3),
        after: Duration::from_secs(40),
    };
    w.picture("play-ended");
    w.app.game = Default::default();
    let game = w.app.choices.game.take();
    w.picture("play-no-game");
    w.app.choices.game = game;
    w.app.page = Page::Settings;
    w.rest();
    // Every page, the pointer on its first option.
    for (i, page) in tempo_game::settings::Page::ALL.iter().enumerate() {
        w.press(pos2(80.0, 144.0 + 38.0 * i as f32));
        w.point(pos2(320.0, 104.0));
        w.picture(&format!("settings-{i:02}-{}", page.section()));
    }
    let after = 144.0 + 38.0 * tempo_game::settings::Page::ALL.len() as f32 + 17.0;
    w.press(pos2(80.0, after));
    w.picture("settings-this-pc-asked");
    let _ = w.app.system.as_ref().unwrap().set(Ok(this_pc()));
    w.point(pos2(320.0, 180.0));
    w.picture("settings-this-pc");
    w.press(pos2(80.0, after + 38.0));
    w.picture("settings-changed");
    for (page, name) in [
        (Page::Mods, "mods"),
        (Page::System, "system"),
        (Page::Logs, "logs"),
        (Page::Profiles, "profiles"),
    ] {
        w.app.page = page;
        w.picture(name);
    }
    w.size = (980, 600);
    w.app.page = Page::Play;
    w.picture("least-play");
    w.app.page = Page::Settings;
    w.picture("least-settings");
}
