//! What the launcher remembers between its runs: `<data>/launcher.ini`,
//! `key = value` lines, written whole at each change. Unknown keys and
//! values it cannot read are dropped. What the run itself takes (its console, safe mode, its
//! memory limits) is kept in the title's settings file, as options of it.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choices {
    /// The title's executable.
    pub game: Option<PathBuf>,
    /// The profile an earlier launcher played as, by its gamertag: made the one in use
    /// (`tempo_core::profiles::use_profile`), which the game's picker keeps too, and written here
    /// only until then.
    pub profile: Option<String>,
    /// The launcher asks, when it starts, whether a newer tempo is out (`crate::update`); on
    /// unless turned off.
    pub check_updates: bool,
    /// The first start's steps (`crate::pages::welcome`) are done with, or were left half way;
    /// not said where the launcher never showed them.
    pub welcomed: Option<bool>,
    /// The options of the title's settings file as an earlier launcher kept them here, by their
    /// keys there: the `launch.<key>` lines, and the console, safe mode and the two memory limits
    /// ([`earlier`]). Moved into the title's settings file, where they are now kept
    /// ([`Choices::move_launch_options`]), and written here only until then.
    pub at_launch: std::collections::BTreeMap<String, String>,
}

impl Default for Choices {
    fn default() -> Choices {
        Choices {
            game: None,
            profile: None,
            check_updates: true,
            welcomed: None,
            at_launch: Default::default(),
        }
    }
}

/// The file under the data directory.
pub const FILE: &str = "launcher.ini";

/// The prefix of an option given at the launch, in the file.
const LAUNCH: &str = "launch.";

impl Choices {
    /// The choices in `data`; the defaults where there is no file or it
    /// cannot be read.
    pub fn load(data: &Path) -> Choices {
        std::fs::read_to_string(data.join(FILE))
            .map(|text| Choices::parse(&text))
            .unwrap_or_default()
    }

    /// Moves the options an earlier launcher kept here into the title's settings file `path`,
    /// where a value it already has stays; true if there were any (the choices are then to be
    /// saved without them).
    pub fn move_launch_options(&mut self, path: &Path) -> std::io::Result<bool> {
        use tempo_game::settings::{SETTINGS, file};
        if self.at_launch.is_empty() {
            return Ok(false);
        }
        let text = std::fs::read_to_string(path).unwrap_or_else(|_| file::default_text());
        let mut parsed = file::File::parse(&text);
        for (key, value) in &self.at_launch {
            let Some(def) = SETTINGS.iter().find(|s| s.key == key) else {
                continue;
            };
            if let Some(place) = def.place()
                && crate::pages::options::current(&parsed, def) == Ok(None)
            {
                parsed.set(def.key, value, place.section.page);
            }
        }
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        file::write(path, &parsed.text())?;
        self.at_launch.clear();
        Ok(true)
    }

    /// Writes them to `data`, through a new file put in the old one's place.
    pub fn save(&self, data: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(data)?;
        let path = data.join(FILE);
        let new = path.with_extension("ini.new");
        std::fs::write(&new, self.text())?;
        std::fs::rename(&new, &path)
    }

    pub fn parse(text: &str) -> Choices {
        let mut c = Choices::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            match key.trim() {
                "game" => c.game = Some(PathBuf::from(value)),
                "profile" => c.profile = Some(value.to_owned()),
                "check_updates" => c.check_updates = value != "off",
                "welcomed" => c.welcomed = Some(value != "no"),
                key => {
                    if let Some(key) = key.strip_prefix(LAUNCH) {
                        c.at_launch.insert(key.to_owned(), value.to_owned());
                    } else if let Some(value) = earlier(key, value) {
                        c.at_launch.insert(key.to_owned(), value);
                    }
                }
            }
        }
        c
    }

    pub fn text(&self) -> String {
        let mut out = String::from("; The launcher's choices, written by it at each change.\n");
        let mut put = |key: &str, value: Option<String>| {
            out.push_str(&format!("{key} = {}\n", value.unwrap_or_default()));
        };
        put("game", self.game.as_ref().map(|p| p.display().to_string()));
        put("profile", self.profile.clone());
        put(
            "check_updates",
            Some(if self.check_updates { "on" } else { "off" }.to_owned()),
        );
        if let Some(done) = self.welcomed {
            put("welcomed", Some(if done { "yes" } else { "no" }.to_owned()));
        }
        // Not moved yet (no game chosen): kept for the move.
        for (key, value) in &self.at_launch {
            put(&format!("{LAUNCH}{key}"), Some(value.clone()));
        }
        out
    }
}

