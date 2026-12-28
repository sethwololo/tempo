//! The layer's settings for the title (`tempo_game::settings`): the
//! settings file beside the saves, the values it gives put into the
//! title's settings blocks at the title's own points, and the menu over
//! the game that changes them (F10, [`input`]).
//!
//! How a value reaches the title: at the entry of every
//! `frame_settings_mgr_apply` ([`applying`]), the block the title is about
//! to make current gets every value of ours, so the boot apply has them
//! before anything reads them. What this run puts in is fixed at the start
//! for an option that takes effect at the next start. An option that takes
//! effect while the title runs is changed the way the title's menu pages
//! change a setting: at the entry of the condition of the settings
//! manager's update ([`asking`]), which the title asks every frame, a copy
//! of the current block with the new value goes to the manager's set. The set keeps it as
//! pending, which the update then commits through the apply, or, for a
//! field of the title's restart list, as restart-pending with a frame
//! reset asked for, which the render thread commits at its next frame
//! boundary before it makes the renderer's resources again
//! (`tempo_game::settings::When::Reset`).

mod menu;

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use tempo_game::hooks::SettingsManager;
use tempo_game::settings::{
    BLOCK_SIZE, Grade, Kind, Overlay, SETTINGS, Setting, SharpenerDial, Target, When, file, size,
    size_of,
};

pub use menu::{
    BACK, CONFIRM, DOWN, FIRST_PERSON, LEFT, NEXT_PAGE, PREV_PAGE, RESET_ONE, RESET_PAGE, RIGHT,
    TOGGLE, UP, click, hover, input, wheel,
};

/// An option's value: one of its choices, or `None`, the title's own (the
/// layer's, for one of the layer's options).
type Pick = Option<usize>;

struct Opt {
    def: &'static Setting,
    /// The file's value.
    wanted: Pick,
    /// What this run puts into the title: the file's value at the start for
    /// an option that takes effect at the next start, the last one given to
    /// the title for one that takes effect at once.
    running: Pick,
    /// A change of an option that takes effect at once, waiting for the
    /// manager's next update.
    queued: Option<Pick>,
    /// The title's own value as its blocks carry it where ours is not in
    /// them (read at its first apply for every option).
    title: Option<f64>,
    /// The value the run started with, ours or the title's own (its first apply).
    begun: Option<f64>,
    /// The environment's value, when a variable fixes the option: its text
    /// and the number.
    env: Option<(String, f64)>,
}

impl Opt {
    /// The number this run writes, if any.
    fn written(&self) -> Option<f64> {
        self.env
            .as_ref()
            .map(|e| e.1)
            .or_else(|| self.running.map(|i| self.def.choices[i].value))
    }

    /// When a change to `to` takes effect in this run. One of the layer's own
    /// options does not go through the title's settings manager.
    fn when(&self, to: Pick, live: bool) -> When {
        if matches!(self.def.target, Target::OutputSize { .. }) {
            // The table has it at the start, which is when the launcher gives it.
            return match self.output(to) {
                Some(to) if live && tempo_gpu::upscale::live() && output_fits(to) => When::Reset,
                _ => When::Start,
            };
        }
        match self.def.when {
            // No hook of the condition of the settings manager's update.
            When::Now | When::Reset if !live && self.def.target.in_block() => When::Start,
            // The title makes room for these shadows once, as it starts: turned on in a run that
            // began with them off, they close it at its next frame reset
            // (`docs/notes/title-settings.md`).
            When::Now if self.def.key == "rt_local_shadows" && self.begun == Some(0.0) => {
                When::Start
            }
            // None of DLSS, FSR and XeSS is there, or no hook of the title's frame reset.
            When::Reset
                if matches!(
                    self.def.target,
                    Target::Upscaler | Target::UpscalerScale | Target::RayReconstruction
                ) && !tempo_gpu::upscale::live() =>
            {
                When::Start
            }
            w => w,
        }
    }

    /// The output size of `to`, the display's own for the default.
    fn output(&self, to: Pick) -> Option<(u32, u32)> {
        let choice = to.or_else(|| fitting_choice(self.def, desktop_size()?))?;
        Some(size_of(self.def.choices[choice].value))
    }

    /// A value for the log.
    fn text(&self, pick: Pick) -> String {
        match (pick, self.def.target.layer_default(), self.title) {
            (Some(i), ..) => self.def.choices[i].text.to_owned(),
            (None, Some(own), _) => format!("default ({own})"),
            (None, None, Some(v)) => format!("default ({})", self.number(v)),
            (None, None, None) => "default".to_owned(),
        }
    }

    /// A number as its choice's text if one has it.
    fn number(&self, v: f64) -> String {
        if let Some(c) = self.def.choices.iter().find(|c| (c.value - v).abs() < 1e-4) {
            return c.text.to_owned();
        }
        if let Target::OutputSize { .. } = self.def.target {
            let (w, h) = size_of(v);
            return format!("{w}x{h}");
        }
        let t = format!("{v:.3}");
        t.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

struct State {
    path: PathBuf,
    file: file::File,
    opts: Vec<Opt>,
    menu: menu::Menu,
    /// The title's settings manager as the hooks found it, and whether its
    /// update is hooked (changes at once).
    manager: Option<&'static SettingsManager>,
    live: bool,
    /// The title's first apply was seen.
    applied: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// A change waits for the manager's update: the one thing the update's
/// hook reads while none does.
static QUEUED: AtomicBool = AtomicBool::new(false);

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The environment's value for `s`, if a variable fixes it.
/// Whether an output of `w` x `h` is wider than 16:9 (21:9, 32:9): one made
/// the title's own display mode (`apps/tempo` `ultrawide_output`).
/// The main display's size in pixels (or `TEMPO_MONITOR`'s), as its current mode has it.
fn desktop_size() -> Option<(u32, u32)> {
    use windows_sys::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW,
    };
    // `TEMPO_MONITOR` (options.ini `monitor`): the display the window opens on, by its Windows number.
    let device: Option<Vec<u16>> = std::env::var("TEMPO_MONITOR")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|n| *n > 0)
        .map(|n| {
            format!(r"\\.\DISPLAY{n}")
                .encode_utf16()
                .chain([0])
                .collect()
        });
    let size = |name: *const u16| {
        // SAFETY: a zeroed DEVMODEW with its size set, filled by the call; a
        // null device is the main display.
        unsafe {
            let mut m: DEVMODEW = std::mem::zeroed();
            m.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
            (EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mut m) != 0
                && m.dmPelsWidth > 0
                && m.dmPelsHeight > 0)
                .then_some((m.dmPelsWidth, m.dmPelsHeight))
        }
    };
    device
        .as_ref()
        .and_then(|d| size(d.as_ptr()))
        .or_else(|| size(std::ptr::null()))
}

