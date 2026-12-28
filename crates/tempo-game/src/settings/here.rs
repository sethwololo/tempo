//! What can run here of the choices that stand on a vendor's files or a card's features: the
//! upscalers, the generators of frames and Ray Reconstruction; and what runs in place of one that
//! cannot.
//!
//! These choices alone are shown greyed, with why, rather than not at all as an option that does
//! nothing is ([`super::layout`]): the player is to know that they are there to be had, and that a
//! choice made earlier is not the one in use. That choice is never changed for them: once it can
//! run, it does.

use std::fmt::Display;

use tempo_core::vendor::Lack;

use super::Setting;

/// A text of the languages' files by its id, with the names that go in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    id: &'static str,
    names: [String; 2],
}

impl Said {
    /// Why each of `names` cannot run.
    fn why(key: &str, lack: Lack, names: &[&str]) -> Said {
        let id = match lack {
            Lack::Files => "lack.files",
            Lack::Card if key == "frame_generator" => "lack.card_frames",
            Lack::Card => "lack.card",
        };
        Said {
            id,
            names: [names.join(" / "), String::new()],
        }
    }

    /// The text as `fill` gives it, which is handed the id and the names
    /// (`tempo_theme::text::trf`).
    pub fn text(&self, fill: impl Fn(&str, &[&dyn Display]) -> String) -> String {
        let [first, second] = &self.names;
        fill(self.id, &[first, second])
    }

    /// Whether files to install are all that is missing.
    pub fn files(&self) -> bool {
        self.id == "lack.files"
    }
}

/// Why each cannot run here, or nothing for one that can. The default is of a computer that has
/// them all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Here {
    pub dlss: Option<Lack>,
    pub ray_reconstruction: Option<Lack>,
    pub dlss_frames: Option<Lack>,
    pub fsr: Option<Lack>,
    pub fsr_frames: Option<Lack>,
    pub xess: Option<Lack>,
    pub xess_frames: Option<Lack>,
    /// The card is NVIDIA's: no other generator stands in for a DLSS that cannot make frames
    /// (`tempo_gpu::framegen`).
    pub nvidia: bool,
}

