//! How an option is shown, alike in the launcher and the menu over the
//! game: the control its choices call for ([`Control`]) and its choices'
//! texts as written for a player.
//!
//! The texts here and in the tables of the settings are English, as the
//! settings file's comments are. What shows them in the player's language
//! (`tempo_theme::text`) asks for each by an id that stays when its words
//! change: [`Setting::label_id`] and [`Setting::about_id`] from the option's
//! key, [`Page::name_id`] from the page's section, [`Section::title_id`]
//! and [`choice_id`] from a choice's text in the file. The English is what
//! is shown where a language's file has no text for the id. The `_in`
//! functions give a text through such a lookup, which is asked for the id
//! and handed the English (`tempo_theme::text::tr_or`).

use super::{Page, Section, Setting};

/// The most a row of buttons holds: its choices, and their texts' letters
/// in all.
const SEGMENTS: usize = 5;
const SEGMENT_LETTERS: usize = 34;

/// How an option's value is chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Control {
    /// Off and on: the choices' indices, in that order.
    Switch(usize, usize),
    /// A row of buttons: two to five short choices, all seen at once.
    Segments,
    /// A slider along a scale of numbers, the choices by their numbers'
    /// order (indices into the choices).
    Slider(Vec<usize>),
    /// A list; the default first where no choice stands for it.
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
        "xess" => "XeSS".to_owned(),
        "nis" | "cas" | "rcas" => text.to_uppercase(),
        "lumasharpen" => "LumaSharpen".to_owned(),
        "playstation" => "PlayStation".to_owned(),
        "series x" => "Series X".to_owned(),
        "series s" => "Series S".to_owned(),
        // (the movies': not the button that starts the game)
        "play" => "Play all".to_owned(),
        "windows" => "As Windows".to_owned(),
        // The languages, each by its own name (`tempo_theme::text::Language::name`).
        "en" => "English".to_owned(),
        "pt-br" => "Português (Brasil)".to_owned(),
        "es" => "Español".to_owned(),
        "es-mx" => "Español (México)".to_owned(),
        "fr" => "Français".to_owned(),
        "de" => "Deutsch".to_owned(),
        "it" => "Italiano".to_owned(),
        "pl" => "Polski".to_owned(),
        "ru" => "Русский".to_owned(),
        "ko" => "한국어".to_owned(),
        "zh-tw" => "繁體中文".to_owned(),
        "zh-cn" => "简体中文".to_owned(),
        "ja" => "日本語".to_owned(),
        t if t.len() == 1 => t.to_uppercase(),
        // A size: digits, x, digits.
        t if t.split_once('x').is_some_and(|(w, h)| {
            [w, h]
                .iter()
                .all(|n| n.len() > 2 && n.bytes().all(|b| b.is_ascii_digit()))
        }) =>
        {
            t.replace('x', "×")
        }
        t => capital(t),
    }
}

/// The id, in the languages' files, of a choice's text as the controls show it ([`shown`]):
/// `choices.` and the choice's text in the settings file, its letters and digits kept and
/// what lies between them an underscore (`skip intros` is `choices.skip_intros`); a plus at its
/// end is a word (`high+` is `choices.high_plus`).
pub fn choice_id(text: &str) -> String {
    if let Some(less) = text.strip_suffix('+') {
        return choice_id(less) + "_plus";
    }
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

impl Section {
    /// The id of the heading's title in the languages' files.
    pub fn title_id(&self) -> String {
        format!("sections.{}", self.id)
    }

    /// The title as `text` gives it.
    pub fn title_in(&self, text: impl Fn(&str, &'static str) -> &'static str) -> &'static str {
        text(&self.title_id(), self.title)
    }
}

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

    /// The control for its choices: a switch for off and on, a slider for
    /// five or more numbers (a scale whose steps are many), buttons for a
    /// few short choices, a list for the rest (names too many or too long
    /// for a row: sizes, corners, languages).
    pub fn control(&self) -> Control {
        let at = |text: &str| self.choices.iter().position(|c| c.text == text);
        if let ([_, _], Some(off), Some(on)) = (self.choices, at("off"), at("on")) {
            return Control::Switch(off, on);
        }
        let numbers: Option<Vec<f64>> = self.choices.iter().map(|c| number(c.text)).collect();
        if let Some(numbers) = numbers
            && numbers.len() >= 5
        {
            let mut order: Vec<usize> = (0..numbers.len()).collect();
            order.sort_by(|&a, &b| numbers[a].total_cmp(&numbers[b]));
            return Control::Slider(order);
        }
        let letters: usize = self.choices.iter().map(|c| c.text.len()).sum();
        if self.choices.len() <= SEGMENTS && letters <= SEGMENT_LETTERS {
            Control::Segments
        } else {
            Control::List
        }
    }
}

