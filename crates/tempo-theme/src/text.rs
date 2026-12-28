//! The words tempo shows a player, in the player's language: the launcher's,
//! the settings menu's over the game, and the names and descriptions of the
//! settings.
//!
//! A text has an id, which stays when its words change: `launcher.play.play`,
//! `menu.reset`, `settings.hdr_peak.about`. Each language, English too, is a
//! file of `locales/` (`en.json`, `pt-BR.json`, ...): one JSON object, an id
//! and its text to a line, sorted by id. The files are part of the program
//! as it is built; nothing is read from the disk as it runs.
//!
//! [`tr`] gives an id's text in the language in use, or the English one
//! where that language has none. A text with parts that change ([`trf`])
//! holds `{0}`, `{1}`, ... where they go, so a language can put them in its
//! own order. What is not for a player (the log, a program's output, an
//! error of the system's) stays in English, written in the code.
//!
//! The ids are named by where the text is shown: `launcher.<page>.`,
//! `menu.`, `picker.`, `overlay.`, and `common.` for one shown in more than
//! one of them. The settings' own (`tempo_game::settings`) are made from
//! what the tables there already name: `settings.<key>.label` and `.about`,
//! `pages.<section>.name`, `sections.<id>` and `choices.<the choice's text
//! in the file>`. Those tables keep their English, which the settings file's
//! comments use, so [`tr_or`] is given it, and a test of the launcher's holds
//! `en.json` to it.
//!
//! The language is the `language` option of the settings (`TEMPO_LANGUAGE`
//! for a run), and Windows' own display language where that is left at
//! `auto`.
//!
//! To add a text: give it an id inside `tr("...")`, `trf("...", ..)` or
//! [`key`], and add the id with its text to `en.json` and to every other
//! file (the tests name what is missing, and an id no code shows). To
//! change a text's English words, change them in `en.json` alone. To add a
//! language: a file of its own with every id, a variant of [`Language`],
//! and its name in `tempo_game::settings::shown`.
//!
//! Brazilian Portuguese, Spanish, French, German, Italian, Russian,
//! Simplified Chinese and Japanese were written without a native speaker's
//! review, and corrections are welcome.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// A language's texts by their ids.
type Table = HashMap<String, String>;

/// The variable that names the language of a run: a [`Language::code`], or
/// `auto` (or nothing) for Windows' own.
pub const VARIABLE: &str = "TEMPO_LANGUAGE";

/// A language the texts are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    En,
    PtBr,
    Es,
    Fr,
    De,
    It,
    Ru,
    ZhCn,
    Ja,
}

impl Language {
    pub const ALL: [Language; 9] = [
        Language::En,
        Language::PtBr,
        Language::Es,
        Language::Fr,
        Language::De,
        Language::It,
        Language::Ru,
        Language::ZhCn,
        Language::Ja,
    ];

