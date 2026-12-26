//! The settings file: an ini of `key = value` lines under `[section]`
//! headers, with `;` or `#` comments. Kept as its lines, so that a value
//! changed from the menu or the launcher replaces its one line and every
//! comment stays. The layer reads it at the start (`tempo_hle::settings`).

use std::path::Path;

use super::{Page, SECTIONS, SETTINGS, Setting, When, laid_out};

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

impl File {
    pub fn parse(text: &str) -> File {
        let mut file = File {
            lines: text.lines().map(str::to_owned).collect(),
        };
        file.carry_over_sharpening();
        file
    }

    /// The two sharpeners of earlier files are one choice now. An upscaler's own
    /// (`upscaler_sharpening`, 0 to 1: NVIDIA Image Scaling after DLSS, RCAS within FSR, nothing
    /// after XeSS) becomes that sharpener at that strength; without one, the picture's
    /// (`luma_sharpen`, by the mask's weight) becomes LumaSharpen at the nearest strength
    /// (`tempo_gpu::sharpen`: a weight of 1.3 at full strength).
    fn carry_over_sharpening(&mut self) {
        let mut number = |key: &str| {
            let was = self.take(key)?;
            was.parse::<f64>()
                .ok()
                .filter(|v| *v > 0.0)
                .map(|v| (was, v))
        };
        let (upscalers, pictures) = (number("upscaler_sharpening"), number("luma_sharpen"));
        let value = |key: &str| Some(self.entries().filter(|e| e.key == key).last()?.value);
        if value("sharpener").is_some() {
            return;
        }
        let own = match value("upscaler").map(str::to_ascii_lowercase).as_deref() {
            Some("dlss" | "dlss-rr" | "1" | "3") => Some("nis"),
            Some("fsr" | "2") => Some("rcas"),
            _ => None,
        };
        let (sharpener, strength) = match (own, upscalers, pictures) {
            (Some(own), Some((strength, _)), _) => (own, strength),
            (_, _, Some((_, weight))) => {
                let strength = (weight / 1.3 * 10.0).round().clamp(1.0, 10.0) / 10.0;
                ("lumasharpen", strength.to_string())
            }
            _ => return,
        };
        self.set("sharpener", sharpener, Page::Display);
        self.set("sharpness", &strength, Page::Display);
    }

