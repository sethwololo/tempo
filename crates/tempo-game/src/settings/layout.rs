//! Where each option stands: the pages, the headings on them, the options under each in their
//! order, which of them are further options (shown when asked for, or changed), and what an
//! option needs to be there at all. The launcher, the menu over the game and the settings file
//! go by this one table.
//!
//! An option that does something only with another one's choice is not shown without it, rather
//! than shown greyed: it takes no room and says nothing the player cannot act on. It comes and
//! goes as the choice changes, set in under the option it hangs on ([`Placed::child`]). What it
//! hangs on is what runs, which is not always what is chosen: an upscaler whose files are missing
//! gives its place to another. Those choices are the one thing that is shown greyed
//! ([`super::here`]).
//!
//! An option of [`super::SETTINGS`] that is on no page is still read from the settings file: it
//! is one nobody found an effect of (docs/notes/title-settings.md, "Twenty-six of the title's
//! options change nothing under the layer"), or that a kinder option stands for.

use std::sync::OnceLock;

use super::{Console, Here, SETTINGS, Setting};

/// A page of the launcher's settings and of the menu, and a section of the settings file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// What the screen shows and when: the window, the upscaler and the sharpener, the frames
    /// and those generated, input delay, HDR.
    Display,
    /// The finished picture: its colour, its blurs and the screen effects.
    Picture,
    Textures,
    Shadows,
    /// Lighting, reflections and fog, ray traced or not.
    Light,
    /// What the world holds and how far it is drawn.
    World,
    Controls,
    /// The view, what the title is given and the console it runs as.
    Game,
    /// tempo itself: its language, its overlay and how it starts the title.
    Tempo,
}

impl Page {
    /// Every page, in the order they are listed and the file's sections come.
    pub const ALL: [Page; 9] = [
        Page::Display,
        Page::Picture,
        Page::Textures,
        Page::Shadows,
        Page::Light,
        Page::World,
        Page::Controls,
        Page::Game,
        Page::Tempo,
    ];

    /// The page's name, in English.
    pub const fn name(self) -> &'static str {
        match self {
            Page::Display => "Display",
            Page::Picture => "Picture",
            Page::Textures => "Textures",
            Page::Shadows => "Shadows",
            Page::Light => "Light and reflections",
            Page::World => "World",
            Page::Controls => "Controls",
            Page::Game => "Game",
            Page::Tempo => "tempo",
        }
    }

    /// The settings file's section of the page's options.
    pub const fn section(self) -> &'static str {
        match self {
            Page::Display => "display",
            Page::Picture => "picture",
            Page::Textures => "textures",
            Page::Shadows => "shadows",
            Page::Light => "light",
            Page::World => "world",
            Page::Controls => "controls",
            Page::Game => "game",
            Page::Tempo => "tempo",
        }
    }
}

/// What an option needs to be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// The option of this key running at one of these choices, and shown itself.
    Chosen(&'static str, &'static [&'static str]),
    /// An output wider than 16:9.
    Ultrawide,
    /// A PlayStation controller connected.
    PlayStationPad,
}

/// An option on a page.
#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub key: &'static str,
    /// One of the page's further options.
    pub more: bool,
    pub needs: &'static [Need],
}

const fn row(key: &'static str) -> Row {
    Row {
        key,
        more: false,
        needs: &[],
    }
}

/// One of a page's further options: for those who tune a picture row by row.
const fn more(key: &'static str) -> Row {
    Row {
        key,
        more: true,
        needs: &[],
    }
}

impl Row {
    const fn with(self, needs: &'static [Need]) -> Row {
        Row { needs, ..self }
    }
}

/// A heading on a page and the options under it, in their order.
pub struct Section {
    pub page: Page,
    /// What names the heading in the languages' files (`sections.<id>`).
    pub id: &'static str,
    /// The title, in English.
    pub title: &'static str,
    pub rows: &'static [Row],
}

const fn section(
    page: Page,
    id: &'static str,
    title: &'static str,
    rows: &'static [Row],
) -> Section {
    Section {
        page,
        id,
        title,
        rows,
    }
}