/// The index of `def`'s choice for a display of `display`: its own size where
/// listed, else the largest that fits inside it (one wider than 16:9 only
/// for a display wider than 16:9).
fn fitting_choice(def: &Setting, display: (u32, u32)) -> Option<usize> {
    let sizes = def
        .choices
        .iter()
        .map(|c| size_of(c.value))
        .collect::<Vec<_>>();
    if let Some(i) = sizes.iter().position(|&s| s == display) {
        return Some(i);
    }
    sizes
        .iter()
        .enumerate()
        .filter(|&(_, &(w, h))| {
            w <= display.0
                && h <= display.1
                && (!wider_than_16_9((w, h)) || wider_than_16_9(display))
        })
        .max_by_key(|&(_, &(w, h))| u64::from(w) * u64::from(h))
        .map(|(i, _)| i)
}

pub fn wider_than_16_9((w, h): (u32, u32)) -> bool {
    u64::from(w) * 9 > u64::from(h) * 16
}

/// A `WxH` text of a size wider than 16:9, 720 to 4320 high and at most
/// 16384 wide (the largest texture side).
fn wide_size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text
        .trim()
        .to_ascii_lowercase()
        .split_once('x')
        .map(|(w, h)| (w.trim().parse().ok(), h.trim().parse().ok()))?;
    let size = (w?, h?);
    (wider_than_16_9(size) && (720..=4320).contains(&size.1) && size.0 <= 16384).then_some(size)
}

/// The output size chosen for this run: the environment's (`TEMPO_RESOLUTION`,
/// or `TEMPO_NATIVE_OUTPUT` / `TEMPO_NATIVE_SIZE`), else the settings file's
/// (F10 writes it), if any.
pub fn output_size() -> Option<(u32, u32)> {
    let guard = state();
    let s = guard.as_ref()?;
    let o = s
        .opts
        .iter()
        .find(|o| matches!(o.def.target, Target::OutputSize { .. }))?;
    match (&o.env, o.running) {
        (Some((_, v)), _) => Some(size_of(*v)),
        (None, Some(i)) => Some(size_of(o.def.choices[i].value)),
        (None, None) => None,
    }
}

/// The radar on a native ultrawide output (`tempo_gpu::hud_layout`):
/// `TEMPO_HUD_PLACEMENT=edges` puts it at the screen's edge, `TEMPO_HUD_SCALE`
/// (0.5 to 1.5, or 50 to 150 %) sizes it.
pub fn ultrawide_hud() {
    if std::env::var("TEMPO_HUD_PLACEMENT")
        .is_ok_and(|v| matches!(v.trim(), "1" | "edges" | "screen edges"))
    {
        tempo_gpu::hud_layout::ask_placement(1.0);
    }
    if let Some(scale) = std::env::var("TEMPO_HUD_SCALE")
        .ok()
        .and_then(|v| v.trim().trim_end_matches('%').parse::<f64>().ok())
    {
        tempo_gpu::hud_layout::ask_scale(if scale > 2.0 { scale / 100.0 } else { scale });
    }
}

fn env(s: &Setting) -> Option<(String, f64)> {
    // A switch given at the launch: its own reader takes the variable.
    if let Target::Launch { .. } = s.target {
        return None;
    }
    let var = s.env?;
    let text = if matches!(s.target, Target::OutputSize { .. }) {
        ["TEMPO_NATIVE_OUTPUT", "TEMPO_NATIVE_SIZE", var]
            .into_iter()
            .find_map(|name| std::env::var(name).ok())?
    } else {
        std::env::var(var).ok()?
    };
    let value = match s.target {
        Target::UpscalerScale => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| (0.33..=1.0).contains(v)),
        Target::Field { .. } => text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|r| (1..=1000).contains(r))
            .map(f64::from),
        // One of the option's own values, by its text, or its number; off
        // also leaves the title's upscaler unhooked
        // (`tempo_gpu::upscale::wanted`).
        // (The earlier name for DLSS with Ray Reconstruction: `tempo_gpu::upscale::ask_upscaler`
        // turns it on.)
        Target::Upscaler if text.trim().eq_ignore_ascii_case("dlss-rr") => Some(3.0),
        // (and by a name the file knew it by: `off` for the title's own upscaler)
        Target::Upscaler | Target::FrameGenerator => match file::pick(s, text.trim()) {
            Some(Some(i)) => Some(s.choices[i].value),
            _ => None,
        },
        // Steps of EV, or off.
        Target::Exposure => match text.trim() {
            t if t.eq_ignore_ascii_case("off") => Some(0.0),
            t => t.parse::<f64>().ok().filter(|v| (-2.0..=2.0).contains(v)),
        },
        // The earlier switch's numbers: 0 hidden, 1 shown (the standard panel).
        Target::PerfOverlay(Overlay::Level) if text.trim() == "0" => Some(0.0),
        Target::PerfOverlay(Overlay::Level) if text.trim() == "1" => Some(2.0),
        // One of the option's own values, by its text.
        Target::HudPlacement | Target::HudScale | Target::PerfOverlay(_) => s
            .choices
            .iter()
            .find(|c| c.text.eq_ignore_ascii_case(text.trim()))
            .map(|c| c.value),
        // A number of nits.
        Target::HdrPaperWhite => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| (80.0..=500.0).contains(v)),
        // One of the option's own values, by its text.
        Target::Reflex
        | Target::RayReconstruction
        | Target::RrGlass
        | Target::Sharpener
        | Target::Sharpness
        | Target::SharpenerDial(_)
        | Target::HdrTonemap
        | Target::HdrGrade(_)
        | Target::TriggerStrength
        | Target::Vsync
        | Target::DrawScale
        | Target::PeopleDensity
        | Target::TrafficDensity
        | Target::StickSensitivity(_) => s
            .choices
            .iter()
            .find(|c| c.text.eq_ignore_ascii_case(text.trim()))
            .map(|c| c.value),
        // The same, or the variable's numbers: 0 none, 1 or 2 one picture
        // to each frame, 3 two, 4 three.
        Target::FrameGeneration => match text.trim() {
            "0" => Some(0.0),
            "1" | "2" => Some(1.0),
            "3" => Some(2.0),
            "4" => Some(3.0),
            t => s
                .choices
                .iter()
                .find(|c| c.text.eq_ignore_ascii_case(t))
                .map(|c| c.value),
        },
        // One of the title's sizes, by its text (`2560x1440`).
        // One of the listed sizes, by its text (`2560x1440`), or any size
        // wider than 16:9 (a monitor's own, made the title's mode).
        Target::OutputSize { .. } => s
            .choices
            .iter()
            .find(|c| c.text.eq_ignore_ascii_case(text.trim()))
            .map(|c| c.value)
            .or_else(|| wide_size(&text).map(|(w, h)| tempo_game::settings::size(w, h))),
        // The levels down, 0 to 2 (0 or 1 for a switch), or one of the
        // option's own values.
        Target::Launch { .. } => None,
        Target::TextureDetail | Target::FirstPerson => match text.trim() {
            "0" => Some(0.0),
            "1" => Some(1.0),
            "2" if s.target == Target::TextureDetail => Some(2.0),
            t => s
                .choices
                .iter()
                .find(|c| c.text.eq_ignore_ascii_case(t))
                .map(|c| c.value),
        },
    };
    match value {
        Some(v) => Some((text.trim().to_owned(), v)),
        None => {
            tracing::warn!("settings: {var}={text} is not a value this option takes, not used");
            None
        }
    }
}