    /// The language's value in the settings file and in [`VARIABLE`].
    pub fn code(self) -> &'static str {
        match self {
            Language::En => "en",
            Language::PtBr => "pt-br",
            Language::Es => "es",
            Language::Fr => "fr",
            Language::De => "de",
            Language::It => "it",
            Language::Ru => "ru",
            Language::ZhCn => "zh-cn",
            Language::Ja => "ja",
        }
    }

    /// The language's name, in the language itself.
    pub fn name(self) -> &'static str {
        match self {
            Language::En => "English",
            Language::PtBr => "Português (Brasil)",
            Language::Es => "Español",
            Language::Fr => "Français",
            Language::De => "Deutsch",
            Language::It => "Italiano",
            Language::Ru => "Русский",
            Language::ZhCn => "简体中文",
            Language::Ja => "日本語",
        }
    }

    /// The language of `code`, any case; `None` for `auto` and for a code
    /// of no language here.
    pub fn from_code(code: &str) -> Option<Language> {
        Language::ALL
            .into_iter()
            .find(|l| l.code().eq_ignore_ascii_case(code.trim()))
    }

    /// The language Windows shows its own interface in, where it is one of
    /// these; English otherwise. Portuguese of any country is the
    /// Brazilian; of the Chinese ones only the simplified is here.
    pub fn system() -> Language {
        // SAFETY: the call takes nothing and returns a number.
        let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
        Language::of_windows(id)
    }

    /// The language of a Windows language identifier: its low ten bits are
    /// the language, the rest the country or script.
    fn of_windows(id: u16) -> Language {
        match id & 0x3FF {
            0x16 => Language::PtBr,
            0x0A => Language::Es,
            0x0C => Language::Fr,
            0x07 => Language::De,
            0x10 => Language::It,
            0x19 => Language::Ru,
            0x11 => Language::Ja,
            // zh-CN and zh-SG: the simplified script.
            0x04 if matches!(id, 0x0804 | 0x1004) => Language::ZhCn,
            _ => Language::En,
        }
    }

    /// The language's file of `locales/`, as it was when the program was built.
    fn file(self) -> &'static str {
        match self {
            Language::En => include_str!("../locales/en.json"),
            Language::PtBr => include_str!("../locales/pt-BR.json"),
            Language::Es => include_str!("../locales/es.json"),
            Language::Fr => include_str!("../locales/fr.json"),
            Language::De => include_str!("../locales/de.json"),
            Language::It => include_str!("../locales/it.json"),
            Language::Ru => include_str!("../locales/ru.json"),
            Language::ZhCn => include_str!("../locales/zh-CN.json"),
            Language::Ja => include_str!("../locales/ja.json"),
        }
    }

    /// The language's texts, read from its file the first time the language is used. The
    /// file is the program's own and the tests read every one: one that is no JSON object
    /// of texts is a fault of the build.
    fn table(self) -> &'static Table {
        static TABLES: [OnceLock<Table>; 9] = [const { OnceLock::new() }; 9];
        TABLES[self as usize].get_or_init(|| {
            serde_json::from_str(self.file())
                .unwrap_or_else(|e| panic!("locales: the file of {self:?} is not read: {e}"))
        })
    }

    /// The text of `id` in the language, where its file has one.
    pub fn text(self, id: &str) -> Option<&'static str> {
        self.table().get(id).map(String::as_str)
    }
}

/// The language in use, as [`Language::ALL`]'s index plus one; 0 until it
/// is first asked for or set.
static NOW: AtomicU8 = AtomicU8::new(0);

/// Sets the language in use.
pub fn set(language: Language) {
    NOW.store(language as u8 + 1, Ordering::Relaxed);
}

/// The language in use: the one [`set`], else the one [`VARIABLE`] names,
/// else Windows' own.
pub fn language() -> Language {
    match NOW.load(Ordering::Relaxed) {
        0 => {
            let asked = std::env::var(VARIABLE).ok();
            let language = asked
                .as_deref()
                .and_then(Language::from_code)
                .unwrap_or_else(Language::system);
            set(language);
            language
        }
        n => Language::ALL[usize::from(n) - 1],
    }
}

/// The text of `id` in the language in use, else in English; `id` itself where it is none's
/// (the tests hold every id the code shows to the files).
pub fn tr(id: &str) -> &str {
    tr_or(id, id)
}

/// The text of `id` in the language in use, else in English; `english` where the files have
/// no such id: a text of the settings' tables, which hold their English themselves.
pub fn tr_or<'a>(id: &str, english: &'a str) -> &'a str {
    language()
        .text(id)
        .or_else(|| Language::En.text(id))
        .unwrap_or(english)
}

/// The text of `id` in the language in use, its `{0}`, `{1}`, ... replaced by `with`'s
/// items in that order.
pub fn trf(id: &str, with: &[&dyn Display]) -> String {
    fill(tr(id), with)
}

