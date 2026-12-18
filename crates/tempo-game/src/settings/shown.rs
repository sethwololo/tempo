//! How an option is shown, alike in the launcher and the menu over the
//! game: the control its choices call for ([`Control`]), the choice that
//! stands for its default, its choices' texts as written for a player,
//! and what each page holds.

use super::{Page, Setting, title_default};

/// The most a row of buttons holds: its choices and Default, and their
/// texts' letters in all.
const SEGMENTS: usize = 4;
const SEGMENT_LETTERS: usize = 34;

/// How an option's value is chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Control {
    /// A row of buttons, Default first unless a choice stands for it: two
    /// to four short choices.
    Segments,
    /// A slider along a scale of numbers, the choices by their numbers'
    /// order (indices into the choices).
    Slider(Vec<usize>),
    /// A list, Default first unless a choice stands for it.
    List,
}

/// A choice's text as a number: `off` as 0, a sign, a percentage or a
/// fraction read; `None` for a name.
pub fn number(text: &str) -> Option<f64> {
    let t = text.trim().trim_start_matches('+').trim_end_matches('%');
    if t.eq_ignore_ascii_case("off") {
        return Some(0.0);
    }
    if let Some((a, b)) = t.split_once('/') {
        return Some(a.trim().parse::<f64>().ok()? / b.trim().parse::<f64>().ok()?);
    }
    t.parse().ok()
}

/// `text` with its first letter a capital.
pub fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(chars).collect())
}

/// A choice's text as the controls show it: names and acronyms as they
/// are written, other words with a capital.
pub fn shown(text: &str) -> String {
    match text {
        "dlss" => "DLSS".to_owned(),
        "dlss-rr" => "DLSS Ray Reconstruction".to_owned(),
        "fsr" => "FSR".to_owned(),
        "dlaa" => "DLAA".to_owned(),
        "mvfg" => "MVFG".to_owned(),
        "dittosr" => "DittoSR".to_owned(),
        "xess" => "XeSS".to_owned(),
        "playstation" => "PlayStation".to_owned(),
        "streamline" => "Streamline".to_owned(),
        "series x" => "Series X".to_owned(),
        "series s" => "Series S".to_owned(),
        "pc (experimental)" => "PC (experimental)".to_owned(),
        // (the movies': not the button that starts the game)
        "play" => "Play all".to_owned(),
        // The languages, each by its own name (`tempo_theme::text::Language::name`).
        "en" => "English".to_owned(),
        "pt-br" => "Português (Brasil)".to_owned(),
        "es" => "Español".to_owned(),
        "fr" => "Français".to_owned(),
        "de" => "Deutsch".to_owned(),
        "it" => "Italiano".to_owned(),
        "ru" => "Русский".to_owned(),
        "zh-cn" => "简体中文".to_owned(),
        "ja" => "日本語".to_owned(),
        t if t.len() == 1 => t.to_uppercase(),
        t => capital(t),
    }
}

/// What an option needs of another to be listed: the other option's choice is one of
/// `any_of` (its choices' texts; `default` for none chosen).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Needs {
    pub key: &'static str,
    pub any_of: &'static [&'static str],
    /// What to choose for it, said to the player: "Needs DLSS as the upscaler".
    pub reason: &'static str,
}

/// Every upscaler of the layer's (the default is the title's own, off).
const AN_UPSCALER: &[&str] = &["dlss", "fsr", "dittosr", "xess"];

