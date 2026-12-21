//! The layer's `TEMPO_*` switches, read from the environment.
//!
//! The switch words: `1`, `on`, `true` and `yes` turn a switch on; `0`,
//! `off`, `false`, `no` and an empty value turn it off. Any other value turns
//! the switch on, with a warning. A word variable ([`word`]) takes one of the
//! words its reader lists. Both ignore case, and surrounding whitespace,
//! which cmd keeps: `set TEMPO_X=0 && ...` stores `"0 "`.
//!
//! A switch is declared where it is read, once, as a `static` of one of the
//! kinds here ([`Flag`], [`Word`], [`Number`], [`Text`]), or with the macro of
//! its kind where it is read at one place ([`flag!`], [`word!`], [`number!`],
//! [`text!`]). Each reads the environment at its first call and keeps the
//! value: after that a read is one atomic load, with no lock and no
//! allocation. A switch the layer itself changes while it runs is read with
//! `now`, which reads it again. `docs/switches.md` lists every switch (a test
//! of the workspace checks it against the sources).
//!
//! One [`Flag`] may be held by the program instead ([`hold`]): a paired
//! measurement alternates it while the layer runs, and [`Flag::get`] then
//! answers what is held, not what it read. That costs every other read one
//! more atomic load.
//!
//! The words and [`on`], [`word`]: from larpcity (174ff25; GPL-3.0-or-later).

use std::ffi::OsStr;
use std::str::FromStr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

/// What [`hold`] holds its switch at: 0 nothing held, 1 off, 2 on.
static HELD: AtomicU8 = AtomicU8::new(0);
/// The switch [`hold`] holds: one name for the life of the process.
static HELD_NAME: OnceLock<String> = OnceLock::new();
/// Reads of the held switch that [`hold`] answered.
static HELD_READS: AtomicU64 = AtomicU64::new(0);

/// Holds the on/off switch `name` at `on` from now, whatever the environment
/// says, until the next call: every [`Flag::get`] of that name answers `on`
/// (so does the [`flag!`] macro). One switch can be held in a process: a
/// second name panics.
///
/// Only a read made at each use follows it. A reader that keeps the answer
/// (a `OnceLock` of its own, a field set when an object is made) or reads
/// with [`Flag::now`] or [`on`] does not, and [`held_reads`] stays where it
/// was. The caller answers for the switch being one whose two paths may
/// change places while the layer runs.
pub fn hold(name: &str, on: bool) {
    let kept = HELD_NAME.get_or_init(|| name.to_owned());
    assert!(
        kept == name,
        "one switch is held in a process: {kept} is, {name} asked"
    );
    HELD.store(if on { 2 } else { 1 }, Ordering::Relaxed);
}

/// How many reads [`hold`] has answered so far: none in a stretch of the run
/// means nothing there read the held switch at its use.
pub fn held_reads() -> u64 {
    HELD_READS.load(Ordering::Relaxed)
}

/// The held answer for the switch `name`, if it is the one held.
fn held(name: &str) -> Option<bool> {
    let at = HELD.load(Ordering::Relaxed);
    if at == 0 || HELD_NAME.get().map(String::as_str) != Some(name) {
        return None;
    }
    HELD_READS.fetch_add(1, Ordering::Relaxed);
    Some(at == 2)
}

/// Read the switch `name` from the environment: off when unset or an off
/// word, on for an on word, and on with a warning for any other value. Each
/// call reads the variable again and warns again, so a caller that needs a
/// fixed answer caches it.
pub fn on(name: &str) -> bool {
    value_on(name, std::env::var_os(name).as_deref())
}

/// Read a switch from a value already read, as [`on`] does; `name` is only
/// for the warning.
fn value_on(name: &str, value: Option<&OsStr>) -> bool {
    match said(value) {
        Said::Unset | Said::Off => false,
        Said::On => true,
        Said::Unknown(value) => {
            tracing::warn!("{name}: {value:?} is not a switch word, read as on; use 1 or 0");
            true
        }
    }
}

/// Read the word variable `name` from the environment: the one of `words`
/// it is set to, `None` when unset or empty, and `None` with a warning for
/// any other value (the caller decides what `None` means). Each call reads the variable again and warns again, so
/// a caller that needs a fixed answer caches it.
pub fn word<'a>(name: &str, words: &[&'a str]) -> Option<&'a str> {
    word_in(name, std::env::var_os(name).as_deref(), words)
}

