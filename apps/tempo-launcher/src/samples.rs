//! The window's pages painted without a window, by the software renderer the layer's overlay uses
//! (tests only): each page laid out and pressed as a player would, and pictures to look at.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use tempo_game::settings::presets::Preset;
use tempo_theme::text;

use crate::components::Found;
use crate::jobs::State;
use crate::pages::components::ComponentsPage;
use crate::pages::import::{Asking, Import};
use crate::pages::welcome::{Step, Welcome};
use crate::{App, Page};

/// The launcher in a data directory of its own, and the painter of its window.
struct Window {
    app: App,
    ctx: egui::Context,
    render: EguiSoftwareRender,
    /// The window's size in points, and the pixels to a point.
    size: (u32, u32),
    scale: u32,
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
        Window::keeping(data, settings)
    }

    /// A window that keeps its files in `data`, made anew.
    fn keeping(data: PathBuf, settings: &str) -> Window {
        let _ = std::fs::remove_dir_all(&data);
        let game = data.join("game").join("game.exe");
        std::fs::create_dir_all(game.parent().unwrap()).unwrap();
        std::fs::write(&game, "a program").unwrap();
        // The manifest a game's folder holds, so Play does not say it is missing.
        let manifest = "<Game><TitleId>0000ABCD</TitleId></Game>";
        std::fs::write(game.with_file_name("MicrosoftGame.config"), manifest).unwrap();
        let tempo = data.join("tempo.exe");
        std::fs::write(&tempo, "tempo").unwrap();
        // Every vendor's files by their names, and the components found to be installed, so Play
        // asks for none.
        for c in &crate::components::ALL {
            let folder = c.folder.beside(&data);
            std::fs::create_dir_all(&folder).unwrap();
            for f in c.files {
                std::fs::write(folder.join(f.name), "").unwrap();
            }
        }
        let mut app = App::at(Ok(data.clone()), Some(data.join("cache")), tempo);
        app.choices.game = Some(game.clone());
        app.choices.check_updates = false;
        // (this computer is not asked about)
        app.system = Some(Arc::new(OnceLock::new()));
        app.play = crate::pages::play::Play::known(&game, "1.0.2.1 (Series X)");
        app.components = ComponentsPage::at([const { Found::Installed }; 6]);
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
            scale: 1,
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
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                vec2(width as f32, height as f32),
            )),
            time: Some(self.time),
            focused: true,
            events,
            ..Default::default()
        };
        let root = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        root.native_pixels_per_point = Some(self.scale as f32);
        let (width, height) = (width * self.scale, height * self.scale);
        let app = &mut self.app;
        let out = self.ctx.run_ui(input, |ui| {
            app.watch(ui.ctx());
            app.whole(ui);
        });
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

    /// Turns what is under `at` down to its end with the wheel.
    fn turn_down(&mut self, at: Pos2) {
        self.point(at);
        self.frame(vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Page,
            delta: vec2(0.0, -4.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        }]);
        for _ in 0..8 {
            self.rest();
        }
    }

    /// Writes the frame as it stands to `target/launcher-samples/<name>.ppm`.
    fn picture(&mut self, name: &str) {
        let to = samples_folder();
        std::fs::create_dir_all(&to).unwrap();
        let pixels = self.rest();
        let (width, height) = (self.size.0 * self.scale, self.size.1 * self.scale);
        let mut ppm = format!("P6 {width} {height} 255\n").into_bytes();
        ppm.extend(pixels.iter().flat_map(|p| p[..3].to_vec()));
        std::fs::write(to.join(format!("{name}.ppm")), ppm).unwrap();
    }
}

/// Settings' page `i` in the column of them: under the search and the presets, 38 apart.
fn settings_page(i: usize) -> Pos2 {
    pos2(80.0, PRESETS_FIELD.y + 57.0 + 38.0 * i as f32)
}

/// The list of what this computer speaks for, under the pages and a line.
fn this_pc_s_list() -> Pos2 {
    settings_page(tempo_game::settings::Page::ALL.len()) + vec2(0.0, 17.0)
}

/// The field of the presets, under the search over Settings' pages.
const PRESETS_FIELD: Pos2 = pos2(120.0, 129.0);

/// Where the pictures are written.
fn samples_folder() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/launcher-samples")
}

/// A few options away from their defaults.
const CHANGED: &str = "[display]\nframe_rate = 60\nupscaler = dlss\n\
    upscaler_mode = balanced\nray_reconstruction = on\n[picture]\nmotion_blur = off\n\
    [light]\nrt_reflection_rays = 1 a pixel\n";