const ON: &[&str] = &["on"];
const HDR: &[Need] = &[Need::Chosen("hdr", ON)];
const RENODRT: &[Need] = &[Need::Chosen("hdr_tonemap", &["RenoDRT"])];
const THE_GAMES_UPSCALER: &[Need] = &[Need::Chosen("upscaler", &["the game's"])];
/// Every upscaler of the layer's: frame generation needs one too, for the motion and the depth
/// the title hands to it (`tempo_gpu::framegen`).
const AN_UPSCALER: &[Need] = &[Need::Chosen("upscaler", &["dlss", "fsr", "xess"])];
const DLSS: &[Need] = &[Need::Chosen("upscaler", &["dlss"])];
const RAY_RECONSTRUCTION: &[Need] = &[Need::Chosen("ray_reconstruction", ON)];
const A_SHARPENER: &[Need] = &[Need::Chosen(
    "sharpener",
    &["nis", "cas", "rcas", "lumasharpen"],
)];
const NIS: &[Need] = &[Need::Chosen("sharpener", &["nis"])];
const CAS: &[Need] = &[Need::Chosen("sharpener", &["cas"])];
const RCAS: &[Need] = &[Need::Chosen("sharpener", &["rcas"])];
const LUMA_SHARPEN: &[Need] = &[Need::Chosen("sharpener", &["lumasharpen"])];
const MOTION_BLUR: &[Need] = &[Need::Chosen("motion_blur", ON)];
const OVERLAY: &[Need] = &[Need::Chosen(
    "perf_overlay",
    &["compact", "standard", "detailed"],
)];