/// Read a word variable from a value already read, as [`word`] does; `name`
/// is only for the warning. For a reader that keeps its own value parser.
pub fn word_in<'a>(name: &str, value: Option<&OsStr>, words: &[&'a str]) -> Option<&'a str> {
    let raw = value?;
    let lossy = raw.to_string_lossy();
    let said = lossy.trim();
    if said.is_empty() {
        return None;
    }
    let found = words.iter().copied().find(|w| w.eq_ignore_ascii_case(said));
    if found.is_none() {
        let list = words.join(", ");
        tracing::warn!("{name}: {raw:?} is none of {list}; ignored");
    }
    found
}

/// What a word or number switch whose default is one of its own values holds: `default` where
/// the environment does not name `name`, nothing where it is set empty or to `off` in any case
/// (the default turned off: the reader's older way), else its value without the surrounding
/// whitespace. Each call reads the variable again, so a caller that needs a fixed answer caches
/// it.
pub fn value_or(name: &str, default: &str) -> Option<String> {
    value_or_in(std::env::var_os(name).as_deref(), default)
}

/// [`value_or`] of a value already read.
fn value_or_in(value: Option<&OsStr>, default: &str) -> Option<String> {
    let Some(raw) = value else {
        return Some(default.to_owned());
    };
    let lossy = raw.to_string_lossy();
    let said = lossy.trim();
    (!said.is_empty() && !said.eq_ignore_ascii_case("off")).then(|| said.to_owned())
}

include!(concat!(env!("OUT_DIR"), "/names.rs"));

/// Names that were switches once, without their `TEMPO_`, and what became of each: said where
/// the environment still sets one ([`strangers`]).
const RETIRED: &[(&str, &str)] = &[
    (
        "DEFAULTS_OFF",
        "each default is its own switch's now: set that switch to off",
    ),
    ("ROOT_SHARE", GONE_UNMEASURED_GAIN),
    ("OBJECT_ONCE", GONE_UNMEASURED_GAIN),
    ("PREALLOC", GONE_UNMEASURED_GAIN),
    ("OPT_LIST_REUSE", GONE_UNMEASURED_GAIN),
    ("FAST_HEAP_TABLES", GONE_UNMEASURED_GAIN),
    ("OPT_VIEW_MIRROR", GONE_UNMEASURED_GAIN),
    ("SPIN_YIELD", GONE_UNMEASURED_GAIN),
    ("TABLE_LOCKS", GONE_UNMEASURED_GAIN),
];
const GONE_UNMEASURED_GAIN: &str = "an experiment measured without a gain, taken out on 2026-12-21";

/// A `TEMPO_*` variable the environment sets that no switch reads.
#[derive(Debug, PartialEq, Eq)]
pub struct Stranger {
    pub name: String,
    /// What became of it, where it was a switch once.
    pub retired: Option<&'static str>,
    /// The switch whose name is one or two letters away, where there is one: a slip of the hand.
    pub near: Option<&'static str>,
}

/// The `TEMPO_*` variables of the environment that no switch reads: a name the documents do
/// not list (`docs/switches.md`, `docs/bandaid.md`), so a slip in a name, or a switch that is
/// gone, does not pass for a run with the switch set. `TEMPO_TEST_*` are the tests' own.
pub fn strangers() -> Vec<Stranger> {
    strangers_in(std::env::vars_os().filter_map(|(name, _)| name.into_string().ok()))
}

