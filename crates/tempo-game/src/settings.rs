//! The title's graphics settings the layer offers the player (the
//! settings file and the menu over the game, `tempo_hle::settings`):
//! where each lies in the title's settings block, its type, the values
//! offered, and when a change reaches the picture.
//!
//! The block (0x6F8 bytes) is the one `frame_settings_mgr_apply` takes
//! and makes current: a profile part at +0x10 and the system part at
//! +0x450, whose graphics part is at +0x460, its advanced graphics part
//! at +0x4E0 and its video part at +0x628. Offsets here are of the
//! block, as read in the title's code.

pub mod file;
mod shown;

pub use shown::{Control, Needs, capital, choice_id, heading_in, number, shown, shown_in};

/// The size of a settings block.
pub const BLOCK_SIZE: usize = 0x6F8;

/// How a field is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One byte, 0 or 1.
    Bool,
    U32,
    I32,
    F32,
}

/// What an option sets.
/// A part of the performance overlay a row sets ([`Target::PerfOverlay`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    Level,
    Corner,
    Scale,
    Opacity,
}

/// A dial of the HDR grading a row sets ([`Target::HdrGrade`]; `tempo_gpu::tonemap`'s `Dial`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grade {
    Contrast,
    Highlights,
    Shadows,
    Saturation,
    HighlightSaturation,
    Blowout,
    HueCorrection,
    Flare,
    WhiteClip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A field of the title's settings block, at this offset.
    Field { at: usize, kind: Kind },
    /// The render size while an upscaler of ours answers the title's, as
    /// a part of the output size (`apps/tempo` `fsr_render_size`).
    UpscalerScale,
    /// The driver's low latency mode (`tempo_gpu::reflex`): 0 off, 1 on,
    /// 2 on with boost.
    Reflex,
    /// What answers the title's upscaler (`tempo_gpu::dlss`): 0 the
    /// title's own, 1 DLSS, 2 FSR.
    Upscaler,
    /// DLSS Ray Reconstruction in place of Super Resolution while DLSS
    /// upscales (`tempo_gpu::dlss` `ask_rr`): 0 off, 1 on.
    RayReconstruction,
    /// While Ray Reconstruction denoises, the title's own denoiser of the
    /// reflections in glass held back as the opaque ones' is
    /// (`tempo_gpu::rrsignal`): 0 off, 1 on.
    RrGlass,
    /// The upscaled picture's sharpening (`tempo_gpu::sharpen`): 0 off
    /// to 1.
    Sharpening,
    /// The pictures frame generation makes to each of the title's frames
    /// (`tempo_gpu::dlssfg`): 0 none, 1 to 3.
    FrameGeneration,
    /// What generates them (`tempo_gpu::dlssfg`): 1 DLSS, 2 FSR.
    FrameGenerator,
    /// The levels below the title's choice every streamed texture is asked
    /// for (`tempo_gpu::cardmem` `ask_texture_drop`): 0 to 2.
    TextureDetail,
    /// The title's first-person view (`tempo_hle::firstperson`): 0 off,
    /// 1 on.
    FirstPerson,
    /// The finished picture's brightness offset in EV (`tempo_gpu::planes`): -2.0 to +2.0.
    Exposure,
    /// On an HDR10 output, the brightness in nits of white in what is drawn as SDR
    /// (`tempo_gpu::hdr` `ask_paper_white`): 80 to 500.
    HdrPaperWhite,
    /// On an HDR10 output, what tone maps the scene (`tempo_gpu::tonemap`): 0 the title's own,
    /// 1 RenoDRT.
    HdrTonemap,
    /// On an HDR10 output, a dial of the grading of the scene before it is tone mapped, or of
    /// RenoDRT (`tempo_gpu::tonemap`): each in its own range, the value that changes nothing
    /// by default.
    HdrGrade(Grade),
    /// The radar on a native ultrawide output (`tempo_gpu::hud_layout`): 0 centered with the rest of
    /// the HUD, 1 at the screen's left edge.
    HudPlacement,
    /// The radar's size there (`tempo_gpu::hud_layout`): 0.5 to 1.5.
    HudScale,
    /// The performance overlay (`tempo_gpu::overlay::perf`): what it shows (0 nothing, 1 the
    /// compact strip, 2 the standard panel, 3 the detailed one), its corner (0 top left, 1 top
    /// right, 2 bottom left, 3 bottom right), its size (0.75 to 2) and how opaque its ground is
    /// (0.25 to 1).
    PerfOverlay(Overlay),
    /// A size, two u32 fields of the title's settings block: the width at
    /// `width_at`, the height at `height_at`. Its choices' values are
    /// [`size`]'s.
    OutputSize { width_at: usize, height_at: usize },
    /// One of the layer's switches, read from its variable once at the
    /// start (where `Setting::env` names it; each choice's
    /// [`Choice::variable`] is what it is given). `default` says what the
    /// layer does when it is not given.
    Launch { default: &'static str },
}

impl Target {
    /// The text of what the layer does with one of its own options left
    /// at default, or with the output size (the display's, which the layer
    /// picks); `None` for another field of the title's, whose default is
    /// the title's value.
    pub const fn layer_default(self) -> Option<&'static str> {
        match self {
            Target::Field { .. } => None,
            Target::OutputSize { .. } => Some("the display's size"),
            Target::Upscaler => Some("off"),
            Target::RayReconstruction => Some("off"),
            Target::RrGlass => Some("off"),
            Target::UpscalerScale => Some("performance"),
            Target::Sharpening => Some("off"),
            Target::Reflex => Some("on"),
            Target::FrameGeneration => Some("off"),
            Target::FrameGenerator => Some("DLSS on NVIDIA, else FSR"),
            Target::TextureDetail => Some("full"),
            Target::FirstPerson => Some("off"),
            Target::Exposure => Some("0.0 EV"),
            Target::HdrPaperWhite => Some("203 nits"),
            Target::HdrTonemap => Some("the game's"),
            Target::HdrGrade(
                Grade::Contrast
                | Grade::Highlights
                | Grade::Shadows
                | Grade::Saturation
                | Grade::HighlightSaturation,
            ) => Some("1.0"),
            Target::HdrGrade(Grade::Blowout | Grade::HueCorrection | Grade::Flare) => Some("0.0"),
            Target::HdrGrade(Grade::WhiteClip) => Some("the curve's"),
            Target::HudPlacement => Some("centered"),
            Target::HudScale => Some("100%"),
            Target::PerfOverlay(Overlay::Level) => Some("compact"),
            Target::PerfOverlay(Overlay::Corner) => Some("top left"),
            Target::PerfOverlay(Overlay::Scale) => Some("100%"),
            Target::PerfOverlay(Overlay::Opacity) => Some("75%"),
            Target::Launch { default } => Some(default),
        }
    }

    /// Whether it sets fields of the title's settings block (else it is one
    /// of the layer's own options).
    pub const fn in_block(self) -> bool {
        match self {
            Target::Field { .. } | Target::OutputSize { .. } => true,
            Target::UpscalerScale
            | Target::Reflex
            | Target::Upscaler
            | Target::RayReconstruction
            | Target::RrGlass
            | Target::Sharpening
            | Target::FrameGeneration
            | Target::FrameGenerator
            | Target::TextureDetail
            | Target::FirstPerson
            | Target::Exposure
            | Target::HdrPaperWhite
            | Target::HdrTonemap
            | Target::HdrGrade(_)
            | Target::HudPlacement
            | Target::HudScale
            | Target::PerfOverlay(_)
            | Target::Launch { .. } => false,
        }
    }
}

/// A size as one number, a [`Choice`]'s value for [`Target::OutputSize`]:
/// width x 65536 + height. Both sides are below 65536, so the number is
/// below 2^32 and an f64 holds it exactly; [`size_of`] gives the two back.
pub const fn size(width: u32, height: u32) -> f64 {
    (width as u64 * 65536 + height as u64) as f64
}

/// The width and the height of a number made by [`size`].
pub fn size_of(v: f64) -> (u32, u32) {
    let n = v as u64;
    ((n >> 16) as u32, (n & 0xFFFF) as u32)
}

/// When a changed value reaches the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// While it runs: the title does not list the field among those
    /// whose change needs a restart (`frame_settings_needs_restart_cmp`),
    /// and the change goes the way the title's own changes go (its
    /// settings manager's set, then its commit at the manager's update).
    Now,
    /// While it runs, by the title's frame reset: the title lists the
    /// field among those whose change it keeps apart
    /// (`frame_settings_needs_restart_cmp`). Its settings manager's set
    /// puts such a change into its restart-pending block and asks for a
    /// frame reset; at the next frame boundary the render thread commits
    /// the block, gives the alias pool back, runs the 48 callbacks that
    /// make the targets, pools and passes again from the current
    /// settings, and builds the pool anew (the frame reset).
    /// The change goes to the same set as one that takes
    /// effect at once.
    Reset,
    /// At the next start, for the reason given: the field's only reader
    /// runs once.
    Start(&'static str),
}

/// The page of the menu and the section of the file. The first five hold
/// the options whose effect is known (the layer's own, and the title's
/// fields read in its code), by what they change, as bandaid's launcher
/// groups them; the rest are the title's other graphics fields, by topic,
/// whose effect on this host is not known ([`Page::advanced`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// The output: its size, rate, window, HDR and HUD.
    Display,
    /// Render size, anti-aliasing, upscaling and frame generation.
    Upscaling,
    /// The finished picture: its brightness, colour and the title's
    /// screen effects.
    Effects,
    /// The view, the pad, the keyboard and the mouse.
    Controls,
    /// How the game starts: the console it runs as, safe mode, its movies, the pipelines made
    /// first, the memory limits and the log.
    Launch,
    Shadows,
    RayTracing,
    Lighting,
    Textures,
    TextureDistance,
    Detail,
    Water,
    Other,
    /// The layer's grading of the HDR picture (`tempo_gpu::tonemap`): for those who tune a
    /// picture by eye, so among the advanced pages.
    HdrGrading,
}