/// Every heading, each page's in its order.
pub const SECTIONS: &[Section] = &[
    section(
        Page::Display,
        "window",
        "Window",
        &[
            row("display_mode"),
            row("monitor"),
            row("resolution"),
            row("hud_placement").with(&[Need::Ultrawide]),
            row("hud_scale").with(&[Need::Ultrawide]),
        ],
    ),
    section(
        Page::Display,
        "upscaler",
        "Upscaler",
        &[
            row("upscaler"),
            row("scaling_mode").with(THE_GAMES_UPSCALER),
            row("taa").with(THE_GAMES_UPSCALER),
            row("upscaler_mode").with(AN_UPSCALER),
            // (Ray Reconstruction has a model of its own in Super Resolution's place)
            row("sr_model").with(&[Need::Chosen("ray_reconstruction", &["off"])]),
            row("ray_reconstruction").with(DLSS),
            row("rr_model").with(RAY_RECONSTRUCTION),
            row("rr_glass").with(RAY_RECONSTRUCTION),
        ],
    ),
    section(
        Page::Display,
        "sharpening",
        "Sharpening",
        &[
            row("sharpener"),
            row("sharpness").with(A_SHARPENER),
            row("nis_edges").with(NIS),
            row("nis_limit").with(NIS),
            row("cas_contrast").with(CAS),
            row("rcas_denoise").with(RCAS),
            row("lumasharpen_radius").with(LUMA_SHARPEN),
            row("lumasharpen_limit").with(LUMA_SHARPEN),
        ],
    ),
    section(
        Page::Display,
        "frames",
        "Frames",
        &[row("frame_rate"), row("vsync"), row("native_renderer")],
    ),
    section(
        Page::Display,
        "frame_generation",
        "Frame generation",
        &[
            row("frame_generation").with(AN_UPSCALER),
            row("frame_generator").with(&[Need::Chosen("frame_generation", &["2x", "3x", "4x"])]),
        ],
    ),
    section(
        Page::Display,
        "input_delay",
        "Input delay",
        &[row("reflex")],
    ),
    section(
        Page::Display,
        "hdr",
        "HDR",
        &[
            row("hdr"),
            row("hdr_brightness").with(HDR),
            row("hdr_peak").with(HDR),
            row("hdr_black_level").with(HDR),
            row("hdr_paper_white").with(HDR),
            row("hdr_tonemap").with(HDR),
            more("hdr_contrast").with(HDR),
            more("hdr_highlights").with(HDR),
            more("hdr_shadows").with(HDR),
            more("hdr_flare").with(HDR),
            more("hdr_saturation").with(HDR),
            more("hdr_highlight_saturation").with(HDR),
            more("hdr_blowout").with(RENODRT),
            more("hdr_hue_correction").with(RENODRT),
            more("hdr_white_clip").with(RENODRT),
        ],
    ),
    section(
        Page::Picture,
        "colour",
        "Colour",
        &[row("exposure"), row("gamma"), row("vibrance")],
    ),
    section(
        Page::Picture,
        "blur",
        "Blur",
        &[
            row("motion_blur"),
            row("motion_blur_scale").with(MOTION_BLUR),
            row("motion_blur_limit").with(MOTION_BLUR),
            row("depth_of_field"),
        ],
    ),
    section(
        Page::Picture,
        "screen_effects",
        "Screen effects",
        &[
            row("lens_flare"),
            more("lens_flares_screen_res_div_exponent").with(&[Need::Chosen("lens_flare", ON)]),
            row("heat_haze"),
            row("vignette"),
            row("aim_vignette"),
            row("screen_gradient"),
            row("screen_overlay"),
        ],
    ),
    section(
        Page::Textures,
        "texture_quality",
        "Quality",
        &[row("texture_detail"), row("anisotropy")],
    ),
    section(
        Page::Textures,
        "memory",
        "Memory",
        &[
            row("card_budget"),
            row("stream_budget"),
            more("texture_packs"),
        ],
    ),
    section(
        Page::Textures,
        "surfaces",
        "Surfaces",
        &[more("decoration_resolution_shift"), more("manual_mip_bias")],
    ),
    section(
        Page::Shadows,
        "sun_and_moon",
        "Sun and moon",
        &[
            row("directional_shadow_quality"),
            row("rt_directional_shadows"),
            more("shadow_soft_shadows"),
            more("directional_screen_space_shadow_quality"),
            more("shadow_long_shadows"),
        ],
    ),
    section(
        Page::Shadows,
        "other_lights",
        "Street lights, headlights and other lights",
        &[row("local_shadow_quality"), row("rt_local_shadows")],
    ),
    section(
        Page::Shadows,
        "casters",
        "What casts a shadow",
        &[
            more("shadow_particle_shadows"),
            more("shadow_alpha_tinted_shadows"),
        ],
    ),
    section(
        Page::Light,
        "lighting",
        "Lighting",
        &[
            row("global_illumination_quality"),
            row("rt_light_history"),
            row("rt_cache_cells"),
            more("lighting_quality"),
            more("subsurface_scatter_quality"),
            more("timecycle_quality"),
        ],
    ),
    section(
        Page::Light,
        "reflections",
        "Reflections",
        &[
            row("clean_reflections"),
            row("rt_reflection_rays"),
            row("rt_hit_light"),
            row("mirror_quality"),
        ],
    ),
    section(
        Page::Light,
        "fog",
        "Fog and light shafts",
        &[
            row("volumetrics_quality"),
            more("volumetrics_lighting_quality"),
        ],
    ),
    section(
        Page::World,
        "distance",
        "Distance",
        &[
            row("draw_scale"),
            more("lod_scale"),
            more("imposter_quality"),
        ],
    ),
    section(
        Page::World,
        "city_life",
        "Life in the city",
        &[row("crowd_density"), row("traffic_density")],
    ),
    section(
        Page::World,
        "plants_and_ground",
        "Plants and ground",
        &[
            row("tree_quality"),
            more("deepsurface_quality"),
            more("map_msaa"),
        ],
    ),
    section(
        Page::World,
        "water",
        "Water",
        &[
            row("water_simulation_quality"),
            row("water_reflection_ssr"),
            more("water_quality"),
            more("water_lighting_quality"),
            more("water_surface_wave_sim_quality"),
            more("water_tessellation_quality"),
            more("water_reflection_res_x"),
            more("water_reflection_res_y"),
        ],
    ),
    section(
        Page::World,
        "smoke_and_sparks",
        "Smoke and sparks",
        &[row("particle_quality")],
    ),
    section(
        Page::World,
        "people_and_vehicles",
        "People and vehicles",
        &[
            more("hair_simulation_quality"),
            more("hair_gpu_memory_budget"),
            more("fur_display_quality"),
            more("damage_models_enabled"),
            more("vehicle_hd_count"),
            more("vehicle_lod_bias"),
        ],
    ),
    section(
        Page::Controls,
        "mouse_and_keyboard",
        "Mouse and keyboard",
        &[
            row("mouse_look"),
            row("mouse_sensitivity"),
            row("mouse_invert"),
            row("vehicle_camera"),
        ],
    ),
    section(
        Page::Controls,
        "controller",
        "Controller",
        &[
            row("prompts"),
            row("right_stick_sensitivity"),
            row("left_stick_sensitivity"),
        ],
    ),
    section(
        Page::Controls,
        "dualsense",
        "DualSense and DualShock 4",
        &[
            row("ds_triggers").with(&[Need::PlayStationPad]),
            row("ds_trigger_strength")
                .with(&[Need::PlayStationPad, Need::Chosen("ds_triggers", ON)]),
            row("ds_lightbar").with(&[Need::PlayStationPad]),
        ],
    ),
    section(Page::Game, "camera", "Camera", &[row("first_person")]),
    section(
        Page::Game,
        "content",
        "Content",
        &[row("game_language"), row("ultimate_edition"), row("movies")],
    ),
    section(
        Page::Game,
        "simulated_console",
        "Simulated console",
        &[row("console")],
    ),
    section(Page::Tempo, "interface", "Interface", &[row("language")]),
    section(
        Page::Tempo,
        "performance_overlay",
        "Performance overlay",
        &[
            row("perf_overlay"),
            row("perf_overlay_corner").with(OVERLAY),
            row("perf_overlay_scale").with(OVERLAY),
            row("perf_overlay_opacity").with(OVERLAY),
        ],
    ),
    section(
        Page::Tempo,
        "start",
        "Start",
        &[
            row("warm_up"),
            row("mods"),
            row("safe_mode"),
            more("shader_math"),
            more("log_level"),
        ],
    ),
];

