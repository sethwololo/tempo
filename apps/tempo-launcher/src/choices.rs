//! What the launcher remembers between its runs: `<data>/launcher.ini`,
//! `key = value` lines, written whole at each change. Unknown keys and
//! values it cannot read are dropped.

use std::path::{Path, PathBuf};

/// The console model the title sees (`tempo run --console`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Console {
    #[default]
    SeriesX,
    SeriesS,
    /// The title takes itself for a PC (experimental).
    Pc,
    /// The title takes itself for a devkit (experimental).
    Devkit,
}

impl Console {
    pub const ALL: [Console; 4] = [
        Console::SeriesX,
        Console::SeriesS,
        Console::Pc,
        Console::Devkit,
    ];

    /// Its name on `tempo run`'s command line and in the file.
    pub fn arg(self) -> &'static str {
        match self {
            Console::SeriesX => "series-x",
            Console::SeriesS => "series-s",
            Console::Pc => "pc",
            Console::Devkit => "devkit",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Console::SeriesX => "Series X",
            Console::SeriesS => "Series S",
            Console::Pc => "PC",
            Console::Devkit => "Devkit",
        }
    }

    /// Not a console the title was made for: it may not run as one.
    pub fn experimental(self) -> bool {
        matches!(self, Console::Pc | Console::Devkit)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Choices {
    /// The title's executable.
    pub game: Option<PathBuf>,
    /// The profile to play as, by its gamertag; `None` for the default.
    pub profile: Option<String>,
    pub console: Console,
    /// The layer's own picture options off for the run, whatever the
    /// settings file says ([`crate::jobs::SAFE_MODE`]).
    pub safe_mode: bool,
    /// The easter egg (`tempo_theme::easter_egg`): here, and given to the
    /// run.
    pub easter_egg: bool,
    /// `tempo run --stream-budget`, in MB.
    pub stream_budget: Option<u64>,
    /// `tempo run --card-budget`, in MB.
    pub card_budget: Option<u64>,
    /// The options the title takes only at its start, by their keys
    /// (`tempo_game::settings::Setting::at_launch`): the choice's text,
    /// given to the run in the option's variable. An option left out is the
    /// title's own.
    pub at_launch: std::collections::BTreeMap<String, String>,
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
                "console" => {
                    if let Some(&console) = Console::ALL.iter().find(|c| c.arg() == value) {
                        c.console = console;
                    }
                }
                "safe_mode" => c.safe_mode = value == "on",
                "easter_egg" => c.easter_egg = value == "on",
                "stream_budget" => c.stream_budget = value.parse().ok(),
                "card_budget" => c.card_budget = value.parse().ok(),
                key => {
                    if let Some(key) = key.strip_prefix(LAUNCH) {
                        c.at_launch.insert(key.to_owned(), value.to_owned());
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
        put("console", Some(self.console.arg().to_owned()));
        put(
            "safe_mode",
            Some(if self.safe_mode { "on" } else { "off" }.to_owned()),
        );
        put(
            "easter_egg",
            Some(if self.easter_egg { "on" } else { "off" }.to_owned()),
        );
        put("stream_budget", self.stream_budget.map(|v| v.to_string()));
        put("card_budget", self.card_budget.map(|v| v.to_string()));
        for (key, value) in &self.at_launch {
            put(&format!("{LAUNCH}{key}"), Some(value.clone()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choices_read_back_as_written() {
        let c = Choices {
            game: Some(PathBuf::from(r"C:\Games\title\game.exe")),
            profile: Some("Ana Bia".to_owned()),
            console: Console::SeriesS,
            safe_mode: true,
            easter_egg: true,
            stream_budget: Some(6000),
            card_budget: None,
            at_launch: [("resolution".to_owned(), "2560x1440".to_owned())].into(),
        };
        assert_eq!(Choices::parse(&c.text()), c);
        for console in Console::ALL {
            let c = Choices {
                console,
                ..Choices::default()
            };
            assert_eq!(Choices::parse(&c.text()).console, console);
        }
        assert_eq!(
            Choices::parse(&Choices::default().text()),
            Choices::default()
        );
    }

    #[test]
    fn what_cannot_be_read_is_left_at_default() {
        let c = Choices::parse("console = xbox\nstream_budget = lots\nnonsense\nother = 1\n");
        assert_eq!(c, Choices::default());
    }
}