/// Gives the layer the value of one of its own options that takes effect
/// while the title runs, or of a field of the title's the layer has a part
/// in (`None`: the default); nothing for the others.
fn ours(def: &Setting, value: Option<f64>) {
    use tempo_gpu::reflex::{self, Mode};
    match def.target {
        // The title's own upscaler renders at two thirds whatever this field says.
        Target::Field { .. } if def.key == "scaling_mode" => {
            tempo_gpu::upscale::ask_own_scale(value.and_then(|v| def.part(v)));
        }
        Target::Field { .. } if def.key == "global_illumination_quality" => {
            crate::rtrays::ask_tier(value);
        }
        Target::Reflex => reflex::set(match value {
            Some(0.0) => Mode::Off,
            Some(2.0) => Mode::Boost,
            _ => Mode::On,
        }),
        Target::FrameGeneration => {
            tempo_gpu::framegen::ask(value.unwrap_or(0.0) as u32);
        }
        Target::Upscaler => tempo_gpu::upscale::ask_upscaler(value.map(|v| v as u32)),
        Target::RayReconstruction => tempo_gpu::upscale::ask_rr(value == Some(1.0)),
        Target::RrGlass => {
            tempo_gpu::rrsignal::ask(tempo_gpu::rrsignal::RrSignal::Glass, value == Some(1.0))
        }
        Target::UpscalerScale => tempo_gpu::upscale::ask_scale(value.unwrap_or(0.5)),
        Target::Sharpener => tempo_gpu::sharpen::ask(value.map(|v| v as u32)),
        Target::Sharpness => tempo_gpu::sharpen::ask_strength(value),
        Target::SharpenerDial(dial) => {
            use tempo_gpu::sharpen::Dial;
            let dial = match dial {
                SharpenerDial::NisEdges => Dial::NisEdges,
                SharpenerDial::NisLimit => Dial::NisLimit,
                SharpenerDial::CasContrast => Dial::CasContrast,
                SharpenerDial::RcasDenoise => Dial::RcasDenoise,
                SharpenerDial::LumaSharpenRadius => Dial::LumaSharpenRadius,
                SharpenerDial::LumaSharpenLimit => Dial::LumaSharpenLimit,
            };
            tempo_gpu::sharpen::ask_dial(dial, value.map(|v| v as f32));
        }
        Target::Exposure => tempo_gpu::planes::ask_exposure(value.unwrap_or(0.0)),
        Target::HdrPaperWhite => tempo_gpu::hdr::ask_paper_white(value.map(|v| v as f32)),
        Target::HdrTonemap => tempo_gpu::tonemap::ask_mode(value.map(|v| v as u32)),
        Target::HdrGrade(grade) => {
            use tempo_gpu::tonemap::Dial;
            let dial = match grade {
                Grade::Contrast => Dial::Contrast,
                Grade::Highlights => Dial::Highlights,
                Grade::Shadows => Dial::Shadows,
                Grade::Saturation => Dial::Saturation,
                Grade::HighlightSaturation => Dial::HighlightSaturation,
                Grade::Blowout => Dial::Blowout,
                Grade::HueCorrection => Dial::HueCorrection,
                Grade::Flare => Dial::Flare,
                Grade::WhiteClip => Dial::WhiteClip,
            };
            tempo_gpu::tonemap::ask_dial(dial, value.map(|v| v as f32));
        }
        Target::HudPlacement => tempo_gpu::hud_layout::ask_placement(value.unwrap_or(0.0)),
        Target::HudScale => tempo_gpu::hud_layout::ask_scale(value.unwrap_or(1.0)),
        Target::PerfOverlay(part) => {
            use tempo_gpu::overlay::perf;
            match part {
                Overlay::Level => perf::ask_level(value.unwrap_or(1.0) as u32),
                Overlay::Corner => perf::ask_corner(value.unwrap_or(0.0) as u32),
                Overlay::Scale => perf::ask_scale(value.unwrap_or(1.0) as f32),
                Overlay::Opacity => perf::ask_opacity(value.unwrap_or(0.75) as f32),
            }
        }
        Target::FrameGenerator => tempo_gpu::framegen::ask_generator(value.map(|v| v as u32)),
        Target::TextureDetail => tempo_gpu::cardmem::ask_texture_drop(value.unwrap_or(0.0) as u32),
        Target::FirstPerson => crate::firstperson::set(value == Some(1.0)),
        Target::Vsync => tempo_gpu::ask_vsync(value == Some(1.0)),
        Target::PeopleDensity => crate::population::ask_people(value.unwrap_or(1.0)),
        Target::TrafficDensity => crate::population::ask_cars(value.unwrap_or(1.0)),
        Target::StickSensitivity(stick) => {
            crate::modules::gameinput::sticks::ask(stick, value.unwrap_or(1.0));
        }
        Target::TriggerStrength => crate::modules::gameinput::ask_trigger_strength(value),
        // (what these change is in the title's block: [`applying`], [`asking`])
        Target::Field { .. }
        | Target::OutputSize { .. }
        | Target::DrawScale
        | Target::Launch { .. } => {}
    }
}