impl Setting {
    /// What it needs to be listed, in the launcher and the menu alike: an option that only
    /// does something with another one's choice is not shown without it.
    pub fn needs(&self) -> Option<Needs> {
        let (key, any_of, reason): (_, &'static [&'static str], _) = match self.key {
            "ray_reconstruction" => ("upscaler", &["dlss"], "Needs DLSS as the upscaler"),
            "hdr_brightness"
            | "hdr_peak"
            | "hdr_black_level"
            | "hdr_paper_white"
            | "hdr_tonemap"
            | "hdr_contrast"
            | "hdr_highlights"
            | "hdr_shadows"
            | "hdr_flare"
            | "hdr_saturation"
            | "hdr_highlight_saturation" => ("hdr", &["on"], "Needs HDR on"),
            "hdr_blowout" | "hdr_hue_correction" | "hdr_white_clip" => (
                "hdr_tonemap",
                &["RenoDRT"],
                "Needs RenoDRT as the HDR tone mapper",
            ),
            "rr_model" => ("ray_reconstruction", &["on"], "Needs Ray Reconstruction on"),
            "sr_model" => ("upscaler", &["dlss"], "Needs DLSS as the upscaler"),
            "upscaler_mode" | "upscaler_sharpening" => {
                ("upscaler", AN_UPSCALER, "Needs an upscaler chosen")
            }
            "frame_generator" => (
                "frame_generation",
                &["2x", "3x", "4x"],
                "Needs frame generation on",
            ),
            "fg_backend" => (
                "frame_generator",
                &["default", "dlss"],
                "Needs DLSS as the frame generator",
            ),
            _ => return None,
        };
        Some(Needs {
            key,
            any_of,
            reason,
        })
    }

    /// Whether it is listed: what it needs is chosen, and the option it needs is listed
    /// itself. `chosen` gives an option's choice as its text, `default` for none.
    pub fn listed(&self, chosen: &dyn Fn(&Setting) -> &'static str) -> bool {
        let Some(needs) = self.needs() else {
            return true;
        };
        let Some(other) = super::SETTINGS.iter().find(|s| s.key == needs.key) else {
            return true;
        };
        needs.any_of.contains(&chosen(other)) && other.listed(chosen)
    }

    /// The control for its choices: a slider for five or more numbers (a
    /// scale whose steps are many), buttons for up to four short choices
    /// (all seen at once), a list for the rest (names too many or too long
    /// for a row: sizes, upscalers, colours).
    pub fn control(&self) -> Control {
        let numbers: Option<Vec<f64>> = self.choices.iter().map(|c| number(c.text)).collect();
        if let Some(numbers) = numbers
            && numbers.len() >= 5
        {
            let mut order: Vec<usize> = (0..numbers.len()).collect();
            order.sort_by(|&a, &b| numbers[a].total_cmp(&numbers[b]));
            return Control::Slider(order);
        }
        // Default has a button of its own unless a choice stands for it.
        let own = if self.as_default().is_some() {
            0
        } else {
            "Default".len()
        };
        let letters = own + self.choices.iter().map(|c| c.text.len()).sum::<usize>();
        if self.choices.len() <= SEGMENTS && letters <= SEGMENT_LETTERS {
            Control::Segments
        } else {
            Control::List
        }
    }

    /// The choice of an option given at the launch that is its default
    /// (the one that leaves its variable out): it stands for Default in
    /// the controls, which then have no Default of their own.
    pub fn as_default(&self) -> Option<usize> {
        self.choices.iter().position(|c| c.sets == Some(""))
    }

    /// `to` as it is kept: the choice that is the default kept as default.
    pub fn kept(&self, to: Option<usize>) -> Option<usize> {
        to.filter(|&i| Some(i) != self.as_default())
    }

    /// The choice that default gives, where one does: for an option given
    /// at the launch, the one that leaves its variable out; else the one
    /// whose text (or number) is the default's ([`Setting::default_text`]'s
    /// value).
    pub fn default_choice(&self) -> Option<usize> {
        if let Some(i) = self.as_default() {
            return Some(i);
        }
        let text = self
            .target
            .layer_default()
            .or_else(|| title_default(self.key))?;
        let first = text.split_whitespace().next().unwrap_or(text);
        self.choices.iter().position(|c| {
            c.text.eq_ignore_ascii_case(text)
                || number(c.text)
                    .zip(number(first))
                    .is_some_and(|(a, b)| (a - b).abs() < 1e-6)
        })
    }
}