impl Here {
    /// What a choice of the option of `key` is, as the player reads it.
    pub fn name(key: &str, choice: &str) -> &'static str {
        match (key, choice) {
            ("ray_reconstruction", _) => "Ray Reconstruction",
            (_, "dlss") => "DLSS",
            (_, "fsr") => "FSR",
            (_, "xess") => "XeSS",
            // (what `auto` takes one of)
            _ => "DLSS / FSR",
        }
    }

    /// Why the option of `key` cannot be at `choice`, by its text in the file; nothing where it
    /// can.
    pub fn lack(&self, key: &str, choice: &str) -> Option<Lack> {
        match (key, choice) {
            ("upscaler", "dlss") => self.dlss,
            ("upscaler", "fsr") => self.fsr,
            ("upscaler", "xess") => self.xess,
            ("ray_reconstruction", "on") => self.ray_reconstruction,
            ("frame_generator", "dlss") => self.dlss_frames,
            ("frame_generator", "fsr") => self.fsr_frames,
            ("frame_generator", "xess") => self.xess_frames,
            // (one of the two, whichever there is)
            ("frame_generator", "auto") => match (self.dlss_frames?, self.fsr_frames?) {
                (Lack::Card, Lack::Card) => Some(Lack::Card),
                _ => Some(Lack::Files),
            },
            _ => None,
        }
    }

    /// What runs with the option of `key` at `chosen`: another choice of it where that one
    /// cannot, by the layer's own rule (`tempo_gpu::upscale`, `tempo_gpu::framegen`); `None`
    /// where nothing does.
    pub fn runs(&self, key: &str, chosen: &'static str) -> Option<&'static str> {
        self.lack(key, chosen)
            .map_or(Some(chosen), |_| self.instead(key, chosen))
    }

    fn instead(&self, key: &str, chosen: &'static str) -> Option<&'static str> {
        let there = |choice: &&'static str| self.lack(key, choice).is_none();
        let mut others = ["dlss", "fsr"].into_iter().filter(there);
        match (key, chosen) {
            ("upscaler", _) => others.next().or(Some("the game's")),
            ("frame_generator", "fsr") => None,
            ("frame_generator", "dlss") if self.nvidia => None,
            ("frame_generator", _) => others.next(),
            _ => Some("off"),
        }
    }

    /// For the player: why the option of `key` cannot be at `choice`, and what to do about it;
    /// nothing where it can.
    pub fn why(&self, key: &str, choice: &str) -> Option<Said> {
        let lack = self.lack(key, choice)?;
        Some(Said::why(key, lack, &[Here::name(key, choice)]))
    }

    /// For the player: why each choice of `s` that cannot be chosen cannot, those of one reason
    /// together; without `chosen`, whose reason is told where it is told apart from what runs
    /// ([`Here::told_apart`]).
    pub fn whys(&self, s: &Setting, chosen: &str) -> Vec<Said> {
        let told = |choice: &str| {
            let either = chosen == "auto" && ["dlss", "fsr"].contains(&choice);
            self.lack(s.key, chosen).is_some() && (choice == chosen || either)
        };
        let of = |lack| {
            // (`auto` is one of two that are said)
            let choices = s.choices.iter().map(|c| c.text);
            let choices = choices.filter(|c| *c != "auto" && !told(c));
            let names: Vec<&str> = choices
                .filter(|c| self.lack(s.key, c) == Some(lack))
                .map(|c| Here::name(s.key, c))
                .collect();
            (!names.is_empty()).then(|| Said::why(s.key, lack, &names))
        };
        [Lack::Files, Lack::Card]
            .into_iter()
            .filter_map(of)
            .collect()
    }

    /// For the player: that the option of `key` is `chosen` and what the game runs with all the
    /// same; nothing where `chosen` is what it runs with.
    pub fn told_apart(&self, key: &str, chosen: &'static str) -> Option<Said> {
        self.lack(key, chosen)?;
        let (id, other) = match (key, self.instead(key, chosen)) {
            ("ray_reconstruction", _) => ("lack.runs_without", ""),
            ("frame_generator", None) => ("lack.runs_without_frames", ""),
            ("upscaler", Some("the game's")) => ("lack.runs_with_its_own", ""),
            (_, other) => ("lack.runs_with", Here::name(key, other.unwrap_or_default())),
        };
        Some(Said {
            id,
            names: [Here::name(key, chosen).to_owned(), other.to_owned()],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::placed;

    const LACKS: [Option<Lack>; 3] = [None, Some(Lack::Files), Some(Lack::Card)];

    #[test]
    fn every_choice_that_can_lack_something_is_one_of_an_option_s() {
        let nothing = Here {
            dlss: Some(Lack::Files),
            ray_reconstruction: Some(Lack::Files),
            dlss_frames: Some(Lack::Files),
            fsr: Some(Lack::Files),
            fsr_frames: Some(Lack::Files),
            xess: Some(Lack::Files),
            xess_frames: Some(Lack::Files),
            nvidia: true,
        };
        let lacking: Vec<(&str, &str)> = placed()
            .iter()
            .flat_map(|p| p.setting.choices.iter().map(|c| (p.setting.key, c.text)))
            .filter(|(key, choice)| nothing.lack(key, choice).is_some())
            .collect();
        assert_eq!(
            lacking,
            [
                ("upscaler", "dlss"),
                ("upscaler", "fsr"),
                ("upscaler", "xess"),
                ("ray_reconstruction", "on"),
                ("frame_generator", "auto"),
                ("frame_generator", "dlss"),
                ("frame_generator", "fsr"),
                ("frame_generator", "xess"),
            ]
        );
    }

    #[test]
    fn what_runs_is_a_choice_that_can_and_the_chosen_one_where_it_can() {
        for dlss in LACKS {
            for fsr in LACKS {
                for xess in LACKS {
                    for nvidia in [false, true] {
                        let here = Here {
                            dlss,
                            ray_reconstruction: dlss,
                            dlss_frames: dlss,
                            fsr,
                            fsr_frames: fsr,
                            xess,
                            xess_frames: xess,
                            nvidia,
                        };
                        for key in ["upscaler", "ray_reconstruction", "frame_generator"] {
                            let row = placed().iter().find(|p| p.setting.key == key).unwrap();
                            for choice in row.setting.choices {
                                let runs = here.runs(key, choice.text);
                                if here.lack(key, choice.text).is_none() {
                                    assert_eq!(runs, Some(choice.text));
                                }
                                let Some(runs) = runs else {
                                    assert_eq!(key, "frame_generator");
                                    continue;
                                };
                                assert_eq!(here.lack(key, runs), None, "{here:?} {key} {runs}");
                                assert!(row.setting.choices.iter().any(|c| c.text == runs));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn without_streamline_s_files_dlss_is_fsr_and_generates_nothing() {
        let here = Here {
            dlss: Some(Lack::Files),
            ray_reconstruction: Some(Lack::Files),
            dlss_frames: Some(Lack::Files),
            nvidia: true,
            ..Here::default()
        };
        assert_eq!(here.runs("upscaler", "dlss"), Some("fsr"));
        assert_eq!(here.runs("upscaler", "xess"), Some("xess"));
        assert_eq!(here.runs("frame_generator", "dlss"), None);
        assert_eq!(here.runs("frame_generator", "auto"), Some("auto"));
        let radeon = Here {
            nvidia: false,
            ..here
        };
        assert_eq!(radeon.runs("frame_generator", "dlss"), Some("fsr"));
    }

    #[test]
    fn what_is_chosen_is_told_apart_from_what_the_game_runs_with() {
        let plain = |id: &str, names: &[&dyn Display]| format!("{id}: {}, {}", names[0], names[1]);
        let missing = Some(Lack::Files);
        let here = Here {
            dlss: missing,
            ray_reconstruction: Some(Lack::Card),
            dlss_frames: Some(Lack::Card),
            fsr_frames: missing,
            nvidia: true,
            ..Here::default()
        };
        let told = |here: Here, key, chosen| here.told_apart(key, chosen).map(|s| s.text(plain));
        let why = |key, choice| here.why(key, choice).map(|s| s.text(plain));
        assert_eq!(
            told(here, "upscaler", "dlss").unwrap(),
            "lack.runs_with: DLSS, FSR"
        );
        assert_eq!(told(here, "upscaler", "fsr"), None);
        assert_eq!(why("upscaler", "dlss").unwrap(), "lack.files: DLSS, ");
        assert_eq!(why("upscaler", "fsr"), None);
        let nothing = Here {
            fsr: missing,
            ..here
        };
        assert_eq!(
            told(nothing, "upscaler", "dlss").unwrap(),
            "lack.runs_with_its_own: DLSS, "
        );
        assert_eq!(
            told(here, "ray_reconstruction", "on").unwrap(),
            "lack.runs_without: Ray Reconstruction, "
        );
        assert_eq!(
            why("ray_reconstruction", "on").unwrap(),
            "lack.card: Ray Reconstruction, "
        );
        assert_eq!(told(here, "ray_reconstruction", "off"), None);
        assert_eq!(
            told(here, "frame_generator", "auto").unwrap(),
            "lack.runs_without_frames: DLSS / FSR, "
        );
        assert_eq!(
            why("frame_generator", "auto").unwrap(),
            "lack.files: DLSS / FSR, "
        );
        assert_eq!(
            why("frame_generator", "dlss").unwrap(),
            "lack.card_frames: DLSS, "
        );
        let whys = |key: &str, chosen: &str| -> Vec<String> {
            let row = placed().iter().find(|p| p.setting.key == key).unwrap();
            let whys = here.whys(row.setting, chosen);
            whys.iter().map(|s| s.text(plain)).collect()
        };
        let none = [""; 0];
        assert_eq!(whys("upscaler", "fsr"), ["lack.files: DLSS, "]);
        assert_eq!(whys("upscaler", "dlss"), none, "told under the option");
        assert_eq!(
            whys("frame_generator", "mvfg"),
            ["lack.files: FSR, ", "lack.card_frames: DLSS, "]
        );
        assert_eq!(whys("frame_generator", "dlss"), ["lack.files: FSR, "]);
        assert_eq!(whys("frame_generator", "auto"), none);
        assert_eq!(whys("sharpener", "off"), none);
    }
}
