//! What this computer asks for beside what is chosen: options where its card, its processor, its
//! monitor or the last minute of play speak for another choice, each with why.
//!
//! Nothing here changes an option, and the defaults stay the title's: the launcher and the menu
//! over the game list these, and the player takes them or leaves them. A rule stands here only
//! where something measured, or how the thing works, stands behind it (docs/notes/advice.md);
//! what nobody measured is left out, not guessed.

use super::{Now, Placed, placed};

/// What is known of the computer: zero, false or nothing where it is not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Machine {
    /// The card's name and its maker's PCI vendor id.
    pub card: String,
    pub vendor: u32,
    /// The card's own memory, in bytes.
    pub memory: u64,
    /// The processor's fast cores.
    pub fast_cores: usize,
    /// Windows has HDR on for a monitor.
    pub windows_hdr: bool,
    /// The size of the picture as chosen, or the monitor's own where that is what is chosen.
    pub output: (u32, u32),
    /// The upscalers a run finds here, by their choice of the `upscaler` option.
    pub upscalers: Vec<&'static str>,
}

/// The last minute of play, in stretches of a few seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Played {
    /// The frames a second of its middle stretch.
    pub fps: f64,
    /// The card's time for a frame, in milliseconds: only one stretch in ten took more.
    pub card_ms: f64,
}

/// An option this computer speaks for another choice of.
#[derive(Clone)]
pub struct Advice {
    pub placed: &'static Placed,
    /// The choice, by its place among the option's.
    pub to: usize,
    /// Why, as a text of the languages' files with what goes in it.
    pub why: &'static str,
    pub figures: Vec<String>,
}

const NVIDIA: u32 = 0x10DE;
const AMD: u32 = 0x1002;
const INTEL: u32 = 0x8086;

/// A limit the run reaches this part of is held.
const HELD: f64 = 0.97;
/// A limit the run reaches less than this part of is missed, not only touched.
const MISSED: f64 = 0.85;
/// The highest limit spoken for: no processor measured holds 120 in the street.
const HIGHEST: f64 = 60.0;
/// The most fast cores that fewer people and cars are spoken for with.
const FEW_CORES: usize = 6;
/// A card of up to this much memory (8 GB as sold, in bytes) is short of what the title takes at
/// 3840x2160.
const LITTLE_MEMORY: u64 = 8 << 30;

/// The options `machine` speaks for another choice of, as things stand, in the pages' order;
/// `played` is the last minute, while the title runs.
pub fn advice(now: &Now, machine: &Machine, played: Option<Played>) -> Vec<Advice> {
    let mut all: Vec<Advice> = [
        upscaler(now, machine),
        hdr(now, machine),
        resolution(now, machine),
        frame_rate(now, machine, played),
    ]
    .into_iter()
    .flatten()
    .chain(fewer(now, machine, played))
    .collect();
    let place = |a: &Advice| {
        placed()
            .iter()
            .position(|p| p.setting.key == a.placed.setting.key)
    };
    all.sort_by_key(place);
    all
}

/// The option of `key` at the choice named `to`, unless it is there already or not shown.
fn to(
    now: &Now,
    key: &str,
    to: &str,
    why: &'static str,
    figures: impl IntoIterator<Item = String>,
) -> Option<Advice> {
    let placed = placed().iter().find(|p| p.setting.key == key)?;
    let choices = placed.setting.choices;
    let at = choices.iter().position(|c| c.text == to)?;
    let there = now.choice(placed.setting).eq_ignore_ascii_case(to);
    (!there && now.listed(placed)).then(|| Advice {
        placed,
        to: at,
        why,
        figures: figures.into_iter().collect(),
    })
}

/// What `key`'s option is at.
fn at(now: &Now, key: &str) -> &'static str {
    placed()
        .iter()
        .find(|p| p.setting.key == key)
        .map_or("", |p| now.choice(p.setting))
}

/// The upscaler of the card's own maker, by its choice of the `upscaler` option, where a run
/// finds it here; and its name.
fn makers_upscaler(machine: &Machine) -> Option<(&'static str, &'static str)> {
    let own = match machine.vendor {
        NVIDIA if machine.card.contains("RTX") => ("dlss", "DLSS"),
        AMD => ("fsr", "FSR"),
        INTEL => ("xess", "XeSS"),
        _ => return None,
    };
    machine.upscalers.contains(&own.0).then_some(own)
}

/// The upscaler a preset takes on this card, by its choice of the `upscaler` option; none where
/// the title's own is the one to use.
pub fn card_upscaler(machine: &Machine) -> Option<&'static str> {
    makers_upscaler(machine).map(|(choice, _)| choice)
}