/// How one of the layer's own options stands, where it can say: a line
/// for the menu, empty with nothing to say.
fn ours_status(def: &Setting) -> String {
    match def.target {
        // The one option given at the launch that can say how it stands.
        Target::Launch { .. } if def.key == "hdr" => tempo_gpu::hdr::status(),
        Target::Reflex => tempo_gpu::reflex::status(),
        Target::FrameGeneration => tempo_gpu::framegen::status(),
        Target::Upscaler | Target::UpscalerScale => tempo_gpu::upscale::status(),
        Target::RayReconstruction => tempo_gpu::upscale::rr_status(),
        Target::Sharpener => tempo_gpu::sharpen::status(),
        Target::HdrTonemap => tempo_gpu::tonemap::status(),
        Target::PeopleDensity | Target::TrafficDensity
            if crate::population::missing(def.target == Target::TrafficDensity) =>
        {
            tempo_theme::text::tr("status.not_in_this_version").to_owned()
        }
        Target::FrameGenerator => tempo_gpu::framegen::status(),
        Target::TextureDetail => tempo_gpu::cardmem::texture_drop_status(),
        _ => String::new(),
    }
}

/// Reads the settings file at `path`, writing it with its defaults first
/// if there is none, and says in the log what it changes. Call before the
/// title runs.
pub fn load(path: PathBuf) {
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let text = file::default_text();
            match file::write(&path, &text) {
                Ok(()) => println!(
                    "settings       {} written with its defaults",
                    path.display()
                ),
                Err(e) => tracing::warn!(
                    "settings: {} not written ({e}), the defaults are used",
                    path.display()
                ),
            }
            text
        }
        Err(e) => {
            tracing::warn!(
                "settings: {} not read ({e}), the defaults are used",
                path.display()
            );
            String::new()
        }
    };
    let file = file::File::parse(&text);
    let mut opts: Vec<Opt> = SETTINGS
        .iter()
        .map(|def| Opt {
            def,
            wanted: None,
            running: None,
            queued: None,
            title: None,
            begun: None,
            env: env(def),
        })
        .collect();
    for line in file.strays() {
        tracing::warn!(
            "settings: {} line {line}: not a `key = value` line, ignored",
            path.display()
        );
    }
    // An earlier file's `upscaler = dlss-rr`: DLSS, and the Ray Reconstruction row on unless
    // the file has that row itself.
    let mut rr_named = false;
    for e in file.entries() {
        let Some(o) = opts.iter_mut().find(|o| o.def.key == e.key) else {
            tracing::warn!(
                "settings: {} line {}: unknown key `{}`, ignored",
                path.display(),
                e.line,
                e.key
            );
            continue;
        };
        if file::names_ray_reconstruction(o.def, e.value) {
            rr_named = true;
        }
        match file::pick(o.def, e.value) {
            // One given at the launch: the launcher read this same value from the file and
            // gave it in the option's variable, which its own reader takes; here it is what the
            // menu shows and changes, for the next start.
            Some(pick) if o.def.at_launch() => {
                o.wanted = pick;
                o.running = pick;
            }
            Some(pick) => o.wanted = pick,
            None => tracing::warn!(
                "settings: {} line {}: `{}` is not a value of {} ({}), ignored",
                path.display(),
                e.line,
                e.value,
                e.key,
                file::values(o.def)
            ),
        }
    }
    if rr_named
        && let Some(o) = opts
            .iter_mut()
            .find(|o| o.def.target == Target::RayReconstruction && o.wanted.is_none())
    {
        o.wanted = o.def.choices.iter().position(|c| c.value == 1.0);
    }
    let mut auto_output = None;
    for o in &mut opts {
        o.running = o.wanted;
        // The launcher gives the file's own output size in the variable: the option stays the
        // menu's to change.
        if matches!(o.def.target, Target::OutputSize { .. })
            && let (Some(i), Some((_, v))) = (o.wanted, &o.env)
            && o.def.choices[i].value == *v
        {
            o.env = None;
        }
        // No resolution in the file or the environment: the largest listed size
        // that fits the main display, not the title's own (4K as a Series X,
        // which a smaller screen shows shrunk, its HUD made for a television).
        if matches!(o.def.target, Target::OutputSize { .. })
            && o.env.is_none()
            && o.running.is_none()
            && let Some(i) = desktop_size().and_then(|d| fitting_choice(o.def, d))
        {
            o.running = Some(i);
            auto_output = Some(i);
        }
        ours(o.def, o.written());
    }
    let set: Vec<String> = opts
        .iter()
        .filter(|o| o.wanted.is_some())
        .map(|o| format!("{}={}", o.def.key, o.text(o.wanted)))
        .collect();
    let fixed: Vec<String> = opts
        .iter()
        .filter_map(|o| {
            o.env
                .as_ref()
                .map(|(t, _)| format!("{}={t} ({})", o.def.key, o.def.env.unwrap_or_default()))
        })
        .collect();
    println!(
        "settings       {}: {}{}",
        path.display(),
        if set.is_empty() {
            "every option at default (the title's own values)".to_owned()
        } else {
            format!(
                "{} of {} options set: {}",
                set.len(),
                opts.len(),
                set.join(", ")
            )
        },
        if fixed.is_empty() {
            String::new()
        } else {
            format!("; fixed by the environment: {}", fixed.join(", "))
        }
    );
    for o in opts
        .iter()
        .filter(|o| matches!(o.def.target, Target::OutputSize { .. }))
    {
        let given = match (&o.env, o.running) {
            (Some((_, v)), _) => format!("{} from {}", o.number(*v), o.def.env.unwrap_or_default()),
            (None, Some(i)) if auto_output == Some(i) && o.wanted.is_none() => {
                format!(
                    "{} (the largest listed size that fits the main display; resolution in F10 or TEMPO_RESOLUTION picks another)",
                    o.def.choices[i].text
                )
            }
            (None, Some(i)) => format!("{} from {}", o.def.choices[i].text, path.display()),
            (None, None) => "the title's own, its saved setting".to_owned(),
        };
        // The display mode a Series X reports follows a chosen output size
        // (`tempo_gpu::dxgi::display_size`).
        let chosen = match (&o.env, o.running) {
            (Some((_, v)), _) => Some(*v),
            (None, Some(i)) => Some(o.def.choices[i].value),
            (None, None) => None,
        };
        if let Some(v) = chosen {
            let (w, h) = size_of(v);
            tempo_gpu::dxgi::output_size_chosen(w, h);
        }
        println!("resolution     the title's output size this run: {given}");
    }
    *state() = Some(State {
        path,
        file,
        opts,
        menu: menu::Menu::default(),
        manager: None,
        live: false,
        applied: false,
    });
}