/// An option where a page has it.
pub struct Placed {
    pub section: &'static Section,
    pub setting: &'static Setting,
    pub more: bool,
    needs: &'static [Need],
    /// It hangs on an option of the same heading: shown set in under it.
    pub child: bool,
}

/// Every option on a page, by page, heading and order.
pub fn placed() -> &'static [Placed] {
    static ALL: OnceLock<Vec<Placed>> = OnceLock::new();
    ALL.get_or_init(|| {
        Page::ALL
            .iter()
            .flat_map(|&page| SECTIONS.iter().filter(move |s| s.page == page))
            .flat_map(|section| section.rows.iter().map(move |row| (section, row)))
            .map(|(section, row)| Placed {
                section,
                setting: SETTINGS
                    .iter()
                    .find(|s| s.key == row.key)
                    .unwrap_or_else(|| panic!("settings: no option {} to place", row.key)),
                more: row.more,
                needs: row.needs,
                child: row.needs.iter().any(|need| match need {
                    Need::Chosen(key, _) => section.rows.iter().any(|r| r.key == *key),
                    Need::Ultrawide => true,
                    Need::PlayStationPad => false,
                }),
            })
            .collect()
    })
}

/// The options of `page`, in their order.
pub fn laid_out(page: Page) -> impl Iterator<Item = &'static Placed> {
    placed().iter().filter(move |p| p.section.page == page)
}

impl Setting {
    /// Where a page has it; `None` for one that is only read from the file.
    pub fn place(&self) -> Option<&'static Placed> {
        placed().iter().find(|p| p.setting.key == self.key)
    }
}

/// How things stand, for what is shown: the choice of each option, the output and the
/// controllers.
pub struct Now<'a> {
    /// An option's choice as its text in the file, `default` for none.
    pub chosen: &'a dyn Fn(&Setting) -> &'static str,
    /// The console the defaults are taken as.
    pub console: Console,
    /// The output is wider than 16:9, whichever way its size was chosen.
    pub ultrawide: bool,
    /// A PlayStation controller is connected.
    pub playstation_pad: bool,
    /// What can run here of the upscalers and what goes with them.
    pub here: Here,
}