/// The card maker's own upscaler, over the title's.
fn upscaler(now: &Now, machine: &Machine) -> Option<Advice> {
    let (choice, name) = makers_upscaler(machine)?;
    if at(now, "upscaler") != "the game's" {
        return None;
    }
    to(
        now,
        "upscaler",
        choice,
        "advice.upscaler",
        [name.to_owned()],
    )
}

fn hdr(now: &Now, machine: &Machine) -> Option<Advice> {
    let off = machine.windows_hdr && at(now, "hdr") == "off";
    off.then(|| to(now, "hdr", "on", "advice.hdr", []))?
}

/// A smaller picture where the card's memory does not hold what the title takes at 3840x2160.
fn resolution(now: &Now, machine: &Machine) -> Option<Advice> {
    let short = machine.memory > 0 && machine.memory <= LITTLE_MEMORY;
    let large = machine.output.0 >= 3840 && machine.output.1 >= 2160;
    let gb = machine.memory as f64 / f64::from(1 << 30);
    let figures = ["8.3".to_owned(), format!("{gb:.0}"), "7.0".to_owned()];
    (short && large).then(|| to(now, "resolution", "2560x1440", "advice.resolution", figures))?
}

/// Fewer people and cars where the processor has few fast cores and the limit asks more of it
/// than the console's.
fn fewer(now: &Now, machine: &Machine, played: Option<Played>) -> Vec<Advice> {
    let limit: f64 = at(now, "frame_rate").parse().unwrap_or(0.0);
    let few = (1..=FEW_CORES).contains(&machine.fast_cores);
    let held = played.is_some_and(|p| p.fps >= limit * HELD);
    if !few || limit < 60.0 || held {
        return Vec::new();
    }
    // (one already at less than the title's own is the player's choice)
    let whole = |key: &&str| at(now, key) == "100%";
    let half = |key| to(now, key, "50%", "advice.fewer", []);
    let keys = ["crowd_density", "traffic_density"];
    keys.into_iter().filter(whole).filter_map(half).collect()
}