/// The title's settings manager is hooked: its apply always, its update's
/// condition if `live` (else every change waits for the next start).
pub fn hooked(manager: &'static SettingsManager, live: bool) {
    if let Some(s) = state().as_mut() {
        s.manager = Some(manager);
        s.live = live;
    }
    #[cfg(feature = "diagnostics")]
    if live {
        let _ = count::TABLE.set(manager);
        tempo_gpu::on_report(count::report);
    }
}

/// Diagnostics: what the hooks of the manager's update and of its condition
/// saw since the last report, so a run's log says whether a change made in
/// the menu was given, held by a flag of the manager ([`asking`] gives
/// nothing while either is set), and committed by an update.
#[cfg(feature = "diagnostics")]
mod count {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use tempo_game::hooks::SettingsManager;

    /// The manager's offsets, read at every entry without the state's lock.
    pub(super) static TABLE: OnceLock<&'static SettingsManager> = OnceLock::new();
    /// Updates entered, and times the update's condition was asked.
    static CALLS: AtomicU64 = AtomicU64::new(0);
    static ASKED: AtomicU64 = AtomicU64::new(0);
    /// Of them, with the pending flag set and with the restart flag set at
    /// entry, whether or not a change of ours waited.
    static PENDING: AtomicU64 = AtomicU64::new(0);
    static RESTART: AtomicU64 = AtomicU64::new(0);
    /// Of them, with a change of ours waiting, and of those held by a flag.
    static WAITING: AtomicU64 = AtomicU64::new(0);
    static HELD: AtomicU64 = AtomicU64::new(0);
    /// Sets of ours given, and of those the title took as no change.
    static GIVEN: AtomicU64 = AtomicU64::new(0);
    static UNCHANGED: AtomicU64 = AtomicU64::new(0);

    /// At the update's entry.
    ///
    /// # Safety
    /// As [`super::updating`].
    pub(super) unsafe fn entered(manager: usize) {
        CALLS.fetch_add(1, Relaxed);
        let Some(m) = TABLE.get() else { return };
        // SAFETY: the manager's flag bytes (the caller; offsets of the table).
        let (pending, restart) = unsafe {
            (
                ((manager + m.pending_flag_at) as *const u8).read() != 0,
                ((manager + m.restart_flag_at) as *const u8).read() != 0,
            )
        };
        PENDING.fetch_add(u64::from(pending), Relaxed);
        RESTART.fetch_add(u64::from(restart), Relaxed);
    }

    pub(super) fn asked() {
        ASKED.fetch_add(1, Relaxed);
    }

    pub(super) fn waiting() {
        WAITING.fetch_add(1, Relaxed);
    }

    pub(super) fn held() {
        HELD.fetch_add(1, Relaxed);
    }

    pub(super) fn given(changed: bool) {
        GIVEN.fetch_add(1, Relaxed);
        UNCHANGED.fetch_add(u64::from(!changed), Relaxed);
    }

    /// The report's line: when the update ran or a change of ours waits.
    pub(super) fn report() {
        let take = |c: &AtomicU64| c.swap(0, Relaxed);
        let (calls, asked) = (take(&CALLS), take(&ASKED));
        let (pending, restart) = (take(&PENDING), take(&RESTART));
        let (waiting, held) = (take(&WAITING), take(&HELD));
        let (given, unchanged) = (take(&GIVEN), take(&UNCHANGED));
        let queued = super::QUEUED.load(Relaxed);
        if calls == 0 && given == 0 && !queued {
            return;
        }
        tracing::debug!(
            "settings manager's update since the last report: {calls} calls, at entry the pending flag set in \
             {pending} and the restart flag in {restart}; its condition asked {asked} times, {waiting} with a \
             change of ours waiting, {held} of them held by a flag; {given} sets given ({unchanged} taken as no \
             change); a change of ours waiting now: {}",
            if queued { "yes" } else { "no" }
        );
    }
}

/// Reads a field of a settings block.
///
/// # Safety
/// `block` must be a settings block of [`BLOCK_SIZE`] bytes.
unsafe fn read(block: *const u8, at: usize, kind: Kind) -> f64 {
    // SAFETY: inside the block, by the caller and the table.
    unsafe {
        let p = block.add(at);
        match kind {
            Kind::Bool => f64::from(p.read()),
            Kind::U32 => f64::from(p.cast::<u32>().read_unaligned()),
            Kind::I32 => f64::from(p.cast::<i32>().read_unaligned()),
            Kind::F32 => f64::from(p.cast::<f32>().read_unaligned()),
        }
    }
}

/// Writes a field of a settings block.
///
/// # Safety
/// As [`read`], and the block writable.
unsafe fn write(block: *mut u8, at: usize, kind: Kind, v: f64) {
    // SAFETY: inside the block, by the caller and the table.
    unsafe {
        let p = block.add(at);
        match kind {
            Kind::Bool => p.write(u8::from(v != 0.0)),
            Kind::U32 => p.cast::<u32>().write_unaligned(v as u32),
            Kind::I32 => p.cast::<i32>().write_unaligned(v as i32),
            Kind::F32 => p.cast::<f32>().write_unaligned(v as f32),
        }
    }
}

/// The value an option has in a settings block; `None` for one of the
/// layer's own options.
///
/// # Safety
/// As [`read`].
unsafe fn get(block: *const u8, target: Target) -> Option<f64> {
    // SAFETY: the caller's block; the offsets lie inside it (the table).
    unsafe {
        match target {
            Target::Field { at, kind } => Some(read(block, at, kind)),
            Target::OutputSize {
                width_at,
                height_at,
            } => Some(size(
                read(block, width_at, Kind::U32) as u32,
                read(block, height_at, Kind::U32) as u32,
            )),
            _ => None,
        }
    }
}