/// A line an earlier launcher kept of what is now a row of the title's settings file: the row's
/// value for it, `None` where the line says the row's default or cannot be read.
/// The console was written as `tempo run --console` takes it, the limits as numbers of MB: one
/// within a twentieth of a choice of the row is that choice, another stays as its number, which
/// the run takes as it is.
fn earlier(key: &str, value: &str) -> Option<String> {
    let text = match (key, value) {
        ("console", "series-s") => "series s",
        ("safe_mode", "on") => "on",
        ("stream_budget" | "card_budget", mb) => {
            let mb: f64 = mb.parse().ok()?;
            let row = tempo_game::settings::SETTINGS
                .iter()
                .find(|s| s.key == key)?;
            let near = row
                .choices
                .iter()
                .filter(|c| c.value > 0.0)
                .find(|c| (c.value - mb).abs() <= c.value / 20.0);
            return Some(near.map_or_else(|| value.to_owned(), |c| c.text.to_owned()));
        }
        _ => return None,
    };
    Some(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choices_read_back_as_written() {
        let c = Choices {
            game: Some(PathBuf::from(r"C:\Games\title\game.exe")),
            profile: Some("Ana Bia".to_owned()),
            check_updates: false,
            welcomed: Some(false),
            at_launch: [("resolution".to_owned(), "2560x1440".to_owned())].into(),
        };
        assert_eq!(Choices::parse(&c.text()), c);
        // A file written before the check was a choice leaves it on.
        assert!(Choices::parse("profile = Ana Bia\n").check_updates);
        assert_eq!(
            Choices::parse(&Choices::default().text()),
            Choices::default()
        );
    }

    #[test]
    fn an_earlier_launcher_s_options_are_read_as_rows_of_the_settings_file() {
        // Its options read at the start, and what it kept of the run itself.
        let old = Choices::parse(
            "launch.resolution = 2560x1440\nconsole = series-s\nsafe_mode = on\nstream_budget = 6000\ncard_budget = 7000\n",
        );
        let row = |key: &str| old.at_launch.get(key).map(String::as_str);
        assert_eq!(row("resolution"), Some("2560x1440"));
        assert_eq!(row("console"), Some("series s"));
        assert_eq!(row("safe_mode"), Some("on"));
        // 6000 MB is the row's 6 GB; 7000 is no choice of it and stays a number.
        assert_eq!(row("stream_budget"), Some("6 GB"));
        assert_eq!(row("card_budget"), Some("7000"));
        // What stood at its default is left to the row's default.
        let plain = Choices::parse("console = series-x\nsafe_mode = off\nstream_budget = \n");
        assert!(plain.at_launch.is_empty());
    }

    #[test]
    fn they_move_into_the_title_s_settings_file_where_it_has_no_value_of_its_own() {
        use tempo_game::settings::file;
        let dir = std::env::temp_dir().join(format!("tempo-choices-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.ini");
        std::fs::write(&path, "[launch]\nsafe_mode = off\n").unwrap();
        let mut c = Choices::parse("console = series-s\nsafe_mode = on\ncard_budget = 8000\n");
        assert!(c.move_launch_options(&path).unwrap());
        assert!(c.at_launch.is_empty());
        let moved = file::File::parse(&std::fs::read_to_string(&path).unwrap());
        let vars = moved.launch_vars();
        assert!(vars.contains(&("TEMPO_CONSOLE", "series-s".to_owned())));
        assert!(vars.contains(&("TEMPO_CARD_BUDGET", "8192".to_owned())));
        // The file's own value stays.
        assert!(!vars.iter().any(|(var, _)| *var == "TEMPO_SAFE_MODE"));
        assert!(!c.move_launch_options(&path).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_cannot_be_read_is_left_at_default() {
        let c = Choices::parse("console = xbox\nstream_budget = lots\nnonsense\nother = 1\n");
        assert_eq!(c, Choices::default());
    }
}
