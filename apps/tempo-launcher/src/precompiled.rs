//! What the last precompile that ended well left, kept in
//! `<data>/precompiled.ini`, and how the pipelines stand against it now.
//!
//! A pipeline's compiled blob is read again only by the same driver, for
//! the same translation: a new driver compiles every pipeline again, and a
//! new build of tempo translates (and so compiles) again the shaders whose
//! translation changed. Runs append the pipelines the title makes to the
//! list the precompile reads (`pipelines/created-pipelines.bin`, in
//! `tempo_gpu`'s `pipeline::created`), which only grows. So the record is
//! the driver, tempo.exe's size and time, and the list's size, at the
//! precompile's end; the pipelines are made where all three are as then
//! and the compiled blobs are still there.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use tempo_theme::text::{tr, trf};

/// The record's file, in the data directory.
const FILE: &str = "precompiled.ini";
/// The list of the title's pipelines, under the cache's `pipelines`.
const LIST: &str = "created-pipelines.bin";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Record {
    /// The driver's version ("" if it was not known).
    pub driver: String,
    /// tempo.exe's size and modification time, `<bytes>:<seconds>`.
    pub tempo: String,
    /// The list's size in bytes.
    pub list: u64,
    /// The pipelines made.
    pub pipelines: u64,
    /// When, in seconds since 1970.
    pub at: u64,
}

/// What stands now, to hold against a [`Record`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Facts {
    pub driver: Option<String>,
    pub tempo: String,
    /// The list's size, if there is one.
    pub list: Option<u64>,
    /// Compiled blobs are in the cache.
    pub blobs: bool,
}

/// How the pipelines stand, from the best to the worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// All listed were made by the last precompile, with this driver and
    /// this build of tempo.
    Made { pipelines: u64, at: u64 },
    /// As [`Standing::Made`], but runs since listed new ones.
    NewListed { pipelines: u64, at: u64 },
    /// No list yet: no run has reached the title's menu.
    NoList,
    /// Never precompiled from this launcher.
    Never,
    /// The compiled pipelines were cleared since.
    Cleared,
    /// The driver changed since: every pipeline is compiled again.
    NewDriver,
    /// tempo changed since: shaders whose translation changed are again.
    NewTempo,
}

impl Standing {
    /// A precompile would save the next start minutes.
    pub fn wants_precompile(self) -> bool {
        matches!(
            self,
            Standing::Never | Standing::Cleared | Standing::NewDriver | Standing::NewTempo
        )
    }
}

pub fn standing(record: Option<&Record>, now: &Facts) -> Standing {
    let Some(list) = now.list else {
        return Standing::NoList;
    };
    let Some(r) = record else {
        return Standing::Never;
    };
    if !now.blobs {
        return Standing::Cleared;
    }
    if now
        .driver
        .as_deref()
        .is_some_and(|d| !r.driver.is_empty() && d != r.driver)
    {
        return Standing::NewDriver;
    }
    if now.tempo != r.tempo {
        return Standing::NewTempo;
    }
    let (pipelines, at) = (r.pipelines, r.at);
    if list > r.list {
        Standing::NewListed { pipelines, at }
    } else {
        Standing::Made { pipelines, at }
    }
}

/// The facts now: `driver` from `tempo check`, if it has answered.
pub fn facts(tempo: &Path, cache: &Path, driver: Option<&str>) -> Facts {
    let pipelines = cache.join("pipelines");
    let blobs = std::fs::read_dir(&pipelines).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            e.file_name().to_string_lossy().starts_with("blobs")
                && std::fs::read_dir(e.path()).is_ok_and(|mut d| d.next().is_some())
        })
    });
    Facts {
        driver: driver.map(str::to_owned),
        tempo: stamp(tempo),
        list: std::fs::metadata(pipelines.join(LIST))
            .ok()
            .map(|m| m.len()),
        blobs,
    }
}

/// A file's size and modification time, `<bytes>:<seconds>`.
fn stamp(path: &Path) -> String {
    let Ok(m) = std::fs::metadata(path) else {
        return String::new();
    };
    let at = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    format!("{}:{at}", m.len())
}

