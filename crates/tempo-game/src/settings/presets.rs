//! Whole pictures to choose at once: those of the three consoles, the Series X's as tempo corrects it (what it
//! starts with), and two for a PC's card.
//!
//! A preset is what makes the picture: the console the title runs as, the upscaler with what hangs
//! on it and the sharpener, the textures, the shadows, the light and the world. What goes by taste or by the
//! computer it leaves as it is: the output, its rate and HDR, the colour, the blurs and the screen
//! effects, frame generation, the input delay, the limits of memory, how many people and cars the
//! city holds, and the controls.
//!
//! Which preset is in use is kept nowhere: it is read off the options ([`in_use`]), so a page
//! never names one whose options are not the ones set.
//!
//! What each console renders with is in docs/notes/presets.md.

use super::{Console, Here, Now, Page, Placed, Setting, placed};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    /// The title's own values as each console it was made for, and its own light, reflections and
    /// shadows, with none of the layer's corrections of them.
    SeriesS,
    SeriesX,
    /// What nothing chosen is: the Series X's own values, with the layer's corrections and a ray to every four
    /// pixels of a reflection.
    SeriesXPlus,
    /// The Series X+'s with what the PS5 Pro adds, as far as the options go.
    Ps5Pro,
    /// For a card of little memory: fewer pixels, and the Series S's weight where it shows least.
    Performance,
    /// Over any console's, for a card with time to spare.
    BeyondConsoles,
}

/// An option's key and the choice a preset puts it at, by its text in the file.
type Set = (&'static str, &'static str);

/// What the PS5 Pro has over the Series X. The shadows its rays trace are not said to be of which
/// lights: the sun's and the others' both have them here.
const PS5_PRO: &[Set] = &[
    ("anisotropy", "16x"),
    ("global_illumination_quality", "high"),
    ("rt_directional_shadows", "high"),
    ("rt_local_shadows", "medium"),
];

/// The picture as the title makes it: the layer's corrections of it off, and the title's own rays.
const UNCORRECTED: &[Set] = &[
    ("clean_reflections", THE_GAMES),
    ("rt_light_history", THE_GAMES),
    ("rt_hit_light", THE_GAMES),
    ("rt_cache_cells", THE_GAMES),
    ("rt_reflection_rays", THE_GAMES),
];

const BEYOND_CONSOLES: &[Set] = &[
    ("anisotropy", "16x"),
    ("global_illumination_quality", "ultra"),
    ("rt_directional_shadows", "ultra"),
    ("rt_local_shadows", "high"),
];

/// The Series S's own values of these.
const PERFORMANCE: &[Set] = &[
    ("local_shadow_quality", "low"),
    ("tree_quality", "low"),
    ("volumetrics_lighting_quality", "low"),
    ("hair_simulation_quality", "low"),
    ("hair_gpu_memory_budget", "low"),
];

/// What can stand for the card's own upscaler, by the choices of the `upscaler` option: the
/// title's where the card has none ([`super::advice::card_upscaler`]).
const UPSCALERS: [&str; 4] = ["dlss", "fsr", "xess", THE_GAMES];
const THE_GAMES: &str = "the game's";

impl Preset {
    pub const CONSOLES: [Preset; 4] = [
        Preset::SeriesS,
        Preset::SeriesX,
        Preset::SeriesXPlus,
        Preset::Ps5Pro,
    ];
    pub const PC: [Preset; 2] = [Preset::Performance, Preset::BeyondConsoles];
    const ALL: [Preset; 6] = [
        Preset::SeriesS,
        Preset::SeriesX,
        Preset::SeriesXPlus,
        Preset::Ps5Pro,
        Preset::Performance,
        Preset::BeyondConsoles,
    ];