impl Page {
    /// Every page, in the order of the menu's tabs and the file's sections.
    pub const ALL: [Page; 14] = [
        Page::Display,
        Page::Upscaling,
        Page::Effects,
        Page::Controls,
        Page::Launch,
        Page::Shadows,
        Page::RayTracing,
        Page::Lighting,
        Page::Textures,
        Page::TextureDistance,
        Page::Detail,
        Page::Water,
        Page::Other,
        Page::HdrGrading,
    ];

    /// The page's name, as its tab shows it.
    pub fn name(self) -> &'static str {
        match self {
            Page::Display => "Display",
            Page::Upscaling => "Upscaling",
            Page::Effects => "Picture",
            Page::Controls => "Controls",
            Page::Launch => "Launch",
            Page::Shadows => "Shadows",
            Page::RayTracing => "Ray tracing",
            Page::Lighting => "Lighting",
            Page::Textures => "Textures",
            Page::TextureDistance => "Texture distance",
            Page::Detail => "Detail",
            Page::Water => "Water",
            Page::Other => "Other",
            Page::HdrGrading => "HDR grading",
        }
    }

    /// A page of the advanced ones: the title's graphics fields whose effect on this host is
    /// not known (no reader of them was followed in the title's code), and the layer's HDR
    /// grading.
    pub const fn advanced(self) -> bool {
        !matches!(
            self,
            Page::Display | Page::Upscaling | Page::Effects | Page::Controls | Page::Launch
        )
    }

    /// The settings file's section of the page's options.
    pub fn section(self) -> &'static str {
        match self {
            Page::Display => "display",
            Page::Upscaling => "upscaling",
            Page::Effects => "effects",
            Page::Controls => "controls",
            Page::Launch => "launch",
            Page::Shadows => "shadows",
            Page::RayTracing => "ray_tracing",
            Page::Lighting => "lighting",
            Page::Textures => "textures",
            Page::TextureDistance => "texture_distance",
            Page::Detail => "detail",
            Page::Water => "water",
            Page::Other => "other",
            Page::HdrGrading => "hdr_grading",
        }
    }
}

/// One value offered: its text in the file and the menu, and the number
/// stored (as the field's kind; for one of the layer's own options, as its
/// [`Target`] says).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choice {
    pub text: &'static str,
    pub value: f64,
    /// For an option given at the launch ([`Target::Launch`]): what its
    /// variable is given for this choice, where that is not `text`; empty,
    /// the variable is left out (the run's own default).
    pub sets: Option<&'static str>,
}

impl Choice {
    /// What the option's variable is given for this choice; `None` to
    /// leave it out.
    pub fn variable(&self) -> Option<&'static str> {
        match self.sets {
            Some("") => None,
            Some(v) => Some(v),
            None => Some(self.text),
        }
    }
}

/// One option of the file, the launcher and the menu; some are given to the run at its launch
/// ([`Setting::at_launch`]).
#[derive(Debug, Clone, Copy)]
pub struct Setting {
    /// The file's key (ours, not the title's).
    pub key: &'static str,
    pub page: Page,
    pub label: &'static str,
    /// What it does, in one line.
    pub about: &'static str,
    pub target: Target,
    pub choices: &'static [Choice],
    pub when: When,
    /// An environment variable that sets the same thing and wins over
    /// the file.
    pub env: Option<&'static str>,
}

impl Setting {
    /// What `default` stands for, as the launcher and the menu say it: `default: <value>` for
    /// one of the layer's own options and for a field of the title's whose default is known
    /// ([`title_default`]), else `default`, the title's own value.
    pub fn default_text(&self) -> String {
        match self.default_value() {
            Some(value) => format!("default: {value}"),
            None => "default".to_owned(),
        }
    }

    /// The value `default` stands for, where it is known: the layer's own for one of its
    /// options, the title's for a field of its own whose default is known
    /// ([`title_default`]).
    pub fn default_value(&self) -> Option<&'static str> {
        self.target
            .layer_default()
            .or_else(|| title_default(self.key))
    }

    /// The part of a whole the choice of `value` is by its text: `1/2` as 0.5. `None` for a
    /// value that is no choice's.
    pub fn part(&self, value: f64) -> Option<f64> {
        let choice = self.choices.iter().find(|c| c.value == value)?;
        number(choice.text)
    }

    /// Whether the option is given at the launch, by its environment variable: one the layer
    /// reads once, at its start ([`When::Start`]). Its value is the file's like any other's;
    /// the launcher gives it in the variable at Play, and a change in the menu waits for the
    /// next start.
    pub const fn at_launch(&self) -> bool {
        matches!(self.when, When::Start(_))
    }
}

/// The title's own value of one of its fields, where it is known: read in
/// its code (the frame-rate cap's 30, the gamma's 15) or said by its
/// settings' defaults (temporal anti-aliasing 1, the motion blur's limit 16
/// and scale 1).
pub fn title_default(key: &str) -> Option<&'static str> {
    Some(match key {
        "frame_rate" => "30",
        "taa" => "1",
        "gamma" => "15",
        "motion_blur_limit" => "16",
        "motion_blur_scale" => "1",
        _ => return default_done(key),
    })
}

/// What the title does with one of its fields as it comes, where the value in
/// the field does not say it: the scaling mode is 1/1 there, and the title's
/// own upscaler renders at two thirds (docs/notes/title-render-size.md).
pub fn default_done(key: &str) -> Option<&'static str> {
    (key == "scaling_mode").then_some("2/3")
}

/// An option given at the launch alone has a variable to be given by.
const _: () = {
    let mut i = 0;
    while i < SETTINGS.len() {
        assert!(!SETTINGS[i].at_launch() || SETTINGS[i].env.is_some());
        i += 1;
    }
};

const fn c(text: &'static str, value: f64) -> Choice {
    Choice {
        text,
        value,
        sets: None,
    }
}

/// A choice of an option given at the launch whose variable takes `sets`
/// (empty: the variable is left out).
const fn v(text: &'static str, value: f64, sets: &'static str) -> Choice {
    Choice {
        text,
        value,
        sets: Some(sets),
    }
}

/// An option of the layer's given at the launch alone, in `env`
/// ([`Target::Launch`]): the run reads the variable once, at its start.
const fn launch(
    page: Page,
    key: &'static str,
    label: &'static str,
    about: &'static str,
    env: &'static str,
    default: &'static str,
    choices: &'static [Choice],
) -> Setting {
    Setting {
        key,
        page,
        label,
        about,
        target: Target::Launch { default },
        choices,
        when: When::Start("the layer reads it once, at the start"),
        env: Some(env),
    }
}

/// What safe mode gives the run, each a variable that wins over the settings file: the layer's own
/// picture options off, and no mod loaded. `tempo run` sets them where the `safe_mode` option's
/// variable is on.
pub const SAFE_MODE: &[(&str, &str)] = &[
    ("TEMPO_UPSCALER", "off"),
    ("TEMPO_FRAME_GENERATION", "0"),
    ("TEMPO_REFLEX", "off"),
    (NO_MODS_VAR, "1"),
];

/// The variable of the `mods` option: set, no mod is loaded.
pub const NO_MODS_VAR: &str = "TEMPO_NO_MODS";

/// The variable of the `safe_mode` option.
pub const SAFE_MODE_VAR: &str = "TEMPO_SAFE_MODE";

const SWITCH: &[Choice] = &[c("off", 0.0), c("on", 1.0)];
/// The title's quality levels (its enum table 0x146D70D18 also has
/// Custom 4 and Special 5, which are not offered).
const QUALITY: &[Choice] = &[
    c("low", 0.0),
    c("medium", 1.0),
    c("high", 2.0),
    c("ultra", 3.0),
];
/// Ray-traced sun shadows: their Low gave blocky tiles, so the row offers
/// Medium up; left at default it keeps the title's own level.
const QUALITY_MEDIUM_UP: &[Choice] = &[c("medium", 1.0), c("high", 2.0), c("ultra", 3.0)];

const fn field(at: usize, kind: Kind) -> Target {
    Target::Field { at, kind }
}

#[allow(clippy::too_many_arguments)]
const fn untested(
    page: Page,
    key: &'static str,
    label: &'static str,
    about: &'static str,
    at: usize,
    kind: Kind,
    choices: &'static [Choice],
    when: When,
) -> Setting {
    Setting {
        key,
        page,
        label,
        about,
        target: field(at, kind),
        choices,
        when,
        env: None,
    }
}

/// A heading on a page, over the options of one kind: its title and their keys, in the order
/// they are shown.
pub struct Section {
    pub page: Page,
    /// What names the heading in the languages' files (`sections.<id>`): it stays when the
    /// title's words change.
    pub id: &'static str,
    /// The title, in English.
    pub title: &'static str,
    pub keys: &'static [&'static str],
}

const fn section(
    page: Page,
    id: &'static str,
    title: &'static str,
    keys: &'static [&'static str],
) -> Section {
    Section {
        page,
        id,
        title,
        keys,
    }
}

