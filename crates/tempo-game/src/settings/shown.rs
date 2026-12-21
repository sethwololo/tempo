//! How an option is shown, alike in the launcher and the menu over the
//! game: the control its choices call for ([`Control`]), the choice that
//! stands for its default, its choices' texts as written for a player,
//! and what each page holds.
//!
//! The texts here and in the tables of the settings are English, as the
//! settings file's comments are. What shows them in the player's language
//! (`tempo_theme::text`) asks for each by an id that stays when its words
//! change: [`Setting::label_id`] and [`Setting::about_id`] from the option's
//! key, [`Page::name_id`] and [`Page::about_id`] from the page's section,
//! [`Section::title_id`], [`Needs::reason_id`] and [`choice_id`] from a
//! choice's text in the file. The English is what is shown where a
//! language's file has no text for the id (the advanced pages' options).
//! The `_in` functions give a text through such a lookup, which is asked
//! for the id and handed the English (`tempo_theme::text::tr_or`).

use super::{Page, Section, Setting, title_default};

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
    /// What names the reason in the languages' files (`needs.<id>`).
    pub id: &'static str,
    /// What to choose for it, said to the player: "Needs DLSS as the upscaler".
    pub reason: &'static str,
}

impl Needs {
    /// The id of the reason's text in the languages' files.
    pub fn reason_id(&self) -> String {
        format!("needs.{}", self.id)
    }

    /// The reason as `text` gives it.
    pub fn reason_in(&self, text: impl Fn(&str, &'static str) -> &'static str) -> &'static str {
        text(&self.reason_id(), self.reason)
    }
}

/// The id, in the languages' files, of a choice's text as the controls show it ([`shown`]):
/// `choices.` and the choice's text in the settings file, its letters and digits kept and
/// what lies between them an underscore (`skip intros` is `choices.skip_intros`).
pub fn choice_id(text: &str) -> String {
    let mut id = String::from("choices.");
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            id.push(c.to_ascii_lowercase());
        } else if c != '\'' && !id.ends_with(['_', '.']) {
            id.push('_');
        }
    }
    let kept = id.trim_end_matches('_').len();
    id.truncate(kept);
    id
}

/// A choice's text as the controls show it ([`shown`]), as `text` gives it: a name as it is
/// written, a word in the language.
pub fn shown_in(choice: &str, text: impl for<'a> Fn(&str, &'a str) -> &'a str) -> String {
    text(&choice_id(choice), &shown(choice)).to_owned()
}

/// The title of a heading of `page` ([`super::laid_out`]'s) as `text` gives it; a title that
/// is no heading's as it is.
pub fn heading_in(
    page: Page,
    title: &'static str,
    text: impl Fn(&str, &'static str) -> &'static str,
) -> &'static str {
    super::SECTIONS
        .iter()
        .find(|section| section.page == page && section.title == title)
        .map_or(title, |section| text(&section.title_id(), title))
}

impl Section {
    /// The id of the heading's title in the languages' files.
    pub fn title_id(&self) -> String {
        format!("sections.{}", self.id)
    }
}

/// Every upscaler of the layer's (the default is the title's own, off).
const AN_UPSCALER: &[&str] = &["dlss", "fsr", "dittosr", "xess"];

impl Setting {
    /// The id of its label in the languages' files.
    pub fn label_id(&self) -> String {
        format!("settings.{}.label", self.key)
    }

    /// The id of its line of what it does in the languages' files.
    pub fn about_id(&self) -> String {
        format!("settings.{}.about", self.key)
    }

    /// Its label as `text` gives it.
    pub fn label_in(&self, text: impl Fn(&str, &'static str) -> &'static str) -> &'static str {
        text(&self.label_id(), self.label)
    }

    /// Its line of what it does as `text` gives it.
    pub fn about_in(&self, text: impl Fn(&str, &'static str) -> &'static str) -> &'static str {
        text(&self.about_id(), self.about)
    }