impl Now<'_> {
    /// The choice of `s` as its text in the file, the default's where a choice stands for it.
    pub fn choice(&self, s: &Setting) -> &'static str {
        let chosen = (self.chosen)(s);
        match s.default_choice(self.console) {
            Some(i) if chosen.eq_ignore_ascii_case("default") => s.choices[i].text,
            _ => chosen,
        }
    }

    /// What runs of `s`: its choice, or what stands in for one that cannot ([`Here::runs`]).
    pub fn runs(&self, s: &Setting) -> Option<&'static str> {
        self.here.runs(s.key, self.choice(s))
    }

    /// Whether `s` is at something other than its default.
    pub fn changed(&self, s: &Setting) -> bool {
        let chosen = (self.chosen)(s);
        !chosen.eq_ignore_ascii_case("default")
            && s.default_choice(self.console)
                .is_none_or(|i| !s.choices[i].text.eq_ignore_ascii_case(chosen))
    }

    /// Whether what `p` needs is there.
    pub fn listed(&self, p: &Placed) -> bool {
        p.needs.iter().all(|need| match need {
            Need::Chosen(key, any_of) => placed()
                .iter()
                .find(|other| other.setting.key == *key)
                .is_some_and(|other| {
                    let runs = self.runs(other.setting);
                    runs.is_some_and(|c| any_of.contains(&c)) && self.listed(other)
                }),
            Need::Ultrawide => self.ultrawide,
            Need::PlayStationPad => self.playstation_pad,
        })
    }

    /// The options `page` shows: those whose needs are there, its further ones among them when
    /// `all` is asked for or where they are changed.
    pub fn page(&self, page: Page, all: bool) -> Vec<&'static Placed> {
        laid_out(page)
            .filter(|p| self.listed(p) && (all || !p.more || self.changed(p.setting)))
            .collect()
    }

    /// How many further options `page` has, changed or not.
    pub fn further(&self, page: Page) -> usize {
        laid_out(page).filter(|p| p.more && self.listed(p)).count()
    }

    /// The options away from their default, of every page.
    pub fn all_changed(&self) -> Vec<&'static Placed> {
        placed()
            .iter()
            .filter(|p| self.listed(p) && self.changed(p.setting))
            .collect()
    }

    /// How many options of `page` are away from their default.
    pub fn changed_on(&self, page: Page) -> usize {
        self.all_changed()
            .iter()
            .filter(|p| p.section.page == page)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now<'a>(chosen: &'a dyn Fn(&Setting) -> &'static str) -> Now<'a> {
        Now {
            chosen,
            console: Console::SeriesX,
            ultrawide: false,
            playstation_pad: false,
            here: Here::default(),
        }
    }

    fn keys(rows: &[&'static Placed]) -> Vec<&'static str> {
        rows.iter().map(|p| p.setting.key).collect()
    }

    #[test]
    fn each_option_stands_in_one_place_and_a_page_s_headings_together() {
        let mut seen = std::collections::HashSet::new();
        for p in placed() {
            assert!(seen.insert(p.setting.key), "{} twice", p.setting.key);
        }
        for section in SECTIONS {
            assert!(!section.rows.is_empty(), "{}", section.id);
        }
        for page in Page::ALL {
            assert!(laid_out(page).count() > 0, "{page:?}");
        }
    }

    #[test]
    fn what_an_option_needs_is_a_choice_of_an_option_placed_before_it() {
        for (i, p) in placed().iter().enumerate() {
            for need in p.needs {
                let Need::Chosen(key, any_of) = need else {
                    continue;
                };
                let at = placed()
                    .iter()
                    .position(|o| o.setting.key == *key)
                    .unwrap_or_else(|| panic!("{}: no option {key}", p.setting.key));
                // (so that choosing in a row never moves the rows above it)
                let same = placed()[at].section.id == p.section.id;
                assert!(
                    at < i || (same && p.setting.key == "sr_model"),
                    "{} stands before {key}",
                    p.setting.key
                );
                for text in *any_of {
                    let other = placed()[at].setting;
                    assert!(
                        other.choices.iter().any(|c| c.text == *text),
                        "{}: {text} is no choice of {key}",
                        p.setting.key
                    );
                }
            }
        }
    }

    #[test]
    fn options_come_and_go_with_the_choice_they_hang_on() {
        let with = |picks: &'static [(&'static str, &'static str)]| {
            move |s: &Setting| {
                picks
                    .iter()
                    .find(|(key, _)| *key == s.key)
                    .map_or("default", |(_, choice)| choice)
            }
        };
        let shown = |picks| {
            let chosen = with(picks);
            keys(&now(&chosen).page(Page::Display, false))
        };
        const WINDOW: [&str; 3] = ["display_mode", "monitor", "resolution"];
        let expect = |rest: &[&'static str]| [&WINDOW[..], rest].concat();
        assert_eq!(
            shown(&[]),
            expect(&[
                "upscaler",
                "scaling_mode",
                "taa",
                "sharpener",
                "frame_rate",
                "vsync",
                "native_renderer",
                "reflex",
                "hdr"
            ]),
            "the game's own upscaler"
        );
        assert_eq!(
            shown(&[("upscaler", "fsr"), ("sharpener", "rcas")]),
            expect(&[
                "upscaler",
                "upscaler_mode",
                "sharpener",
                "sharpness",
                "rcas_denoise",
                "frame_rate",
                "vsync",
                "native_renderer",
                "frame_generation",
                "reflex",
                "hdr"
            ])
        );
        // Each sharpener brings its own dials and no other's.
        const DIALS: [(&[(&str, &str)], &[&str]); 3] = [
            (&[("sharpener", "nis")], &["nis_edges", "nis_limit"]),
            (&[("sharpener", "cas")], &["cas_contrast"]),
            (
                &[("sharpener", "lumasharpen")],
                &["lumasharpen_radius", "lumasharpen_limit"],
            ),
        ];
        for (chosen, dials) in DIALS {
            let page = shown(chosen);
            let at = page.iter().position(|k| *k == "sharpness").unwrap();
            assert_eq!(&page[at + 1..][..dials.len()], dials);
            assert_eq!(page[at + 1 + dials.len()], "frame_rate");
        }
        assert_eq!(
            shown(&[
                ("upscaler", "dlss"),
                ("ray_reconstruction", "on"),
                ("frame_generation", "2x")
            ]),
            expect(&[
                "upscaler",
                "upscaler_mode",
                "ray_reconstruction",
                "rr_model",
                "rr_glass",
                "sharpener",
                "frame_rate",
                "vsync",
                "native_renderer",
                "frame_generation",
                "frame_generator",
                "reflex",
                "hdr"
            ])
        );
        // Ray Reconstruction left on under another upscaler: its model goes with it.
        assert!(
            !shown(&[("upscaler", "xess"), ("ray_reconstruction", "on")]).contains(&"rr_model")
        );
    }

    #[test]
    fn what_only_one_upscaler_has_goes_by_the_one_that_runs() {
        use tempo_core::vendor::Lack;
        let chosen = |s: &Setting| match s.key {
            "upscaler" => "dlss",
            "ray_reconstruction" => "on",
            "frame_generation" => "2x",
            _ => "default",
        };
        let shown = |here| {
            let page = Now {
                here,
                ..now(&chosen)
            }
            .page(Page::Display, false);
            let mut keys = keys(&page);
            keys.retain(|k| {
                let place = page.iter().find(|p| p.setting.key == *k).unwrap();
                ["upscaler", "frame_generation"].contains(&place.section.id)
            });
            keys
        };
        let missing = Some(Lack::Files);
        assert_eq!(
            shown(Here {
                dlss: missing,
                ray_reconstruction: missing,
                ..Here::default()
            }),
            [
                "upscaler",
                "upscaler_mode",
                "frame_generation",
                "frame_generator"
            ],
            "FSR in DLSS's place"
        );
        assert_eq!(
            shown(Here {
                dlss: missing,
                ray_reconstruction: missing,
                fsr: missing,
                ..Here::default()
            }),
            ["upscaler", "scaling_mode", "taa"],
            "the game's own, for want of any other"
        );
        assert_eq!(
            shown(Here {
                ray_reconstruction: missing,
                ..Here::default()
            }),
            [
                "upscaler",
                "upscaler_mode",
                "sr_model",
                "ray_reconstruction",
                "frame_generation",
                "frame_generator"
            ],
            "DLSS without Ray Reconstruction"
        );
    }

    #[test]
    fn a_further_option_shows_when_asked_for_or_changed() {
        let none = |_: &Setting| "default";
        let sun = |s: &Setting| {
            if s.key == "shadow_long_shadows" {
                "on"
            } else {
                "default"
            }
        };
        assert!(!keys(&now(&none).page(Page::Shadows, false)).contains(&"shadow_long_shadows"));
        assert!(keys(&now(&none).page(Page::Shadows, true)).contains(&"shadow_long_shadows"));
        assert!(keys(&now(&sun).page(Page::Shadows, false)).contains(&"shadow_long_shadows"));
        assert_eq!(
            now(&none).further(Page::Shadows),
            now(&sun).further(Page::Shadows)
        );
        assert_eq!(now(&sun).changed_on(Page::Shadows), 1);
        assert_eq!(keys(&now(&sun).all_changed()), ["shadow_long_shadows"]);
    }

    #[test]
    fn the_hud_s_rows_need_a_wide_output_and_the_pad_s_a_pad() {
        let none = |_: &Setting| "default";
        assert!(!keys(&now(&none).page(Page::Display, true)).contains(&"hud_scale"));
        assert!(!keys(&now(&none).page(Page::Controls, true)).contains(&"ds_lightbar"));
        let all = Now {
            chosen: &none,
            console: Console::SeriesX,
            ultrawide: true,
            playstation_pad: true,
            here: Here::default(),
        };
        assert!(keys(&all.page(Page::Display, false)).contains(&"hud_scale"));
        assert!(keys(&all.page(Page::Controls, false)).contains(&"ds_lightbar"));
    }
}