/// `text` with each `{n}` replaced by `with[n]`; one past `with`'s end stays
/// as written.
fn fill(text: &str, with: &[&dyn Display]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let item = after
            .split_once('}')
            .and_then(|(n, tail)| Some((with.get(n.parse::<usize>().ok()?)?, tail)));
        match item {
            Some((value, tail)) => {
                let _ = write!(out, "{value}");
                rest = tail;
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A moment on this computer's calendar and clock, as a player reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    pub year: u16,
    /// 1 to 12.
    pub month: u8,
    /// 1 to 31.
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
}

impl Moment {
    /// `time` in this computer's time zone; `None` where Windows cannot say it.
    pub fn local(time: std::time::SystemTime) -> Option<Moment> {
        use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
        use windows_sys::Win32::System::Time::{
            FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime,
        };
        // FILETIME counts 100 ns from 1601; the Unix epoch is 11,644,473,600 s after it.
        let since = time.duration_since(std::time::UNIX_EPOCH).ok()?;
        let ticks =
            (since.as_secs() + 11_644_473_600) * 10_000_000 + u64::from(since.subsec_nanos() / 100);
        let file = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        // SAFETY: plain conversions into structures of ours.
        let local = unsafe {
            let mut utc: SYSTEMTIME = std::mem::zeroed();
            let mut local: SYSTEMTIME = std::mem::zeroed();
            if FileTimeToSystemTime(&file, &mut utc) == 0
                || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
            {
                return None;
            }
            local
        };
        Some(Moment {
            year: local.wYear,
            month: local.wMonth as u8,
            day: local.wDay as u8,
            hour: local.wHour as u8,
            minute: local.wMinute as u8,
        })
    }

    /// Now, on this computer's clock.
    pub fn now() -> Option<Moment> {
        Moment::local(std::time::SystemTime::now())
    }

    /// Days since 1970-01-01 (from Howard Hinnant's `days_from_civil`, public domain).
    fn days(self) -> i64 {
        let (m, d) = (i64::from(self.month), i64::from(self.day));
        let y = i64::from(self.year) - i64::from(m <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }
}

/// When `then` was, said from `now`: today, yesterday or a weekday of the last week with the
/// time ("today at 09:12", "on Saturday at 16:05"), else the date ("on 12/14/2026").
pub fn when(then: Moment, now: Moment) -> String {
    let clock = format!("{:02}:{:02}", then.hour, then.minute);
    // 1970-01-01 was a Thursday.
    const WEEKDAYS: [&str; 7] = [
        key("common.on_thursday_at"),
        key("common.on_friday_at"),
        key("common.on_saturday_at"),
        key("common.on_sunday_at"),
        key("common.on_monday_at"),
        key("common.on_tuesday_at"),
        key("common.on_wednesday_at"),
    ];
    match now.days() - then.days() {
        0 => trf("common.today_at", &[&clock]),
        1 => trf("common.yesterday_at", &[&clock]),
        2..=6 => trf(WEEKDAYS[then.days().rem_euclid(7) as usize], &[&clock]),
        _ => trf(
            "common.on_date",
            &[
                &format!("{:02}", then.day),
                &format!("{:02}", then.month),
                &then.year,
            ],
        ),
    }
}

/// Marks `id` as a text's, where it is shown through [`tr`] elsewhere (a field of a table,
/// an arm of a match).
pub const fn key(id: &'static str) -> &'static str {
    id
}

/// Whether `id` is a text's (the English file is asked: the tests hold every file to its
/// ids).
pub fn known(id: &str) -> bool {
    Language::En.text(id).is_some()
}

/// The English text of `id`, where it is a text's.
pub fn english(id: &str) -> Option<&'static str> {
    Language::En.text(id)
}

/// Every id, in no order: for the tests of the crates that show texts.
pub fn ids() -> impl Iterator<Item = &'static str> {
    Language::En.table().keys().map(String::as_str)
}

/// The ids `source` (a Rust file) shows through [`tr`], [`trf`] or [`key`]: the string that
/// is their first argument. For the tests of the crates that show texts, which hold each
/// to the files.
pub fn literals(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    for call in ["tr(", "trf(", "key("] {
        let mut from = 0;
        while let Some(at) = source[from..].find(call) {
            let start = from + at;
            from = start + call.len();
            let before = source[..start].chars().next_back();
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let inside = source[from..].trim_start();
            if let Some(body) = inside.strip_prefix('"')
                && let Some(text) = literal(body)
            {
                found.push(text);
            }
        }
    }
    found
}

/// The string literal whose text starts at `body` (after its opening
/// quote), its escapes read.
fn literal(body: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = body.chars();
    loop {
        match chars.next()? {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                'u' => {
                    let code: String = chars.by_ref().skip(1).take_while(|c| *c != '}').collect();
                    out.push(char::from_u32(u32::from_str_radix(&code, 16).ok()?)?);
                }
                // A line that goes on in the next: its leading blanks are not the text's.
                '\n' => {
                    let rest = chars.as_str().trim_start();
                    chars = rest.chars();
                }
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `{n}` of `text`, sorted.
    fn places(text: &str) -> Vec<&str> {
        let mut found: Vec<&str> = text
            .match_indices('{')
            .filter_map(|(at, _)| {
                let n = text[at + 1..].split_once('}')?.0;
                n.parse::<usize>().ok().map(|_| n)
            })
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    }

    /// The ids of a file as its lines write them: one `"id": "text"` to a line.
    fn written(file: &str) -> Vec<&str> {
        file.lines()
            .filter_map(|line| {
                line.trim_start()
                    .strip_prefix('"')?
                    .split_once("\": \"")
                    .map(|p| p.0)
            })
            .collect()
    }

    #[test]
    fn every_language_has_every_id_once() {
        let english = Language::En.table();
        assert!(!english.is_empty());
        for language in Language::ALL {
            let table = language.table();
            let lines = written(language.file());
            // (a JSON object read into a map keeps the last of an id written twice)
            let mut seen = std::collections::HashSet::new();
            for id in &lines {
                assert!(seen.insert(*id), "{language:?} has {id:?} twice");
            }
            assert_eq!(lines.len(), table.len(), "{language:?}: an id to a line");
            let mut sorted = lines.clone();
            sorted.sort_unstable();
            assert_eq!(lines, sorted, "{language:?}: its ids are not in order");
            for id in table.keys() {
                assert!(
                    english.contains_key(id),
                    "{language:?} has {id:?}, which is no id"
                );
            }
            for id in english.keys() {
                assert!(table.contains_key(id), "{language:?} lacks {id:?}");
            }
        }
    }

    #[test]
    fn an_id_is_lower_case_words_joined_by_dots() {
        for id in ids() {
            let parts: Vec<&str> = id.split('.').collect();
            let word = |p: &&str| {
                !p.is_empty()
                    && p.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            };
            assert!(parts.len() >= 2 && parts.iter().all(word), "{id:?}");
        }
    }

    #[test]
    fn a_text_keeps_its_places_in_every_language() {
        let english = Language::En.table();
        for language in Language::ALL {
            for (id, text) in language.table() {
                assert!(!text.trim().is_empty(), "{language:?}: {id:?} is empty");
                assert_eq!(places(&english[id]), places(text), "{language:?}: {id:?}");
            }
        }
    }

    /// The Rust sources below `dir`, read.
    fn sources(dir: &std::path::Path, out: &mut String) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|x| x == "rs") {
                out.push_str(&std::fs::read_to_string(path).unwrap());
            }
        }
    }

    #[test]
    fn every_id_is_shown_by_some_code() {
        // The settings' ids are made from their tables (`tempo_game::settings::shown`), and the
        // benchmark's scenes' from the list of scenes; the launcher's tests and `tempo`'s hold
        // those to the tables. Every other is written in a source.
        const MADE: [&str; 5] = [
            "settings.",
            "pages.",
            "sections.",
            "choices.",
            "benchmark.scenes.",
        ];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut all = String::new();
        sources(&root.join("apps"), &mut all);
        sources(&root.join("crates"), &mut all);
        let mut unused: Vec<&str> = ids()
            .filter(|id| !MADE.iter().any(|made| id.starts_with(made)))
            .filter(|id| !all.contains(&format!("\"{id}\"")))
            .collect();
        unused.sort_unstable();
        assert!(unused.is_empty(), "ids no code shows: {unused:#?}");
    }

    #[test]
    fn the_places_are_filled_in_the_text_s_own_order() {
        assert_eq!(fill("{1} of {0}", &[&3, &"x"]), "x of 3");
        assert_eq!(fill("{0}%", &[&50]), "50%");
        // No such item, and braces that are no place, stay as written.
        assert_eq!(fill("{2} {a} {", &[&1]), "{2} {a} {");
    }

    #[test]
    fn a_moment_is_said_by_how_long_ago_it_was() {
        // In the language of the run (the tests share it, and none changes it): English says
        // "today at 09:12", "on Saturday at 16:05", "on 12/14/2026".
        let at = |day: u8, hour: u8, minute: u8| Moment {
            year: 2026,
            month: 12,
            day,
            hour,
            minute,
        };
        // 2026-12-21 is a Monday.
        let now = at(21, 10, 0);
        assert_eq!(
            when(at(21, 9, 12), now),
            trf("common.today_at", &[&"09:12"])
        );
        assert_eq!(
            when(at(20, 21, 40), now),
            trf("common.yesterday_at", &[&"21:40"])
        );
        assert_eq!(
            when(at(19, 16, 5), now),
            trf("common.on_saturday_at", &[&"16:05"])
        );
        assert_eq!(
            when(at(15, 8, 0), now),
            trf("common.on_tuesday_at", &[&"08:00"])
        );
        assert_eq!(
            when(at(14, 8, 0), now),
            trf("common.on_date", &[&"14", &"12", &2026])
        );
        let new_year = Moment {
            year: 2027,
            month: 1,
            day: 1,
            hour: 0,
            minute: 30,
        };
        assert_eq!(
            when(at(31, 23, 0), new_year),
            trf("common.yesterday_at", &[&"23:00"])
        );
    }

    #[test]
    fn a_code_names_its_language_and_auto_none() {
        for language in Language::ALL {
            assert_eq!(Language::from_code(language.code()), Some(language));
        }
        assert_eq!(Language::from_code("PT-BR"), Some(Language::PtBr));
        assert_eq!(Language::from_code("auto"), None);
        assert_eq!(Language::from_code(""), None);
    }

    #[test]
    fn windows_languages_are_ours_where_we_have_them() {
        assert_eq!(Language::of_windows(0x0416), Language::PtBr);
        assert_eq!(Language::of_windows(0x0816), Language::PtBr);
        assert_eq!(Language::of_windows(0x0409), Language::En);
        assert_eq!(Language::of_windows(0x0804), Language::ZhCn);
        // Traditional Chinese has no table.
        assert_eq!(Language::of_windows(0x0404), Language::En);
        assert_eq!(Language::of_windows(0x0411), Language::Ja);
        assert_eq!(Language::of_windows(0x0413), Language::En);
    }

    #[test]
    fn the_texts_of_a_source_are_found_with_their_escapes_read() {
        let source = r#"
            ui.label(tr("a.play"));
            let a = trf(
                "a.of \"lines\"",
                &[&1, &2],
            );
            const B: &str = key("\u{2039} back");
            let not = str("no"); look::key(painter, "no");
            let dynamic = tr(label);
        "#;
        assert_eq!(
            literals(source),
            ["a.play", "a.of \"lines\"", "\u{2039} back"]
        );
    }
}
