//! The title's graphics settings the layer offers the player (the
//! settings file and the menu over the game, `tempo_hle::settings`):
//! where each lies in the title's settings block, its type, the values
//! offered, and when a change reaches the picture. [`layout`] has where
//! each is shown, [`own`] what it is at by default.
//!
//! The block (0x6F8 bytes) is the one `frame_settings_mgr_apply` takes
//! and makes current: a profile part at +0x10 and the system part at
//! +0x450, whose graphics part is at +0x460, its advanced graphics part
//! at +0x4E0 and its video part at +0x628. Offsets here are of the
//! block, as read in the title's code.

pub mod advice;
pub mod file;
mod layout;
mod own;
pub mod presets;
mod shown;

pub use layout::{Need, Now, Page, Placed, SECTIONS, Section, laid_out, placed};
pub use own::{Console, from_the_display, title_own};
pub use shown::{Control, capital, choice_id, number, shown, shown_in};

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

/// What one of the sharpeners lets one tune besides the strength ([`Target::SharpenerDial`];
/// `tempo_gpu::sharpen`'s `Dial`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharpenerDial {
    NisEdges,
    NisLimit,
    CasContrast,
    RcasDenoise,
    LumaSharpenRadius,
    LumaSharpenLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A field of the title's settings block, at this offset.
    Field {
        at: usize,
        kind: Kind,
    },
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
    /// What sharpens the finished picture (`tempo_gpu::sharpen`): 0 nothing, 1 NVIDIA Image
    /// Scaling, 2 AMD's CAS, 3 AMD's RCAS, 4 LumaSharpen.
    Sharpener,
    /// How much it sharpens: 0 to 1.
    Sharpness,
    /// A dial of one of them alone, each in its own range.
    SharpenerDial(SharpenerDial),
    /// The pictures frame generation makes to each of the title's frames
    /// (`tempo_gpu::framegen`): 0 none, 1 to 3.
    FrameGeneration,
    /// What generates them (`tempo_gpu::framegen`): 0 what fits the card, 1 DLSS, 2 FSR,
    /// 3 MVFG, 5 XeSS.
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
    /// Whether a frame waits for the screen's refresh (`tempo_gpu::host` `ask_vsync`): 0 off, 1 on.
    Vsync,
    /// How far the world is drawn, as a part of the title's own: the fields [`Target::drawn`]
    /// names, where the player has not chosen one of them alone.
    DrawScale,
    /// How many people, and how many cars, driven and parked, the city holds, as a part of the
    /// title's own (`tempo_hle::population`): 0 to 1.5.
    PeopleDensity,
    TrafficDensity,
    /// How far a controller's stick reaches in play, as a part of its own push
    /// (`tempo_hle` `gameinput::sticks`): 0.5 to 1.5.
    StickSensitivity(Stick),
    /// The strength of a DualSense's adaptive triggers (`tempo_hle` `gameinput::playstation`):
    /// 0 weak, 1 medium, 2 the title's own.
    TriggerStrength,
    /// A size, two u32 fields of the title's settings block: the width at
    /// `width_at`, the height at `height_at`. Its choices' values are
    /// [`size`]'s.
    OutputSize {
        width_at: usize,
        height_at: usize,
    },
    /// One of the layer's switches, read from its variable once at the
    /// start (where `Setting::env` names it; each choice's
    /// [`Choice::variable`] is what it is given). `default` says what the
    /// layer does when it is not given.
    Launch {
        default: &'static str,
    },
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
            Target::Upscaler => Some("the game's"),
            Target::RayReconstruction => Some("off"),
            Target::RrGlass => Some("off"),
            Target::UpscalerScale => Some("performance"),
            Target::Sharpener => Some("off"),
            Target::Sharpness => Some("0.5"),
            Target::SharpenerDial(SharpenerDial::NisEdges | SharpenerDial::NisLimit) => Some("1.0"),
            Target::SharpenerDial(SharpenerDial::CasContrast) => Some("0.0"),
            Target::SharpenerDial(SharpenerDial::RcasDenoise) => Some("on"),
            Target::SharpenerDial(SharpenerDial::LumaSharpenRadius) => Some("1.0"),
            Target::SharpenerDial(SharpenerDial::LumaSharpenLimit) => Some("0.035"),
            Target::Reflex => Some("on"),
            Target::FrameGeneration => Some("off"),
            Target::FrameGenerator => Some("auto"),
            Target::TextureDetail => Some("full"),
            Target::FirstPerson => Some("off"),
            Target::Exposure => Some("0.0"),
            Target::HdrPaperWhite => Some("203"),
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
            Target::Vsync => Some("off"),
            Target::DrawScale
            | Target::PeopleDensity
            | Target::TrafficDensity
            | Target::StickSensitivity(_) => Some("100%"),
            Target::TriggerStrength => Some("strong"),
            Target::Launch { default } => Some(default),
        }
    }

    /// Whether it sets fields of the title's settings block (else it is one
    /// of the layer's own options).
    pub const fn in_block(self) -> bool {
        match self {
            Target::Field { .. } | Target::OutputSize { .. } | Target::DrawScale => true,
            Target::UpscalerScale
            | Target::Reflex
            | Target::Upscaler
            | Target::RayReconstruction
            | Target::RrGlass
            | Target::Sharpener
            | Target::Sharpness
            | Target::SharpenerDial(_)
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
            | Target::Vsync
            | Target::PeopleDensity
            | Target::TrafficDensity
            | Target::StickSensitivity(_)
            | Target::TriggerStrength
            | Target::Launch { .. } => false,
        }
    }

    /// What [`Target::DrawScale`] makes of the option of `key` whose value is the title's `own`:
    /// objects and grass kept to that part of their distance, small things left out at a size
    /// that much larger. `None` for an option it has no part in.
    pub fn drawn(key: &str, own: f64, scale: f64) -> Option<f64> {
        match key {
            "lod_scale" | "grass_lod" => Some(own * scale),
            "small_cull_threshold" => Some(own / scale),
            _ => None,
        }
    }
}