/// [`strangers`] of names already read.
fn strangers_in(set: impl Iterator<Item = String>) -> Vec<Stranger> {
    let mut found: Vec<Stranger> = set
        .filter(|name| name.starts_with("TEMPO_") && !name.starts_with("TEMPO_TEST_"))
        .filter(|name| NAMES.binary_search(&name.as_str()).is_err())
        .map(|name| {
            let retired = RETIRED
                .iter()
                .find(|(was, _)| name.strip_prefix("TEMPO_") == Some(was))
                .map(|&(_, became)| became);
            let near = match retired {
                Some(_) => None,
                None => NAMES
                    .iter()
                    .copied()
                    .map(|known| (distance(&name, known), known))
                    .filter(|&(d, _)| d <= 2)
                    .min()
                    .map(|(_, known)| known),
            };
            Stranger {
                name,
                retired,
                near,
            }
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// The edits (a letter put in, taken out or changed) between two names.
fn distance(a: &str, b: &str) -> usize {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, &x) in a.iter().enumerate() {
        let mut before = row[0];
        row[0] = i + 1;
        for (j, &y) in b.iter().enumerate() {
            let here = (before + usize::from(x != y))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            before = row[j + 1];
            row[j + 1] = here;
        }
    }
    row[b.len()]
}

/// An on/off switch: off when unset if declared [`Flag::off`], on if declared
/// [`Flag::on`]; set, an on or off word ([`on`]).
pub struct Flag {
    name: &'static str,
    default: bool,
    value: OnceLock<bool>,
}

impl Flag {
    /// A switch that is off unless turned on.
    pub const fn off(name: &'static str) -> Self {
        Self {
            name,
            default: false,
            value: OnceLock::new(),
        }
    }

    /// A switch that is on unless turned off (an off word, or an empty value).
    pub const fn on(name: &'static str) -> Self {
        Self {
            name,
            default: true,
            value: OnceLock::new(),
        }
    }

    /// Whether it is on, as read at the first call; while the program holds
    /// this switch ([`hold`]), what it is held at.
    pub fn get(&self) -> bool {
        if let Some(on) = held(self.name) {
            return on;
        }
        *self.value.get_or_init(|| self.now())
    }

    /// Whether it is on, read from the environment now.
    pub fn now(&self) -> bool {
        let value = std::env::var_os(self.name);
        match said(value.as_deref()) {
            Said::Unset => self.default,
            _ => value_on(self.name, value.as_deref()),
        }
    }

    pub const fn name(&self) -> &'static str {
        self.name
    }
}

/// A variable that takes one of a few words ([`word`]): the word it was set
/// to, or `None` (unset, empty, or none of the words, with a warning).
pub struct Word {
    name: &'static str,
    words: &'static [&'static str],
    value: OnceLock<Option<&'static str>>,
}

impl Word {
    pub const fn new(name: &'static str, words: &'static [&'static str]) -> Self {
        Self {
            name,
            words,
            value: OnceLock::new(),
        }
    }

    /// The word it was set to, as read at the first call.
    pub fn get(&self) -> Option<&'static str> {
        *self.value.get_or_init(|| self.now())
    }

    /// The word it is set to, read from the environment now.
    pub fn now(&self) -> Option<&'static str> {
        word(self.name, self.words)
    }

    /// Whether it was set to `word` (one of its words).
    pub fn is(&self, word: &str) -> bool {
        debug_assert!(
            self.words.contains(&word),
            "{}: {word} is none of its words",
            self.name
        );
        self.get() == Some(word)
    }

    pub const fn name(&self) -> &'static str {
        self.name
    }
}

/// A variable that holds a number: `None` when unset or empty, and when it
/// does not parse (with a warning). Surrounding whitespace is ignored.
pub struct Number<T: 'static> {
    name: &'static str,
    value: OnceLock<Option<T>>,
}

impl<T: FromStr + Copy + Send + Sync + 'static> Number<T> {
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            value: OnceLock::new(),
        }
    }

    /// The number, as read at the first call.
    pub fn get(&self) -> Option<T> {
        *self.value.get_or_init(|| self.now())
    }

    /// The number, read from the environment now.
    pub fn now(&self) -> Option<T> {
        number_in(self.name, std::env::var_os(self.name).as_deref())
    }

    pub const fn name(&self) -> &'static str {
        self.name
    }
}

/// Read a number from a value already read, as [`Number`] does; `name` is
/// only for the warning.
fn number_in<T: FromStr>(name: &str, value: Option<&OsStr>) -> Option<T> {
    let raw = value?;
    let lossy = raw.to_string_lossy();
    let said = lossy.trim();
    if said.is_empty() {
        return None;
    }
    let parsed = said.parse().ok();
    if parsed.is_none() {
        tracing::warn!("{name}: {raw:?} is not a number; ignored");
    }
    parsed
}

/// A variable that holds text (a path, a list, a value its reader parses):
/// `None` when unset or empty; the text without surrounding whitespace.
pub struct Text {
    name: &'static str,
    value: OnceLock<Option<String>>,
}