impl Page {
    /// The id of the page's name in the languages' files.
    pub fn name_id(self) -> String {
        format!("pages.{}.name", self.section())
    }

    /// The page's name as `text` gives it.
    pub fn name_in(self, text: impl Fn(&str, &'static str) -> &'static str) -> &'static str {
        text(&self.name_id(), self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{SECTIONS, SETTINGS};

    fn setting(key: &str) -> &'static Setting {
        SETTINGS.iter().find(|s| s.key == key).unwrap()
    }

    #[test]
    fn scales_of_numbers_are_sliders_and_few_short_choices_buttons() {
        for key in [
            "exposure",
            "gamma",
            "sharpness",
            "hud_scale",
            "mouse_sensitivity",
            "vibrance",
            "lod_scale",
            "scaling_mode",
        ] {
            assert!(
                matches!(setting(key).control(), Control::Slider(_)),
                "{key}"
            );
        }
        for key in [
            "reflex",
            "lighting_quality",
            "movies",
            "upscaler",
            "frame_rate",
        ] {
            assert_eq!(setting(key).control(), Control::Segments, "{key}");
        }
        for key in ["resolution", "upscaler_mode", "ds_lightbar", "language"] {
            assert_eq!(setting(key).control(), Control::List, "{key}");
        }
        for key in ["motion_blur", "taa", "vignette", "ds_triggers", "mods"] {
            let s = setting(key);
            let Control::Switch(off, on) = s.control() else {
                panic!("{key} is a switch");
            };
            assert_eq!((s.choices[off].text, s.choices[on].text), ("off", "on"));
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
    }

    #[test]
    fn an_id_is_made_of_what_stays_when_the_words_change() {
        assert_eq!(setting("hdr_peak").label_id(), "settings.hdr_peak.label");
        assert_eq!(setting("hdr_peak").about_id(), "settings.hdr_peak.about");
        assert_eq!(Page::Light.name_id(), "pages.light.name");
        assert_eq!(choice_id("skip intros"), "choices.skip_intros");
        assert_eq!(choice_id("the game's"), "choices.the_games");
        assert_eq!(choice_id("1/1"), "choices.1_1");
        assert_eq!(choice_id("high+"), "choices.high_plus");
        // Two headings have ids of their own.
        for (i, a) in SECTIONS.iter().enumerate() {
            assert!(SECTIONS[i + 1..].iter().all(|b| a.id != b.id), "{}", a.id);
        }
    }

    #[test]
    fn a_text_is_asked_for_by_its_id_and_handed_the_english() {
        let english = |_: &str, english: &'static str| english;
        assert_eq!(setting("hdr_peak").label_in(english), "Peak brightness");
        let ids = |id: &str, _: &'static str| -> &'static str {
            match id {
                "settings.hdr_peak.label" => "label",
                "pages.display.name" => "page",
                "sections.hdr" => "heading",
                _ => "?",
            }
        };
        assert_eq!(setting("hdr_peak").label_in(ids), "label");
        assert_eq!(Page::Display.name_in(ids), "page");
        let hdr = SECTIONS.iter().find(|s| s.id == "hdr").unwrap();
        assert_eq!(hdr.title_in(ids), "heading");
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
        assert_eq!(shown("3840x2160"), "3840×2160");
    }
}