    /// The last value of `key`, whose every line goes with the comment right above it.
    fn take(&mut self, key: &str) -> Option<String> {
        let mut last = None;
        while let Some(i) = self
            .lines
            .iter()
            .rposition(|l| entry(l).is_some_and(|(k, _)| k == key))
        {
            let value = entry(&self.lines[i]).map(|(_, v)| v.to_owned());
            last = last.or(value);
            let above = self.lines[..i]
                .iter()
                .rev()
                .take_while(|l| l.trim().starts_with([';', '#']))
                .count();
            self.lines.drain(i - above..=i);
        }
        last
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
        let header = format!("[{}]", page.section());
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

/// A choice's earlier name in the file: the option's key, the name, the choice's text now.
const RENAMED: &[(&str, &str, &str)] = &[
    ("upscaler", "off", "the game's"),
    // DLSS with Ray Reconstruction, which is a row of its own ([`names_ray_reconstruction`]).
    ("upscaler", "dlss-rr", "dlss"),
    ("upscaler", "3", "dlss"),
    ("taa", "1", "on"),
    ("rt_local_shadows", "low", "off"),
    ("rt_reflection_rays", "quarter", "1 in 4 pixels"),
    ("rt_reflection_rays", "full", "1 a pixel"),
    ("vehicle_camera", "title's", "the game's"),
    ("ds_triggers", "auto", "on"),
    // DLSS's frame generation is Streamline's, whatever it was called.
    ("frame_generator", "skodar", "dlss"),
    ("frame_generator", "streamline", "dlss"),
    ("frame_generator", "4", "dlss"),
    ("console", "pc (experimental)", "series x"),
    ("console", "devkit (experimental)", "series x"),
];

/// The choice of `s` whose text is `value` (any case) or whose number it
/// is; `Some(None)` for `default`, `None` if it is neither.
pub fn pick(s: &Setting, value: &str) -> Option<Option<usize>> {
    if value.eq_ignore_ascii_case("default") {
        return Some(None);
    }
    let value = RENAMED
        .iter()
        .find(|(key, was, _)| *key == s.key && was.eq_ignore_ascii_case(value.trim()))
        .map_or(value, |(_, _, now)| now);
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

/// The file as it is written when there is none: every option a page shows, at its default.
pub fn default_text() -> String {
    let mut out = String::from(
        "; tempo's settings for this game. The launcher and the menu over the game (F10) show the same
; options and write each change here at once, keeping these comments.
;
; `default` leaves the game's own value, or tempo's for one of its options: with every key at
; default this file changes nothing. A variable of the environment that sets the same thing (each
; option names its own) wins over this file. Unknown keys and values not listed are reported in
; the log and ignored.
",
    );
    for page in Page::ALL {
        out.push_str(&format!("\n; {}\n[{}]\n", page.name(), page.section()));
        for section in SECTIONS.iter().filter(|s| s.page == page) {
            for placed in laid_out(page).filter(|p| p.section.id == section.id) {
                let s = placed.setting;
                out.push_str(&format!(
                    "\n; {}, {}. {}\n",
                    section.title, s.label, s.about
                ));
                let when = match s.when {
                    When::Now | When::Reset => "Takes effect at once.",
                    When::Start => "Takes effect at the next start.",
                };
                let mut tail = format!("Values: {}. {when}", values(s));
                if let Some(var) = s.env {
                    tail.push_str(&format!(" {var} wins over it."));
                }
                out.push_str(&format!("; {tail}\n{} = default\n", s.key));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picked(key: &str, value: &str) -> Option<&'static str> {
        let s = SETTINGS.iter().find(|s| s.key == key).unwrap();
        Some(match pick(s, value)? {
            Some(i) => s.choices[i].text,
            None => "default",
        })
    }

    #[test]
    fn an_earlier_file_s_names_are_read() {
        assert_eq!(picked("upscaler", "off"), Some("the game's"));
        assert_eq!(picked("upscaler", "dlss-rr"), Some("dlss"));
        assert_eq!(picked("taa", "1"), Some("on"));
        assert_eq!(picked("taa", "0"), Some("off"));
        assert_eq!(
            picked("rt_reflection_rays", "Quarter"),
            Some("1 in 4 pixels")
        );
        assert_eq!(picked("rt_local_shadows", "low"), Some("off"));
        assert_eq!(picked("decoration_resolution_shift", "1"), Some("1/2"));
        assert_eq!(picked("upscaler", "sometimes"), None);
        for (key, was, now) in RENAMED {
            assert_eq!(picked(key, was), Some(*now), "{key} = {was}");
        }
    }

    #[test]
    fn an_earlier_file_s_sharpening_goes_on_as_its_upscaler_s_sharpener() {
        let read = |text: &str| {
            let file = File::parse(text);
            assert!(File::parse(&file.text()).text() == file.text(), "once");
            let entries = file.entries().map(|e| format!("{}={}", e.key, e.value));
            entries.collect::<Vec<_>>().join(" ")
        };
        let both = "upscaler_sharpening = 0.3\nluma_sharpen = 0.4\n";
        assert_eq!(
            read(&format!("[upscaling]\nupscaler = dlss\n{both}")),
            "upscaler=dlss sharpener=nis sharpness=0.3"
        );
        assert_eq!(
            read(&format!("upscaler = FSR\n{both}")),
            "upscaler=FSR sharpener=rcas sharpness=0.3"
        );
        // It did nothing after XeSS, nor after the title's own: the picture's is left.
        assert_eq!(
            read(&format!("upscaler = xess\n{both}")),
            "upscaler=xess sharpener=lumasharpen sharpness=0.3"
        );
        assert_eq!(
            read("upscaler = dlss\nluma_sharpen = 1.0\nupscaler_sharpening = off\n"),
            "upscaler=dlss sharpener=lumasharpen sharpness=0.8"
        );
        assert_eq!(
            read("luma_sharpen = 0.65\n"),
            "sharpener=lumasharpen sharpness=0.5"
        );
        assert_eq!(read("upscaler_sharpening = 0.3\nluma_sharpen = off\n"), "");
        assert_eq!(
            read("upscaler = dlss\nupscaler_sharpening = default\n"),
            "upscaler=dlss"
        );
        // A choice of the new one's stands.
        assert_eq!(
            read(&format!("upscaler = dlss\nsharpener = cas\n{both}")),
            "upscaler=dlss sharpener=cas"
        );
        let left = File::parse("; mine\n\n; what it does\n; Values: off\nluma_sharpen = off\n");
        assert_eq!(left.text(), "; mine\n\n");
    }

    #[test]
    fn the_file_as_first_written_has_each_shown_option_once_at_default() {
        let file = File::parse(&default_text());
        assert_eq!(file.strays().count(), 0);
        let written: Vec<&str> = file.entries().map(|e| e.key).collect();
        let shown: Vec<&str> = super::super::placed()
            .iter()
            .map(|p| p.setting.key)
            .collect();
        assert_eq!(written, shown);
        assert!(file.entries().all(|e| e.value == "default"));
        assert!(file.launch_vars().is_empty());
    }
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