#[test]
fn a_press_on_a_control_is_written_to_the_settings_file() {
    let mut w = Window::new("press", "[shadows]\ndirectional_shadow_quality = high\n");
    w.app.page = Page::Settings;
    w.rest();
    // The page whose first row is that one.
    let shadows = tempo_game::settings::Page::Shadows;
    let pages = tempo_game::settings::Page::ALL;
    w.press(settings_page(
        pages.iter().position(|&p| p == shadows).unwrap(),
    ));
    // Under the first heading; the row's buttons end at the list's right, the last one another
    // choice.
    let row = 58.0 + 46.0 + 22.0;
    w.press(pos2(1120.0 - 270.0 - 28.0 - 20.0, row));
    let file = tempo_game::settings::file::File::parse(&w.settings());
    let key = "directional_shadow_quality";
    let chosen = file.entries().find(|e| e.key == key).unwrap().value;
    let last = tempo_game::settings::SETTINGS
        .iter()
        .find(|s| s.key == key)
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
        Page::Benchmark,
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

/// A page turned down leaves the others at their top.
#[test]
fn a_page_opens_at_its_top_whatever_another_was_turned_to() {
    let mut w = Window::new("turned", "");
    w.size = (980, 600);
    w.app.shaders = crate::pages::shaders::ShadersPage::counted(Vec::new());
    let at = pos2(490.0, 400.0);
    w.point(at);
    w.app.page = Page::System;
    for _ in 0..8 {
        w.rest();
    }
    let top = w.rest();
    w.app.page = Page::Mods;
    let mods = w.rest();
    w.turn_down(at);
    assert!(w.rest() != mods, "the page of the mods did not turn");
    w.app.page = Page::System;
    for _ in 0..8 {
        w.rest();
    }
    assert!(w.rest() == top, "the System page opened turned down");
}

/// A profile is made on its page with a press and a name typed, and made the one the game opens
/// with by its button.
#[test]
fn a_profile_is_made_and_put_in_use_on_its_page() {
    use tempo_core::profiles;
    let mut w = Window::new("made", "");
    w.app.page = Page::Profiles;
    w.rest();
    // "New profile" under the one profile: the list starts 16 under the bar, a row is 56 high and
    // 2 from the next, with 2 more before it.
    w.press(pos2(150.0, 58.0 + 16.0 + 58.0 + 2.0 + 28.0));
    w.rest();
    w.frame(vec![Event::Text("Rafa".to_owned())]);
    w.frame(vec![Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    let names: Vec<String> = profiles::list(&w.data)
        .unwrap()
        .into_iter()
        .map(|p| p.gamertag)
        .collect();
    assert_eq!(names, ["Player", "Rafa"]);
    assert_eq!(profiles::in_use(&w.data).unwrap().gamertag, "Player");
    // The new profile is shown, not in use: its button, under its name beside the picture, makes
    // it so.
    w.rest();
    w.press(pos2(312.0 + 32.0 + 96.0 + 22.0 + 20.0, 58.0 + 32.0 + 74.0));
    assert_eq!(profiles::in_use(&w.data).unwrap().gamertag, "Rafa");
}

/// Four profiles with saves of their own, the second in use, as an evening of play leaves them.
fn people(w: &Window) -> Vec<tempo_core::profiles::Profile> {
    use tempo_core::profiles;
    for name in ["Marina", "Téo", "Dona Lu"] {
        profiles::create(&w.data, name).unwrap();
    }
    let list = profiles::list(&w.data).unwrap();
    profiles::use_profile(&w.data, list[1].xuid).unwrap();
    let saves = w.app.title_folder().unwrap().join("saves");
    let now = std::time::SystemTime::now();
    for (n, bytes, hours) in [(0, 3_250_000, 50), (1, 13_000_000, 14), (2, 29_400_000, 1)] {
        let folder = profiles::saves_folder(&saves, list[n].xuid);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("slot0.sav");
        std::fs::write(&file, vec![0u8; bytes]).unwrap();
        let then = now - Duration::from_secs(hours * 3600);
        let file = std::fs::File::options().write(true).open(&file).unwrap();
        file.set_modified(then).unwrap();
    }
    list
}

/// A folder of the project `project` as a player of another tells it, its first player's saves for
/// the window's game `bytes` large and last written `hours` ago.
fn theirs(w: &Window, project: &str, bytes: usize, hours: u64) -> PathBuf {
    let folder = w.data.join("others").join(project);
    let title = w.app.title_folder().unwrap();
    let player = folder.join("data").join(title.file_name().unwrap());
    let player = tempo_core::profiles::saves_folder(&player.join("saves"), 0x0009_0000_0000_0001);
    let save = player.join("00000000-0000-0000-0000-00000000abcd/slot~0123456789abcdef/v3");
    std::fs::create_dir_all(&save).unwrap();
    std::fs::write(save.join("0"), vec![7u8; bytes]).unwrap();
    let file = std::fs::File::options()
        .write(true)
        .open(save.join("0"))
        .unwrap();
    let then = std::time::SystemTime::now() - Duration::from_secs(hours * 3600);
    file.set_modified(then).unwrap();
    folder
}

/// What was found of `projects`, each with its size and the hours since its last save.
fn saves_found(w: &Window, projects: &[(&str, usize, u64)]) -> Import {
    let mut import = Import::default();
    for (project, bytes, hours) in projects {
        import.look_in(&w.app, &theirs(w, project, *bytes, *hours));
    }
    import.chosen.clear();
    import
}

/// Presses down the column at `x` from `top` until `done`.
fn press_down(w: &mut Window, x: f32, top: f32, done: impl Fn(&Window) -> bool) {
    let mut y = top;
    while !done(w) {
        assert!(y < w.size.1 as f32, "nothing there does it");
        w.press(pos2(x, y));
        w.rest();
        y += 12.0;
    }
}

/// Waits for what goes on beside the window.
fn wait(w: &mut Window, done: impl Fn(&Window) -> bool) {
    for _ in 0..500 {
        w.rest();
        if done(w) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("it did not end");
}

/// The first start, pressed through from the welcome to Play: the player is named, another
/// project's saves are theirs, and the steps are not shown again.
#[test]
fn the_first_start_leads_to_play_with_a_name_and_the_saves_of_another_project() {
    use tempo_core::profiles;
    let step = |w: &Window| w.app.welcome.as_ref().map(Welcome::step);
    let mut w = Window::new("first", "");
    w.size = (980, 600);
    w.app.welcome = Some(Welcome::at(Step::Language));
    w.rest();
    let ini = |w: &Window| std::fs::read_to_string(w.data.join("launcher.ini")).unwrap();
    assert!(ini(&w).contains("welcomed = no"));
    // The button is the first thing under the words.
    press_down(&mut w, 60.0, 70.0, |w| step(w) != Some(Step::Language));
    assert_eq!(step(&w), Some(Step::Game));
    press_down(&mut w, 60.0, 70.0, |w| step(w) != Some(Step::Game));
    assert_eq!(step(&w), Some(Step::Name));
    w.frame(vec![Event::Text("Ana".to_owned())]);
    w.frame(vec![Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    w.rest();
    assert_eq!(step(&w), Some(Step::Saves));
    let ana = profiles::in_use(&w.data).unwrap();
    assert_eq!(
        (ana.xuid, ana.gamertag.as_str()),
        (0x0009_0000_0000_0001, "Ana")
    );

    // Two projects have saves: the first chosen is Ana's, the other gets a profile of its own.
    let import = saves_found(&w, &[("Darner", 3_000, 30), ("larp", 2_000, 400)]);
    w.app.welcome = Some(Welcome::with_saves(import));
    w.rest();
    // The switches, at the right of the two rows that stand in the middle of the panel.
    let brought = |w: &Window, xuid: u64| {
        let title = w.app.title_folder().unwrap();
        profiles::saves(&profiles::saves_folder(&title.join("saves"), xuid)).bytes
    };
    let middle = (58.0 + 600.0 - 88.0) / 2.0 - 16.0;
    for row in [middle - 40.0, middle + 40.0] {
        w.press(pos2(980.0 - 28.0 - 10.0 - 14.0 - 20.0, row));
        w.rest();
    }
    let import = |w: &Window| w.app.welcome.as_ref().and_then(Welcome::import).cloned();
    press_down(&mut w, 60.0, 70.0, |w| {
        import(w).is_some_and(|i| i.going() || !i.came.is_empty())
    });
    wait(&mut w, |w| import(w).is_some_and(|i| !i.going()));
    assert_eq!(brought(&w, ana.xuid), 3_000);
    assert_eq!(brought(&w, ana.xuid + 1), 2_000);
    assert_eq!(profiles::list(&w.data).unwrap()[1].gamertag, "larp");
    assert_eq!(profiles::in_use(&w.data).unwrap(), ana);

    press_down(&mut w, 60.0, 70.0, |w| step(w) != Some(Step::Saves));
    assert_eq!(step(&w), Some(Step::Components));
    // (this computer has not answered, so there is nothing the button could download)
    press_down(&mut w, 60.0, 70.0, |w| step(w).is_none());
    assert!(w.app.page == Page::Play);
    assert!(ini(&w).contains("welcomed = yes"));
}

/// A player with a name and saves goes through the steps again: all they have stays, saves of
/// another project go into a profile of their own, and a launcher closed half way opens on Play.
#[test]
fn the_steps_gone_through_again_leave_what_the_player_has() {
    use tempo_core::profiles;
    let step = |w: &Window| w.app.welcome.as_ref().map(Welcome::step);
    let mut w = Window::new("again", "");
    let list = people(&w);
    w.app.reload_profiles();
    let own = profiles::in_use(&w.data).unwrap();
    let kept = |w: &Window| {
        let title = w.app.title_folder().unwrap();
        profiles::saves(&profiles::saves_folder(&title.join("saves"), own.xuid)).bytes
    };
    let bytes = kept(&w);
    assert!(bytes > 0);
    crate::pages::welcome::again(&mut w.app);
    w.rest();
    assert_eq!(w.app.choices.welcomed, Some(true));
    for next in [Step::Game, Step::Name, Step::Saves] {
        press_down(&mut w, 60.0, 70.0, |w| step(w) == Some(next));
    }
    assert_eq!(
        profiles::in_use(&w.data).unwrap(),
        own,
        "the name as it was"
    );

    let import = saves_found(&w, &[("larp", 2_000, 400)]);
    w.app.welcome = Some(Welcome::with_saves(import));
    w.rest();
    let row = (58.0 + 720.0 - 88.0) / 2.0 - 16.0;
    w.press(pos2(1120.0 - 28.0 - 10.0 - 14.0 - 20.0, row));
    let import = |w: &Window| w.app.welcome.as_ref().and_then(Welcome::import).cloned();
    press_down(&mut w, 60.0, 70.0, |w| {
        import(w).is_some_and(|i| i.going() || !i.came.is_empty())
    });
    wait(&mut w, |w| import(w).is_some_and(|i| !i.going()));
    assert_eq!(kept(&w), bytes);
    assert_eq!(profiles::list(&w.data).unwrap().len(), list.len() + 1);
    assert_eq!(profiles::in_use(&w.data).unwrap(), own);
}

/// The way back, by the link and by the strip along the foot, and the way past all the steps.
#[test]
fn the_first_start_s_steps_can_be_gone_back_to_and_passed_by() {
    let step = |w: &Window| w.app.welcome.as_ref().map(Welcome::step);
    let mut w = Window::new("first-back", "");
    w.app.welcome = Some(Welcome::at(Step::Saves));
    w.rest();
    // The third of the five cells, then the first; the last was not come to yet.
    let cell = |n: f32| pos2(1120.0 / 5.0 * (n + 0.5), 720.0 - 44.0);
    w.press(cell(4.0));
    assert_eq!(step(&w), Some(Step::Saves));
    w.press(cell(2.0));
    assert_eq!(step(&w), Some(Step::Name));
    w.press(cell(0.0));
    assert_eq!(step(&w), Some(Step::Language));
    // At the bar's right.
    w.press(pos2(1120.0 - 28.0 - 10.0, 29.0));
    assert_eq!(step(&w), None);
    assert!(w.app.page == Page::Play && w.app.choices.welcomed == Some(true));
}

/// A profile that has saves gets another project's in its place on the Profiles page only when the
/// player says so, and is told where its own are kept.
#[test]
fn saves_are_brought_over_a_profile_s_own_only_as_the_player_says() {
    use tempo_core::profiles;
    let mut w = Window::new("import", "");
    let list = people(&w);
    w.app.reload_profiles();
    w.app.page = Page::Profiles;
    w.rest();
    let title = w.app.title_folder().unwrap();
    let bytes =
        |xuid: u64| profiles::saves(&profiles::saves_folder(&title.join("saves"), xuid)).bytes;
    let ask = |w: &mut Window| {
        let mut import = saves_found(w, &[("larp", 2_000, 400)]);
        import.chosen = vec![0];
        w.app.profiles_page.importing = Some(Asking::with(&w.app, list[1].clone(), import));
        w.rest();
        w.rest();
    };
    // Its button is at its foot.
    let go = |w: &mut Window| {
        let id = egui::Id::new("import saves");
        let question = w.ctx.memory(|m| m.area_rect(id)).unwrap();
        w.press(question.left_bottom() + vec2(24.0 + 20.0, -24.0 - 18.0));
        wait(w, |w| {
            let asking = w.app.profiles_page.importing.as_ref();
            asking.is_some_and(Asking::answered)
        });
        assert_eq!(w.app.profiles.len(), 5);
    };
    // As it opens, they go into a profile of their own.
    ask(&mut w);
    go(&mut w);
    assert_eq!(
        (bytes(list[1].xuid), bytes(list[3].xuid + 1)),
        (13_000_000, 2_000)
    );
    assert!(!title.join("save-backups").exists());
    // And over the profile's own where that is chosen.
    ask(&mut w);
    if let Some(asking) = &mut w.app.profiles_page.importing {
        asking.over_its_own();
    }
    go(&mut w);
    assert_eq!(bytes(list[1].xuid), 2_000);
    let kept = crate::saves::folders_in(&title.join("save-backups"));
    assert_eq!(profiles::saves(&kept[0]).bytes, 13_000_000);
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
    w.press(this_pc_s_list());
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

/// A preset taken in Settings goes by the card, leaves the rest as it is and keeps the player's own
/// choices, which `Custom` brings back.
#[test]
fn a_preset_is_taken_and_the_player_s_own_choices_brought_back() {
    let mut w = Window::new("presets", CHANGED);
    // The list opens under its field, a line every 26: the consoles', the PC's, the player's own.
    let take = |w: &mut Window, i: usize| {
        w.press(PRESETS_FIELD);
        w.rest();
        w.press(PRESETS_FIELD + vec2(0.0, 45.0 + 26.0 * i as f32));
        w.rest();
    };
    let chosen = |w: &Window, key: &str| -> String {
        let file = tempo_game::settings::file::File::parse(&w.settings());
        let of = file.entries().filter(|e| e.key == key).last();
        of.map_or("default".to_owned(), |e| e.value.to_owned())
    };
    w.app.page = Page::Settings;
    w.app.system = Some(Arc::new(OnceLock::new()));
    w.rest();
    // The computer has not answered yet: nothing is written.
    take(&mut w, 3);
    assert_eq!(w.app.preset, Some(Preset::Ps5Pro));
    assert_eq!(w.settings(), CHANGED);
    let _ = w.app.system.as_ref().unwrap().set(Ok(this_pc()));
    w.rest();
    assert_eq!(w.app.preset, None);
    for (key, text) in [
        ("upscaler", "dlss"),
        ("upscaler_mode", "quality"),
        ("rt_local_shadows", "medium"),
        ("rt_reflection_rays", "default"),
        ("frame_rate", "60"),
        ("motion_blur", "off"),
    ] {
        assert_eq!(chosen(&w, key), text, "{key}");
    }
    take(&mut w, 0);
    assert_eq!(chosen(&w, "console"), "series s");
    assert_eq!(chosen(&w, "upscaler"), "default");
    take(&mut w, 6);
    for line in CHANGED.lines().filter(|l| l.contains('=')) {
        assert!(w.settings().lines().any(|l| l == line), "{line}");
    }
    assert_eq!(chosen(&w, "console"), "default");
    assert_eq!(chosen(&w, "rt_local_shadows"), "default");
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
        w.press(settings_page(i));
        w.point(pos2(320.0, 104.0));
        w.picture(&format!("settings-{i:02}-{}", page.section()));
    }
    w.press(this_pc_s_list());
    w.picture("settings-this-pc-asked");
    let _ = w.app.system.as_ref().unwrap().set(Ok(this_pc()));
    w.point(pos2(320.0, 180.0));
    w.picture("settings-this-pc");
    w.press(this_pc_s_list() + vec2(0.0, 38.0));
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
    w.app.page = Page::System;
    w.app.textures.state = State::Running {
        since: Instant::now(),
    };
    let line = "textures       21513 of 59334 read".to_owned();
    w.app.textures.log.lock().unwrap().lines.push_back(line);
    w.picture("system-packing");
    w.app.page = Page::Play;
    w.picture("play-packing");
    w.app.textures = Default::default();
    w.size = (980, 600);
    w.app.page = Page::Play;
    w.picture("least-play");
    w.app.page = Page::Settings;
    w.picture("least-settings");
    preset_samples();
    profile_samples();
    benchmark_samples();
}

/// A made-up run of the benchmark, its frames `share` as long as another's: no measurement.
fn a_run(taken: &str, share: f32) -> tempo_core::benchmark::Report {
    use tempo_core::benchmark::{Report, Scene, System};
    let scenes = [
        ("pool", 14.0, 18.5, 17.8, 10_300),
        ("neon", 14.0, 17.2, 16.6, 7_400),
        ("rain", 14.0, 16.0, 13.1, 5_100),
        ("noon", 14.0, 12.4, 12.1, 4_600),
        ("beach", 12.0, 10.8, 7.9, 2_300),
        ("house", 14.0, 11.6, 8.2, 2_700),
        ("wild", 12.0, 14.9, 8.8, 3_100),
        ("drive", 15.0, 13.3, 13.0, 4_800),
    ];
    let scenes = scenes.map(
        |(id, seconds, frame, processor, draws): (&str, f32, f32, f32, u32)| {
            let (mut frames, mut at) = (Vec::new(), 0.0f32);
            while at < seconds * 1000.0 {
                let n = frames.len() as f32;
                let sway = 1.0 + 0.09 * (n / 71.0).sin() + 0.05 * (n / 13.0).cos();
                let held = if frames.len() % 331 == 200 { 2.1 } else { 1.0 };
                let took = frame * share * sway * held;
                frames.push((took * 1000.0) as u32);
                at += took;
            }
            Scene {
                id: id.to_owned(),
                frames,
                card_ms: frame * share * 0.93,
                processor_ms: processor * share,
                card_clock: if draws > 5_000 { 2_310 } else { 2_745 },
                draws,
                card_memory: 9_800_000_000,
                card_budget: 23_000_000_000,
                memory: 14_200_000_000,
                ..Default::default()
            }
        },
    );
    Report {
        taken: taken.to_owned(),
        tempo: "0.7.0".to_owned(),
        set: "sample".to_owned(),
        system: System {
            card: "NVIDIA GeForce RTX 4070".to_owned(),
            driver: "616.02".to_owned(),
            card_memory: 12 << 30,
            processor: "AMD Ryzen 5 7600 6-Core Processor".to_owned(),
            threads: 12,
            memory: 32 << 30,
            windows: 26200,
        },
        output: [3840, 2160],
        settings: [("upscaler", "dlss"), ("upscaler_mode", "balanced")]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .to_vec(),
        scenes: scenes.to_vec(),
    }
}

fn benchmark_samples() {
    let mut w = Window::new("benchmark-samples", CHANGED);
    w.app.page = Page::Benchmark;
    w.picture("benchmark-none");
    w.app.measuring = true;
    w.app.game.state = State::Running {
        since: Instant::now(),
    };
    w.picture("benchmark-running");
    w.app.measuring = false;
    w.app.game = Default::default();
    a_run("2026-12-24 18-05-10", 1.0).write(&w.data).unwrap();
    w.app.benchmark.look_again();
    w.picture("benchmark-one");
    a_run("2026-12-24 21-40-33", 0.91).write(&w.data).unwrap();
    w.app.benchmark.look_again();
    w.size = (1120, 1500);
    w.point(pos2(600.0, 330.0));
    w.picture("benchmark-two");
    w.size = (980, 600);
    w.picture("least-benchmark");
}

/// The places of the components in their table.
const AGILITY: usize = 0;
const STREAMLINE: usize = 1;
const FSR: usize = 2;
const XESS: usize = 3;
const PACKS: usize = 4;
const SDL: usize = 5;

/// The components of a window whose `without` files are gone from the disk too: `found` is each
/// one's folder in the order of the table.
fn found(w: &mut Window, without: &[(usize, &str)], found: [Found; 6]) {
    for (i, file) in without {
        let folder = crate::components::ALL[*i].folder.beside(&w.data);
        std::fs::remove_file(folder.join(file)).unwrap();
    }
    w.app.components = ComponentsPage::at(found);
}

/// A folder an older version of tempo filled, `missing` a file it had no use for.
fn old(missing: &'static str) -> Found {
    Found::Other {
        missing: Vec::from_iter((!missing.is_empty()).then_some(missing)),
        changed: vec!["one.dll", "another.dll"],
    }
}

/// Play, the bar and the System page ask for what the choices and the computer make of what the
/// folders hold; nothing is asked for what was never installed and nobody needs.
#[test]
fn a_component_is_asked_for_by_what_was_chosen() {
    use Found::{Installed, Missing};
    let mut w = Window::new("asked-for", CHANGED);
    w.app.system = Some(Arc::new(OnceLock::from(Ok(this_pc()))));
    w.rest();
    assert_eq!(w.app.components.asking(), [0; 0]);
    let nothing = [const { Missing }; 6];
    found(&mut w, &[], nothing.clone());
    w.rest();
    // DLSS is chosen; the Agility SDK is only said to suit this computer.
    assert_eq!(w.app.components.asking(), [STREAMLINE]);
    assert_eq!(w.app.components.recommended_and_missing(), [AGILITY]);
    // An old one is asked for whoever needs it, after the one a choice waits for.
    let folders = [old(""), Missing, Missing, old(""), Missing, Missing];
    found(&mut w, &[], folders);
    w.rest();
    assert_eq!(w.app.components.asking(), [STREAMLINE, AGILITY, XESS]);
    // Another choice, taken in the settings file, is followed; one that does not count, for the
    // option it hangs on, is not.
    let file = w.app.title_folder().unwrap().join("settings.ini");
    let chosen = "[display]\nupscaler = fsr\nframe_generation = 2x\nframe_generator = xess\n";
    std::fs::write(&file, chosen).unwrap();
    found(&mut w, &[], nothing.clone());
    w.rest();
    assert_eq!(w.app.components.asking(), [FSR, XESS]);
    std::fs::write(&file, chosen.replace("fsr", "the game's")).unwrap();
    w.rest();
    assert_eq!(w.app.components.asking(), [0; 0]);
    std::fs::write(&file, "[launch]\ntexture_packs = on\nsafe_mode = on\n").unwrap();
    w.rest();
    assert_eq!(w.app.components.asking(), [PACKS]);
    let whole = [Installed, Installed, Missing, Missing, Installed, Missing];
    found(&mut w, &[], whole);
    w.rest();
    assert_eq!(w.app.components.asking(), [0; 0]);
    assert_eq!(w.app.components.recommended_and_missing(), [0; 0]);
}

/// The launcher reads the folders by itself as it opens, whatever page it opens at.
#[test]
fn the_components_are_looked_at_as_the_launcher_opens() {
    let mut w = Window::new("looked-at", CHANGED);
    w.app.components = ComponentsPage::default();
    std::fs::remove_dir_all(w.data.join("xess")).unwrap();
    for _ in 0..200 {
        w.rest();
        std::thread::sleep(Duration::from_millis(10));
        if !w.app.components.asking().is_empty() {
            break;
        }
    }
    // Empty files are of no version pinned; XeSS is not there, and nothing needs it.
    let asking = w.app.components.asking();
    assert_eq!(asking, [STREAMLINE, AGILITY, FSR, PACKS, SDL]);
}

/// The first start's last step installs what the card on Play would speak of, and what it has
/// told is not told again there; an install still under way is.
#[test]
fn the_first_start_s_components_are_the_ones_play_speaks_of() {
    use crate::components::Install;
    use Found::{Installed, Missing};
    let mut w = Window::new("first-components", "");
    w.size = (980, 600);
    w.app.system = Some(Arc::new(OnceLock::from(Ok(this_pc()))));
    let step = |w: &mut Window, streamline: Found, job: Option<Install>| {
        let page =
            ComponentsPage::at([Installed, streamline, Missing, old(""), Missing, Installed]);
        w.app.components = page.with(Vec::from_iter(job.map(|job| (STREAMLINE, job))));
        w.app.welcome = Some(Welcome::at(Step::Components));
        w.rest();
    };
    let ended = |how: Result<(), String>| {
        let job = Install::new(1);
        job.outcome.set(how).unwrap();
        job
    };
    // XeSS, of another version, is Play's to speak of: this computer has no need of it.
    step(&mut w, Missing, None);
    assert_eq!(w.app.components.lacking(), [STREAMLINE]);
    step(&mut w, old("sl.dlss.dll"), None);
    assert_eq!(w.app.components.lacking(), [STREAMLINE]);
    step(&mut w, Found::Newer(vec!["sl.dlss.dll"]), None);
    assert_eq!(w.app.components.lacking(), [0; 0]);

    // The button leads to Play once there is nothing to install, or while it is installed.
    step(&mut w, Installed, Some(ended(Ok(()))));
    press_down(&mut w, 60.0, 70.0, |w| w.app.welcome.is_none());
    assert!(!w.app.components.to_tell());
    step(&mut w, Missing, Some(Install::new(1)));
    press_down(&mut w, 60.0, 70.0, |w| w.app.welcome.is_none());
    assert!(w.app.components.installing() && w.app.components.to_tell());
}

/// How an install ended while another page was shown is told on Play, and not again after it.
#[test]
fn an_end_away_from_play_is_told_there() {
    use crate::components::Install;
    use Found::{Installed, Missing};
    let mut w = Window::new("ended-away", CHANGED);
    w.app.page = Page::Settings;
    w.rest();
    let failed = Install::new(1);
    failed.outcome.set(Err("lost".to_owned())).unwrap();
    let found = [Installed, old(""), Missing, Missing, Missing, Installed];
    w.app.components = ComponentsPage::at(found).with(vec![(STREAMLINE, failed)]);
    for (page, to_tell) in [
        (Page::Profiles, true),
        (Page::Play, true),
        (Page::Settings, false),
    ] {
        w.app.page = page;
        w.rest();
        assert_eq!(w.app.components.to_tell(), to_tell);
    }
}

/// The components on Play and on their own page, in each way they can stand, at the least window
/// and a large one: `cargo test -p tempo-launcher component_samples -- --ignored`, in the language
/// of `TEMPO_LANGUAGE`.
#[test]
#[ignore = "writes pictures to look at"]
fn component_samples() {
    use crate::components::Install;
    use Found::{Installed, Missing};
    let language = std::env::var(text::VARIABLE)
        .ok()
        .and_then(|code| text::Language::from_code(&code));
    text::set(language.unwrap_or(text::Language::En));
    let code = text::language().code();
    let mb = |i: usize| crate::components::ALL[i].download_bytes();
    let going = |i: usize, done: u64| {
        let job = Install::new(mb(i));
        let mut progress = job.progress.lock().unwrap();
        progress.step = "…".to_owned();
        progress.from = Some(crate::components::ALL[i].host().to_owned());
        progress.arrived_over(done, Duration::from_secs(5));
        drop(progress);
        job
    };
    let ended = |i: usize, how: Result<(), String>| {
        let job = Install::new(mb(i));
        job.outcome.set(how).unwrap();
        job
    };
    let lost = text::trf(
        "launcher.components.not_reached",
        &[
            &"github.com",
            &"io: No such host is known. (os error 11001)",
        ],
    );
    let after = ["tempo-launcher", "--updated-from", "v0.0.1"].map(str::to_owned);
    for (size, name) in [((980, 600), "least"), ((1360, 900), "large")] {
        let mut w = Window::new(&format!("components-{code}-{name}"), CHANGED);
        w.size = size;
        w.app.system = Some(Arc::new(OnceLock::from(Ok(this_pc()))));
        w.rest();
        let picture = |w: &mut Window, what: &str, both: bool| {
            w.app.page = Page::Play;
            w.point(pos2(4.0, 400.0));
            w.picture(&format!("components-{code}-{name}-play-{what}"));
            if both {
                let news = std::mem::take(&mut w.app.components);
                (w.app.page, w.app.system_tab) =
                    (Page::System, crate::pages::system::Tab::Components);
                w.rest();
                w.app.components = news;
                w.picture(&format!("components-{code}-{name}-page-{what}"));
            }
        };
        // DLSS chosen, a file of it not there, and FSR to run instead.
        let one = || {
            let streamline = old("sl.dlss.dll");
            [
                Installed, streamline, Installed, Missing, Missing, Installed,
            ]
        };
        found(&mut w, &[(STREAMLINE, "sl.dlss.dll")], one());
        picture(&mut w, "one", true);
        let several = || {
            let streamline = old("sl.dlss.dll");
            [old(""), streamline, Missing, old(""), Missing, Installed]
        };
        found(&mut w, &[], several());
        picture(&mut w, "several", true);
        w.app.components = ComponentsPage::at(one()).kept(STREAMLINE, 120_000_000);
        picture(&mut w, "partly", false);
        w.app.components = ComponentsPage::at(several()).with(vec![
            (STREAMLINE, going(STREAMLINE, 120_000_000)),
            (AGILITY, Install::new(mb(AGILITY))),
            (XESS, Install::new(mb(XESS))),
        ]);
        picture(&mut w, "going", true);
        w.app.components = ComponentsPage::at(one())
            .with(vec![(STREAMLINE, ended(STREAMLINE, Err(lost.clone())))]);
        picture(&mut w, "failed", true);
        let whole = || [Installed, Installed, Missing, Missing, Missing, Installed];
        w.app.components = ComponentsPage::at(whole()).with(vec![
            (AGILITY, ended(AGILITY, Ok(()))),
            (STREAMLINE, ended(STREAMLINE, Ok(()))),
        ]);
        picture(&mut w, "done", false);
        // Only suited to this computer, the Agility SDK is a line under the button.
        w.app.components =
            ComponentsPage::at([Missing, Installed, Missing, Missing, Missing, Missing]);
        picture(&mut w, "recommended", true);
        // The launcher an update of tempo has just started: the next version's Agility SDK.
        w.app.updates = crate::pages::updates::UpdatesPage::started_with(after.clone());
        w.app.components =
            ComponentsPage::at([old(""), Installed, Missing, Missing, Missing, Installed]);
        picture(&mut w, "updated", false);
        (w.app.page, w.app.system_tab) = (Page::System, crate::pages::system::Tab::Updates);
        w.picture(&format!("components-{code}-{name}-updates-tab"));
    }
}

/// The upscaler's row on the Display page: under the first heading, its three rows and a gap.
const UPSCALER_ROW: f32 = 58.0 + 20.0 + 26.0 + 3.0 * 44.0 + 14.0 + 22.0;

/// A file of Streamline's that an older version did not need.
fn newer_file(w: &Window) -> PathBuf {
    let streamline = tempo_core::vendor::STREAMLINE.beside(&w.data);
    streamline.join("sl.dlss.dll")
}

#[test]
fn an_upscaler_is_there_to_be_chosen_once_its_files_are() {
    let mut w = Window::new("files", "upscaler = the game's\n");
    let newer = newer_file(&w);
    std::fs::remove_file(&newer).unwrap();
    w.app.page = Page::Settings;
    w.rest();
    w.press(settings_page(0));
    let asked = w.app.system.clone().unwrap();
    // Every place along the row's buttons, from the right.
    let chosen = |w: &mut Window| -> Vec<String> {
        let places = (0..16).map(|i| 1120.0 - 270.0 - 40.0 - 20.0 * i as f32);
        let mut chosen = Vec::new();
        for x in places {
            w.press(pos2(x, UPSCALER_ROW));
            let file = tempo_game::settings::file::File::parse(&w.settings());
            let of = file.entries().filter(|e| e.key == "upscaler").last();
            chosen.push(of.unwrap().value.to_owned());
        }
        chosen.dedup();
        chosen
    };
    let without = chosen(&mut w);
    assert!(without.contains(&"fsr".to_owned()), "{without:?}");
    assert!(!without.contains(&"dlss".to_owned()), "{without:?}");
    assert!(Arc::ptr_eq(&asked, w.app.system.as_ref().unwrap()));
    // The components are installed while the page is open: what a run finds is asked again.
    std::fs::write(&newer, "").unwrap();
    let with = chosen(&mut w);
    assert!(with.contains(&"dlss".to_owned()), "{with:?}");
    assert!(!Arc::ptr_eq(&asked, w.app.system.as_ref().unwrap()));
}

/// The upscalers that cannot run here, and what is said of them, in the language of
/// `TEMPO_LANGUAGE`: `cargo test -p tempo-launcher lacking_samples -- --ignored`.
#[test]
#[ignore = "writes pictures to look at"]
fn lacking_samples() {
    if let Some(language) = std::env::var(text::VARIABLE)
        .ok()
        .and_then(|code| text::Language::from_code(&code))
    {
        text::set(language);
    }
    let settings = |w: &mut Window, size| {
        w.size = size;
        w.app.page = Page::Settings;
        w.rest();
        w.press(settings_page(0));
    };
    // DLSS chosen, its folder an older version's: the page, then the mouse over the choice.
    for (name, size) in [("lacking", (1120, 720)), ("lacking-least", (980, 600))] {
        let mut w = Window::new(name, CHANGED);
        std::fs::remove_file(newer_file(&w)).unwrap();
        settings(&mut w, size);
        w.point(pos2(320.0, UPSCALER_ROW));
        w.picture(name);
        let button = pos2(size.0 as f32 - 270.0 - 160.0, UPSCALER_ROW);
        for _ in 0..6 {
            w.point(button);
            w.rest();
        }
        w.picture(&format!("{name}-tooltip"));
    }
    // Another maker's card, without XeSS's files: a reason of each kind.
    let mut w = Window::new("lacking-card", "upscaler = dlss\nframe_generation = 2x\n");
    let xess = tempo_core::vendor::XESS.beside(&w.data);
    std::fs::remove_dir_all(xess).unwrap();
    let radeon = "adapter AMD Radeon RX 9070 XT\nvendor 1002\nfsr yes\n\
                  dlss no: the host card is AMD's, not NVIDIA's\n";
    settings(&mut w, (1120, 860));
    w.app.system = Some(Arc::new(OnceLock::from(Ok(crate::system::System::parse(
        radeon,
    )))));
    w.point(pos2(320.0, UPSCALER_ROW));
    w.picture("lacking-card");
    // Ray Reconstruction on, which the driver refuses; the generator of frames too.
    let text = "upscaler = dlss\nray_reconstruction = on\nframe_generation = 2x\n\
                frame_generator = dlss\n";
    let mut w = Window::new("lacking-rr", text);
    settings(&mut w, (1120, 860));
    w.app.system = Some(Arc::new(OnceLock::from(Ok(crate::system::System::parse(
        "adapter NVIDIA GeForce RTX 4090\nvendor 10DE\nfsr yes\ndlss yes\n\
         dlss-rr no: not on this driver\ndlss-fg no: not on this driver\n",
    )))));
    w.point(pos2(320.0, UPSCALER_ROW + 3.0 * 44.0));
    w.picture("lacking-rr");
    // Nothing but the game's own.
    let mut w = Window::new("lacking-all", CHANGED);
    for folder in crate::system::UPSCALERS {
        std::fs::remove_dir_all(folder.beside(&w.data)).unwrap();
    }
    settings(&mut w, (980, 600));
    w.point(pos2(320.0, UPSCALER_ROW));
    w.picture("lacking-all");
    w.app.page = Page::Play;
    w.picture("lacking-play");
}

/// The benchmark's page alone, as [`launcher_samples`] writes it.
#[test]
#[ignore = "writes pictures to look at"]
fn launcher_benchmark_samples() {
    if let Some(language) = std::env::var(text::VARIABLE)
        .ok()
        .and_then(|code| text::Language::from_code(&code))
    {
        text::set(language);
    }
    benchmark_samples();
}

/// The Display page with each sharpener chosen, whose own dials show under it: `cargo test -p
/// tempo-launcher sharpener_samples -- --ignored`.
#[test]
#[ignore = "writes pictures to look at"]
fn sharpener_samples() {
    for sharpener in ["nis", "cas", "rcas", "lumasharpen"] {
        let name = format!("sharpener-{sharpener}");
        let mut w = Window::new(&name, &format!("sharpener = {sharpener}\n"));
        w.size = (1120, 1000);
        w.app.page = Page::Settings;
        w.rest();
        w.press(settings_page(0));
        w.picture(&name);
    }
}

/// A folder is moved from its page, and the launcher goes on with it there: `cargo test -p
/// tempo-launcher a_folder_is_moved -- --ignored`, alone, as it says for its process where tempo's
/// folders are.
#[test]
#[ignore = "changes the environment of its process"]
fn a_folder_is_moved_from_its_page_and_the_launcher_goes_on() {
    use crate::pages::{folders::FoldersPage, system::Tab};
    use tempo_core::folders::{Folder, Said, find};
    let mut w = Window::new("moved", "");
    let local = w.data.join("local");
    // SAFETY: this test is run alone: no other thread reads the environment.
    unsafe {
        std::env::set_var("LOCALAPPDATA", &local);
        for folder in Folder::ALL {
            std::env::remove_var(folder.variable());
        }
    }
    let shader = |cache: &std::path::Path| std::fs::read(cache.join("shaders/one")).ok();
    let (cache, data) = (local.join("tempo/cache"), local.join("tempo/data"));
    std::fs::create_dir_all(cache.join("shaders")).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(cache.join("shaders/one"), "a shader").unwrap();
    std::fs::write(data.join("launcher.ini"), "check_updates = off\n").unwrap();
    text::set(text::Language::En);
    w.app = App::new();
    assert_eq!(w.app.cache.as_ref(), Some(&cache));
    // "Move the files" is the first button of the question.
    let go = |w: &mut Window, folder: Folder, from: &std::path::Path, to: &std::path::Path| {
        w.app.system = Some(Arc::new(OnceLock::new()));
        (w.app.page, w.app.system_tab) = (Page::System, Tab::Folders);
        w.app.folders = FoldersPage::asking(folder, from, to, false);
        w.rest();
        for y in (300..490).step_by(12) {
            w.press(pos2(360.0, y as f32));
        }
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(20));
            w.rest();
        }
    };
    let far = w.data.join("far");
    go(&mut w, Folder::Cache, &cache, &far.join("cache"));
    assert_eq!(
        find(Folder::Cache).unwrap(),
        (far.join("cache"), Said::Player)
    );
    assert_eq!(w.app.cache, Some(far.join("cache")));
    assert_eq!(
        shader(&far.join("cache")).as_deref(),
        Some(&b"a shader"[..])
    );
    assert!(!cache.exists());
    go(&mut w, Folder::Data, &data, &far.join("data"));
    assert_eq!(w.app.data, Ok(far.join("data")));
    assert!(!w.app.choices.check_updates && !data.exists());
    assert!(w.app.page == Page::System && w.app.system_tab == Tab::Folders);
    // Back at its default, the file names it no more.
    go(&mut w, Folder::Cache, &far.join("cache"), &cache);
    assert_eq!(find(Folder::Cache).unwrap(), (cache.clone(), Said::Default));
    assert!(shader(&cache).is_some());
}

/// The Folders tab and what it asks, in every language: `cargo test -p tempo-launcher
/// folder_samples -- --ignored`. The folders shown are this computer's.
#[test]
#[ignore = "writes pictures to look at"]
fn folder_samples() {
    use crate::pages::{folders::FoldersPage, system::Tab};
    use tempo_core::folders::Folder;
    let was = text::language();
    let mut w = Window::new("folders", "");
    w.size = (980, 600);
    w.app.page = Page::System;
    w.app.system_tab = Tab::Folders;
    let (from, to) = (r"C:\Users\Player\AppData\Local\tempo", r"D:\Games\tempo");
    let [from, to] = [from, to].map(PathBuf::from);
    for language in text::Language::ALL {
        text::set(language);
        let name = |what: &str| format!("folders-{}-{what}", language.code());
        w.app.folders = FoldersPage::default();
        w.picture(&name("tab"));
        for used in [false, true] {
            let (folder, at) = match used {
                false => (Folder::Cache, "cache"),
                true => (Folder::Data, "data"),
            };
            w.app.folders = FoldersPage::asking(folder, &from.join(at), &to.join(at), used);
            w.picture(&name(at));
        }
    }
    w.app.folders = FoldersPage::default();
    text::set(text::Language::En);
    w.app.data = Err(r"the data folder chosen in the launcher, D:\Games\tempo\data, is not there: The system cannot find the path specified. (os error 3)".into());
    w.picture("folders-en-not-there");
    text::set(was);
}

/// The settings file with `preset` taken on a card with DLSS.
fn taken(preset: Preset) -> String {
    let mut file = tempo_game::settings::file::File::parse("");
    for (s, to) in preset.choices(Some("dlss")) {
        if let Some(i) = to {
            file.set(s.key, s.choices[i].text, s.place().unwrap().section.page);
        }
    }
    file.text()
}

/// Play and Settings with each preset in use, the list of them open, and the presets on Play in
/// every language.
fn preset_samples() {
    for (i, preset) in Preset::CONSOLES.into_iter().chain(Preset::PC).enumerate() {
        let mut w = Window::new("preset", &taken(preset));
        w.picture(&format!("preset-{i}-play"));
        w.app.page = Page::Settings;
        w.rest();
        w.press(settings_page(1));
        w.picture(&format!("preset-{i}-settings"));
    }
    let mut w = Window::new("preset-own", CHANGED);
    w.app.page = Page::Settings;
    w.rest();
    w.point(PRESETS_FIELD);
    for _ in 0..4 {
        w.rest();
    }
    w.picture("preset-own-hover");
    w.press(PRESETS_FIELD);
    w.picture("preset-own-list");
    let was = text::language();
    for language in text::Language::ALL {
        text::set(language);
        w.app.page = Page::Play;
        w.point(pos2(20.0, 300.0));
        w.picture(&format!("preset-in-{}-play", language.code()));
        w.app.page = Page::Settings;
        w.picture(&format!("preset-in-{}-settings", language.code()));
    }
    text::set(was);
}

/// The first start and the import on Profiles, in the language of `TEMPO_LANGUAGE` at three
/// sizes and in every language at the least: `cargo test -p tempo-launcher welcome_samples --
/// --ignored`. The saves shown are made up.
#[test]
#[ignore = "writes pictures to look at"]
fn welcome_samples() {
    let was = text::language();
    for (size, name) in [((1120, 720), "window"), ((1360, 900), "large")] {
        welcome_pictures(size, name);
    }
    for language in text::Language::ALL {
        text::set(language);
        welcome_pictures((980, 600), &format!("least-{}", language.code()));
    }
    text::set(was);
}

/// The first start's step of the components, in each way they can stand.
fn component_step_pictures(w: &mut Window, name: &str) {
    use crate::components::Install;
    use Found::{Installed, Missing};
    let mut show = |components: ComponentsPage, stands: &str| {
        w.app.components = components;
        w.app.welcome = Some(Welcome::at(Step::Components));
        for _ in 0..3 {
            w.rest();
        }
        w.picture(&format!("welcome-{name}-5-components{stands}"));
    };
    let with = |agility, streamline| {
        ComponentsPage::at([agility, streamline, Missing, Missing, Missing, Missing])
    };
    show(with(Missing, Missing), "");
    show(with(old(""), old("sl.dlss.dll")), "-old");
    let partly = with(Installed, Missing).kept(STREAMLINE, 120_000_000);
    show(partly, "-partly");
    let job = |i: usize| Install::new(crate::components::ALL[i].download_bytes());
    let going = job(STREAMLINE);
    {
        let mut progress = going.progress.lock().unwrap();
        progress.step = "…".to_owned();
        progress.from = Some(crate::components::ALL[STREAMLINE].host().to_owned());
        progress.arrived_over(120_000_000, Duration::from_secs(5));
    }
    let first = job(AGILITY);
    first.outcome.set(Ok(())).unwrap();
    let both = vec![(AGILITY, first), (STREAMLINE, going)];
    show(with(Installed, Missing).with(both), "-coming");
    let lost = text::trf(
        "launcher.components.not_reached",
        &[
            &"github.com",
            &"io: No such host is known. (os error 11001)",
        ],
    );
    let failed = job(STREAMLINE);
    failed.outcome.set(Err(lost)).unwrap();
    let failed = with(Installed, Missing).with(vec![(STREAMLINE, failed)]);
    show(failed, "-failed");
    show(with(Installed, Installed), "-ready");
}

fn welcome_pictures(size: (u32, u32), name: &str) {
    let mut w = Window::new("welcome", "");
    w.size = size;
    w.app.system = Some(Arc::new(OnceLock::from(Ok(this_pc()))));
    let show = |w: &mut Window, welcome: Welcome, step: &str| {
        w.app.welcome = Some(welcome);
        for _ in 0..3 {
            w.rest();
        }
        w.picture(&format!("welcome-{name}-{step}"));
    };
    show(&mut w, Welcome::at(Step::Language), "1-language");
    show(&mut w, Welcome::at(Step::Game), "2-game-found");
    let game = w.app.choices.game.take();
    show(&mut w, Welcome::at(Step::Game), "2-game");
    w.app.choices.game = game;
    show(&mut w, Welcome::at(Step::Name), "3-name");
    tempo_core::profiles::rename(&w.data, w.app.in_use, "Rafa").unwrap();
    w.app.reload_profiles();
    let none = Import::default();
    show(&mut w, Welcome::with_saves(none), "4-saves-none");
    let projects = [
        ("Darner", 12_400_000, 14),
        ("larp", 8_100_000, 400),
        ("VODKA", 41_000, 390),
    ];
    let mut import = saves_found(&w, &projects);
    show(&mut w, Welcome::with_saves(import), "4-saves");
    import = saves_found(&w, &projects);
    import.chosen = vec![0, 1];
    show(&mut w, Welcome::with_saves(import), "4-saves-chosen");
    import = saves_found(&w, &projects);
    let brought = crate::saves::Brought {
        to: w.app.player(),
        backup: None,
    };
    import.came = vec![
        (import.found[0].clone(), Ok(brought)),
        (
            import.found[1].clone(),
            Err(r"D:\larp\data: The device is not ready. (os error 21)".to_owned()),
        ),
    ];
    show(&mut w, Welcome::with_saves(import), "4-saves-came");
    component_step_pictures(&mut w, name);

    // The same import from a profile's page.
    w.app.welcome = None;
    let list = people(&w);
    w.app.reload_profiles();
    w.app.page = Page::Profiles;
    w.picture(&format!("import-{name}-link"));
    let mut import = saves_found(&w, &projects);
    import.chosen = vec![0];
    let into = list[1].clone();
    w.app.profiles_page.importing = Some(Asking::with(&w.app, into.clone(), import));
    w.rest();
    w.picture(&format!("import-{name}-asks"));
    let mut import = saves_found(&w, &projects);
    import.came = vec![(
        import.found[0].clone(),
        Ok(crate::saves::Brought {
            to: into.clone(),
            backup: Some(PathBuf::from(
                r"C:\Users\Player\AppData\Local\tempo\data\0000ABCD\save-backups\2026-12-28 21-30-05\0009000000000002",
            )),
        }),
    )];
    w.app.profiles_page.importing = Some(Asking::with(&w.app, into.clone(), import));
    w.rest();
    w.picture(&format!("import-{name}-done"));
    w.app.profiles_page.importing = Some(Asking::with(&w.app, into, Import::default()));
    w.rest();
    w.picture(&format!("import-{name}-none"));
}

/// The Profiles page and the profile on Play, with four profiles and with one.
fn profile_samples() {
    use crate::pages::profiles::ProfilesPage;
    use tempo_core::profiles;
    let mut w = Window::new("profiles", CHANGED);
    let list = people(&w);
    w.app.reload_profiles();
    w.app.page = Page::Profiles;
    w.picture("profiles-four");
    w.app.profiles_page = ProfilesPage::at(list[2].xuid);
    w.picture("profiles-other");
    w.app.profiles_page = ProfilesPage::at(list[3].xuid);
    w.picture("profiles-no-saves");
    w.app.profiles_page = ProfilesPage::renaming(list[1].xuid, "Marina S", None);
    w.picture("profiles-rename");
    let taken = text::trf("common.profile_name_taken", &[&"Téo"]);
    w.app.profiles_page = ProfilesPage::renaming(list[1].xuid, "Téo", Some(taken.clone()));
    w.picture("profiles-rename-taken");
    w.app.profiles_page = ProfilesPage::making("", None);
    w.picture("profiles-new");
    w.app.profiles_page = ProfilesPage::making("Téo", Some(taken));
    w.picture("profiles-new-taken");
    w.app.profiles_page = ProfilesPage::removing(list[1].clone(), false);
    w.picture("profiles-remove");
    w.app.profiles_page = ProfilesPage::removing(list[1].clone(), true);
    w.picture("profiles-remove-delete");
    w.app.profiles_page = ProfilesPage::removing(list[3].clone(), false);
    w.picture("profiles-remove-no-saves");
    w.app.profiles_page = ProfilesPage::default();
    profiles::remove(&w.data, list[3].xuid, true).unwrap();
    w.app.reload_profiles();
    w.picture("profiles-removed");
    profiles::restore(&w.data, list[3].xuid).unwrap();
    profiles::set_asks(&w.data, true).unwrap();
    w.app.reload_profiles();
    w.picture("profiles-asks");
    w.app.page = Page::Play;
    w.picture("play-asks");
    w.app.play.ask();
    w.picture("play-asking");
    profiles::set_asks(&w.data, false).unwrap();
    w.app.play =
        crate::pages::play::Play::known(w.app.choices.game.as_ref().unwrap(), "1.0.2.1 (Series X)");
    w.app.reload_profiles();
    w.picture("play-profile");
    let mut one = Window::new("profiles-one", CHANGED);
    one.app.page = Page::Profiles;
    one.picture("profiles-one");
}

/// The README's pictures, in English and at two pixels a point, written to
/// `target/launcher-samples` as `readme-<name>.ppm`:
/// `cargo test -p tempo-launcher readme_pictures -- --ignored`. The players, the mods and the
/// sizes are invented. The data directory is a folder named as a player would write it, under a
/// folder of the pictures' own, so the paths the pages show are nobody's; the run stands in that
/// folder, so this test is run alone.
#[test]
#[ignore = "writes pictures to look at"]
fn readme_pictures() {
    use crate::pages::{mods::ModsPage, shaders::ShadersPage};
    use crate::precompiled;
    use tempo_core::profiles;
    text::set(text::Language::En);
    let stand = samples_folder().join("readme");
    std::fs::create_dir_all(&stand).unwrap();
    std::env::set_current_dir(&stand).unwrap();
    let tempo = PathBuf::from(r"%LOCALAPPDATA%\tempo");
    let settings = format!("{CHANGED}[launch]\nmods = on\n");
    let mut w = Window::keeping(tempo.join("data"), &settings);
    w.scale = 2;

    for name in ["Nights", "Photo"] {
        profiles::create(&w.data, name).unwrap();
    }
    let players = profiles::list(&w.data).unwrap();
    let saves = w.app.title_folder().unwrap().join("saves");
    for (player, bytes, minutes) in [
        (0, 29_400_000, 72),
        (1, 13_000_000, 1_583),
        (2, 3_250_000, 4_417),
    ] {
        let folder = profiles::saves_folder(&saves, players[player].xuid);
        std::fs::create_dir_all(&folder).unwrap();
        let file = std::fs::File::create(folder.join("slot0.sav")).unwrap();
        file.set_len(bytes).unwrap();
        let then = std::time::SystemTime::now() - Duration::from_secs(minutes * 60);
        file.set_modified(then).unwrap();
    }
    w.app.reload_profiles();

    let mods = tempo_core::mods::folder(&w.data);
    for (file, bytes) in [
        (r"Longer Evenings\longer-evenings.dll", 412_000),
        (r"Photo Tools\photo-tools.dll", 1_730_000),
        (r"Photo Tools\frames.asi", 286_000),
        (r"Photo Tools\grain.asi.off", 94_000),
        (r"Quiet Radio.off\quiet-radio.dll", 158_000),
        (r"Steady Camera\steady-camera.dll", 233_000),
        (r"Taller Grass\taller-grass.dll", 301_000),
    ] {
        let path = mods.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(path).unwrap();
        file.set_len(bytes).unwrap();
    }

    // The shaders as a precompile of a few hours ago left them.
    let cache = tempo.join("cache");
    let blobs = cache.join("pipelines").join("blobs");
    std::fs::create_dir_all(&blobs).unwrap();
    std::fs::write(blobs.join("0"), "a pipeline").unwrap();
    std::fs::write(cache.join("pipelines/created-pipelines.bin"), "a list").unwrap();
    let facts = precompiled::facts(&w.app.tempo, &cache, w.app.driver().as_deref());
    let mut made = precompiled::record(&facts, 8_508);
    made.at -= 5 * 3600;
    precompiled::save(&w.data, &made).unwrap();
    w.app.cache = Some(cache);

    // Play as tempo starts, at its own preset; the pages after it with a few options changed.
    let file = w.app.title_folder().unwrap().join("settings.ini");
    std::fs::write(&file, "[display]\nframe_rate = 60\n[launch]\nmods = on\n").unwrap();
    w.picture("readme-play");
    std::fs::write(&file, &settings).unwrap();
    w.app.page = Page::Settings;
    w.rest();
    w.press(settings_page(0));
    w.point(pos2(320.0, 272.0));
    w.picture("readme-settings");
    w.app.page = Page::Profiles;
    w.picture("readme-profiles");
    w.app.page = Page::System;
    w.app.shaders = ShadersPage::counted(vec![
        (1_310_000_000, 11_284),
        (2_460_000_000, 8_508),
        (117_000_000, 6),
        (674_000_000, 1_120),
    ]);
    w.picture("readme-system");
    w.app.page = Page::Mods;
    w.app.mods = ModsPage::opened(&["Photo Tools"]);
    w.rest();
    // Turned down to the list.
    w.turn_down(pos2(560.0, 400.0));
    w.picture("readme-mods");
    drop(w);
    std::fs::remove_dir_all(&tempo).unwrap();
}