/// Puts an option's value into a settings block; nothing for one of the
/// layer's own options.
///
/// # Safety
/// As [`write`].
unsafe fn put(block: *mut u8, target: Target, v: f64) {
    // SAFETY: the caller's block; the offsets lie inside it (the table).
    unsafe {
        match target {
            Target::Field { at, kind } => write(block, at, kind, v),
            Target::OutputSize {
                width_at,
                height_at,
            } => {
                let (w, h) = size_of(v);
                write(block, width_at, Kind::U32, f64::from(w));
                write(block, height_at, Kind::U32, f64::from(h));
            }
            _ => {}
        }
    }
}

/// The back-buffer block has room for a 4K UI plane (`apps/tempo` hooks'
/// `patch_backbuffer_budget`).
static UI_PLANE_ROOM: AtomicBool = AtomicBool::new(false);

/// Called once with the run's output size at the first settings apply,
/// before the title makes its back buffers ([`on_output`]).
static ON_OUTPUT: std::sync::OnceLock<Box<dyn Fn(u32, u32) + Send + Sync>> =
    std::sync::OnceLock::new();

/// `f` is called once with the run's output size, at the title's first
/// settings apply: the size whichever way it was chosen (the environment,
/// or the title's own saved one), for what must be sized from it
/// before the title makes its back buffers (`apps/tempo` hooks'
/// `backbuffer_budget`).
pub fn on_output(f: impl Fn(u32, u32) + Send + Sync + 'static) {
    let _ = ON_OUTPUT.set(Box::new(f));
}

/// Told by the back-buffer budget patch, before the title runs.
pub fn ui_plane_room() {
    UI_PLANE_ROOM.store(true, Ordering::Relaxed);
}

/// The output size of this run's first apply (`(0, 0)` before it).
static RUN_OUTPUT: Mutex<(u32, u32)> = Mutex::new((0, 0));

/// Whether the title can change to an output of `to` while it runs: it makes its back buffers
/// once, at the first apply's size, so any 16:9 size that fits in them. An output wider than
/// 16:9 is patched into the title before it starts, and keeps to the next start.
fn output_fits(to: (u32, u32)) -> bool {
    let run = *RUN_OUTPUT.lock().unwrap_or_else(|e| e.into_inner());
    !wider_than_16_9(run) && !wider_than_16_9(to) && to.0 <= run.0 && to.1 <= run.1
}

/// The output size given to the title's settings manager, for the frame reset it asks for.
static GIVEN_OUTPUT: Mutex<Option<(u32, u32)>> = Mutex::new(None);

/// The title's frame reset is about to set its sizes: the picture is of the output size given
/// to it, from here on.
pub fn resetting() {
    crate::rtrays::frame_resetting();
    let given = GIVEN_OUTPUT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some((w, h)) = given {
        tempo_gpu::set_present_size(w, h);
        println!("resolution     the window's picture from here on: {w}x{h}");
    }
}

/// The title's frame reset has set its sizes, `interface` the one it lays its interface out for.
/// Without a plane of its own ([`ui_layout`]) that is the output's, but the interface is drawn
/// into the back buffers, which keep the size of the start: laid out for a smaller output its
/// texts were right and its panels and prompts too large (docs/notes/title-render-size.md).
///
/// # Safety
/// `interface` must be the title's width and height, on the thread of its frame reset.
pub unsafe fn sizes_set(interface: [*mut i32; 2]) {
    let Some(start) = tempo_gpu::moved_from() else {
        return;
    };
    // SAFETY: the caller's.
    unsafe {
        let now = (*interface[0], *interface[1]);
        // (a plane of its own is as large as the back buffers were at 4K, and stays)
        if now.0 < start.0 as i32 {
            *interface[0] = start.0 as i32;
            *interface[1] = start.1 as i32;
        }
    }
}

/// Retail b99f876b: the UI plane (the video settings' `uiOverlay` +0x638 and
/// `uiResolution` +0x63C, +0x640), as larp-dilih's `ui_layout` sets it. With it
/// on, the title draws its interface into a plane of its own at that size and
/// hands both planes over (`tempo_gpu` planes stretches each over the window).
/// Below 4K it is on at 4K, where the back-buffer block has room for it; left
/// as the title saved it, the interface laid out for 4K was drawn into the
/// smaller picture and showed far too large. At 4K it is off. Every apply,
/// with the run's size from its first (the title makes its back buffers once).
///
/// # Safety
/// `block` must be the title's settings block, writable.
unsafe fn ui_layout(block: *mut u8, first: bool) {
    let Some((width_at, height_at)) = SETTINGS.iter().find_map(|d| match d.target {
        Target::OutputSize {
            width_at,
            height_at,
        } => Some((width_at, height_at)),
        _ => None,
    }) else {
        return;
    };
    let mut run = RUN_OUTPUT.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: inside the block (the table), by the caller.
    unsafe {
        if first {
            *run = (
                read(block, width_at, Kind::U32) as u32,
                read(block, height_at, Kind::U32) as u32,
            );
            println!(
                "ui layout      output {}x{}; the title's UI plane as it came: on {}, {}x{}",
                run.0,
                run.1,
                read(block, 0x638, Kind::Bool),
                read(block, 0x63C, Kind::U32),
                read(block, 0x640, Kind::U32)
            );
        }
        match *run {
            (0, _) | (_, 0) => {}
            (3840, 2160) => write(block, 0x638, Kind::Bool, 0.0),
            _ if UI_PLANE_ROOM.load(Ordering::Relaxed) => {
                write(block, 0x638, Kind::Bool, 1.0);
                write(block, 0x63C, Kind::U32, 3840.0);
                write(block, 0x640, Kind::U32, 2160.0);
            }
            _ => {}
        }
    }
}

/// The part of the title's own distances the `draw_scale` option asks for, if any.
fn draw_scale(opts: &[Opt]) -> Option<f64> {
    opts.iter()
        .find(|o| o.def.target == Target::DrawScale)?
        .written()
}

/// What `scale` makes of the title's own value of `o`, for one of the fields it has a part in
/// ([`Target::drawn`]).
fn scaled(o: &Opt, scale: f64) -> Option<f64> {
    Target::drawn(o.def.key, o.title?, scale)
}