    /// The ids of its name and of what it is, in the languages' files.
    pub const fn name_id(self) -> &'static str {
        match self {
            Preset::SeriesS => "presets.series_s.name",
            Preset::SeriesX => "presets.series_x.name",
            Preset::SeriesXPlus => "presets.series_x_plus.name",
            Preset::Ps5Pro => "presets.ps5_pro.name",
            Preset::Performance => "presets.performance.name",
            Preset::BeyondConsoles => "presets.beyond_consoles.name",
        }
    }

    pub const fn about_id(self) -> &'static str {
        match self {
            Preset::SeriesS => "presets.series_s.about",
            Preset::SeriesX => "presets.series_x.about",
            Preset::SeriesXPlus => "presets.series_x_plus.about",
            Preset::Ps5Pro => "presets.ps5_pro.about",
            Preset::Performance => "presets.performance.about",
            Preset::BeyondConsoles => "presets.beyond_consoles.about",
        }
    }

    /// The console the title runs as, whose own values the preset starts from.
    pub const fn console(self) -> Console {
        match self {
            Preset::SeriesS => Console::SeriesS,
            _ => Console::SeriesX,
        }
    }

    /// Whether it asks for the card's own upscaler: what the card is has to be known to take it.
    pub const fn by_the_card(self) -> bool {
        !matches!(
            self,
            Preset::SeriesS | Preset::SeriesX | Preset::SeriesXPlus
        )
    }

    /// The options away from the console's own values, with `upscaler` for the card's.
    fn sets(self, upscaler: &'static str) -> Vec<Set> {
        let mut sets = Vec::new();
        if self.console() == Console::SeriesS {
            sets.push(("console", "series s"));
        }
        let ours = self.by_the_card() && upscaler != THE_GAMES;
        if ours {
            sets.push(("upscaler", upscaler));
        }
        match self {
            Preset::SeriesS | Preset::SeriesX => sets.extend(UNCORRECTED),
            Preset::SeriesXPlus => {}
            Preset::Ps5Pro | Preset::BeyondConsoles => {
                sets.extend(match self {
                    Preset::Ps5Pro => PS5_PRO,
                    _ => BEYOND_CONSOLES,
                });
                if ours {
                    sets.push(("upscaler_mode", "quality"));
                }
                // (a light hand of each maker's own; XeSS's picture is left as it is)
                match upscaler {
                    "dlss" => sets.extend([("sharpener", "nis"), ("sharpness", "0.2")]),
                    "fsr" => sets.extend([("sharpener", "rcas"), ("sharpness", "0.2")]),
                    _ => {}
                }
                if upscaler == "dlss" {
                    sets.push(("ray_reconstruction", "on"));
                }
            }
            Preset::Performance => {
                sets.extend(PERFORMANCE);
                // (the title's own at the same part of the output where the card has none)
                sets.push(match ours {
                    true => ("upscaler_mode", "performance"),
                    false => ("scaling_mode", "1/2"),
                });
            }
        }
        sets
    }

    /// The choice of `s` under the preset, by its place among the option's; none for one the
    /// title takes from elsewhere.
    fn choice(self, s: &Setting, sets: &[Set]) -> Option<usize> {
        match sets.iter().find(|(key, _)| *key == s.key) {
            Some((_, text)) => s.choices.iter().position(|c| c.text == *text),
            None => s.default_choice(self.console()),
        }
    }

    /// Every option the preset goes by with the choice it puts it at, as the file keeps it: none
    /// where that is the default as [`Preset::console`]. `upscaler` is the card's own, where it
    /// has one.
    pub fn choices(self, upscaler: Option<&'static str>) -> Vec<(&'static Setting, Option<usize>)> {
        let sets = self.sets(upscaler.unwrap_or(THE_GAMES));
        governed()
            .map(|p| {
                let to = self.choice(p.setting, &sets);
                (p.setting, p.setting.kept(to, self.console()))
            })
            .collect()
    }

    /// Whether every option that does something as things stand is at the preset's choice, with
    /// one of the upscalers a card can have.
    fn is(self, now: &Now) -> bool {
        self.console() == now.console
            && UPSCALERS.iter().any(|upscaler| {
                let sets = self.sets(upscaler);
                governed().filter(|p| now.listed(p)).all(|p| {
                    let to = self.choice(p.setting, &sets);
                    to.is_some_and(|i| {
                        p.setting.choices[i]
                            .text
                            .eq_ignore_ascii_case(now.choice(p.setting))
                    })
                })
            })
    }
}

/// The options a preset goes by, on the pages that have them.
pub fn governed() -> impl Iterator<Item = &'static Placed> {
    placed().iter().filter(|p| {
        let section = p.section.id;
        match p.section.page {
            Page::Display => matches!(section, "upscaler" | "sharpening"),
            Page::Textures => section != "memory",
            Page::Shadows | Page::Light => true,
            Page::World => section != "city_life",
            Page::Game => section == "simulated_console",
            Page::Picture | Page::Controls | Page::Tempo => false,
        }
    })
}