/// A higher limit where the card has the time for it, a lower one where the run misses the one
/// it has; before a minute is played, what was measured on the card itself.
fn frame_rate(now: &Now, machine: &Machine, played: Option<Played>) -> Option<Advice> {
    let limit: f64 = at(now, "frame_rate").parse().ok()?;
    let row = placed().iter().find(|p| p.setting.key == "frame_rate")?;
    let limits = || row.setting.choices.iter();
    let Some(played) = played else {
        let measured = ["RTX 4090", "RTX 5090"];
        let fast = measured.iter().any(|card| machine.card.contains(card));
        return (fast && limit < HIGHEST)
            .then(|| to(now, "frame_rate", "60", "advice.frame_rate_card", []))?;
    };
    if played.fps < limit * MISSED {
        let held = limits().rev().find(|c| c.value <= played.fps)?;
        let figures = [format!("{:.0}", played.fps)];
        return to(
            now,
            "frame_rate",
            held.text,
            "advice.frame_rate_down",
            figures,
        );
    }
    // (a limit that leaves the card idle lets its clock down, so that the same frame takes it
    // about a tenth longer: what it has to spare is in the time it took)
    let fits = |fps: f64| played.card_ms <= 1000.0 / fps;
    let higher = limits()
        .rev()
        .find(|c| c.value > limit && c.value <= HIGHEST && fits(c.value))?;
    let figures = [
        format!("{:.1}", played.card_ms),
        higher.text.to_owned(),
        format!("{:.1}", 1000.0 / higher.value),
    ];
    to(
        now,
        "frame_rate",
        higher.text,
        "advice.frame_rate_up",
        figures,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Console, Here, Setting};

    /// The advice with every option at its default but those of `set`.
    fn with(
        set: &[(&str, &'static str)],
        machine: &Machine,
        played: Option<Played>,
    ) -> Vec<(&'static str, &'static str)> {
        let chosen = |s: &Setting| {
            let of = set.iter().find(|(key, _)| *key == s.key);
            of.map_or("default", |(_, to)| to)
        };
        let now = Now {
            chosen: &chosen,
            console: Console::SeriesX,
            ultrawide: false,
            playstation_pad: false,
            here: Here::default(),
        };
        advice(&now, machine, played)
            .iter()
            .map(|a| (a.placed.setting.key, a.placed.setting.choices[a.to].text))
            .collect()
    }

    fn rtx() -> Machine {
        Machine {
            card: "NVIDIA GeForce RTX 4070".to_owned(),
            vendor: NVIDIA,
            memory: 12 << 30,
            fast_cores: 8,
            windows_hdr: false,
            output: (2560, 1440),
            upscalers: vec!["dlss", "fsr"],
        }
    }

    #[test]
    fn nothing_known_of_the_computer_says_nothing() {
        assert_eq!(with(&[], &Machine::default(), None), []);
    }

    #[test]
    fn each_maker_s_card_gets_its_own_upscaler_where_a_run_finds_it() {
        let of = |vendor, card: &str, found| {
            let machine = Machine {
                vendor,
                card: card.to_owned(),
                upscalers: vec![found],
                ..Machine::default()
            };
            let all = with(&[], &machine, None);
            all.iter().find(|a| a.0 == "upscaler").map(|a| a.1)
        };
        assert_eq!(of(NVIDIA, "NVIDIA GeForce RTX 3060", "dlss"), Some("dlss"));
        assert_eq!(of(NVIDIA, "NVIDIA GeForce GTX 1660", "dlss"), None);
        assert_eq!(of(AMD, "AMD Radeon RX 7800 XT", "fsr"), Some("fsr"));
        assert_eq!(of(AMD, "AMD Radeon RX 7800 XT", "dlss"), None);
        assert_eq!(of(INTEL, "Intel(R) Arc(TM) B580", "xess"), Some("xess"));
    }

    #[test]
    fn what_is_taken_is_not_said_again() {
        let machine = Machine {
            windows_hdr: true,
            ..rtx()
        };
        let all = with(&[], &machine, None);
        assert_eq!(all, [("upscaler", "dlss"), ("hdr", "on")]);
        assert_eq!(with(&all, &machine, None), []);
        // (another maker's upscaler chosen by the player is theirs to choose)
        let fsr = [("upscaler", "fsr"), ("hdr", "on")];
        assert_eq!(with(&fsr, &machine, None), []);
    }

    #[test]
    fn the_frame_limit_goes_by_what_the_last_minute_took() {
        let quiet = [("upscaler", "dlss")];
        let at = |limit, fps, card_ms| {
            let set = [quiet[0], ("frame_rate", limit)];
            let all = with(&set, &rtx(), Some(Played { fps, card_ms }));
            all.first().map(|a| a.1)
        };
        assert_eq!(at("30", 30.0, 12.0), Some("60"));
        assert_eq!(at("30", 30.0, 16.2), Some("60"));
        assert_eq!(at("30", 30.0, 20.0), Some("40"));
        assert_eq!(at("30", 30.0, 29.0), None);
        assert_eq!(at("60", 59.0, 6.0), None);
        assert_eq!(at("60", 47.0, 21.0), Some("40"));
        assert_eq!(at("120", 70.0, 14.0), Some("60"));
        // (the lowest there is, missed)
        assert_eq!(at("30", 20.0, 50.0), None);
    }

    #[test]
    fn a_card_of_8_gb_speaks_for_a_smaller_picture_than_4k() {
        let quiet = [("upscaler", "dlss")];
        let of = |gb: u64, output| {
            let machine = Machine {
                // (a card says a little less than it is sold with)
                memory: (gb << 30) - (200 << 20),
                output,
                ..rtx()
            };
            with(&quiet, &machine, None)
        };
        assert_eq!(of(8, (3840, 2160)), [("resolution", "2560x1440")]);
        assert_eq!(of(8, (2560, 1440)), []);
        assert_eq!(of(12, (3840, 2160)), []);
    }

    #[test]
    fn few_cores_speak_for_fewer_people_only_above_the_console_s_limit() {
        let machine = Machine {
            fast_cores: 6,
            ..rtx()
        };
        let at = |limit, people, played| {
            let set = [
                ("upscaler", "dlss"),
                ("frame_rate", limit),
                ("crowd_density", people),
            ];
            with(&set, &machine, played)
        };
        let half = [("crowd_density", "50%"), ("traffic_density", "50%")];
        assert_eq!(at("30", "default", None), []);
        assert_eq!(at("60", "default", None), half);
        assert_eq!(at("60", "80%", None), half[1..]);
        let played = |fps| Some(Played { fps, card_ms: 14.0 });
        assert_eq!(at("60", "default", played(55.0)), half);
        assert_eq!(at("60", "default", played(59.9)), []);
    }

    #[test]
    fn before_a_minute_is_played_only_a_measured_card_speaks_for_a_limit() {
        let quiet = [("upscaler", "dlss")];
        assert_eq!(with(&quiet, &rtx(), None), []);
        let fast = Machine {
            card: "NVIDIA GeForce RTX 4090".to_owned(),
            ..rtx()
        };
        assert_eq!(with(&quiet, &fast, None), [("frame_rate", "60")]);
    }
}