/// The headings of the pages that have them, each page's in its order: a page with headings
/// has every option of its under one (a test holds it to that); the others list theirs as
/// [`SETTINGS`] has them.
pub const SECTIONS: &[Section] = &[
    section(
        Page::Display,
        "screen",
        "Screen",
        &[
            "resolution",
            "display_mode",
            "monitor",
            "frame_rate",
            "sync_interval",
        ],
    ),
    section(
        Page::Display,
        "hdr",
        "HDR",
        &[
            "hdr",
            "hdr_brightness",
            "hdr_peak",
            "hdr_black_level",
            "hdr_paper_white",
            "hdr_tonemap",
        ],
    ),
    section(
        Page::Display,
        "ultrawide",
        "Ultrawide",
        &["hud_placement", "hud_scale"],
    ),
    section(
        Page::Display,
        "performance_overlay",
        "Performance overlay",
        &[
            "perf_overlay",
            "perf_overlay_corner",
            "perf_overlay_scale",
            "perf_overlay_opacity",
        ],
    ),
    section(
        Page::Upscaling,
        "upscaler",
        "Upscaler",
        &[
            "upscaler",
            "upscaler_mode",
            "upscaler_sharpening",
            "sr_model",
        ],
    ),
    section(
        Page::Upscaling,
        "ray_reconstruction",
        "Ray Reconstruction",
        &["ray_reconstruction", "rr_model", "rr_glass"],
    ),
    section(
        Page::Upscaling,
        "frame_generation",
        "Frame generation",
        &["frame_generation", "frame_generator", "fg_backend"],
    ),
    section(Page::Upscaling, "latency", "Latency", &["reflex"]),
    section(
        Page::Upscaling,
        "the_games_own",
        "The game's own",
        &["scaling_mode", "taa"],
    ),
    section(
        Page::Effects,
        "brightness_and_colour",
        "Brightness and colour",
        &["exposure", "gamma", "vibrance", "luma_sharpen"],
    ),
    section(
        Page::Effects,
        "motion_blur",
        "Motion blur",
        &["motion_blur", "motion_blur_limit", "motion_blur_scale"],
    ),
    section(
        Page::Effects,
        "the_games_screen_effects",
        "The game's screen effects",
        &[
            "depth_of_field",
            "lens_flare",
            "vignette",
            "screen_gradient",
            "screen_overlay",
        ],
    ),
    section(
        Page::Effects,
        "textures",
        "Textures",
        &["texture_detail", "anisotropy"],
    ),
    section(Page::Controls, "view", "View", &["first_person"]),
    section(
        Page::Controls,
        "mouse",
        "Mouse",
        &[
            "mouse_look",
            "mouse_sensitivity",
            "mouse_invert",
            "vehicle_camera",
        ],
    ),
    section(Page::Controls, "controller", "Controller", &["prompts"]),
    section(
        Page::Controls,
        "dualsense",
        "DualSense",
        &["ds_triggers", "ds_lightbar"],
    ),
    section(Page::Launch, "tempo", "tempo", &["language", "log_level"]),
    section(
        Page::Launch,
        "at_the_start",
        "At the start",
        &["movies", "warm_up", "shader_math", "safe_mode", "mods"],
    ),
    section(
        Page::Launch,
        "what_the_game_sees",
        "What the game sees",
        &["console", "ultimate_edition"],
    ),
    section(
        Page::Launch,
        "memory_limits",
        "Memory limits",
        &["stream_budget", "card_budget"],
    ),
];

/// The options of `page` in the order it shows them, each with the title of the heading it
/// stands under (the same for the options of one heading, empty on a page without headings).
pub fn laid_out(page: Page) -> Vec<(&'static str, &'static Setting)> {
    let of = |key: &str| SETTINGS.iter().find(|s| s.key == key && s.page == page);
    let headed: Vec<(&'static str, &'static Setting)> = SECTIONS
        .iter()
        .filter(|section| section.page == page)
        .flat_map(|section| {
            section
                .keys
                .iter()
                .filter_map(move |key| Some((section.title, of(key)?)))
        })
        .collect();
    if !headed.is_empty() {
        return headed;
    }
    SETTINGS
        .iter()
        .filter(|s| s.page == page)
        .map(|s| ("", s))
        .collect()
}

/// 0.0 to 2.0 in tenths: a dial of the HDR grading that changes nothing at 1.0.
const TWO_BY_TENTHS: &[Choice] = &[
    c("0.0", 0.0),
    c("0.1", 0.1),
    c("0.2", 0.2),
    c("0.3", 0.3),
    c("0.4", 0.4),
    c("0.5", 0.5),
    c("0.6", 0.6),
    c("0.7", 0.7),
    c("0.8", 0.8),
    c("0.9", 0.9),
    c("1.0", 1.0),
    c("1.1", 1.1),
    c("1.2", 1.2),
    c("1.3", 1.3),
    c("1.4", 1.4),
    c("1.5", 1.5),
    c("1.6", 1.6),
    c("1.7", 1.7),
    c("1.8", 1.8),
    c("1.9", 1.9),
    c("2.0", 2.0),
];

/// 0.0 to 1.0 in tenths: a dial of the HDR grading that changes nothing at 0.0.
const ONE_BY_TENTHS: &[Choice] = &[
    c("0.0", 0.0),
    c("0.1", 0.1),
    c("0.2", 0.2),
    c("0.3", 0.3),
    c("0.4", 0.4),
    c("0.5", 0.5),
    c("0.6", 0.6),
    c("0.7", 0.7),
    c("0.8", 0.8),
    c("0.9", 0.9),
    c("1.0", 1.0),
];

/// A dial of the HDR grading (`tempo_gpu::tonemap`), changed while the title runs.
const fn grade(
    key: &'static str,
    label: &'static str,
    about: &'static str,
    dial: Grade,
    choices: &'static [Choice],
) -> Setting {
    Setting {
        key,
        page: Page::HdrGrading,
        label,
        about,
        target: Target::HdrGrade(dial),
        choices,
        when: When::Now,
        env: None,
    }
}

/// 0 to 100 in fives, for a field of the title's that is a percentage.
const HUNDRED_BY_FIVE: &[Choice] = &[
    c("0", 0.0),
    c("5", 5.0),
    c("10", 10.0),
    c("15", 15.0),
    c("20", 20.0),
    c("25", 25.0),
    c("30", 30.0),
    c("35", 35.0),
    c("40", 40.0),
    c("45", 45.0),
    c("50", 50.0),
    c("55", 55.0),
    c("60", 60.0),
    c("65", 65.0),
    c("70", 70.0),
    c("75", 75.0),
    c("80", 80.0),
    c("85", 85.0),
    c("90", 90.0),
    c("95", 95.0),
    c("100", 100.0),
];