impl Page {
    /// What the page's options are, in a line under its tab.
    pub fn about(self) -> &'static str {
        match self {
            Page::Display => {
                "The game's output: its size and rate, its window and monitor, HDR, and the HUD on an ultrawide screen."
            }
            Page::Upscaling => {
                "The size the game renders at, its anti-aliasing, the upscaler that brings it to the output, and frame generation."
            }
            Page::Effects => {
                "The finished picture: its brightness and colour, sharpening, and the title's own screen effects."
            }
            Page::Controls => "The view, the prompts, the mouse, and PlayStation pads.",
            Page::Launch => {
                "How the game starts: tempo's language, the console it runs as, safe mode, its movies, the shaders compiled first, memory limits and the log."
            }
            Page::HdrGrading => {
                "Grading of the HDR picture, for those who tune one by eye: the scene before it is tone mapped, and RenoDRT's own dials. Nothing in SDR."
            }
            _ => {
                "Settings the title reads whose effect on this host is not known: each may change the picture, or nothing."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SETTINGS;

    fn setting(key: &str) -> &'static Setting {
        SETTINGS.iter().find(|s| s.key == key).unwrap()
    }

    #[test]
    fn scales_of_numbers_are_sliders_and_few_short_choices_buttons() {
        for key in [
            "exposure",
            "gamma",
            "upscaler_sharpening",
            "hud_scale",
            "mouse_sensitivity",
            "vibrance",
            "lod_scale",
        ] {
            assert!(
                matches!(setting(key).control(), Control::Slider(_)),
                "{key}"
            );
        }
        for key in ["motion_blur", "reflex", "taa", "lighting_quality", "movies"] {
            assert_eq!(setting(key).control(), Control::Segments, "{key}");
        }
        for key in ["resolution", "upscaler", "upscaler_mode", "ds_lightbar"] {
            assert_eq!(setting(key).control(), Control::List, "{key}");
        }
    }

    #[test]
    fn a_slider_goes_by_the_numbers_order() {
        // 1/1 is listed first but is the largest.
        let Control::Slider(order) = setting("scaling_mode").control() else {
            panic!("the render scale is a slider");
        };
        assert_eq!(order.first(), Some(&1));
        assert_eq!(order.last(), Some(&0));
    }

    #[test]
    fn the_default_is_a_choice_where_one_says_it() {
        assert_eq!(setting("gamma").default_choice(), Some(15));
        assert_eq!(setting("upscaler_sharpening").default_choice(), Some(0));
        assert_eq!(setting("upscaler").default_choice(), Some(0));
        assert_eq!(setting("exposure").default_choice(), Some(6));
        assert_eq!(setting("mouse_sensitivity").default_choice(), Some(4));
        assert_eq!(setting("lighting_quality").default_choice(), None);
    }

    #[test]
    fn what_an_option_needs_is_a_choice_of_an_option_listed_before_it() {
        for (i, s) in SETTINGS.iter().enumerate() {
            let Some(needs) = s.needs() else { continue };
            let at = SETTINGS
                .iter()
                .position(|o| o.key == needs.key)
                .unwrap_or_else(|| panic!("{}: no option {}", s.key, needs.key));
            // (so that choosing in a row never moves the rows above it)
            assert!(
                at < i || s.page != SETTINGS[at].page,
                "{} is listed before {}",
                s.key,
                needs.key
            );
            for text in needs.any_of {
                assert!(
                    *text == "default" || SETTINGS[at].choices.iter().any(|c| c.text == *text),
                    "{}: {} is no choice of {}",
                    s.key,
                    text,
                    needs.key
                );
            }
        }
    }

    #[test]
    fn options_of_another_ones_choice_are_listed_with_it() {
        let with = |upscaler: &'static str, rr: &'static str| {
            move |s: &Setting| match s.key {
                "upscaler" => upscaler,
                "ray_reconstruction" => rr,
                _ => "default",
            }
        };
        assert!(setting("ray_reconstruction").listed(&with("dlss", "default")));
        assert!(!setting("ray_reconstruction").listed(&with("default", "default")));
        assert!(!setting("upscaler_mode").listed(&with("default", "default")));
        assert!(!setting("ray_reconstruction").listed(&with("fsr", "default")));
        assert!(!setting("rr_model").listed(&with("dlss", "default")));
        assert!(setting("rr_model").listed(&with("dlss", "on")));
        // Ray Reconstruction left on under another upscaler: its model goes with it.
        assert!(!setting("rr_model").listed(&with("xess", "on")));
        assert!(!setting("upscaler_mode").listed(&with("off", "default")));
        assert!(setting("upscaler_mode").listed(&with("xess", "default")));
        assert!(!setting("frame_generator").listed(&with("dlss", "default")));
        assert!(setting("resolution").listed(&with("off", "default")));
    }

    #[test]
    fn names_are_written_as_they_are_and_words_with_a_capital() {
        assert_eq!(shown("dlss"), "DLSS");
        assert_eq!(shown("playstation"), "PlayStation");
        assert_eq!(shown("d"), "D");
        assert_eq!(shown("skip intros"), "Skip intros");
    }
}