/// At the entry of `frame_settings_mgr_apply(manager, block, flag)`: our
/// values into `block`, which the title is about to make current; the
/// title's own values read from it first where ours are not in it.
/// A key left at default keeps the title's own value, whatever it is: the
/// layer puts no value of its own, or of another project's, in its place.
///
/// # Safety
/// `block` must be the title's settings block, [`BLOCK_SIZE`] bytes,
/// writable, and not read by another thread meanwhile.
pub unsafe fn applying(block: *mut u8) {
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return };
    let first = !s.applied;
    s.applied = true;
    let mut ours = Vec::new();
    let mut own = Vec::new();
    let drawn = draw_scale(&s.opts);
    for o in &mut s.opts {
        // SAFETY: the caller's block.
        let Some(was) = (unsafe { get(block, o.def.target) }) else {
            continue;
        };
        // The block of a later apply is one of ours with a change in it: what it holds here is
        // what the scale made of the title's own, which the first apply had.
        if !first
            && o.written().is_none()
            && let Some(to) = drawn.and_then(|scale| scaled(o, scale))
        {
            // SAFETY: the caller's block, writable.
            unsafe { put(block, o.def.target, to) };
            continue;
        }
        if first {
            o.begun = Some(o.written().unwrap_or(was));
        }
        if (first || o.written().is_none()) && o.title != Some(was) {
            own.push(format!("{}={}", o.def.key, o.number(was)));
        }
        match o.written() {
            None => {
                o.title = Some(was);
                if let Some(to) = drawn.and_then(|scale| scaled(o, scale)) {
                    // SAFETY: as above, and writable (the caller).
                    unsafe { put(block, o.def.target, to) };
                    ours.push(format!(
                        "{} {} (the title's {}, by draw_scale)",
                        o.def.key,
                        o.number(to),
                        o.number(was)
                    ));
                }
            }
            Some(v) => {
                if first {
                    o.title = Some(was);
                }
                // SAFETY: as above, and writable (the caller).
                unsafe { put(block, o.def.target, v) };
                if first {
                    ours.push(format!(
                        "{} {} (the title's {})",
                        o.def.key,
                        o.number(v),
                        o.number(was)
                    ));
                }
                if o.def.env == Some("TEMPO_FRAME_RATE") && o.env.is_some() && was != v {
                    println!(
                        "frame rate     the title's settings held a cap of {was} frames a second: made {v} (TEMPO_FRAME_RATE)"
                    );
                }
            }
        }
    }
    if !own.is_empty() {
        tracing::info!(
            "settings: the title's own values, new in this apply: {}",
            own.join(" ")
        );
    }
    // The frames are paced by the cap the block now holds (`tempo_gpu::frame::cap`): the
    // interval the title asks after this apply is the cap's before it.
    if let Some(o) = s.opts.iter().find(|o| o.def.key == "frame_rate")
        // SAFETY: the caller's block.
        && let Some(fps) = unsafe { get(block, o.def.target) }
    {
        tempo_gpu::frame::cap(fps);
    }
    // The layer's tone mapper aims at the peak the block now holds (`tempo_gpu::tonemap`).
    if let Some(o) = s.opts.iter().find(|o| o.def.key == "hdr_peak")
        // SAFETY: the caller's block.
        && let Some(nits) = unsafe { get(block, o.def.target) }
    {
        tempo_gpu::tonemap::ask_peak(Some(nits as f32));
    }
    // SAFETY: the caller's block, writable.
    unsafe { ui_layout(block, first) };
    if first {
        // The window's picture keeps the run's output size when the title's UI
        // plane is larger (4K on every output; `tempo_gpu::output_mode`).
        if let Some((width_at, height_at)) = SETTINGS.iter().find_map(|d| match d.target {
            Target::OutputSize {
                width_at,
                height_at,
            } => Some((width_at, height_at)),
            _ => None,
        }) {
            // SAFETY: the caller's block; the offsets lie inside it (the table).
            let (w, h) = unsafe {
                (
                    read(block, width_at, Kind::U32) as u32,
                    read(block, height_at, Kind::U32) as u32,
                )
            };
            tempo_gpu::set_present_size(w, h);
            println!("resolution     the window's picture this run: {w}x{h}");
        }
        println!(
            "settings       the title's first settings apply: {}",
            if ours.is_empty() {
                "nothing of ours in it".to_owned()
            } else {
                format!("ours put in: {}", ours.join(", "))
            }
        );
    }
}

/// At the entry of `frame_settings_mgr_update(manager)`, in a diagnostics
/// build: counted.
///
/// # Safety
/// `manager` must be the title's settings manager.
#[cfg(feature = "diagnostics")]
pub unsafe fn updating(manager: usize) {
    // SAFETY: the caller's.
    unsafe { count::entered(manager) };
}

