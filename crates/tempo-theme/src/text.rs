//! The words tempo shows a player, in the player's language: the launcher's,
//! the settings menu's over the game, and the names and descriptions of the
//! settings.
//!
//! A text is written in the code in English, and that English text is its
//! key: [`tr`] gives the same text in the language in use, or the English
//! one where that language has none. A text with parts that change
//! ([`trf`]) holds `{0}`, `{1}`, ... where they go, so a language can put
//! them in its own order. What is not for a player (the log, a program's
//! output, an error of the system's) stays in English.
//!
//! Each language is a table of pairs, English then its own, in a file of
//! `text/`. The language is the `language` option of the settings
//! (`TEMPO_LANGUAGE` for a run), and Windows' own display language where
//! that is left at `auto`.
//!
//! To add a text: write it in the code inside `tr("...")`, `trf("...", ..)`
//! or [`key`], and add its pair to every table (the tests name what is
//! missing). To add a language: a table of its own with every key, a
//! variant of [`Language`], and its name in `tempo_game::settings::shown`.
//!
//! A table's file says whether a native speaker has reviewed it; most were
//! written without one, and corrections are welcome.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

mod de;
mod es;
mod fr;
mod it;
mod ja;
mod pt_br;
mod ru;
mod zh_cn;

/// A language's table: a text in English, and in the language.
type Table = &'static [(&'static str, &'static str)];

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

    fn table(self) -> Table {
        match self {
            Language::En => &[],
            Language::PtBr => pt_br::TEXT,
            Language::Es => es::TEXT,
            Language::Fr => fr::TEXT,
            Language::De => de::TEXT,
            Language::It => it::TEXT,
            Language::Ru => ru::TEXT,
            Language::ZhCn => zh_cn::TEXT,
            Language::Ja => ja::TEXT,
        }
    }

    /// The table as a map, made the first time the language is used.
    fn map(self) -> &'static HashMap<&'static str, &'static str> {
        static MAPS: [OnceLock<HashMap<&'static str, &'static str>>; 9] =
            [const { OnceLock::new() }; 9];
        MAPS[self as usize].get_or_init(|| self.table().iter().copied().collect())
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

/// `text` in the language in use; `text` itself where the language has
/// none for it.
pub fn tr(text: &str) -> &str {
    language().map().get(text).copied().unwrap_or(text)
}

/// `text` in the language in use, its `{0}`, `{1}`, ... replaced by `with`'s
/// items in that order.
pub fn trf(text: &str, with: &[&dyn Display]) -> String {
    fill(tr(text), with)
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

/// Marks `text` as one a language's table holds, where it is shown through
/// [`tr`] elsewhere (a field of a table, an arm of a match).
pub const fn key(text: &'static str) -> &'static str {
    text
}

/// Whether the tables hold `text` (the Brazilian Portuguese one is asked:
/// the tests hold every table to its keys).
pub fn known(text: &str) -> bool {
    Language::PtBr.map().contains_key(text)
}

/// The texts `source` (a Rust file) shows through [`tr`], [`trf`] or
/// [`key`]: the string that is their first argument. For the tests of the
/// crates that show texts, which hold each to the tables.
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

    #[test]
    fn every_language_has_every_key_once() {
        let keys: Vec<&str> = pt_br::TEXT.iter().map(|(k, _)| *k).collect();
        for language in Language::ALL.into_iter().skip(1) {
            let table = language.table();
            let mut seen = std::collections::HashSet::new();
            for (k, _) in table {
                assert!(seen.insert(*k), "{language:?} has {k:?} twice");
                assert!(keys.contains(k), "{language:?} has {k:?}, which is no key");
            }
            for k in &keys {
                assert!(seen.contains(k), "{language:?} lacks {k:?}");
            }
        }
    }

    #[test]
    fn a_text_keeps_its_places_in_every_language() {
        for language in Language::ALL.into_iter().skip(1) {
            for (k, v) in language.table() {
                assert!(!v.trim().is_empty(), "{language:?}: {k:?} is empty");
                assert_eq!(places(k), places(v), "{language:?}: {k:?}");
            }
        }
    }

    #[test]
    fn the_places_are_filled_in_the_text_s_own_order() {
        assert_eq!(fill("{1} of {0}", &[&3, &"x"]), "x of 3");
        assert_eq!(fill("{0}%", &[&50]), "50%");
        // No such item, and braces that are no place, stay as written.
        assert_eq!(fill("{2} {a} {", &[&1]), "{2} {a} {");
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
            ui.label(tr("Play"));
            let a = trf(
                "{0} of {1} \"lines\"",
                &[&1, &2],
            );
            const B: &str = key("\u{2039} Back");
            let not = str("no"); look::key(painter, "no");
            let dynamic = tr(label);
        "#;
        assert_eq!(
            literals(source),
            ["Play", "{0} of {1} \"lines\"", "\u{2039} Back"]
        );
    }
}