    /// What it needs to be listed, in the launcher and the menu alike: an option that only
    /// does something with another one's choice is not shown without it.
    pub fn needs(&self) -> Option<Needs> {
        let (key, any_of, id, reason): (_, &'static [&'static str], _, _) = match self.key {
            "ray_reconstruction" => (
                "upscaler",
                &["dlss"],
                "dlss_upscaler",
                "Needs DLSS as the upscaler",
            ),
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
            | "hdr_highlight_saturation" => ("hdr", &["on"], "hdr_on", "Needs HDR on"),
            "hdr_blowout" | "hdr_hue_correction" | "hdr_white_clip" => (
                "hdr_tonemap",
                &["RenoDRT"],
                "renodrt_tone_mapper",
                "Needs RenoDRT as the HDR tone mapper",
            ),
            "rr_model" | "rr_glass" => (
                "ray_reconstruction",
                &["on"],
                "ray_reconstruction_on",
                "Needs Ray Reconstruction on",
            ),
            "sr_model" => (
                "upscaler",
                &["dlss"],
                "dlss_upscaler",
                "Needs DLSS as the upscaler",
            ),
            "upscaler_mode" | "upscaler_sharpening" => (
                "upscaler",
                AN_UPSCALER,
                "an_upscaler",
                "Needs an upscaler chosen",
            ),
            "frame_generator" => (
                "frame_generation",
                &["2x", "3x", "4x"],
                "frame_generation_on",
                "Needs frame generation on",
            ),
            "fg_backend" => (
                "frame_generator",
                &["default", "dlss"],
                "dlss_frame_generator",
                "Needs DLSS as the frame generator",
            ),
            _ => return None,
        };
        Some(Needs {
            key,
            any_of,
            id,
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
    /// The id of the page's name in the languages' files.
    pub fn name_id(self) -> String {
        format!("pages.{}.name", self.section())
    }

    /// The id of the line under the page's tab in the languages' files: the page's own, or
    /// the one the advanced pages of the title's fields share.
    pub fn about_id(self) -> String {
        if self.advanced() && self != Page::HdrGrading {
            "pages.advanced.about".to_owned()
        } else {
            format!("pages.{}.about", self.section())
        }
    }

    /// The page's name as `text` gives it.
    pub fn name_in(self, text: impl Fn(&str, &'static str) -> &'static str) -> &'static str {
        text(&self.name_id(), self.name())
    }

    /// The line under the page's tab as `text` gives it.
    pub fn about_in(self, text: impl Fn(&str, &'static str) -> &'static str) -> &'static str {
        text(&self.about_id(), self.about())
    }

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
    fn the_render_scale_reads_as_a_part() {
        let scale = setting("scaling_mode");
        assert_eq!(scale.part(0.0), Some(1.0));
        assert_eq!(scale.part(1.0), Some(0.5));
        assert_eq!(scale.part(2.0), Some(2.0 / 3.0));
        assert_eq!(scale.part(99.0), None);
        assert!(scale.choices.iter().all(|c| scale.part(c.value).is_some()));
        assert_eq!(scale.default_text(), "default: 2/3");
    }

    #[test]
    fn the_default_is_a_choice_where_one_says_it() {
        assert_eq!(setting("scaling_mode").default_choice(), Some(2));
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
    fn an_id_is_made_of_what_stays_when_the_words_change() {
        assert_eq!(setting("hdr_peak").label_id(), "settings.hdr_peak.label");
        assert_eq!(setting("hdr_peak").about_id(), "settings.hdr_peak.about");
        assert_eq!(
            setting("hdr_peak").needs().unwrap().reason_id(),
            "needs.hdr_on"
        );
        assert_eq!(Page::RayTracing.name_id(), "pages.ray_tracing.name");
        assert_eq!(Page::Display.about_id(), "pages.display.about");
        assert_eq!(Page::Water.about_id(), "pages.advanced.about");
        assert_eq!(Page::HdrGrading.about_id(), "pages.hdr_grading.about");
        assert_eq!(choice_id("skip intros"), "choices.skip_intros");
        assert_eq!(choice_id("the game's"), "choices.the_games");
        assert_eq!(choice_id("pc (experimental)"), "choices.pc_experimental");
        assert_eq!(choice_id("1/1"), "choices.1_1");
        // Two headings of one page have ids of their own.
        for (i, a) in crate::settings::SECTIONS.iter().enumerate() {
            for b in &crate::settings::SECTIONS[i + 1..] {
                assert!(
                    a.id != b.id || a.title == b.title,
                    "{} and {}",
                    a.title,
                    b.title
                );
            }
        }
    }

    #[test]
    fn a_text_is_asked_for_by_its_id_and_handed_the_english() {
        let english = |_: &str, english: &'static str| english;
        assert_eq!(setting("hdr_peak").label_in(english), "HDR peak brightness");
        let ids = |id: &str, _: &'static str| -> &'static str {
            match id {
                "settings.hdr_peak.label" => "label",
                "pages.display.name" => "page",
                "sections.hdr" => "heading",
                "needs.hdr_on" => "reason",
                _ => "?",
            }
        };
        assert_eq!(setting("hdr_peak").label_in(ids), "label");
        assert_eq!(Page::Display.name_in(ids), "page");
        assert_eq!(heading_in(Page::Display, "HDR", ids), "heading");
        assert_eq!(heading_in(Page::Display, "", ids), "");
        assert_eq!(
            setting("hdr_peak").needs().unwrap().reason_in(ids),
            "reason"
        );
        assert_eq!(shown_in("skip intros", |_, english| english), "Skip intros");
        assert_eq!(
            shown_in("skip intros", |id, _| if id == "choices.skip_intros" {
                "x"
            } else {
                "?"
            }),
            "x"
        );
    }

    #[test]
    fn names_are_written_as_they_are_and_words_with_a_capital() {
        assert_eq!(shown("dlss"), "DLSS");
        assert_eq!(shown("playstation"), "PlayStation");
        assert_eq!(shown("d"), "D");
        assert_eq!(shown("skip intros"), "Skip intros");
    }
}