/// At the entry of `frame_settings_mgr_needs_update(manager)`: a change
/// waiting to take effect in this run goes to the manager's set in a copy
/// of its current block, unless the manager holds a pending or a
/// restart-pending block of its own (then at a later frame).
///
/// The place is the title's: the manager's update is a node of a job
/// graph the title begins every frame, and this function is the node's
/// condition. With the settings file idle and nothing pending it answers
/// no and the update is not entered, which is every frame of the world;
/// the update itself is no place to hand a change over. The condition is
/// asked every frame, after the frame before's run of the graph was waited
/// for and before this one's update can be queued, so the set races with
/// no update, and its answer then has the pending flag the set raised:
/// the update commits the change in the same frame. A change of the
/// restart list needs no update (`tempo_game::settings::When::Reset`).
///
/// # Safety
/// `manager` must be the title's settings manager, at the entry of its
/// update's condition.
pub unsafe fn asking(manager: usize) {
    #[cfg(feature = "diagnostics")]
    count::asked();
    if HDR_AGAIN.load(Ordering::Relaxed) < 2 && tempo_gpu::hdr::hdr_active() {
        // SAFETY: the caller's.
        unsafe { hdr_again(manager) };
    }
    if !QUEUED.load(Ordering::Acquire) {
        return;
    }
    #[cfg(feature = "diagnostics")]
    count::waiting();
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return };
    let Some(m) = s.manager else { return };
    // SAFETY: the manager's flag bytes (the caller; offsets of the table).
    let busy = unsafe {
        ((manager + m.pending_flag_at) as *const u8).read() != 0
            || ((manager + m.restart_flag_at) as *const u8).read() != 0
    };
    if busy {
        #[cfg(feature = "diagnostics")]
        count::held();
        return;
    }
    // Aligned as the title's own blocks; a copy the title only reads.
    let mut copy = vec![0u128; BLOCK_SIZE.div_ceil(16)];
    let block = copy.as_mut_ptr().cast::<u8>();
    // SAFETY: the manager's current block, BLOCK_SIZE bytes; written only
    // on this thread (by the apply).
    unsafe {
        std::ptr::copy_nonoverlapping((manager + m.current_at) as *const u8, block, BLOCK_SIZE)
    };
    let mut given = Vec::new();
    let mut fields_drawn = false;
    for o in &mut s.opts {
        let Some(pick) = o.queued.take() else {
            continue;
        };
        o.running = pick;
        if o.def.target == Target::DrawScale {
            fields_drawn = true;
            given.push(format!("{}={}", o.def.key, o.text(pick)));
        } else if o.def.target.in_block()
            && let Some(v) = pick.map(|i| o.def.choices[i].value).or(o.title)
        {
            // SAFETY: our copy, BLOCK_SIZE bytes.
            unsafe { put(block, o.def.target, v) };
            given.push(format!("{}={}", o.def.key, o.number(v)));
            if matches!(o.def.target, Target::OutputSize { .. }) {
                *GIVEN_OUTPUT.lock().unwrap_or_else(|e| e.into_inner()) = Some(size_of(v));
            }
        }
    }
    if fields_drawn {
        let scale = draw_scale(&s.opts).unwrap_or(1.0);
        for o in s.opts.iter().filter(|o| o.written().is_none()) {
            if let Some(to) = scaled(o, scale) {
                // SAFETY: our copy, BLOCK_SIZE bytes.
                unsafe { put(block, o.def.target, to) };
            }
        }
    }
    QUEUED.store(false, Ordering::Release);
    drop(guard);
    if given.is_empty() {
        return;
    }
    // SAFETY: the manager's vtable and its set slot (the table); the set
    // reads the copy (frame_settings_copy into its pending block) and does
    // not keep it.
    let changed = unsafe {
        let vtable = *(manager as *const usize);
        let set: extern "system" fn(usize, usize) -> u8 =
            std::mem::transmute(*((vtable + m.set_slot) as *const usize));
        set(manager, block as usize)
    };
    #[cfg(feature = "diagnostics")]
    count::given(changed & 1 != 0);
    println!(
        "settings       given at once to the title's settings manager ({}): {}{}",
        thread(),
        given.join(", "),
        if changed & 1 != 0 {
            ""
        } else {
            "; it took no change"
        }
    );
    drop(copy);
}

/// The title's HDR values given to it again ([`hdr_again`]): 0 not yet, 1 its brightness given
/// one off, 2 done.
static HDR_AGAIN: AtomicU8 = AtomicU8::new(0);
/// The brightness the second step gives back.
static HDR_BRIGHTNESS: AtomicU32 = AtomicU32::new(0);

/// Under an HDR10 output, once in a run: the title's HDR brightness goes to the manager's set
/// one off and, at the next frame, back as it was. The manager's listener of the three HDR
/// numbers (brightness, peak, black level) puts all three into the picture at an apply that
/// changes one of them, and at the start that is not enough: the apply that brings the title's
/// calibration is its third, in the first seconds, and in four starts of six the picture did
/// not have it (it kept the title's own brightness and peak, with no black level) until one
/// of the three was changed (`docs/notes/hdr.md`). A change by one for one frame is the least
/// that makes the listener run.
///
/// # Safety
/// As [`asking`].
unsafe fn hdr_again(manager: usize) {
    let stage = HDR_AGAIN.load(Ordering::Relaxed);
    let Some(m) = state().as_ref().and_then(|s| s.manager) else {
        return;
    };
    let at = |key| {
        SETTINGS.iter().find_map(|s| match s.target {
            Target::Field { at, .. } if s.key == key => Some(at),
            _ => None,
        })
    };
    let (Some(brightness), Some(peak), Some(black)) =
        (at("hdr_brightness"), at("hdr_peak"), at("hdr_black_level"))
    else {
        HDR_AGAIN.store(2, Ordering::Relaxed);
        return;
    };
    // SAFETY: the manager's flag bytes and current block (the caller; offsets of the table);
    // the copy is ours, aligned as the title's blocks, and the set only reads it.
    unsafe {
        if ((manager + m.pending_flag_at) as *const u8).read() != 0
            || ((manager + m.restart_flag_at) as *const u8).read() != 0
        {
            return;
        }
        let mut copy = vec![0u128; BLOCK_SIZE.div_ceil(16)];
        let block = copy.as_mut_ptr().cast::<u8>();
        std::ptr::copy_nonoverlapping((manager + m.current_at) as *const u8, block, BLOCK_SIZE);
        let now = read(block, brightness, Kind::U32) as u32;
        let give = if stage == 0 {
            HDR_BRIGHTNESS.store(now, Ordering::Relaxed);
            if now == 0 { 1 } else { now - 1 }
        } else {
            HDR_BRIGHTNESS.load(Ordering::Relaxed)
        };
        write(block, brightness, Kind::U32, f64::from(give));
        let vtable = *(manager as *const usize);
        let set: extern "system" fn(usize, usize) -> u8 =
            std::mem::transmute(*((vtable + m.set_slot) as *const usize));
        set(manager, block as usize);
        if stage == 1 {
            println!(
                "settings       the title's HDR values given to its settings manager again: brightness {give}, peak {} nits, black level {}",
                read(block, peak, Kind::U32),
                read(block, black, Kind::U32)
            );
        }
    }
    HDR_AGAIN.store(stage + 1, Ordering::Relaxed);
}

/// The calling thread, for the log.
fn thread() -> String {
    // SAFETY: a plain query.
    let id = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    format!("thread {id}")
}

#[cfg(test)]
mod default_output_tests {
    use super::{SETTINGS, fitting_choice, size_of};

    fn pick(display: (u32, u32)) -> Option<(u32, u32)> {
        let def = SETTINGS.iter().find(|d| d.key == "resolution").unwrap();
        fitting_choice(def, display).map(|i| size_of(def.choices[i].value))
    }

    #[test]
    fn the_default_output_fits_the_main_display() {
        assert_eq!(pick((2560, 1440)), Some((2560, 1440)));
        assert_eq!(pick((3440, 1440)), Some((3440, 1440)));
        assert_eq!(pick((3840, 2160)), Some((3840, 2160)));
        assert_eq!(pick((1920, 1200)), Some((1920, 1080)));
        assert_eq!(pick((2560, 1600)), Some((2560, 1440)));
        assert_eq!(pick((3840, 1600)), Some((3440, 1440)));
        assert_eq!(pick((1366, 768)), Some((1280, 720)));
        assert_eq!(pick((1024, 768)), None);
    }
}