impl Text {
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            value: OnceLock::new(),
        }
    }

    /// The text, as read at the first call.
    pub fn get(&self) -> Option<&str> {
        self.value.get_or_init(|| self.now()).as_deref()
    }

    /// The text, read from the environment now.
    pub fn now(&self) -> Option<String> {
        let raw = std::env::var_os(self.name)?;
        let text = raw.to_string_lossy();
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }

    pub const fn name(&self) -> &'static str {
        self.name
    }
}

/// Whether the switch `$name` is on, read once at this place ([`Flag`]): off
/// unless turned on, or with `, on`, on unless turned off.
#[macro_export]
macro_rules! flag {
    ($name:literal) => {{
        static SWITCH: $crate::Flag = $crate::Flag::off($name);
        SWITCH.get()
    }};
    ($name:literal, on) => {{
        static SWITCH: $crate::Flag = $crate::Flag::on($name);
        SWITCH.get()
    }};
}

/// The word the variable `$name` was set to, one of `$words`, read once at
/// this place ([`Word`]).
#[macro_export]
macro_rules! word {
    ($name:literal, [$($word:literal),+ $(,)?]) => {{
        static SWITCH: $crate::Word = $crate::Word::new($name, &[$($word),+]);
        SWITCH.get()
    }};
}

/// The number the variable `$name` holds, as a `$ty`, read once at this
/// place ([`Number`]).
#[macro_export]
macro_rules! number {
    ($name:literal, $ty:ty) => {{
        static SWITCH: $crate::Number<$ty> = $crate::Number::new($name);
        SWITCH.get()
    }};
}

/// The text the variable `$name` holds, read once at this place ([`Text`]).
#[macro_export]
macro_rules! text {
    ($name:literal) => {{
        static SWITCH: $crate::Text = $crate::Text::new($name);
        SWITCH.get()
    }};
}

/// What a switch's raw value says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Said<'a> {
    Unset,
    Off,
    On,
    Unknown(&'a OsStr),
}

/// Classify a switch's raw value (see the module docs).
fn said(value: Option<&OsStr>) -> Said<'_> {
    let Some(value) = value else {
        return Said::Unset;
    };
    match value.to_string_lossy().trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Said::On,
        "" | "0" | "off" | "false" | "no" => Said::Off,
        _ => Said::Unknown(value),
    }
}

#[cfg(test)]
mod tests {
    use super::{Flag, Said, held_reads, hold, said, value_on, value_or_in, word_in};
    use std::ffi::OsStr;

    #[test]
    fn a_variable_no_switch_reads_is_a_stranger_named_with_what_became_of_it_or_its_neighbour() {
        use super::{NAMES, RETIRED, Stranger, strangers_in};
        assert!(NAMES.len() > 300 && NAMES.is_sorted());
        for (was, _) in RETIRED {
            let name = format!("TEMPO_{was}");
            assert!(
                NAMES.binary_search(&name.as_str()).is_err(),
                "{name} is retired and the documents still list it"
            );
        }
        // (Named without their beginning: the test of the documents takes a whole quoted name
        // for a switch the sources read.)
        let name = |rest: &str| format!("TEMPO_{rest}");
        let set = [
            "PATH".to_owned(),
            name("LOG"),
            name("TEST_ANYTHING"),
            name("BEHIMD"),
            name("ROOT_SHARE"),
            name("NOTHING_LIKE_A_SWITCH"),
        ];
        let found = strangers_in(set.into_iter());
        let near = NAMES.iter().copied().find(|n| *n == name("BEHIND"));
        assert!(near.is_some());
        assert_eq!(
            found,
            [
                Stranger {
                    name: name("BEHIMD"),
                    retired: None,
                    near,
                },
                Stranger {
                    name: name("NOTHING_LIKE_A_SWITCH"),
                    retired: None,
                    near: None,
                },
                Stranger {
                    name: name("ROOT_SHARE"),
                    retired: Some(super::GONE_UNMEASURED_GAIN),
                    near: None,
                },
            ]
        );
    }