/// Every option, in the order of the file and the menu. Left out of the
/// title's graphics, advanced graphics and video parts: what the layer's
/// presentation decides on this host (adapter and output, the other
/// resolutions, refresh rate, the window, triple buffering) and the HDR
/// switch (the title asks about the display once, as it starts: the `hdr` row).
pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "resolution",
        page: Page::Display,
        label: "Resolution",
        about: "The size of the game's picture and window. Left at default, the display's size (the largest listed one that fits it).",
        // video.resolutionFullscreen: frame_settings_fill_device_cfg copies
        // it into the device config and takes the mode of that size from
        // the title's own fixed list (these five sizes; one not in it
        // becomes a listed one there, while the frame resets take the
        // setting as it is). rdev_init makes the window and the back
        // buffers at the config's size, once; nothing makes the back
        // buffers again for a changed size.
        target: Target::OutputSize {
            width_at: 0x654,
            height_at: 0x658,
        },
        // Sizes wider than 16:9 (these and any other `WxH` of the file or the
        // environment) are made the title's own mode by `apps/larp`
        // `ultrawide_output` (larp-dilih 1.2.3); the 16:9 ones are the title's own.
        choices: &[
            c("3840x2160", size(3840, 2160)),
            c("5120x1440", size(5120, 1440)),
            c("3440x1440", size(3440, 1440)),
            c("2560x1440", size(2560, 1440)),
            c("2560x1080", size(2560, 1080)),
            c("1920x1080", size(1920, 1080)),
            c("1664x936", size(1664, 936)),
            c("1280x720", size(1280, 720)),
        ],
        when: When::Start(
            "the title makes its window and back buffers at this size once, at start",
        ),
        env: Some("TEMPO_RESOLUTION"),
    },
    Setting {
        key: "frame_rate",
        page: Page::Display,
        label: "Frame-rate cap",
        about: "The frames a second the game aims for.",
        // video.frameRateLimit: frame_settings_apply_display_q makes the
        // target interval and the game timer's least step from it at
        // every apply.
        target: field(0x660, Kind::U32),
        choices: &[c("30", 30.0), c("40", 40.0), c("60", 60.0)],
        when: When::Now,
        env: Some("TEMPO_FRAME_RATE"),
    },
    Setting {
        key: "upscaler",
        page: Page::Upscaling,
        label: "Upscaler",
        about: "What brings the rendered picture up to the output size: NVIDIA DLSS, AMD FSR, Intel XeSS (the launcher's System page installs it) or DittoSR (not included). Off, the game's own upscaler works from the render scale below, two thirds of the output size by default. DLSS on an AMD or Intel card gives FSR.",
        target: Target::Upscaler,
        choices: &[
            c("off", 0.0),
            c("dlss", 1.0),
            c("fsr", 2.0),
            c("dittosr", 4.0),
            c("xess", 5.0),
        ],
        when: When::Reset,
        env: Some("TEMPO_UPSCALER"),
    },
    Setting {
        key: "ray_reconstruction",
        page: Page::Upscaling,
        label: "Ray Reconstruction",
        about: "DLSS denoises the ray-traced light and upscales in one pass, in place of Super Resolution. NVIDIA RTX only; costs frames.",
        target: Target::RayReconstruction,
        choices: SWITCH,
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "rr_glass",
        page: Page::Upscaling,
        label: "Ray Reconstruction on glass",
        about: "With Ray Reconstruction on, the reflections in glass reach it with less of the game's own filtering, as the other reflections do. Off, the game filters them fully first.",
        target: Target::RrGlass,
        choices: SWITCH,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "upscaler_mode",
        page: Page::Upscaling,
        label: "Upscaling quality",
        about: "The size the game renders at before the upscaler, each side as a share of the output's: DLAA 100% (anti-aliasing only), ultra quality 77%, quality 67%, balanced 58%, performance 50%, ultra performance 33%.",
        target: Target::UpscalerScale,
        choices: &[
            c("dlaa", 1.0),
            c("ultra quality", 0.77),
            c("quality", 2.0 / 3.0),
            c("balanced", 0.58),
            c("performance", 0.5),
            c("ultra performance", 1.0 / 3.0),
        ],
        when: When::Reset,
        env: Some("TEMPO_UPSCALER_SCALE"),
    },
    Setting {
        key: "upscaler_sharpening",
        page: Page::Upscaling,
        label: "Upscaler sharpening",
        about: "Sharpening of the upscaled picture, by the upscaler chosen.",
        target: Target::Sharpening,
        choices: &[
            c("off", 0.0),
            c("0.1", 0.1),
            c("0.2", 0.2),
            c("0.3", 0.3),
            c("0.4", 0.4),
            c("0.5", 0.5),
            c("0.6", 0.6),
            c("0.7", 0.7),
            c("0.8", 0.8),
            c("0.9", 0.9),
            c("1", 1.0),
        ],
        when: When::Now,
        env: Some("TEMPO_SHARPENING"),
    },
    Setting {
        key: "exposure",
        page: Page::Effects,
        label: "Exposure",
        about: "Brightness of the finished picture, in EV steps; 0.0 leaves it as the game makes it.",
        target: Target::Exposure,
        choices: &[
            c("-2.0", -2.0),
            c("-1.5", -1.5),
            c("-1.0", -1.0),
            c("-0.75", -0.75),
            c("-0.5", -0.5),
            c("-0.25", -0.25),
            c("0.0", 0.0),
            c("+0.25", 0.25),
            c("+0.5", 0.5),
            c("+0.75", 0.75),
            c("+1.0", 1.0),
            c("+1.5", 1.5),
            c("+2.0", 2.0),
        ],
        when: When::Now,
        env: Some("TEMPO_EXPOSURE"),
    },
    Setting {
        key: "hud_placement",
        page: Page::Display,
        label: "HUD placement (ultrawide)",
        about: "Where the radar goes on a native ultrawide output: centered with the rest of the HUD, or at the screen's left edge. Nothing on a 16:9 output.",
        target: Target::HudPlacement,
        choices: &[c("centered", 0.0), c("screen edges", 1.0)],
        when: When::Now,
        env: Some("TEMPO_HUD_PLACEMENT"),
    },
    Setting {
        key: "hud_scale",
        page: Page::Display,
        label: "HUD scale (ultrawide)",
        about: "The radar's size on a native ultrawide output, held at the bottom left. Nothing on a 16:9 output.",
        target: Target::HudScale,
        choices: &[
            c("50%", 0.5),
            c("75%", 0.75),
            c("100%", 1.0),
            c("125%", 1.25),
            c("150%", 1.5),
        ],
        when: When::Now,
        env: Some("TEMPO_HUD_SCALE"),
    },
    Setting {
        key: "perf_overlay",
        page: Page::Display,
        label: "Performance overlay",
        about: "Figures drawn over the game: a compact strip (frame rate, frame time, GPU, CPU and video memory), a standard panel with a frame-time graph, or a detailed one. F9 goes through the levels while playing.",
        target: Target::PerfOverlay(Overlay::Level),
        choices: &[
            c("off", 0.0),
            c("compact", 1.0),
            c("standard", 2.0),
            c("detailed", 3.0),
        ],
        when: When::Now,
        env: Some("TEMPO_PERF_OVERLAY"),
    },
    Setting {
        key: "perf_overlay_corner",
        page: Page::Display,
        label: "Performance overlay corner",
        about: "The corner of the screen the performance overlay stands in.",
        target: Target::PerfOverlay(Overlay::Corner),
        choices: &[
            c("top left", 0.0),
            c("top right", 1.0),
            c("bottom left", 2.0),
            c("bottom right", 3.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "perf_overlay_scale",
        page: Page::Display,
        label: "Performance overlay size",
        about: "The size of the performance overlay; 100% follows the display's scaling.",
        target: Target::PerfOverlay(Overlay::Scale),
        choices: &[
            c("75%", 0.75),
            c("100%", 1.0),
            c("125%", 1.25),
            c("150%", 1.5),
            c("175%", 1.75),
            c("200%", 2.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "perf_overlay_opacity",
        page: Page::Display,
        label: "Performance overlay opacity",
        about: "How much the performance overlay's background hides the game behind it; its figures stay solid.",
        target: Target::PerfOverlay(Overlay::Opacity),
        choices: &[
            c("25%", 0.25),
            c("50%", 0.5),
            c("75%", 0.75),
            c("100%", 1.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "frame_generation",
        page: Page::Upscaling,
        label: "Frame generation",
        about: "Pictures generated between the game's frames: one, two or three to each (2x to 4x; FSR makes one). Needs an upscaler other than the game's own.",
        target: Target::FrameGeneration,
        choices: &[c("off", 0.0), c("2x", 1.0), c("3x", 2.0), c("4x", 3.0)],
        when: When::Now,
        env: Some("TEMPO_FRAME_GENERATION"),
    },
    Setting {
        key: "frame_generator",
        page: Page::Upscaling,
        label: "Frame generator",
        about: "What generates them: DLSS (RTX 40 and 50; 3x and 4x on RTX 50), FSR (any card), MVFG (tempo's own, any card, up to 4x), XeSS (any card; the launcher's System page installs it), Ditto (not included) or Skodar (DLSS through NVIDIA Streamline). Skodar and XeSS are taken at the next start. DLSS on an AMD or Intel card gives FSR.",
        target: Target::FrameGenerator,
        choices: &[
            c("dlss", 1.0),
            c("fsr", 2.0),
            c("mvfg", 3.0),
            c("ditto", 4.0),
            c("skodar", 5.0),
            c("xess", 6.0),
        ],
        when: When::Now,
        env: Some("TEMPO_FRAME_GENERATOR"),
    },
    Setting {
        key: "reflex",
        page: Page::Upscaling,
        label: "NVIDIA Reflex",
        about: "Lower input delay: each frame starts as late as the card can take it. Boost also keeps the card at its highest clock. NVIDIA cards.",
        target: Target::Reflex,
        choices: &[c("off", 0.0), c("on", 1.0), c("boost", 2.0)],
        when: When::Now,
        env: Some("TEMPO_REFLEX"),
    },
    Setting {
        key: "texture_detail",
        page: Page::Effects,
        label: "Texture detail",
        about: "Streamed textures one or two levels coarser than the game asks for: each level down takes about three quarters off the nearest textures' memory. For a card whose memory fills (the VRAM line of the performance overlay, F9).",
        target: Target::TextureDetail,
        choices: &[
            c("full", 0.0),
            c("1 level down", 1.0),
            c("2 levels down", 2.0),
        ],
        when: When::Now,
        env: Some("TEMPO_TEXTURE_DETAIL"),
    },
    Setting {
        key: "first_person",
        page: Page::Controls,
        label: "First-person view",
        about: "The view from the character's eyes, on foot and driving. F7 switches it too. Game build 1.0.2.1 only.",
        target: Target::FirstPerson,
        choices: SWITCH,
        when: When::Now,
        env: Some("TEMPO_FIRST_PERSON"),
    },
    Setting {
        key: "scaling_mode",
        page: Page::Upscaling,
        label: "Render scale",
        about: "The size the game renders at, as a share of the output's: two thirds by default, as on the console; 1/1 renders at the output's size and costs the most. Not used while an upscaler of the row above is chosen.",
        // advancedGraphics.scalingMode: frame_render_ratio_by_mode_q. The title's own upscaler
        // puts two thirds over it, so the layer gives it to that too (`tempo_gpu::dlss`
        // `ask_own_scale`; docs/notes/title-render-size.md).
        target: field(0x594, Kind::I32),
        choices: &[
            c("1/1", 0.0),
            c("1/2", 1.0),
            c("2/3", 2.0),
            c("3/4", 3.0),
            c("4/5", 4.0),
            c("5/6", 5.0),
            c("7/8", 6.0),
            c("9/10", 7.0),
            c("11/12", 8.0),
            c("14/15", 9.0),
            c("29/30", 10.0),
        ],
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "taa",
        page: Page::Upscaling,
        label: "Temporal anti-aliasing",
        about: "The game's temporal anti-aliasing: 0 turns it off, above 0 on.",
        // graphics.taa: frame_settings_apply_sharpen_taa_fsr (> 0, == 1).
        target: field(0x4CC, Kind::I32),
        choices: &[c("0", 0.0), c("1", 1.0), c("2", 2.0)],
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "motion_blur",
        page: Page::Effects,
        label: "Motion blur",
        about: "The title's motion blur.",
        // advancedGraphics.motionBlur: frame_settings_apply_motion_blur.
        target: field(0x56C, Kind::Bool),
        choices: SWITCH,
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "motion_blur_limit",
        page: Page::Effects,
        label: "Motion blur limit",
        about: "Longest blur, the limit of the motion blur's length (the title's default is 16).",
        // advancedGraphics.motionBlurLimit: read every frame by
        // frame_settings_apply_motion_blur.
        target: field(0x570, Kind::F32),
        choices: &[
            c("4", 4.0),
            c("8", 8.0),
            c("12", 12.0),
            c("16", 16.0),
            c("24", 24.0),
            c("32", 32.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "motion_blur_scale",
        page: Page::Effects,
        label: "Motion blur scale",
        about: "Strength of the motion blur, a factor on its length (the title's default is 1).",
        target: field(0x574, Kind::F32),
        choices: &[
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("1", 1.0),
            c("1.5", 1.5),
            c("2", 2.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "gamma",
        page: Page::Effects,
        label: "Gamma",
        about: "The picture's gamma, 2.4 at the title's default of 15 (gamma x 0.0533 + 1.6).",
        // graphics.gamma: frame_render_settings_init_q at the renderer's
        // start, and frame_settings_listener_gamma_q, a listener of the
        // settings manager's, at every apply that changes it.
        target: field(0x490, Kind::U32),
        choices: &[
            c("0", 0.0),
            c("1", 1.0),
            c("2", 2.0),
            c("3", 3.0),
            c("4", 4.0),
            c("5", 5.0),
            c("6", 6.0),
            c("7", 7.0),
            c("8", 8.0),
            c("9", 9.0),
            c("10", 10.0),
            c("11", 11.0),
            c("12", 12.0),
            c("13", 13.0),
            c("14", 14.0),
            c("15", 15.0),
            c("16", 16.0),
            c("17", 17.0),
            c("18", 18.0),
            c("19", 19.0),
            c("20", 20.0),
            c("21", 21.0),
            c("22", 22.0),
            c("23", 23.0),
            c("24", 24.0),
            c("25", 25.0),
            c("26", 26.0),
            c("27", 27.0),
            c("28", 28.0),
            c("29", 29.0),
            c("30", 30.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "sync_interval",
        page: Page::Display,
        label: "V-sync interval",
        about: "Display refreshes each frame is held for. It sets the frame rate only while the frame-rate cap is 0.",
        // video.vSync: frame_settings_target_fps.
        target: field(0x664, Kind::U32),
        choices: &[c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0)],
        when: When::Reset,
        env: None,
    },
    launch(
        Page::Display,
        "hdr",
        "HDR",
        "HDR10 output: with Windows' HDR on for the display, the game renders HDR and shows it at the display's own brightness; with Windows' HDR off it stays SDR.",
        "TEMPO_HDR",
        "off",
        &[v("off", 0.0, ""), v("on", 1.0, "1")],
    ),
    // The title's own HDR settings (`docs/notes/hdr.md`): three numbers of the graphics part,
    // which the settings manager's listeners put in the picture at every apply that changes
    // them. Left at default they are the title's: its calibration of the display it was told
    // of.
    Setting {
        key: "hdr_brightness",
        page: Page::Display,
        label: "HDR brightness",
        about: "On an HDR10 output, how bright the game makes its picture, from 0 to 100: the game's own setting. Nothing in SDR.",
        target: field(0x474, Kind::U32),
        choices: HUNDRED_BY_FIVE,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "hdr_peak",
        page: Page::Display,
        label: "HDR peak brightness",
        about: "On an HDR10 output, the brightest the game lets a highlight go, in nits: the game's own setting, the display's peak unless chosen. Nothing in SDR.",
        target: field(0x484, Kind::U32),
        choices: &[
            c("400", 400.0),
            c("500", 500.0),
            c("600", 600.0),
            c("700", 700.0),
            c("800", 800.0),
            c("1000", 1000.0),
            c("1200", 1200.0),
            c("1400", 1400.0),
            c("1600", 1600.0),
            c("2000", 2000.0),
            c("3000", 3000.0),
            c("4000", 4000.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "hdr_black_level",
        page: Page::Display,
        label: "HDR black level",
        about: "On an HDR10 output, how far the game lifts its darkest tones, from 0 (black is black) to 100: the game's own setting. Nothing in SDR.",
        target: field(0x488, Kind::U32),
        choices: HUNDRED_BY_FIVE,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "hdr_paper_white",
        page: Page::Display,
        label: "HDR paper white",
        about: "On an HDR10 output, the brightness in nits of white in this menu and tempo's other panels, and in the game's interface where the game hands it over apart from the scene. Nothing in SDR.",
        target: Target::HdrPaperWhite,
        choices: &[
            c("80", 80.0),
            c("100", 100.0),
            c("120", 120.0),
            c("150", 150.0),
            c("203", 203.0),
            c("250", 250.0),
            c("300", 300.0),
            c("400", 400.0),
            c("500", 500.0),
        ],
        when: When::Now,
        env: Some("TEMPO_HDR_PAPER_WHITE"),
    },
    // The layer's tone mapper in the title's HDR table (`tempo_gpu::tonemap`): the title's
    // own picture unless chosen.
    Setting {
        key: "hdr_tonemap",
        page: Page::Display,
        label: "HDR tone mapper",
        about: "On an HDR10 output, what brings the scene's light into the display's range: the game's own, or RenoDRT (from RenoDX), which leaves shadows and mid tones as the game's and takes highlights up to the HDR peak brightness, whatever the HDR brightness. Nothing in SDR.",
        target: Target::HdrTonemap,
        choices: &[c("the game's", 0.0), c("RenoDRT", 1.0)],
        when: When::Now,
        env: None,
    },
    // The dials of the HDR grading (`tempo_gpu::tonemap`; hdr-larp's controls): on the scene
    // before it is tone mapped, under either tone mapper, and three of RenoDRT's own.
    grade(
        "hdr_contrast",
        "Contrast",
        "On an HDR10 output, the scene's contrast around mid grey, before it is tone mapped: over 1.0 more, under it less; 1.0 leaves it as the game's.",
        Grade::Contrast,
        TWO_BY_TENTHS,
    ),
    grade(
        "hdr_highlights",
        "Highlights",
        "On an HDR10 output, how fast the scene brightens above mid grey, before it is tone mapped: over 1.0 brighter highlights, under it dimmer; 1.0 leaves them as the game's.",
        Grade::Highlights,
        TWO_BY_TENTHS,
    ),
    grade(
        "hdr_shadows",
        "Shadows",
        "On an HDR10 output, the scene below mid grey, before it is tone mapped: over 1.0 lifts the shadows, under it deepens them; 1.0 leaves them as the game's.",
        Grade::Shadows,
        TWO_BY_TENTHS,
    ),
    grade(
        "hdr_flare",
        "Black floor",
        "On an HDR10 output, pulls the scene's darkest tones toward black without crushing the shadows above them; 0.0 leaves them as the game's.",
        Grade::Flare,
        ONE_BY_TENTHS,
    ),
    grade(
        "hdr_saturation",
        "Saturation",
        "On an HDR10 output, the scene's saturation, with its hues kept (in OkLab): 0.0 is grey, 1.0 the game's, 2.0 twice the colour.",
        Grade::Saturation,
        TWO_BY_TENTHS,
    ),
    grade(
        "hdr_highlight_saturation",
        "Highlight saturation",
        "On an HDR10 output, the saturation of what is brighter than mid grey, more the brighter it is: 1.0 leaves it as the game's.",
        Grade::HighlightSaturation,
        TWO_BY_TENTHS,
    ),
    grade(
        "hdr_blowout",
        "Highlight blowout",
        "With RenoDRT, how far the brightest highlights lose their colour toward white: 0.0 not at all, 1.0 white at the peak.",
        Grade::Blowout,
        ONE_BY_TENTHS,
    ),
    grade(
        "hdr_hue_correction",
        "Hue correction",
        "With RenoDRT, whose hues highlights keep: 0.0 the game's own tone mapper's, which shift as a colour brightens, 1.0 the scene's.",
        Grade::HueCorrection,
        ONE_BY_TENTHS,
    ),
    grade(
        "hdr_white_clip",
        "White clip",
        "With RenoDRT, the scene brightness that reaches the HDR peak brightness, in multiples of the scene's white: lower, highlights get there sooner and more of them end at the peak. The curve's own (128 to 256, by the peak) by default.",
        Grade::WhiteClip,
        &[
            c("the curve's", 0.0),
            c("4", 4.0),
            c("8", 8.0),
            c("16", 16.0),
            c("32", 32.0),
            c("64", 64.0),
        ],
    ),
    launch(
        Page::Display,
        "display_mode",
        "Window",
        "How the game's window starts: a window with a frame, or borderless over its whole monitor (full screen without exclusive mode). Alt+Enter switches between the two in the game.",
        "TEMPO_DISPLAY_MODE",
        "window",
        &[v("window", 0.0, ""), v("borderless", 1.0, "borderless")],
    ),
    launch(
        Page::Display,
        "monitor",
        "Monitor",
        "The display the game's window opens on, by the number Windows gives it (Settings > System > Display). The output size left at default is that display's.",
        "TEMPO_MONITOR",
        "the main display",
        &[v("main", 1.0, ""), c("2", 2.0), c("3", 3.0), c("4", 4.0)],
    ),
    launch(
        Page::Upscaling,
        "sr_model",
        "DLSS model",
        "The model DLSS upscales with (the upscaler on DLSS): K, L or M, the transformer models. The default is M, and K at 100% (DLAA), which M is not made for.",
        "TEMPO_DLSS_PRESET",
        "M, K for DLAA",
        &[c("k", 11.0), c("l", 12.0), c("m", 13.0)],
    ),
    launch(
        Page::Upscaling,
        "rr_model",
        "Ray Reconstruction model",
        "The model DLSS Ray Reconstruction denoises with (Ray Reconstruction on): D, E or F. The default is the driver's choice.",
        "TEMPO_DLSS_RR_PRESET",
        "the driver's",
        &[c("d", 4.0), c("e", 5.0), c("f", 6.0)],
    ),
    launch(
        Page::Upscaling,
        "fg_backend",
        "DLSS frame generation through",
        "How DLSS frame generation reaches the card: tempo's own way (native), or NVIDIA Streamline (its files in a streamline folder beside tempo.exe).",
        "TEMPO_FG_BACKEND",
        "native",
        &[v("native", 0.0, ""), c("streamline", 1.0)],
    ),
    launch(
        Page::RayTracing,
        "rt_reflection_rays",
        "Reflection rays",
        "How many rays trace the reflections. The game's own is one ray to four pixels of the rendered picture, and to sixteen on glass, filtered up. Quarter is one to four everywhere: thin things seen in glass (a fence, a railing) come out whole and steady. Full is one a pixel, at any global illumination quality, for the most of the card's time: the game smooths it less, so thin things in glass are dotted again; past 5.6 million rendered pixels (a native 3840x2160) it is as quarter. Game build 1.0.2.1 only.",
        "TEMPO_RT_REFLECTION_RAYS",
        "the game's",
        &[c("quarter", 1.0), c("full", 2.0)],
    ),
    launch(
        Page::RayTracing,
        "rt_cache_cells",
        "Light cache cells",
        "How long the game's light cache keeps a place that only its own rays reach. The game's own is 64 frames; long is 255: far trees and buildings in a reflection no longer go dark every few seconds where the view is wide.",
        "TEMPO_RT_CACHE_CELLS",
        "64 frames",
        &[c("long", 1.0)],
    ),
    launch(
        Page::Effects,
        "anisotropy",
        "Anisotropic filtering",
        "How sharp textures stay at grazing angles (roads and walls seen along their length): the game's own level, or 16x on every texture the game filters this way. A small cost on the card.",
        "TEMPO_ANISOTROPY",
        "the game's",
        &[v("the game's", 0.0, ""), v("16x", 16.0, "16")],
    ),
    launch(
        Page::Effects,
        "luma_sharpen",
        "LumaSharpen",
        "Sharpening of the finished picture's brightness alone, with any upscaler or none: 0.4 is light, 0.65 medium, 1.0 strong.",
        "TEMPO_LUMASHARPEN",
        "off",
        &[
            v("off", 0.0, ""),
            c("0.2", 0.2),
            c("0.4", 0.4),
            c("0.65", 0.65),
            c("0.8", 0.8),
            c("1.0", 1.0),
        ],
    ),
    launch(
        Page::Effects,
        "vibrance",
        "Vibrance",
        "Colour of the finished picture, raised most where it is least saturated: below 0 less colour, 0.15 light, 0.3 medium, 0.5 strong.",
        "TEMPO_VIBRANCE",
        "off",
        &[
            c("-0.3", -0.3),
            c("-0.15", -0.15),
            v("off", 0.0, ""),
            c("0.15", 0.15),
            c("0.3", 0.3),
            c("0.5", 0.5),
        ],
    ),
    launch(
        Page::Effects,
        "vignette",
        "Vignette",
        "The title's darkening toward the picture's corners.",
        "TEMPO_NO_VIGNETTE",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "1")],
    ),
    launch(
        Page::Effects,
        "screen_gradient",
        "Dark screen edges",
        "The title's gradient that darkens the top and bottom of the picture.",
        "TEMPO_NO_SCREEN_GRADIENT",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "1")],
    ),
    launch(
        Page::Effects,
        "screen_overlay",
        "Screen overlay",
        "The title's overlay over the whole picture.",
        "TEMPO_NO_SCREEN_OVERLAY",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "1")],
    ),
    launch(
        Page::Effects,
        "lens_flare",
        "Lens flare",
        "The title's ghosts, halos and star streaks around bright lights.",
        "TEMPO_NO_LENS_FLARE",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "1")],
    ),
    launch(
        Page::Effects,
        "depth_of_field",
        "Depth of field",
        "The title's blur of what is nearer or farther than what the camera looks at.",
        "TEMPO_NO_DOF",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "1")],
    ),
    launch(
        Page::Launch,
        "language",
        "Language",
        "The language of tempo's own texts: the launcher, the settings menu and what tempo shows over the game. The game's own language is chosen in the game. Auto is the language Windows is shown in.",
        "TEMPO_LANGUAGE",
        "auto",
        // (the languages of `tempo_theme::text`, by their codes there)
        &[
            v("auto", 0.0, ""),
            c("en", 1.0),
            c("pt-br", 2.0),
            c("es", 3.0),
            c("fr", 4.0),
            c("de", 5.0),
            c("it", 6.0),
            c("ru", 7.0),
            c("zh-cn", 8.0),
            c("ja", 9.0),
        ],
    ),
    launch(
        Page::Launch,
        "console",
        "Console",
        "The console the game takes this computer for: its device type and its memory. The game was made for the two Series consoles; as a PC or a devkit it may not run.",
        "TEMPO_CONSOLE",
        "Series X",
        &[
            v("series x", 0.0, ""),
            v("series s", 1.0, "series-s"),
            v("pc (experimental)", 2.0, "pc"),
            v("devkit (experimental)", 3.0, "devkit"),
        ],
    ),
    launch(
        Page::Launch,
        "safe_mode",
        "Safe mode",
        "Upscaler, frame generation and Reflex off and no mod loaded at the next start, whatever their rows say: for a game that does not start, or shows a wrong picture.",
        SAFE_MODE_VAR,
        "off",
        &[v("off", 0.0, ""), v("on", 1.0, "1")],
    ),
    launch(
        Page::Launch,
        "mods",
        "Mods",
        "Loads the mods that are on in the mods folder before the game starts: programs by other people that run inside the game. The launcher's Mods page lists them.",
        NO_MODS_VAR,
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "1")],
    ),
    launch(
        Page::Launch,
        "movies",
        "Intro movies",
        "The intro movie at the start: played or skipped. Skip all skips every movie of the game, those on its televisions too, which then stay dark.",
        "TEMPO_SKIP_BINK",
        "play",
        &[
            v("play", 0.0, ""),
            v("skip intros", 1.0, "1"),
            v("skip all", 2.0, "all"),
        ],
    ),
    launch(
        Page::Launch,
        "shader_math",
        "Shader arithmetic",
        "How the game's shaders, made anew for this card, do their float arithmetic. Fast: the card's fast arithmetic and plain products, some frames a second more, not exact to the console's results (on an AMD card it is exact all the same). Plain products: only the products are not exact. Exact: as the console computes. After a change the next start makes the shaders again, which takes some minutes.",
        "TEMPO_SHADER_OPT",
        "fast",
        &[
            v("fast", 0.0, ""),
            v("plain products", 1.0, "4194303"),
            v("exact", 2.0, "2097151"),
        ],
    ),
    launch(
        Page::Launch,
        "warm_up",
        "Shaders compiled at the start",
        "Used: the pipelines earlier runs drew with, about 5,000 (a quick start; others compile the first time they are drawn, which can stutter once). All: every pipeline the game is known to make, about 100,000 (a longer start, no compiling in play).",
        "TEMPO_WARM",
        "used",
        &[v("used", 0.0, ""), c("all", 1.0)],
    ),
    launch(
        Page::Launch,
        "stream_budget",
        "Limit the game's streaming",
        "The most memory the game fills with the textures and models it loads as you move: it loads less detail to stay under it, as on a smaller console. For a card with less memory than the game asks for, where the VRAM line of the performance overlay (F9) reaches its budget.",
        "TEMPO_STREAM_BUDGET",
        "off",
        &[
            v("off", 0.0, ""),
            v("4 GB", 4096.0, "4096"),
            v("6 GB", 6144.0, "6144"),
            v("8 GB", 8192.0, "8192"),
            v("10 GB", 10240.0, "10240"),
            v("12 GB", 12288.0, "12288"),
            v("16 GB", 16384.0, "16384"),
        ],
    ),
    launch(
        Page::Launch,
        "card_budget",
        "Limit the video memory tempo uses",
        "The most of the card's memory tempo lets the game use: near it, tempo empties its caches and moves what it can to the PC's memory, before Windows does it more slowly. For when other programs use the card at the same time, or to try how the game runs on a smaller card.",
        "TEMPO_CARD_BUDGET",
        "off",
        &[
            v("off", 0.0, ""),
            v("6 GB", 6144.0, "6144"),
            v("8 GB", 8192.0, "8192"),
            v("10 GB", 10240.0, "10240"),
            v("12 GB", 12288.0, "12288"),
            v("16 GB", 16384.0, "16384"),
            v("20 GB", 20480.0, "20480"),
            v("24 GB", 24576.0, "24576"),
        ],
    ),
    launch(
        Page::Launch,
        "log_level",
        "Log",
        "What the run's log keeps: everything (for bug reports), or warnings and errors alone.",
        "TEMPO_LOG",
        "full",
        &[v("full", 0.0, ""), v("warnings", 1.0, "warn")],
    ),
    launch(
        Page::Launch,
        "ultimate_edition",
        "Ultimate Edition content",
        "For a player who owns the Ultimate Edition: the game finds the licences of its upgrade and of the item pack valid, as a console signed in to that account would. Off, it runs as the base game.",
        "TEMPO_ULTIMATE",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "0")],
    ),
    launch(
        Page::Controls,
        "prompts",
        "Button prompts",
        "The buttons the game's prompts show: those of the device in use, key caps, a PlayStation pad's, or an Xbox pad's.",
        "TEMPO_PROMPTS",
        "auto",
        &[
            v("auto", 0.0, ""),
            c("keys", 1.0),
            c("playstation", 2.0),
            c("xbox", 3.0),
        ],
    ),
    launch(
        Page::Controls,
        "mouse_look",
        "Mouse look",
        "The mouse turns the camera one to one (direct), or as the right stick does (stick). controls.ini's mouse_mode wins over this.",
        "TEMPO_MOUSE_MODE",
        "direct",
        &[v("direct", 0.0, ""), c("stick", 1.0)],
    ),
    launch(
        Page::Controls,
        "mouse_sensitivity",
        "Look sensitivity",
        "How far the camera turns for a move of the mouse, 1.0 the layer's own. controls.ini's sensitivity wins over this.",
        "TEMPO_MOUSE_SENS",
        "1.0",
        &[
            c("0.1", 0.1),
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            v("1.0", 1.0, ""),
            c("1.25", 1.25),
            c("1.5", 1.5),
            c("2", 2.0),
            c("3", 3.0),
        ],
    ),
    launch(
        Page::Controls,
        "mouse_invert",
        "Invert mouse Y",
        "Moving the mouse up looks down. controls.ini's invert_y wins over this.",
        "TEMPO_MOUSE_INVERT_Y",
        "off",
        &[v("off", 0.0, ""), v("on", 1.0, "1")],
    ),
    launch(
        Page::Controls,
        "vehicle_camera",
        "Vehicle camera",
        "After the mouse turns the camera in a vehicle: it centres again after 1.5 s (recentre), stays where it was turned (stay), or centres as the title does with a pad (title's).",
        "TEMPO_VEHICLE_AUTO_CENTER",
        "recentre",
        &[
            v("recentre", 0.0, ""),
            v("stay", 1.0, "off"),
            v("title's", 2.0, "on"),
        ],
    ),
    launch(
        Page::Controls,
        "ds_triggers",
        "DualSense triggers",
        "A DualSense's adaptive triggers (weapons, the notch of the throttle when driving, trigger rumble): on whenever one is connected (auto), always on, or off.",
        "TEMPO_DS_TRIGGERS",
        "auto",
        &[v("auto", 0.0, ""), v("on", 1.0, "1"), v("off", 2.0, "0")],
    ),
    launch(
        Page::Controls,
        "ds_lightbar",
        "Light bar",
        "The light bar of a DualSense or DualShock 4: the title's own effects (dynamic), a colour, or left as the pad has it (off).",
        "TEMPO_DS_LIGHTBAR",
        "dynamic",
        &[
            v("dynamic", 0.0, ""),
            c("red", 1.0),
            c("amber", 2.0),
            c("white", 3.0),
            c("magenta", 4.0),
            c("blue", 5.0),
            c("off", 6.0),
        ],
    ),
    untested(
        Page::Other,
        "desired_fps",
        "Desired frame rate",
        "A frame rate the title keeps beside the cap; no reader of it was found.",
        0x49c,
        Kind::U32,
        &[c("30", 30.0), c("40", 40.0), c("60", 60.0)],
        When::Now,
    ),
    untested(
        Page::Shadows,
        "directional_shadow_quality",
        "Sun shadow quality",
        "Quality of the sun's shadows.",
        0x4a0,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    untested(
        Page::Lighting,
        "global_illumination_quality",
        "Global illumination quality",
        "Quality of the global illumination.",
        0x4a8,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    untested(
        Page::Other,
        "graphics_quality_preset",
        "Graphics quality preset",
        "The title's graphics preset number; no reader of it was found.",
        0x4ac,
        Kind::F32,
        &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)],
        When::Now,
    ),
    untested(
        Page::Lighting,
        "lighting_quality",
        "Lighting quality",
        "Quality of the lighting.",
        0x4b4,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Shadows,
        "local_shadow_quality",
        "Local shadow quality",
        "Quality of the shadows of local lights.",
        0x4b8,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    untested(
        Page::Lighting,
        "mirror_quality",
        "Mirror quality",
        "Quality of mirror reflections.",
        0x4bc,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    untested(
        Page::Lighting,
        "particle_quality",
        "Particle quality",
        "Quality of particles.",
        0x4c0,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Lighting,
        "reflection_quality",
        "Reflection quality",
        "Quality of reflections.",
        0x4c4,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    untested(
        Page::Lighting,
        "subsurface_scatter_quality",
        "Subsurface scattering",
        "Quality of subsurface scattering (skin and the like).",
        0x4c8,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    untested(
        Page::Detail,
        "tessellation",
        "Tessellation",
        "Tessellation level.",
        0x4d0,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Textures,
        "texture_quality",
        "Texture quality",
        "Texture quality; no reader of it was found.",
        0x4d4,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Lighting,
        "volumetrics_quality",
        "Volumetrics quality",
        "Quality of volumetric effects (fog, light shafts).",
        0x4d8,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Water,
        "water_quality",
        "Water quality",
        "Quality of water.",
        0x4dc,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Other,
        "async_compute_enabled",
        "Asynchronous compute",
        "Lets the title run work on its asynchronous compute queue.",
        0x4f0,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    untested(
        Page::Lighting,
        "alpha_transmission",
        "Light through thin surfaces",
        "Quality of light through thin surfaces (leaves, cloth).",
        0x4f4,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::RayTracing,
        "bvh_quality",
        "Ray-tracing structure quality",
        "Quality of the ray-tracing structures; Low makes reflections blocky.",
        0x4f8,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Detail,
        "damage_models_enabled",
        "Damage models",
        "Damage models of vehicles and objects.",
        0x4fc,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    untested(
        Page::Detail,
        "decal_quality",
        "Decal quality",
        "Quality of decals.",
        0x500,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Textures,
        "decoration_resolution_shift",
        "Decoration texture shift",
        "Resolution of decoration textures, as a power-of-two shift down.",
        0x504,
        Kind::I32,
        &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)],
        When::Reset,
    ),
    untested(
        Page::Detail,
        "deepsurface_quality",
        "Deep surface quality",
        "Quality of deep surfaces (snow, mud, sand that deforms).",
        0x508,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    untested(
        Page::Shadows,
        "directional_screen_space_shadow_quality",
        "Sun screen-space shadows",
        "Quality of the sun's screen-space shadows.",
        0x50c,
        Kind::F32,
        &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)],
        When::Now,
    ),
    untested(
        Page::Detail,
        "fur_display_quality",
        "Fur display quality",
        "Quality of fur.",
        0x514,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Detail,
        "grass_lod",
        "Grass detail distance",
        "Distance scale of grass detail.",
        0x518,
        Kind::F32,
        &[
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("1", 1.0),
            c("1.5", 1.5),
            c("2", 2.0),
            c("4", 4.0),
        ],
        When::Now,
    ),
    untested(
        Page::Detail,
        "hair_gpu_memory_budget",
        "Hair memory budget",
        "Memory budget of hair on the card.",
        0x51c,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Detail,
        "hair_simulation_quality",
        "Hair simulation quality",
        "Quality of the hair simulation.",
        0x520,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Detail,
        "lod_scale",
        "Object detail distance",
        "Distance scale of object detail.",
        0x524,
        Kind::F32,
        &[
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("1", 1.0),
            c("1.5", 1.5),
            c("2", 2.0),
            c("4", 4.0),
        ],
        When::Now,
    ),
    untested(
        Page::TextureDistance,
        "tex_lod_scale_global",
        "Texture distance, all",
        "Texture detail distance scale, all textures.",
        0x528,
        Kind::F32,
        &[
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("1", 1.0),
            c("1.5", 1.5),
            c("2", 2.0),
            c("4", 4.0),
        ],
        When::Now,
    ),
    untested(
        Page::TextureDistance,
        "tex_lod_scale_mat_high",
        "Texture distance, high mat.",
        "Texture detail distance scale, high-detail materials.",
        0x52c,
        Kind::F32,
        &[
            c("0.0625", 0.0625),
            c("0.125", 0.125),
            c("0.1875", 0.1875),
            c("0.25", 0.25),
            c("0.375", 0.375),
            c("0.5", 0.5),
            c("1", 1.0),
        ],
        When::Now,
    ),
    untested(
        Page::TextureDistance,
        "tex_lod_scale_mat_med",
        "Texture distance, medium mat.",
        "Texture detail distance scale, medium-detail materials.",
        0x530,
        Kind::F32,
        &[
            c("0.125", 0.125),
            c("0.25", 0.25),
            c("0.375", 0.375),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("1", 1.0),
            c("2", 2.0),
        ],
        When::Now,
    ),
    untested(
        Page::TextureDistance,
        "tex_lod_scale_mat_low",
        "Texture distance, low mat.",
        "Texture detail distance scale, low-detail materials.",
        0x534,
        Kind::F32,
        &[
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("1", 1.0),
            c("1.5", 1.5),
            c("2", 2.0),
            c("4", 4.0),
        ],
        When::Now,
    ),
    untested(
        Page::TextureDistance,
        "tex_lod_scale_buildings",
        "Texture distance, buildings",
        "Texture detail distance scale, buildings.",
        0x538,
        Kind::F32,
        &[
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("1", 1.0),
            c("1.5", 1.5),
            c("2", 2.0),
            c("4", 4.0),
        ],
        When::Now,
    ),
    untested(
        Page::TextureDistance,
        "tex_lod_scale_objects",
        "Texture distance, objects",
        "Texture detail distance scale, objects.",
        0x53c,
        Kind::F32,
        &[
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("1", 1.0),
            c("1.5", 1.5),
            c("2", 2.0),
            c("4", 4.0),
        ],
        When::Now,
    ),
    untested(
        Page::TextureDistance,
        "tex_lod_scale_hd",
        "Texture distance, HD models",
        "Texture detail distance scale, high-detail models.",
        0x540,
        Kind::F32,
        &[
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("1", 1.0),
            c("1.5", 1.5),
            c("2", 2.0),
            c("4", 4.0),
        ],
        When::Now,
    ),
    untested(
        Page::TextureDistance,
        "tex_lod_scale_orphan_hd",
        "Texture distance, lone HD",
        "Texture detail distance scale, high-detail models without a parent.",
        0x544,
        Kind::F32,
        &[
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("1", 1.0),
            c("1.5", 1.5),
            c("2", 2.0),
            c("4", 4.0),
        ],
        When::Now,
    ),
    untested(
        Page::TextureDistance,
        "tex_lod_scale_lod",
        "Texture distance, distant",
        "Texture detail distance scale, distant models.",
        0x548,
        Kind::F32,
        &[
            c("0.5", 0.5),
            c("1", 1.0),
            c("1.5", 1.5),
            c("2", 2.0),
            c("3", 3.0),
            c("4", 4.0),
            c("8", 8.0),
        ],
        When::Now,
    ),
    untested(
        Page::TextureDistance,
        "tex_lod_scale_slod1",
        "Texture distance, far 1",
        "Texture detail distance scale, far models, level 1.",
        0x54c,
        Kind::F32,
        &[
            c("1", 1.0),
            c("2", 2.0),
            c("3", 3.0),
            c("4", 4.0),
            c("6", 6.0),
            c("8", 8.0),
            c("16", 16.0),
        ],
        When::Now,
    ),
    untested(
        Page::TextureDistance,
        "tex_lod_scale_slod2",
        "Texture distance, far 2",
        "Texture detail distance scale, far models, level 2.",
        0x550,
        Kind::F32,
        &[
            c("2", 2.0),
            c("4", 4.0),
            c("6", 6.0),
            c("8", 8.0),
            c("12", 12.0),
            c("16", 16.0),
            c("32", 32.0),
        ],
        When::Now,
    ),
    untested(
        Page::TextureDistance,
        "tex_lod_scale_slod3",
        "Texture distance, far 3",
        "Texture detail distance scale, far models, level 3.",
        0x554,
        Kind::F32,
        &[
            c("4", 4.0),
            c("8", 8.0),
            c("12", 12.0),
            c("16", 16.0),
            c("24", 24.0),
            c("32", 32.0),
            c("64", 64.0),
        ],
        When::Now,
    ),
    untested(
        Page::TextureDistance,
        "tex_lod_scale_slod4",
        "Texture distance, far 4",
        "Texture detail distance scale, far models, level 4.",
        0x558,
        Kind::F32,
        &[
            c("8", 8.0),
            c("16", 16.0),
            c("24", 24.0),
            c("32", 32.0),
            c("48", 48.0),
            c("64", 64.0),
            c("128", 128.0),
        ],
        When::Now,
    ),
    untested(
        Page::Detail,
        "small_cull_threshold",
        "Small object cull size",
        "Size under which small objects are not drawn.",
        0x55c,
        Kind::F32,
        &[
            c("0", 0.0),
            c("0.5", 0.5),
            c("1", 1.0),
            c("2", 2.0),
            c("4", 4.0),
        ],
        When::Now,
    ),
    untested(
        Page::Textures,
        "max_tex_upgrades_per_frame",
        "Texture upgrades a frame",
        "Texture detail upgrades the streamer makes a frame at most.",
        0x560,
        Kind::I32,
        &[
            c("1", 1.0),
            c("2", 2.0),
            c("5", 5.0),
            c("10", 10.0),
            c("20", 20.0),
            c("40", 40.0),
        ],
        When::Now,
    ),
    untested(
        Page::Textures,
        "texture_streaming_quality",
        "Texture streaming quality",
        "Quality of texture streaming.",
        0x564,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Lighting,
        "lens_flares_screen_res_div_exponent",
        "Lens flare resolution shift",
        "Resolution of lens flares, as a power-of-two division of the screen.",
        0x568,
        Kind::I32,
        &[
            c("0", 0.0),
            c("1", 1.0),
            c("2", 2.0),
            c("3", 3.0),
            c("4", 4.0),
        ],
        When::Now,
    ),
    untested(
        Page::Textures,
        "ped_max_texture_quality",
        "People texture limit",
        "Highest texture quality of people.",
        0x57c,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Textures,
        "ped_prop_max_texture_quality",
        "People props texture limit",
        "Highest texture quality of people's props.",
        0x580,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Textures,
        "pom_quality",
        "Parallax occlusion quality",
        "Quality of parallax occlusion mapping.",
        0x584,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::RayTracing,
        "rt_directional_shadows",
        "Ray-traced sun shadows",
        "Ray-traced shadows of the sun: Medium at least.",
        0x588,
        Kind::I32,
        QUALITY_MEDIUM_UP,
        When::Now,
    ),
    untested(
        Page::RayTracing,
        "rt_local_shadows",
        "Ray-traced local shadows",
        "Ray-traced shadows of local lights.",
        0x58c,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::RayTracing,
        "rt_lod_light_shadows",
        "Ray-traced distant lights",
        "Ray-traced shadows of distant lights.",
        0x590,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    untested(
        Page::RayTracing,
        "rt_dynamic_shadows",
        "Ray-traced moving shadows",
        "Ray-traced shadows of moving objects.",
        0x591,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    untested(
        Page::Shadows,
        "shadow_alpha_shadow_quality",
        "See-through shadow quality",
        "Quality of shadows of see-through surfaces.",
        0x59c,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Shadows,
        "shadow_alpha_tinted_shadows",
        "Tinted see-through shadows",
        "Tinted shadows of see-through surfaces.",
        0x5a0,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    untested(
        Page::Shadows,
        "shadow_grass_shadows",
        "Grass shadows",
        "Quality of grass shadows.",
        0x5a4,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Shadows,
        "shadow_long_shadows",
        "Long shadows",
        "Long shadows.",
        0x5a8,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    untested(
        Page::Shadows,
        "shadow_particle_shadows",
        "Particle shadows",
        "Shadows of particles.",
        0x5a9,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    untested(
        Page::Shadows,
        "shadow_soft_shadows",
        "Soft shadows",
        "Soft shadows.",
        0x5ac,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    untested(
        Page::Other,
        "sharpen_intensity",
        "Sharpening strength (adv.)",
        "A second sharpening strength, of the advanced part; no reader of it was found.",
        0x5b4,
        Kind::F32,
        &[
            c("0", 0.0),
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("1", 1.0),
            c("1.25", 1.25),
            c("1.5", 1.5),
            c("2", 2.0),
        ],
        When::Now,
    ),
    untested(
        Page::Lighting,
        "ssro_sample_count",
        "Screen-space samples",
        "Samples of the screen-space reflection and occlusion.",
        0x5b8,
        Kind::I32,
        &[c("1", 1.0), c("2", 2.0), c("4", 4.0), c("8", 8.0)],
        When::Now,
    ),
    untested(
        Page::Other,
        "transfer_queues_enabled",
        "Transfer queues",
        "Lets the title use its transfer queues.",
        0x5c4,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    untested(
        Page::Detail,
        "tree_quality",
        "Tree quality",
        "Quality of trees.",
        0x5c8,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Detail,
        "tree_tessellation_enabled",
        "Tree tessellation",
        "Tessellation of trees.",
        0x5cc,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    untested(
        Page::Detail,
        "imposter_quality",
        "Imposter quality",
        "Quality of imposters (flat stand-ins for distant objects).",
        0x5d0,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Detail,
        "vehicle_lod_bias",
        "Vehicle detail bias",
        "Detail bias of vehicles.",
        0x5d4,
        Kind::F32,
        &[
            c("-1", -1.0),
            c("-0.5", -0.5),
            c("0", 0.0),
            c("0.5", 0.5),
            c("1", 1.0),
        ],
        When::Now,
    ),
    untested(
        Page::Textures,
        "vehicle_max_texture_quality",
        "Vehicle texture limit",
        "Highest texture quality of vehicles.",
        0x5d8,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Detail,
        "vehicle_hd_count",
        "High-detail vehicles",
        "Vehicles in high detail at once.",
        0x5dc,
        Kind::I32,
        &[
            c("0", 0.0),
            c("1", 1.0),
            c("2", 2.0),
            c("3", 3.0),
            c("4", 4.0),
            c("6", 6.0),
            c("8", 8.0),
        ],
        When::Now,
    ),
    untested(
        Page::Lighting,
        "volumetrics_lighting_quality",
        "Volumetric lighting quality",
        "Quality of the lighting of volumetric effects.",
        0x5e0,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    untested(
        Page::Lighting,
        "volumetrics_raymarch_resolution_unclamped",
        "Volumetric full resolution",
        "Ray marching of volumetric effects at an unclamped resolution.",
        0x5e8,
        Kind::Bool,
        SWITCH,
        When::Reset,
    ),
    untested(
        Page::Water,
        "water_lighting_quality",
        "Water lighting quality",
        "Quality of the lighting of water.",
        0x5ec,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    untested(
        Page::Water,
        "water_reflection_res_x",
        "Water reflection width",
        "Width of the water reflection.",
        0x5f0,
        Kind::I32,
        &[
            c("256", 256.0),
            c("512", 512.0),
            c("1024", 1024.0),
            c("2048", 2048.0),
        ],
        When::Now,
    ),
    untested(
        Page::Water,
        "water_reflection_res_y",
        "Water reflection height",
        "Height of the water reflection.",
        0x5f4,
        Kind::I32,
        &[
            c("128", 128.0),
            c("256", 256.0),
            c("512", 512.0),
            c("1024", 1024.0),
        ],
        When::Now,
    ),
    untested(
        Page::Water,
        "water_reflection_ssr",
        "Water screen-space reflection",
        "Screen-space reflections on water.",
        0x5f8,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    untested(
        Page::Water,
        "water_simulation_quality",
        "Water simulation quality",
        "Quality of the water simulation.",
        0x604,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    untested(
        Page::Water,
        "water_surface_wave_sim_quality",
        "Water wave simulation",
        "Quality of the water surface wave simulation.",
        0x608,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Water,
        "water_tessellation_quality",
        "Water tessellation",
        "Tessellation of water.",
        0x60c,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Textures,
        "weapon_max_texture_quality",
        "Weapon texture limit",
        "Highest texture quality of weapons.",
        0x610,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Shadows,
        "world_height_shadow_quality",
        "Height-map shadow quality",
        "Quality of the world height-map shadows.",
        0x614,
        Kind::F32,
        &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)],
        When::Now,
    ),
    untested(
        Page::Other,
        "map_msaa",
        "Map multisampling",
        "Multisampling of the map.",
        0x618,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    untested(
        Page::Other,
        "vrs_enabled",
        "Variable-rate shading",
        "Variable-rate shading.",
        0x619,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    untested(
        Page::Lighting,
        "timecycle_quality",
        "Time-of-day quality",
        "Quality of the time-of-day effects.",
        0x61c,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    untested(
        Page::Textures,
        "manual_mip_bias",
        "Texture level bias",
        "Texture level bias added by hand (below 0 sharper, above 0 blurrier).",
        0x620,
        Kind::F32,
        &[
            c("-2", -2.0),
            c("-1.5", -1.5),
            c("-1", -1.0),
            c("-0.5", -0.5),
            c("0", 0.0),
            c("0.5", 0.5),
            c("1", 1.0),
        ],
        When::Now,
    ),
];

#[cfg(test)]
mod section_tests {
    use super::{Page, SECTIONS, SETTINGS, laid_out};

    #[test]
    fn a_page_with_headings_has_each_of_its_options_under_one_once() {
        for section in SECTIONS {
            for key in section.keys {
                let named = SETTINGS.iter().find(|s| s.key == *key);
                assert_eq!(
                    named.map(|s| s.page),
                    Some(section.page),
                    "{key} under {:?}",
                    section.title
                );
            }
        }
        for page in Page::ALL {
            let shown = laid_out(page);
            let mut keys: Vec<&str> = shown.iter().map(|(_, s)| s.key).collect();
            let mut all: Vec<&str> = SETTINGS
                .iter()
                .filter(|s| s.page == page)
                .map(|s| s.key)
                .collect();
            keys.sort_unstable();
            all.sort_unstable();
            assert_eq!(keys, all, "{page:?}");
            // The pages a player reads have headings; the advanced ones are plain lists.
            let headed = shown.iter().all(|(title, _)| !title.is_empty());
            assert_eq!(headed, !page.advanced(), "{page:?}");
        }
    }

    #[test]
    fn a_heading_s_options_stand_together() {
        let shown = laid_out(Page::Controls);
        let at = |key: &str| shown.iter().position(|(_, s)| s.key == key).unwrap();
        assert_eq!(at("ds_lightbar"), at("ds_triggers") + 1);
        assert_eq!(shown[at("ds_triggers")].0, "DualSense");
        assert_eq!(shown[at("mouse_look")].0, "Mouse");
    }
}