/// A controller's stick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stick {
    Left,
    Right,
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
    /// At the next start: its only reader runs once.
    Start,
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
        matches!(self.when, When::Start)
    }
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
    key: &'static str,
    label: &'static str,
    about: &'static str,
    env: &'static str,
    default: &'static str,
    choices: &'static [Choice],
) -> Setting {
    Setting {
        key,
        label,
        about,
        target: Target::Launch { default },
        choices,
        when: When::Start,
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
    (NATIVE_VAR, "0"),
    (MODS_VAR, "0"),
];

/// The variable of the `native_renderer` option.
pub const NATIVE_VAR: &str = "TEMPO_NATIVE";

/// The variable of the `mods` option: without it no mod is loaded.
pub const MODS_VAR: &str = "TEMPO_MODS";

/// The variable of the `safe_mode` option.
pub const SAFE_MODE_VAR: &str = "TEMPO_SAFE_MODE";

const SWITCH: &[Choice] = &[c("off", 0.0), c("on", 1.0)];
/// The title's quality levels (its enum table 0x146D70D18 also has
/// Custom 4, [`QUALITY_OR_CUSTOM`], and Special 5, which is not offered).
const QUALITY: &[Choice] = &[
    c("low", 0.0),
    c("medium", 1.0),
    c("high", 2.0),
    c("ultra", 3.0),
];
/// The global illumination's, with one of the layer's between the title's High and its Ultra.
const QUALITY_WITH_HIGH_PLUS: &[Choice] = &[
    c("low", 0.0),
    c("medium", 1.0),
    c("high", 2.0),
    c("high+", HIGH_PLUS),
    c("ultra", 3.0),
];
/// `high+`: the title's field holds whole numbers, and High's 2 for this one; the layer brings the
/// screen probes closer together at that tier (`tempo_hle::rtrays`).
pub const HIGH_PLUS: f64 = 2.5;
/// The same with the title's own Custom, for the two fields it leaves there: each part of the
/// water or of the fog then goes by a field of its own.
const QUALITY_OR_CUSTOM: &[Choice] = &[
    c("the game's", 4.0),
    c("low", 0.0),
    c("medium", 1.0),
    c("high", 2.0),
    c("ultra", 3.0),
];
/// The same where the title's Low is no shadow of the kind at all.
const QUALITY_OR_OFF: &[Choice] = &[
    c("off", 0.0),
    c("medium", 1.0),
    c("high", 2.0),
    c("ultra", 3.0),
];

/// A part of the title's own, 50 % to 150 % of it.
const HALF_TO_HALF_MORE: &[Choice] = &[
    c("50%", 0.5),
    c("60%", 0.6),
    c("70%", 0.7),
    c("80%", 0.8),
    c("90%", 0.9),
    c("100%", 1.0),
    c("110%", 1.1),
    c("120%", 1.2),
    c("130%", 1.3),
    c("140%", 1.4),
    c("150%", 1.5),
];
/// The same from none at all.
const NONE_TO_HALF_MORE: &[Choice] = &[
    c("0%", 0.0),
    c("10%", 0.1),
    c("20%", 0.2),
    c("30%", 0.3),
    c("40%", 0.4),
    c("50%", 0.5),
    c("60%", 0.6),
    c("70%", 0.7),
    c("80%", 0.8),
    c("90%", 0.9),
    c("100%", 1.0),
    c("110%", 1.1),
    c("120%", 1.2),
    c("130%", 1.3),
    c("140%", 1.4),
    c("150%", 1.5),
];

const fn field(at: usize, kind: Kind) -> Target {
    Target::Field { at, kind }
}

/// A field of the title's graphics settings, with its own effect on the picture as its texts say
/// it: read off by the title alone, the layer has no part in it.
const fn engine(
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
        label,
        about,
        target: field(at, kind),
        choices,
        when,
        env: None,
    }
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
        label,
        about,
        target: Target::HdrGrade(dial),
        choices,
        when: When::Now,
        env: None,
    }
}