    #[test]
    fn a_value_with_a_default_is_the_default_unset_nothing_turned_off_and_else_what_is_said() {
        let of = |v: Option<&str>| value_or_in(v.map(OsStr::new), "lean");
        assert_eq!(of(None).as_deref(), Some("lean"));
        assert_eq!(of(Some("")), None);
        assert_eq!(of(Some(" ")), None);
        assert_eq!(of(Some("off")), None);
        assert_eq!(of(Some(" OFF ")), None);
        // `0` is a value of its own: a reader that counts takes it as a number.
        assert_eq!(of(Some("0")).as_deref(), Some("0"));
        assert_eq!(of(Some(" fast ")).as_deref(), Some("fast"));
    }

    /// One test holds a switch: the hold is the process's.
    #[test]
    fn a_held_switch_answers_what_it_is_held_at_and_no_other_switch_does() {
        static HELD: Flag = Flag::off("TEMPO_TEST_HELD");
        static HELD_ON: Flag = Flag::on("TEMPO_TEST_HELD");
        static OTHER: Flag = Flag::on("TEMPO_TEST_NOT_HELD");
        // Before any hold each answers its own default.
        assert!(!HELD.get() && HELD_ON.get() && OTHER.get());
        let before = held_reads();

        hold("TEMPO_TEST_HELD", true);
        assert!(HELD.get() && HELD_ON.get() && OTHER.get());
        assert!(crate::flag!("TEMPO_TEST_HELD"));
        hold("TEMPO_TEST_HELD", false);
        assert!(!HELD.get() && !HELD_ON.get() && OTHER.get());
        assert!(!crate::flag!("TEMPO_TEST_HELD", on));
        // Six reads of the held name were answered; the other switch's were not counted.
        assert_eq!(held_reads() - before, 6);
        // A read from the environment is not held.
        assert!(HELD_ON.now());

        let second = std::panic::catch_unwind(|| hold("TEMPO_TEST_HELD_TOO", true));
        assert!(second.is_err(), "a second name is refused");
    }

