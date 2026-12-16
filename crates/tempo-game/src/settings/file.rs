//! The settings file: an ini of `key = value` lines under `[section]`
//! headers, with `;` or `#` comments. Kept as its lines, so that a value
//! changed from the menu or the launcher replaces its one line and every
//! comment stays. The layer reads it at the start (`tempo_hle::settings`).

use std::path::Path;

use super::{Page, SETTINGS, Setting, When};

pub struct File {
    lines: Vec<String>,
}

/// One `key = value` line: its number (from 1), the key and the value,
/// trimmed, without an inline comment.
pub struct Entry<'a> {
    pub line: usize,
    pub key: &'a str,
    pub value: &'a str,
}

/// A line's key and value, if it is a `key = value` line.
fn entry(line: &str) -> Option<(&str, &str)> {
    let t = line.trim();
    if t.is_empty() || t.starts_with([';', '#', '[']) {
        return None;
    }
    let (key, value) = t.split_once('=')?;
    let value = value.split([';', '#']).next().unwrap_or("");
    Some((key.trim(), value.trim()))
}

/// The section a page's options are in.
pub fn section(page: Page) -> &'static str {
    page.section()
}

impl File {
    pub fn parse(text: &str) -> File {
        File {
            lines: text.lines().map(str::to_owned).collect(),
        }
    }

    /// Lines that are not entries, comments, blank or a section header.
    pub fn strays(&self) -> impl Iterator<Item = usize> + '_ {
        self.lines.iter().enumerate().filter_map(|(i, l)| {
            let t = l.trim();
            let plain = t.is_empty()
                || t.starts_with([';', '#'])
                || (t.starts_with('[') && t.ends_with(']'));
            (!plain && entry(l).is_none()).then_some(i + 1)
        })
    }

    pub fn entries(&self) -> impl Iterator<Item = Entry<'_>> {
        self.lines.iter().enumerate().filter_map(|(i, l)| {
            entry(l).map(|(key, value)| Entry {
                line: i + 1,
                key,
                value,
            })
        })
    }

    /// `key = value` in place of the key's last line; a key the file does
    /// not have goes at the end of its section, a section it does not have
    /// at the end of the file.
    pub fn set(&mut self, key: &str, value: &str, page: Page) {
        let line = format!("{key} = {value}");
        if let Some(i) = self
            .lines
            .iter()
            .rposition(|l| entry(l).is_some_and(|(k, _)| k == key))
        {
            self.lines[i] = line;
            return;
        }
        let header = format!("[{}]", section(page));
        match self.lines.iter().position(|l| l.trim() == header) {
            Some(start) => {
                // After the section's last entry, or its header.
                let end = self.lines[start + 1..]
                    .iter()
                    .position(|l| l.trim().starts_with('['))
                    .map_or(self.lines.len(), |n| start + 1 + n);
                let after = (start + 1..end)
                    .rev()
                    .find(|&i| entry(&self.lines[i]).is_some())
                    .unwrap_or(start);
                self.lines.insert(after + 1, line);
            }
            None => {
                self.lines.push(String::new());
                self.lines.push(header);
                self.lines.push(line);
            }
        }
    }

    pub fn text(&self) -> String {
        let mut text = self.lines.join("\n");
        text.push('\n');
        text
    }

    /// What this file gives the options the layer reads only at its start
    /// ([`Setting::at_launch`]), each as its variable and value: what the
    /// chosen choice gives it ([`super::Choice::variable`]; `default`, and a
    /// choice whose variable is left out, give none), or a value the option
    /// does not list, as it is written. The launcher gives them to the run it
    /// starts, and `tempo run` to itself.
    pub fn launch_vars(&self) -> Vec<(&'static str, String)> {
        SETTINGS
            .iter()
            .filter(|s| s.at_launch())
            .filter_map(|s| {
                let var = s.env?;
                let written = self.entries().filter(|e| e.key == s.key).last()?.value;
                match pick(s, written) {
                    Some(choice) => {
                        let value = s.choices[choice?].variable()?;
                        Some((var, value.to_owned()))
                    }
                    None => Some((var, written.to_owned())),
                }
            })
            .collect()
    }
}

/// The choice of `s` whose text is `value` (any case) or whose number it
/// is; `Some(None)` for `default`, `None` if it is neither.
pub fn pick(s: &Setting, value: &str) -> Option<Option<usize>> {
    if value.eq_ignore_ascii_case("default") {
        return Some(None);
    }
    // An earlier file's name for DLSS with Ray Reconstruction, which is now a row of its own
    // ([`names_ray_reconstruction`]).
    let value = if names_ray_reconstruction(s, value) {
        "dlss"
    } else {
        value
    };
    if let Some(i) = s
        .choices
        .iter()
        .position(|c| c.text.eq_ignore_ascii_case(value))
    {
        return Some(Some(i));
    }
    let n = value.parse::<f64>().ok()?;
    s.choices
        .iter()
        .position(|c| (c.value - n).abs() < 1e-4)
        .map(Some)
}