/// The preset the options stand at; `None` where they are the player's own. By what is chosen,
/// whether or not it can run here: a file that is missing makes no choice the player's own.
pub fn in_use(now: &Now) -> Option<Preset> {
    let chosen = Now {
        here: Here::default(),
        ..*now
    };
    Preset::ALL.into_iter().find(|preset| preset.is(&chosen))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::title_own;

    /// The options with those of `set` at their choices and the others at default.
    fn stands(set: &[(&'static Setting, Option<usize>)]) -> Option<Preset> {
        let text = |s: &Setting| {
            let of = set.iter().find(|(o, _)| o.key == s.key);
            of.and_then(|(o, to)| to.map(|i| o.choices[i].text))
                .unwrap_or("default")
        };
        let console = placed().iter().find(|p| p.setting.key == "console");
        in_use(&Now {
            chosen: &text,
            console: Console::of_choice(text(console.unwrap().setting)),
            ultrawide: false,
            playstation_pad: false,
            here: Here::default(),
        })
    }

    const CARDS: [Option<&str>; 4] = [None, Some("dlss"), Some("fsr"), Some("xess")];

    #[test]
    fn every_key_and_choice_is_there_and_set_away_from_the_console_s_own() {
        for preset in Preset::ALL {
            for upscaler in UPSCALERS {
                for (key, text) in preset.sets(upscaler) {
                    let p = governed()
                        .find(|p| p.setting.key == key)
                        .unwrap_or_else(|| panic!("{preset:?}: no preset goes by {key}"));
                    let s = p.setting;
                    let at = s.choices.iter().position(|c| c.text == text);
                    assert!(at.is_some(), "{preset:?}: {key} has no choice {text}");
                    // (`performance` is the layer's own of the quality)
                    if key != "upscaler_mode" {
                        assert_ne!(at, s.default_choice(preset.console()), "{preset:?}: {key}");
                    }
                }
            }
        }
        for p in governed() {
            for console in [Console::SeriesX, Console::SeriesS] {
                assert!(
                    p.setting.default_choice(console).is_some(),
                    "{}: its default is no choice of it",
                    p.setting.key
                );
            }
        }
    }

    #[test]
    fn a_preset_taken_is_the_one_in_use_whatever_the_card() {
        for preset in Preset::ALL {
            for card in CARDS {
                assert_eq!(stands(&preset.choices(card)), Some(preset), "{card:?}");
            }
        }
        assert_eq!(stands(&[]), Some(Preset::SeriesXPlus), "nothing chosen");
    }

    #[test]
    fn an_option_away_from_the_preset_makes_the_choices_the_player_s() {
        for preset in Preset::ALL {
            // (another upscaler is another card's; another console's own values are its preset)
            let mine = |p: &&Placed| !["upscaler", "console"].contains(&p.setting.key);
            for p in governed().filter(mine) {
                let mut set = preset.choices(Some("dlss"));
                let mine = set.iter_mut().find(|(s, _)| s.key == p.setting.key);
                let (s, to) = mine.unwrap();
                let was = to.or(s.default_choice(preset.console())).unwrap();
                *to = Some(if was == 0 { 1 } else { 0 });
                let stood = stands(&set);
                // One that another option's choice leaves without effect changes nothing.
                assert!(
                    stood.is_none() || !listed(&set, p),
                    "{preset:?} with {} changed is {stood:?}",
                    p.setting.key
                );
            }
        }
    }

    fn listed(set: &[(&'static Setting, Option<usize>)], p: &Placed) -> bool {
        let text = |s: &Setting| {
            let of = set.iter().find(|(o, _)| o.key == s.key);
            of.and_then(|(o, to)| to.map(|i| o.choices[i].text))
                .unwrap_or("default")
        };
        let now = Now {
            chosen: &text,
            console: Console::SeriesX,
            ultrawide: false,
            playstation_pad: false,
            here: Here::default(),
        };
        now.listed(p)
    }

    #[test]
    fn what_goes_by_taste_or_by_the_computer_is_left_as_it_is() {
        let of = |key: &str| governed().any(|p| p.setting.key == key);
        for key in [
            "resolution",
            "frame_rate",
            "hdr",
            "exposure",
            "motion_blur",
            "vignette",
            "frame_generation",
            "reflex",
            "card_budget",
            "stream_budget",
            "crowd_density",
            "traffic_density",
            "mouse_sensitivity",
            "language",
            "mods",
            "warm_up",
        ] {
            assert!(!of(key), "{key}");
        }
        for key in [
            "console",
            "upscaler",
            "anisotropy",
            "rt_local_shadows",
            "draw_scale",
        ] {
            assert!(of(key), "{key}");
        }
    }

    #[test]
    fn performance_takes_the_series_s_s_own_values() {
        for (key, text) in PERFORMANCE {
            assert_eq!(title_own(key, Console::SeriesS), Some(*text), "{key}");
        }
    }
}