    fn said_str(value: &str) -> Said<'_> {
        said(Some(OsStr::new(value)))
    }

    #[test]
    fn unset_is_unset() {
        assert_eq!(said(None), Said::Unset);
    }

    #[test]
    fn off_words() {
        for value in [
            "0", "", "off", "OFF", "false", "No", " 0", "0 ", "0\r", " off ",
        ] {
            assert_eq!(
                said_str(value),
                Said::Off,
                "{value:?} should be an off word"
            );
        }
    }

    #[test]
    fn on_words() {
        for value in ["1", "on", "yes", "TRUE", " 1 "] {
            assert_eq!(said_str(value), Said::On, "{value:?} should be an on word");
        }
    }

    #[test]
    fn other_values_are_unknown() {
        for value in ["2", "00", "offline", "disabled", "\"0\""] {
            assert_eq!(
                said_str(value),
                Said::Unknown(OsStr::new(value)),
                "{value:?} should not be a switch word"
            );
        }
    }

    #[test]
    fn on_reads_unset_and_off_words_as_off_and_anything_else_as_on() {
        let on = |value: Option<&str>| value_on("TEMPO_TEST_WORD", value.map(OsStr::new));
        assert!(!on(None), "unset");
        assert!(!on(Some("0")), "\"0\", the documented off");
        assert!(!on(Some("")), "empty");
        assert!(on(Some("1")), "\"1\"");
        assert!(on(Some("garbage")), "an unknown word reads as on");
    }

    const WORDS: &[&str] = &["fast", "title", "free"];

    fn word_str(value: &str) -> Option<&'static str> {
        word_in("TEMPO_TEST_WORD", Some(OsStr::new(value)), WORDS)
    }

    #[test]
    fn word_unset_and_empty_are_none() {
        assert_eq!(word_in("TEMPO_TEST_WORD", None, WORDS), None, "unset");
        for value in ["", " ", "\r\n"] {
            assert_eq!(word_str(value), None, "{value:?} reads as unset");
        }
    }

    #[test]
    fn word_finds_each_listed_word_whatever_its_case_and_padding() {
        for (value, word) in [
            ("fast", "fast"),
            ("title", "title"),
            ("free", "free"),
            ("FREE", "free"),
            ("FAST", "fast"),
            ("Title", "title"),
            (" free ", "free"),
            ("free\r", "free"),
        ] {
            assert_eq!(word_str(value), Some(word), "{value:?} should be {word:?}");
        }
    }

    #[test]
    fn word_reads_other_values_as_unset() {
        // `fre` and `freely` are near the word `free`; `1` is a switch word,
        // not one of these.
        for value in ["fre", "freely", "fast title", "\"free\"", "1", "0"] {
            assert_eq!(word_str(value), None, "{value:?} should not be a word");
        }
    }

    #[cfg(unix)]
    #[test]
    fn word_reads_a_value_that_is_not_utf8_as_unset() {
        use std::os::unix::ffi::OsStrExt;
        let value = OsStr::from_bytes(b"fre\xffe");
        assert_eq!(word_in("TEMPO_TEST_WORD", Some(value), WORDS), None);
    }

    #[cfg(windows)]
    #[test]
    fn word_reads_a_value_that_is_not_utf16_text_as_unset() {
        use std::os::windows::ffi::OsStringExt;
        // `free` with a lone surrogate in it.
        let value = std::ffi::OsString::from_wide(&[0x66, 0x72, 0xD800, 0x65, 0x65]);
        assert_eq!(word_in("TEMPO_TEST_WORD", Some(&value), WORDS), None);
    }

    #[test]
    fn word_with_no_words_reads_everything_as_unset() {
        assert_eq!(
            word_in("TEMPO_TEST_WORD", Some(OsStr::new("fast")), &[]),
            None
        );
    }

    // Each test below has variables of its own: the tests of a crate run together.
    fn set(name: &str, value: &str) {
        // SAFETY: only these tests read or write these variables.
        unsafe { std::env::set_var(name, value) };
    }

    #[test]
    fn a_flag_unset_is_its_default_and_keeps_its_first_value() {
        static OFF: super::Flag = super::Flag::off("TEMPO_TEST_FLAG_OFF");
        static ON: super::Flag = super::Flag::on("TEMPO_TEST_FLAG_ON");
        assert!(!OFF.get());
        assert!(ON.get());
        static KEPT: super::Flag = super::Flag::off("TEMPO_TEST_FLAG_KEPT");
        set("TEMPO_TEST_FLAG_KEPT", " 1 ");
        assert!(KEPT.get());
        set("TEMPO_TEST_FLAG_KEPT", "0");
        assert!(KEPT.get(), "kept from the first read");
        assert!(!KEPT.now(), "read again");
    }

    #[test]
    fn a_flag_on_by_default_is_turned_off_by_an_off_word_or_an_empty_value() {
        for (i, value) in ["0", "off", "", "No"].into_iter().enumerate() {
            let name = format!("TEMPO_TEST_FLAG_DEFAULT_ON_{i}");
            set(&name, value);
            let flag = super::Flag::on(Box::leak(name.into_boxed_str()));
            assert!(!flag.get(), "{value:?} turns it off");
        }
    }

    #[test]
    fn the_macros_read_once_at_their_place() {
        set("TEMPO_TEST_MACRO_FLAG", "yes");
        set("TEMPO_TEST_MACRO_WORD", "Fast");
        set("TEMPO_TEST_MACRO_NUMBER", " 12 ");
        set("TEMPO_TEST_MACRO_TEXT", " a b ");
        let read = || {
            (
                crate::flag!("TEMPO_TEST_MACRO_FLAG"),
                crate::flag!("TEMPO_TEST_MACRO_UNSET", on),
                crate::word!("TEMPO_TEST_MACRO_WORD", ["fast", "slow"]),
                crate::number!("TEMPO_TEST_MACRO_NUMBER", u32),
                crate::text!("TEMPO_TEST_MACRO_TEXT"),
            )
        };
        assert_eq!(read(), (true, true, Some("fast"), Some(12), Some("a b")));
        set("TEMPO_TEST_MACRO_NUMBER", "13");
        assert_eq!(read().3, Some(12), "kept from the first read");
    }

    #[test]
    fn a_number_that_does_not_parse_is_none() {
        let n = |value: &str| super::number_in::<u32>("TEMPO_TEST_WORD", Some(OsStr::new(value)));
        assert_eq!(n("7"), Some(7));
        assert_eq!(n(" 7\r"), Some(7));
        assert_eq!(n(""), None);
        assert_eq!(n("seven"), None);
        assert_eq!(n("-1"), None);
    }
}