/// Whether `value` for `s` is an earlier file's `upscaler = dlss-rr` (or its number, 3): DLSS,
/// with the Ray Reconstruction row on.
pub fn names_ray_reconstruction(s: &Setting, value: &str) -> bool {
    s.target == super::Target::Upscaler
        && (value.eq_ignore_ascii_case("dlss-rr") || value.trim() == "3")
}

/// Writes the file's text at `path`, through a new file put in its place,
/// so a crash leaves the old file or the new one.
pub fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let new = path.with_extension("ini.new");
    std::fs::write(&new, text)?;
    std::fs::rename(&new, path)
}

/// The values an option takes, for its comment and for a warning.
pub fn values(setting: &Setting) -> String {
    let numbers: Vec<Option<i64>> = setting
        .choices
        .iter()
        .map(|c| c.text.parse::<i64>().ok().filter(|&n| n as f64 == c.value))
        .collect();
    let consecutive = numbers.len() > 4
        && numbers.iter().all(Option::is_some)
        && numbers
            .windows(2)
            .all(|w| w[1].unwrap() == w[0].unwrap() + 1);
    if consecutive {
        return format!(
            "default, {} to {}",
            setting.choices[0].text,
            setting.choices[setting.choices.len() - 1].text
        );
    }
    let mut out = String::from("default");
    for c in setting.choices {
        out.push_str(", ");
        out.push_str(c.text);
    }
    out
}

/// When a change takes effect, as the file's comments and the menu say it.
pub fn when(when: When) -> String {
    match when {
        When::Now => "Takes effect at once.".into(),
        When::Reset => {
            "Takes effect at once: the title makes its renderer's resources again.".into()
        }
        When::Start(why) => format!("Takes effect at the next start ({why})."),
    }
}

/// The file as it is written when there is none: every option at its
/// default, which leaves the title's own values.
pub fn default_text() -> String {
    let mut out = String::from(
        "; The compatibility layer's settings for this title: the title's graphics settings, which the
; console build has no menu for, and the layer's own options.
;
; `default` leaves the title's own value (the layer's, for one of the layer's options): with every key at
; default this file changes nothing. The menu over the game (F10) shows the same options and writes
; each change here at once, keeping these comments. An environment variable that sets the same thing
; (each option's comment names it) wins over this file. Unknown keys and values not listed are
; reported in the log and ignored.
",
    );
    for page in Page::ALL {
        out.push('\n');
        if page.advanced() {
            out.push_str(&format!(
                "; {}: settings the title reads whose effect on this host is not known. Quality levels:\n\
                 ; low, medium, high, ultra.\n",
                page.name()
            ));
        } else {
            out.push_str(&format!("; {}.\n", page.name()));
        }
        out.push_str(&format!("[{}]\n", section(page)));
        for s in SETTINGS.iter().filter(|s| s.page == page) {
            out.push('\n');
            out.push_str(&format!("; {}. {}\n", s.label, s.about));
            let mut tail = format!("Values: {}. {}", values(s), when(s.when));
            if let Some(var) = s.env {
                tail.push_str(&format!(" {var} wins over it."));
            }
            out.push_str(&format!("; {tail}\n"));
            out.push_str(&format!("{} = default\n", s.key));
        }
    }
    out
}

#[cfg(test)]
mod launch_tests {
    use super::File;

    #[test]
    fn launch_vars_give_the_chosen_value_and_a_value_not_listed_as_it_is() {
        let vars = |text: &str| File::parse(text).launch_vars();
        assert_eq!(
            vars("[game]\nmovies = skip intros\n"),
            [("TEMPO_SKIP_BINK", "1".to_owned())]
        );
        assert_eq!(
            vars("[game]\nmovies = Skip All\n"),
            [("TEMPO_SKIP_BINK", "all".to_owned())]
        );
        assert!(
            vars("[game]\nmovies = play\n").is_empty(),
            "a choice that leaves it out"
        );
        assert!(vars("[game]\nmovies = default\n").is_empty());
        assert!(vars("[game]\n").is_empty(), "not written");
        assert_eq!(
            vars("[game]\nmovies = sometimes\n"),
            [("TEMPO_SKIP_BINK", "sometimes".to_owned())]
        );
    }

    #[test]
    fn the_launch_page_s_rows_give_their_variables() {
        let vars = |text: &str| File::parse(text).launch_vars();
        assert_eq!(
            vars("[launch]\nconsole = series s\n"),
            [("TEMPO_CONSOLE", "series-s".to_owned())]
        );
        assert!(vars("console = series x\n").is_empty(), "the default");
        assert_eq!(
            vars("safe_mode = on\n"),
            [("TEMPO_SAFE_MODE", "1".to_owned())]
        );
        assert_eq!(
            vars("stream_budget = 6 GB\ncard_budget = off\n"),
            [("TEMPO_STREAM_BUDGET", "6144".to_owned())]
        );
        // A number of MB that is no row's choice, as an earlier launcher kept it.
        assert_eq!(
            vars("card_budget = 7000\n"),
            [("TEMPO_CARD_BUDGET", "7000".to_owned())]
        );
    }
}