/// The record of a precompile that made `pipelines`, ending now.
pub fn record(facts: &Facts, pipelines: u64) -> Record {
    Record {
        driver: facts.driver.clone().unwrap_or_default(),
        tempo: facts.tempo.clone(),
        list: facts.list.unwrap_or(0),
        pipelines,
        at: now(),
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn load(data: &Path) -> Option<Record> {
    let text = std::fs::read_to_string(data.join(FILE)).ok()?;
    let mut r = Record::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "driver" => r.driver = value.to_owned(),
            "tempo" => r.tempo = value.to_owned(),
            "list" => r.list = value.parse().ok()?,
            "pipelines" => r.pipelines = value.parse().ok()?,
            "at" => r.at = value.parse().ok()?,
            _ => {}
        }
    }
    Some(r)
}

pub fn save(data: &Path, r: &Record) -> std::io::Result<()> {
    std::fs::write(
        data.join(FILE),
        format!(
            "; The last precompile that ended well (the launcher's).\ndriver = {}\ntempo = {}\nlist = {}\npipelines = {}\nat = {}\n",
            r.driver, r.tempo, r.list, r.pipelines, r.at
        ),
    )
}

/// The pipelines a precompile's last line says it made: `done: <n>
/// pipelines in <s> s`.
pub fn made(line: &str) -> Option<u64> {
    line.strip_prefix("done: ")?
        .split_once(" pipelines")?
        .0
        .parse()
        .ok()
}

/// `just now`, `12 min ago`, `3 h ago`, `2 days ago`.
pub fn ago(at: u64) -> String {
    let s = now().saturating_sub(at);
    match s {
        0..60 => tr("launcher.precompiled.just_now").to_owned(),
        60..3600 => trf("launcher.precompiled.min_ago", &[&(s / 60)]),
        3600..86_400 => trf("launcher.precompiled.h_ago", &[&(s / 3600)]),
        _ => trf("launcher.precompiled.days_ago", &[&(s / 86_400)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts {
            driver: Some("32.0.16.2147".to_owned()),
            tempo: "100:5".to_owned(),
            list: Some(1000),
            blobs: true,
        }
    }

    #[test]
    fn the_pipelines_stand_against_the_last_precompile() {
        let now = facts();
        let r = record(&now, 60_620);
        let made = |s| {
            matches!(
                s,
                Standing::Made {
                    pipelines: 60_620,
                    ..
                }
            )
        };
        assert!(made(standing(Some(&r), &now)));
        assert_eq!(standing(None, &now), Standing::Never);
        let no_list = Facts {
            list: None,
            ..facts()
        };
        assert_eq!(standing(Some(&r), &no_list), Standing::NoList);
        let cleared = Facts {
            blobs: false,
            ..facts()
        };
        assert_eq!(standing(Some(&r), &cleared), Standing::Cleared);
        let driver = Facts {
            driver: Some("32.0.16.9999".to_owned()),
            ..facts()
        };
        assert_eq!(standing(Some(&r), &driver), Standing::NewDriver);
        // A driver not known yet is not a new one.
        let unknown = Facts {
            driver: None,
            ..facts()
        };
        assert!(made(standing(Some(&r), &unknown)));
        let tempo = Facts {
            tempo: "101:6".to_owned(),
            ..facts()
        };
        assert_eq!(standing(Some(&r), &tempo), Standing::NewTempo);
        let grown = Facts {
            list: Some(1200),
            ..facts()
        };
        assert!(matches!(
            standing(Some(&r), &grown),
            Standing::NewListed { .. }
        ));
    }

    #[test]
    fn a_record_reads_back_and_the_done_line_gives_the_count() {
        let dir = std::env::temp_dir().join(format!("tempo-launcher-pre-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(load(&dir), None);
        let r = record(&facts(), 42);
        save(&dir, &r).unwrap();
        assert_eq!(load(&dir), Some(r));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(made("done: 90553 pipelines in 19 s"), Some(90_553));
        assert_eq!(made("1234 of 90553 made"), None);
        assert_eq!(
            made("no list of earlier runs' pipelines in the cache: a run makes it"),
            None
        );
    }
}