/// A dial of one of the sharpeners (`tempo_gpu::sharpen`), changed while the title runs.
const fn sharpener(
    key: &'static str,
    label: &'static str,
    about: &'static str,
    dial: SharpenerDial,
    choices: &'static [Choice],
) -> Setting {
    Setting {
        key,
        label,
        about,
        target: Target::SharpenerDial(dial),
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
        label: "Resolution",
        about: "The size of the finished picture. Left at default, the monitor's own size. An ultrawide one brings up the HUD options.",
        // video.resolutionFullscreen: frame_settings_fill_device_cfg copies
        // it into the device config and takes the mode of that size from
        // the title's own fixed list (these five sizes; one not in it
        // becomes a listed one there, while the frame resets take the
        // setting as it is). rdev_init makes the window and the back
        // buffers at the config's size, once; nothing makes the back
        // buffers again for a changed size. A smaller 16:9 one the title
        // takes while it runs (`tempo_hle::settings` `output_fits`,
        // docs/notes/title-render-size.md); any other waits for the start.
        target: Target::OutputSize {
            width_at: 0x654,
            height_at: 0x658,
        },
        // Sizes wider than 16:9 (these and any other `WxH` of the file or the
        // environment) are made the title's own mode by `apps/tempo`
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
        when: When::Start,
        env: Some("TEMPO_RESOLUTION"),
    },
    Setting {
        key: "frame_rate",
        label: "Frame rate limit",
        about: "A low, steady limit looks smoother than a high one that swings. 120 asks a lot of the CPU.",
        // video.frameRateLimit: frame_settings_apply_display_q makes the
        // target interval and the game timer's least step from it at
        // every apply.
        target: field(0x660, Kind::U32),
        choices: &[c("30", 30.0), c("40", 40.0), c("60", 60.0), c("120", 120.0)],
        when: When::Now,
        env: Some("TEMPO_FRAME_RATE"),
    },
    Setting {
        key: "upscaler",
        label: "Upscaler",
        about: "Renders smaller and rebuilds the picture at the output's size. Any but the game's brings up quality and frame generation; DLSS also its model and Ray Reconstruction. XeSS is installed on the System page. DLSS on an AMD or Intel card becomes FSR.",
        target: Target::Upscaler,
        choices: &[
            c("the game's", 0.0),
            c("dlss", 1.0),
            c("fsr", 2.0),
            c("xess", 4.0),
        ],
        when: When::Reset,
        env: Some("TEMPO_UPSCALER"),
    },
    Setting {
        key: "ray_reconstruction",
        label: "Ray Reconstruction",
        about: "DLSS's network in place of the game's noise filter: cleaner ray-traced reflections and shadows, for some frames. RTX cards only.",
        target: Target::RayReconstruction,
        choices: SWITCH,
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "rr_glass",
        label: "Ray Reconstruction on glass",
        about: "Hands it the reflections on glass too with less of the game's filter on them.",
        target: Target::RrGlass,
        choices: SWITCH,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "upscaler_mode",
        label: "Quality",
        about: "How large the game renders before the upscaler. Lower levels draw fewer pixels and give more frames. DLAA renders at the output's own size.",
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
        key: "sharpener",
        label: "Sharpener",
        about: "Sharpens the finished picture, whichever upscaler made it. NIS is NVIDIA's; CAS and RCAS are AMD's, RCAS the one FSR uses; LumaSharpen touches the brightness alone. All run on any card.",
        target: Target::Sharpener,
        choices: &[
            c("off", 0.0),
            c("nis", 1.0),
            c("cas", 2.0),
            c("rcas", 3.0),
            c("lumasharpen", 4.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "sharpness",
        label: "Sharpness",
        about: "Too much leaves halos around edges.",
        target: Target::Sharpness,
        choices: &[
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
        env: None,
    },
    // What each sharpener lets one tune besides, shown with it alone.
    sharpener(
        "nis_edges",
        "Edge threshold",
        "The contrast NIS takes for an edge. Lower sharpens finer detail, grain with it; higher only strong edges. 1.0 is NVIDIA's.",
        SharpenerDial::NisEdges,
        &[
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("1.0", 1.0),
            c("1.5", 1.5),
            c("2.0", 2.0),
            c("3.0", 3.0),
        ],
    ),
    sharpener(
        "nis_limit",
        "Halo limit",
        "The most NIS changes a pixel. Lower keeps halos down. 1.0 is NVIDIA's.",
        SharpenerDial::NisLimit,
        &[
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("1.0", 1.0),
            c("1.25", 1.25),
            c("1.5", 1.5),
            c("2.0", 2.0),
        ],
    ),
    sharpener(
        "cas_contrast",
        "Contrast adaptation",
        "How much CAS sharpens where the contrast is high already. 0.0 is AMD's gentlest.",
        SharpenerDial::CasContrast,
        ONE_BY_TENTHS,
    ),
    sharpener(
        "rcas_denoise",
        "Spare the grain",
        "RCAS sharpens less where a pixel looks like noise, the game's film grain included.",
        SharpenerDial::RcasDenoise,
        &[c("off", 0.0), c("on", 1.0)],
    ),
    sharpener(
        "lumasharpen_radius",
        "Radius",
        "How far around each pixel LumaSharpen looks, in pixels. Wider brings out broader shapes, and wider halos.",
        SharpenerDial::LumaSharpenRadius,
        &[
            c("0.5", 0.5),
            c("1.0", 1.0),
            c("1.5", 1.5),
            c("2.0", 2.0),
            c("2.5", 2.5),
            c("3.0", 3.0),
        ],
    ),
    sharpener(
        "lumasharpen_limit",
        "Halo limit",
        "The most LumaSharpen changes a pixel's brightness, out of 1. Lower keeps halos down.",
        SharpenerDial::LumaSharpenLimit,
        &[
            c("0.01", 0.01),
            c("0.02", 0.02),
            c("0.035", 0.035),
            c("0.05", 0.05),
            c("0.07", 0.07),
            c("0.1", 0.1),
            c("0.2", 0.2),
            c("1.0", 1.0),
        ],
    ),
    Setting {
        key: "exposure",
        label: "Exposure",
        about: "The brightness of the finished picture, in EV steps.",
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
        label: "HUD position",
        about: "Where the radar stands on an ultrawide screen: centered with the rest of the HUD, or at the screen's left edge.",
        target: Target::HudPlacement,
        choices: &[c("centered", 0.0), c("screen edges", 1.0)],
        when: When::Now,
        env: Some("TEMPO_HUD_PLACEMENT"),
    },
    Setting {
        key: "hud_scale",
        label: "HUD size",
        about: "The size of the radar on an ultrawide screen.",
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
        label: "Overlay",
        about: "F9 goes from one to the next while you play.",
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
        label: "Corner",
        about: "Where it stands.",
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
        label: "Size",
        about: "100% follows Windows' own scale.",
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
        label: "Background opacity",
        about: "The numbers always stay solid.",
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
        key: "vsync",
        label: "V-sync",
        about: "Keeps the picture from tearing, for a little more input delay.",
        target: Target::Vsync,
        choices: SWITCH,
        when: When::Now,
        env: None,
    },
    // (the names of these and what they are for, from vodka's `crates/larp-game/src/settings.rs`)
    Setting {
        key: "draw_scale",
        label: "View distance",
        about: "Objects, grass and small things at once. Lower gives more frames, above all in the city.",
        target: Target::DrawScale,
        choices: HALF_TO_HALF_MORE,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "crowd_density",
        label: "Pedestrians",
        about: "Fewer people in the street ease the CPU in crowded places. Those already there stay until you move on.",
        target: Target::PeopleDensity,
        choices: NONE_TO_HALF_MORE,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "traffic_density",
        label: "Traffic",
        about: "Fewer cars ease the CPU in crowded places. Those already there stay until you move on.",
        target: Target::TrafficDensity,
        choices: NONE_TO_HALF_MORE,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "right_stick_sensitivity",
        label: "Right stick",
        about: "The speed of the camera.",
        target: Target::StickSensitivity(Stick::Right),
        choices: HALF_TO_HALF_MORE,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "left_stick_sensitivity",
        label: "Left stick",
        about: "How movement answers.",
        target: Target::StickSensitivity(Stick::Left),
        choices: HALF_TO_HALF_MORE,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "ds_trigger_strength",
        label: "Trigger strength",
        about: "Strong is the PS5's.",
        target: Target::TriggerStrength,
        choices: &[c("light", 0.0), c("medium", 1.0), c("strong", 2.0)],
        when: When::Now,
        env: Some("TEMPO_DS_TRIGGER_STRENGTH"),
    },
    Setting {
        key: "frame_generation",
        label: "Frame generation",
        about: "Puts generated frames between the game's. Smoother, with a little more input delay: best when the game already runs past 40. FSR makes one a frame; 3x and 4x with DLSS need an RTX 50.",
        target: Target::FrameGeneration,
        choices: &[c("off", 0.0), c("2x", 1.0), c("3x", 2.0), c("4x", 3.0)],
        when: When::Now,
        env: Some("TEMPO_FRAME_GENERATION"),
    },
    Setting {
        key: "frame_generator",
        label: "Generator",
        about: "Auto is DLSS on an RTX 40 or 50 and FSR on the others. MVFG is tempo's own, for any card. XeSS is installed on the System page and taken at the next start.",
        target: Target::FrameGenerator,
        choices: &[
            c("auto", 0.0),
            c("dlss", 1.0),
            c("fsr", 2.0),
            c("mvfg", 3.0),
            c("xess", 5.0),
        ],
        when: When::Now,
        env: Some("TEMPO_FRAME_GENERATOR"),
    },
    Setting {
        key: "reflex",
        label: "NVIDIA Reflex",
        about: "Starts each frame as late as the card can take it. Boost also holds the card's clock up. NVIDIA cards only.",
        target: Target::Reflex,
        choices: &[c("off", 0.0), c("on", 1.0), c("boost", 2.0)],
        when: When::Now,
        env: Some("TEMPO_REFLEX"),
    },
    Setting {
        key: "texture_detail",
        label: "Detail",
        about: "Lower it when video memory runs out: each level takes about three quarters off the weight of the textures near you.",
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
        label: "First person",
        about: "On foot and driving. F7 switches it in the game. For game version 1.0.2.1.",
        target: Target::FirstPerson,
        choices: SWITCH,
        when: When::Now,
        env: Some("TEMPO_FIRST_PERSON"),
    },
    Setting {
        key: "scaling_mode",
        label: "Render scale",
        about: "The size the game renders at with its own upscaler, as a part of the output's. 1/1 is native, and costs the most.",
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
        label: "Temporal anti-aliasing",
        about: "Smooths edges by joining several frames.",
        // graphics.taa: frame_settings_apply_sharpen_taa_fsr (> 0, == 1). The title's own is 2
        // on both consoles.
        target: field(0x4CC, Kind::I32),
        choices: &[c("off", 0.0), c("on", 2.0)],
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "motion_blur",
        label: "Motion blur",
        about: "On, it brings up strength and length.",
        // advancedGraphics.motionBlur: frame_settings_apply_motion_blur.
        target: field(0x56C, Kind::Bool),
        choices: SWITCH,
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "motion_blur_limit",
        label: "Longest blur",
        about: "The longest trail it draws.",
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
        label: "Strength",
        about: "How much it blurs.",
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
        label: "Gamma",
        about: "The brightness of the mid tones. 15 is the middle.",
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
        label: "V-sync interval",
        about: "Display refreshes each frame is held for. It sets the frame rate only while the frame-rate cap is 0.",
        // video.vSync: frame_settings_target_fps.
        target: field(0x664, Kind::U32),
        choices: &[c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0)],
        when: When::Reset,
        env: None,
    },
    launch(
        "hdr",
        "HDR",
        "Turn on Windows' own HDR for the monitor first. On, it brings up brightness, peak, black level and tone mapping.",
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
        label: "Picture brightness",
        about: "How bright the picture is overall. Lights still stay under the peak.",
        target: field(0x474, Kind::U32),
        choices: HUNDRED_BY_FIVE,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "hdr_peak",
        label: "Peak brightness",
        about: "The most your monitor reaches, in nits. Too high, and bright lights burn out to white.",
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
        label: "Black level",
        about: "Lower is a deeper black. Raise it if dark places lose their detail.",
        target: field(0x488, Kind::U32),
        choices: HUNDRED_BY_FIVE,
        when: When::Now,
        env: None,
    },
    Setting {
        key: "hdr_paper_white",
        label: "HUD brightness",
        about: "White in the menus, the subtitles and the HUD, in nits.",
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
        label: "Tone mapping",
        about: "What brings the scene's light into the monitor's range. RenoDRT, from RenoDX, keeps the game's shadows and mid tones and takes lights up to the peak; it has three options of its own under More options.",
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
        "Around mid grey, before the tone mapping. 1.0 is the game's.",
        Grade::Contrast,
        TWO_BY_TENTHS,
    ),
    grade(
        "hdr_highlights",
        "Highlights",
        "How much the scene brightens above mid grey. 1.0 is the game's.",
        Grade::Highlights,
        TWO_BY_TENTHS,
    ),
    grade(
        "hdr_shadows",
        "Shadows",
        "Over 1.0 lifts the shadows, under it deepens them. 1.0 is the game's.",
        Grade::Shadows,
        TWO_BY_TENTHS,
    ),
    grade(
        "hdr_flare",
        "Black floor",
        "Pulls the darkest tones toward black without crushing the shadows above them.",
        Grade::Flare,
        ONE_BY_TENTHS,
    ),
    grade(
        "hdr_saturation",
        "Saturation",
        "The colour of the whole scene. 0.0 is grey, 1.0 the game's.",
        Grade::Saturation,
        TWO_BY_TENTHS,
    ),
    grade(
        "hdr_highlight_saturation",
        "Highlight saturation",
        "The colour of what is brighter than mid grey. 1.0 is the game's.",
        Grade::HighlightSaturation,
        TWO_BY_TENTHS,
    ),
    grade(
        "hdr_blowout",
        "Highlight blowout",
        "RenoDRT's: how far the brightest lights lose their colour toward white.",
        Grade::Blowout,
        ONE_BY_TENTHS,
    ),
    grade(
        "hdr_hue_correction",
        "Hue correction",
        "RenoDRT's: whose hues lights keep. 0.0 is the game's tone mapping, 1.0 the scene.",
        Grade::HueCorrection,
        ONE_BY_TENTHS,
    ),
    grade(
        "hdr_white_clip",
        "White clip",
        "RenoDRT's: how bright a light has to be, against the scene's white, to reach the peak. Lower, and more of them get there.",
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
        "display_mode",
        "Mode",
        "A window with a frame, or borderless over the whole monitor. Alt+Enter switches between the two in the game.",
        "TEMPO_DISPLAY_MODE",
        "window",
        &[v("window", 0.0, ""), v("borderless", 1.0, "borderless")],
    ),
    launch(
        "monitor",
        "Monitor",
        "The monitor the window opens on, by the number Windows gives it.",
        "TEMPO_MONITOR",
        "main",
        &[v("main", 1.0, ""), c("2", 2.0), c("3", 3.0), c("4", 4.0)],
    ),
    launch(
        "sr_model",
        "DLSS model",
        "Auto is NVIDIA's choice for the mode: K, or M at half the size and L at a third.",
        "TEMPO_DLSS_PRESET",
        "auto",
        &[v("auto", 0.0, ""), c("k", 11.0), c("l", 12.0), c("m", 13.0)],
    ),
    launch(
        "rr_model",
        "Ray Reconstruction model",
        "The model that takes the noise out. Auto leaves it to the driver.",
        "TEMPO_DLSS_RR_PRESET",
        "auto",
        &[v("auto", 0.0, ""), c("d", 4.0), c("e", 5.0), c("f", 6.0)],
    ),
    launch(
        "rt_reflection_rays",
        "Reflection rays",
        "One in 4 pixels takes the grain out of glass at no cost we could measure. One a pixel costs about 1.8 ms on an RTX 4090. For game version 1.0.2.1.",
        "TEMPO_RT_REFLECTION_RAYS",
        "1 in 4 pixels",
        &[
            v("the game's", 0.0, "title"),
            v("1 in 4 pixels", 1.0, ""),
            v("1 a pixel", 2.0, "full"),
        ],
    ),
    launch(
        "rt_light_history",
        "Steady indirect light",
        "Standard keeps the light of walls and corners steady. Long also averages it over twice the frames: walls pulse even less, but a light turned on or off takes longer to settle.",
        "TEMPO_RT_LIGHT_HISTORY",
        "standard",
        &[
            v("the game's", 0.0, "title"),
            v("standard", 1.0, ""),
            c("long", 2.0),
        ],
    ),
    launch(
        "rt_hit_light",
        "Light in reflections",
        "Exact lights what a reflection shows by all the light around it, not by one sample: less grain, and no white patches in glass.",
        "TEMPO_RT_HIT_LIGHT",
        "exact",
        &[v("the game's", 0.0, "title"), v("exact", 1.0, "")],
    ),
    launch(
        "clean_reflections",
        "Cleaner reflections and shadows",
        "Takes out what the console leaves in them: dark stains on polished floors, solid leaves in water, smoke behind who walks, dashes on walls lit by lamps.",
        "TEMPO_PICTURE_FIXES",
        "on",
        &[v("the game's", 0.0, "title"), v("on", 1.0, "")],
    ),
    launch(
        "rt_cache_cells",
        "Light cache",
        "Long keeps the light of far places for longer: trees flicker less in reflections.",
        "TEMPO_RT_CACHE_CELLS",
        "long",
        &[v("the game's", 0.0, "title"), v("long", 1.0, "")],
    ),
    launch(
        "anisotropy",
        "Anisotropic filtering",
        "Sharp textures at a shallow angle, as on roads and walls. 16x costs the card little.",
        "TEMPO_ANISOTROPY",
        "the game's",
        &[
            v("the game's", 0.0, ""),
            v("4x", 4.0, "4"),
            v("8x", 8.0, "8"),
            v("16x", 16.0, "16"),
        ],
    ),
    launch(
        "vibrance",
        "Vibrance",
        "More colour where there is little.",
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
        "vignette",
        "Vignette",
        "Darkens the corners.",
        "TEMPO_NO_VIGNETTE",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "1")],
    ),
    launch(
        "screen_gradient",
        "Dark edges",
        "Darkens the top and the bottom of the screen.",
        "TEMPO_NO_SCREEN_GRADIENT",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "1")],
    ),
    launch(
        "screen_overlay",
        "Overlay",
        "The layer the game puts over the whole picture.",
        "TEMPO_NO_SCREEN_OVERLAY",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "1")],
    ),
    launch(
        "lens_flare",
        "Lens flare",
        "Ghosts, halos and streaks around bright lights.",
        "TEMPO_NO_LENS_FLARE",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "1")],
    ),
    launch(
        "depth_of_field",
        "Depth of field",
        "Blurs what is out of the camera's focus, mostly in cutscenes.",
        "TEMPO_NO_DOF",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "1")],
    ),
    launch(
        "heat_haze",
        "Heat haze",
        "The air that shimmers over hot asphalt and engines.",
        "TEMPO_NO_HEAT_HAZE",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "1")],
    ),
    launch(
        "aim_vignette",
        "Vignette when aiming and speeding",
        "Darkens the corners while you aim or drive fast.",
        "TEMPO_NO_AIM_VIGNETTE",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "1")],
    ),
    launch(
        "game_language",
        "Game language",
        "The language a new profile starts the game in. A profile that has played keeps its own.",
        "TEMPO_GAME_LANGUAGE",
        "windows",
        // (the languages the title's own manifest lists, one of each)
        &[
            v("windows", 0.0, ""),
            v("en", 1.0, "en-US"),
            v("pt-br", 2.0, "pt-BR"),
            v("es", 3.0, "es-ES"),
            v("es-mx", 4.0, "es-MX"),
            v("fr", 5.0, "fr-FR"),
            v("de", 6.0, "de-DE"),
            v("it", 7.0, "it-IT"),
            v("pl", 8.0, "pl-PL"),
            v("ru", 9.0, "ru-RU"),
            v("ko", 10.0, "ko-KR"),
            v("zh-tw", 11.0, "zh-TW"),
            v("zh-cn", 12.0, "zh-CN"),
        ],
    ),
    launch(
        "language",
        "tempo's language",
        "The launcher, this menu and the overlay.",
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
        "console",
        "Console",
        "Where the graphics and the memory start from. Series S uses less video memory.",
        "TEMPO_CONSOLE",
        "Series X",
        &[v("series x", 0.0, ""), v("series s", 1.0, "series-s")],
    ),
    launch(
        "native_renderer",
        "Native renderer",
        "The same picture with less work for the processor: about 5% more frames where it is what limits them, none where the graphics card is. Auto turns it on with an NVIDIA card. For game version 1.0.2.1.",
        NATIVE_VAR,
        "auto",
        &[v("auto", 0.0, ""), v("off", 1.0, "0"), v("on", 2.0, "1")],
    ),
    launch(
        "texture_packs",
        "Texture packs",
        "The graphics card unpacks the game's textures itself, which saves the processor work in places you see for the first time. The packs are made once, in the launcher (System > Shaders).",
        "TEMPO_TEXTURE_PACKS",
        "off",
        &[v("off", 0.0, ""), v("on", 1.0, "1")],
    ),
    launch(
        "safe_mode",
        "Safe mode",
        "Opens without an upscaler, frame generation, Reflex or mods. Use it if the game does not open.",
        SAFE_MODE_VAR,
        "off",
        &[v("off", 0.0, ""), v("on", 1.0, "1")],
    ),
    launch(
        "mods",
        "Mods",
        "Loads the mods that are on in the Mods page.",
        MODS_VAR,
        "off",
        &[v("off", 0.0, ""), v("on", 1.0, "1")],
    ),
    launch(
        "movies",
        "Intro videos",
        "Skip all takes out those inside the game too.",
        "TEMPO_SKIP_BINK",
        "play",
        &[
            v("play", 0.0, ""),
            v("skip intros", 1.0, "1"),
            v("skip all", 2.0, "all"),
        ],
    ),
    launch(
        "shader_math",
        "Shader arithmetic",
        "Exact repeats the console's sums, a little slower. A change makes every shader again.",
        "TEMPO_SHADER_OPT",
        "fast",
        &[
            v("fast", 0.0, ""),
            v("plain products", 1.0, "4194303"),
            v("exact", 2.0, "2097151"),
        ],
    ),
    launch(
        "warm_up",
        "Shaders before playing",
        "All takes longer to open, and stutters less.",
        "TEMPO_WARM",
        "used",
        &[v("used", 0.0, ""), c("all", 1.0)],
    ),
    launch(
        "stream_budget",
        "Streaming limit",
        "How much memory the game fills with what it loads as you move. Lower it on a card with little memory.",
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
        "card_budget",
        "Video memory limit",
        "How much of the card's memory tempo lets the game use. For when other programs share the card.",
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
        "log_level",
        "Log",
        "Leave it full to report a problem.",
        "TEMPO_LOG",
        "full",
        &[v("full", 0.0, ""), v("warnings", 1.0, "warn")],
    ),
    launch(
        "ultimate_edition",
        "Ultimate Edition",
        "Turn it on if you own this edition.",
        "TEMPO_ULTIMATE",
        "on",
        &[v("on", 1.0, ""), v("off", 0.0, "0")],
    ),
    launch(
        "prompts",
        "Button icons",
        "Auto follows the device you are using.",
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
        "mouse_look",
        "Camera with the mouse",
        "Direct follows the mouse one to one.",
        "TEMPO_MOUSE_MODE",
        "direct",
        &[v("direct", 0.0, ""), c("stick", 1.0)],
    ),
    launch(
        "mouse_sensitivity",
        "Sensitivity",
        "How far the camera turns with the mouse.",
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
        "mouse_invert",
        "Invert Y axis",
        "Moving the mouse up looks down.",
        "TEMPO_MOUSE_INVERT_Y",
        "off",
        &[v("off", 0.0, ""), v("on", 1.0, "1")],
    ),
    launch(
        "vehicle_camera",
        "Camera in a vehicle",
        "What the camera does after you let go of the mouse: it centres again, it stays, or it does what it does with a controller.",
        "TEMPO_VEHICLE_AUTO_CENTER",
        "recentre",
        &[
            v("recentre", 0.0, ""),
            v("stay", 1.0, "off"),
            v("the game's", 2.0, "on"),
        ],
    ),
    launch(
        "ds_triggers",
        "Adaptive triggers",
        "The resistance of a DualSense's triggers.",
        "TEMPO_DS_TRIGGERS",
        "on",
        &[v("on", 0.0, ""), v("off", 2.0, "0")],
    ),
    launch(
        "ds_lightbar",
        "Light bar",
        "The game's own changes with what happens on the screen.",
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
    engine(
        "desired_fps",
        "Desired frame rate",
        "A frame rate the title keeps beside the cap; no reader of it was found.",
        0x49c,
        Kind::U32,
        &[c("30", 30.0), c("40", 40.0), c("60", 60.0)],
        When::Now,
    ),
    engine(
        "directional_shadow_quality",
        "Sun shadows",
        "High takes the detail farther; Ultra makes them sharper.",
        0x4a0,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    engine(
        "global_illumination_quality",
        "Global illumination",
        "The light that bounces from one surface to another. High+ is tempo's own step between High and Ultra. Surfaces lit by neon flicker more at High+ and Ultra.",
        0x4a8,
        Kind::I32,
        QUALITY_WITH_HIGH_PLUS,
        When::Reset,
    ),
    engine(
        "graphics_quality_preset",
        "Graphics quality preset",
        "The title's graphics preset number; no reader of it was found.",
        0x4ac,
        Kind::F32,
        &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)],
        When::Now,
    ),
    engine(
        "lighting_quality",
        "Direct light",
        "The light that comes straight from each source.",
        0x4b4,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "local_shadow_quality",
        "Shadows of lights",
        "Resolution and detail of the shadows of street lights, headlights and lamps.",
        0x4b8,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    engine(
        "mirror_quality",
        "Mirrors",
        "The reflection in mirrors.",
        0x4bc,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    engine(
        "particle_quality",
        "Smoke and sparks",
        "How many particles there are, and how detailed.",
        0x4c0,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "reflection_quality",
        "Reflections",
        "Wet streets, cars, glass. Low is what every console uses.",
        0x4c4,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    engine(
        "subsurface_scatter_quality",
        "Skin",
        "The light that passes under skin and surfaces like it.",
        0x4c8,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    engine(
        "tessellation",
        "Ground relief",
        "The extra geometry of the ground and the water.",
        0x4d0,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "texture_quality",
        "Texture quality",
        "Texture quality; no reader of it was found.",
        0x4d4,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "volumetrics_quality",
        "Fog and light shafts",
        "Fog, haze and sun rays.",
        0x4d8,
        Kind::I32,
        QUALITY_OR_CUSTOM,
        When::Now,
    ),
    engine(
        "water_quality",
        "Overall quality",
        "The overall level of the water.",
        0x4dc,
        Kind::I32,
        QUALITY_OR_CUSTOM,
        When::Now,
    ),
    engine(
        "async_compute_enabled",
        "Asynchronous compute",
        "Lets the game use the card's asynchronous queue.",
        0x4f0,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    engine(
        "alpha_transmission",
        "Leaves and cloth against the light",
        "The light that comes through thin surfaces.",
        0x4f4,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "bvh_quality",
        "Ray tracing scene",
        "How much of the world is in the scene the rays are traced in. Low leaves reflections in blocks.",
        0x4f8,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "damage_models_enabled",
        "Damage marks",
        "What hits leave on people and things.",
        0x4fc,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    engine(
        "decal_quality",
        "Decals",
        "Tyre marks, bullet holes, stains.",
        0x500,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "decoration_resolution_shift",
        "Tattoos",
        "The resolution of tattoos and details like them.",
        0x504,
        Kind::I32,
        &[c("full", 0.0), c("1/2", 1.0), c("1/4", 2.0), c("1/8", 3.0)],
        When::Reset,
    ),
    engine(
        "deepsurface_quality",
        "Sand and mud",
        "Ground that sinks under feet and wheels.",
        0x508,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    engine(
        "directional_screen_space_shadow_quality",
        "Contact shadows",
        "Where a thing touches what holds it up.",
        0x50c,
        Kind::F32,
        &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)],
        When::Now,
    ),
    engine(
        "fur_display_quality",
        "Fur",
        "On animals and clothes.",
        0x514,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "grass_lod",
        "Grass",
        "How far the grass stays whole.",
        0x518,
        Kind::F32,
        &[
            c("0.25", 0.25),
            c("0.5", 0.5),
            c("0.75", 0.75),
            c("0.8", 0.8),
            c("1", 1.0),
            c("1.5", 1.5),
            c("2", 2.0),
            c("4", 4.0),
        ],
        When::Now,
    ),
    engine(
        "hair_gpu_memory_budget",
        "Hair memory",
        "The card's memory given to hair.",
        0x51c,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "hair_simulation_quality",
        "Hair movement",
        "The detail of how it moves.",
        0x520,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "lod_scale",
        "Objects",
        "How far objects keep their detailed model.",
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
    engine(
        "tex_lod_scale_global",
        "Distance",
        "How far textures keep their full detail.",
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
    engine(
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
    engine(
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
    engine(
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
    engine(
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
    engine(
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
    engine(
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
    engine(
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
    engine(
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
    engine(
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
    engine(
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
    engine(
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
    engine(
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
    engine(
        "small_cull_threshold",
        "Small things",
        "The size under which a thing is not drawn.",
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
    engine(
        "max_tex_upgrades_per_frame",
        "Upgrades per frame",
        "How many textures gain detail in each frame.",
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
    engine(
        "texture_streaming_quality",
        "Streaming quality",
        "How far away textures load in full.",
        0x564,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "lens_flares_screen_res_div_exponent",
        "Lens flare resolution",
        "The size it is drawn at, as a part of the screen's.",
        0x568,
        Kind::I32,
        &[c("full", 0.0), c("1/2", 1.0), c("1/4", 2.0), c("1/8", 3.0)],
        When::Now,
    ),
    engine(
        "ped_max_texture_quality",
        "Limit on people",
        "The best texture a person gets.",
        0x57c,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "ped_prop_max_texture_quality",
        "Limit on accessories",
        "Hats, glasses and what people carry.",
        0x580,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "pom_quality",
        "Surface relief",
        "Depth on flat surfaces such as brick and cobblestone.",
        0x584,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "rt_directional_shadows",
        "Sun shadows, ray traced",
        "Shadows of the sun traced by rays. Low can leave them in blocks.",
        0x588,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "rt_local_shadows",
        "Shadows of lights, ray traced",
        "At Off the game uses ordinary shadows.",
        0x58c,
        Kind::I32,
        QUALITY_OR_OFF,
        When::Now,
    ),
    engine(
        "rt_lod_light_shadows",
        "Distant lights, ray traced",
        "Shadows of lights far from the camera.",
        0x590,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    engine(
        "rt_dynamic_shadows",
        "Moving things, ray traced",
        "People and cars in the ray-traced shadows.",
        0x591,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    engine(
        "shadow_alpha_shadow_quality",
        "See-through things",
        "Shadows of see-through surfaces.",
        0x59c,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "shadow_alpha_tinted_shadows",
        "Coloured glass tints its shadow",
        "The colour of the glass passes to the shadow.",
        0x5a0,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    engine(
        "shadow_grass_shadows",
        "Grass",
        "Shadows of the grass.",
        0x5a4,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "shadow_long_shadows",
        "Long shadows",
        "Takes the shadows of the sun and the moon farther.",
        0x5a8,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    engine(
        "shadow_particle_shadows",
        "Smoke and particles",
        "Whether smoke casts a shadow.",
        0x5a9,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    engine(
        "shadow_soft_shadows",
        "Soft edges",
        "How much a shadow's edge is softened.",
        0x5ac,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    engine(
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
    engine(
        "ssro_sample_count",
        "Screen space samples",
        "Samples of the reflections' occlusion.",
        0x5b8,
        Kind::I32,
        &[c("1", 1.0), c("2", 2.0), c("4", 4.0), c("8", 8.0)],
        When::Now,
    ),
    engine(
        "transfer_queues_enabled",
        "Transfer queues",
        "Copies data in a queue of its own.",
        0x5c4,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    engine(
        "tree_quality",
        "Trees",
        "The detail of trees, and how far it reaches.",
        0x5c8,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "tree_tessellation_enabled",
        "Tree relief",
        "Extra geometry on the trunks.",
        0x5cc,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    engine(
        "imposter_quality",
        "Far silhouettes",
        "The flat pictures that stand in for what is far away.",
        0x5d0,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "vehicle_lod_bias",
        "Vehicle distance",
        "When a vehicle changes to a simpler model.",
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
    engine(
        "vehicle_max_texture_quality",
        "Limit on vehicles",
        "The best texture a vehicle gets.",
        0x5d8,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "vehicle_hd_count",
        "Vehicles in full detail",
        "How many at the same time.",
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
    engine(
        "volumetrics_lighting_quality",
        "Light inside the fog",
        "How light spreads in the fog.",
        0x5e0,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    engine(
        "volumetrics_raymarch_resolution_unclamped",
        "Full resolution",
        "No limit on its resolution. Heavy.",
        0x5e8,
        Kind::Bool,
        SWITCH,
        When::Reset,
    ),
    engine(
        "water_lighting_quality",
        "Light on water",
        "Over the water and under it.",
        0x5ec,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    engine(
        "water_reflection_res_x",
        "Reflection width",
        "In pixels.",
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
    engine(
        "water_reflection_res_y",
        "Reflection height",
        "In pixels.",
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
    engine(
        "water_reflection_ssr",
        "Reflections on water",
        "Those taken from what is already on the screen.",
        0x5f8,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    engine(
        "water_simulation_quality",
        "Waves",
        "Waves, wakes and ripples.",
        0x604,
        Kind::I32,
        QUALITY,
        When::Reset,
    ),
    engine(
        "water_surface_wave_sim_quality",
        "Open sea",
        "The waves of the surface out at sea.",
        0x608,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "water_tessellation_quality",
        "Water relief",
        "The extra geometry of the surface.",
        0x60c,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "weapon_max_texture_quality",
        "Limit on weapons",
        "The best texture a weapon gets.",
        0x610,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "world_height_shadow_quality",
        "Terrain shadows",
        "The large shadows of the land itself.",
        0x614,
        Kind::F32,
        &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)],
        When::Now,
    ),
    engine(
        "map_msaa",
        "Map anti-aliasing",
        "On the map of the pause menu.",
        0x618,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    engine(
        "vrs_enabled",
        "Variable rate shading",
        "Some passes shade fewer pixels where there is little detail.",
        0x619,
        Kind::Bool,
        SWITCH,
        When::Now,
    ),
    engine(
        "timecycle_quality",
        "Time of day",
        "The detail of the light and the sky through the day.",
        0x61c,
        Kind::I32,
        QUALITY,
        When::Now,
    ),
    engine(
        "manual_mip_bias",
        "Sharpness bias",
        "Below zero is sharper, and may shimmer.",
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
