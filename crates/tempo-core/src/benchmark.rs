//! The benchmark's result (`tempo benchmark`): what a run measured, kept as a file of its own in
//! the data directory (`benchmarks/<date> <time>.json`), written by the run and read by the
//! launcher, and the figures both make from it.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// The folder of the results, in the data directory.
pub const FOLDER: &str = "benchmarks";

/// One run of the benchmark.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    /// The local date and time it ended, `2026-12-24 18-05-10`: also its file's name.
    pub taken: String,
    /// The tempo that ran it.
    pub tempo: String,
    /// Which scenes, by the hash of their description: two runs are compared only where it is
    /// the same.
    pub set: String,
    pub system: System,
    /// The picture's size in pixels.
    pub output: [u32; 2],
    /// The settings that were not at their default, each as the settings file has it.
    pub settings: Vec<(String, String)>,
    pub scenes: Vec<Scene>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct System {
    pub card: String,
    /// The driver's version, as the vendor writes it.
    pub driver: String,
    pub card_memory: u64,
    pub processor: String,
    pub threads: u32,
    pub memory: u64,
    /// Windows' build number.
    pub windows: u32,
}

/// One scene's measurement.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene {
    /// The scene's name in its description, which the texts name it by.
    pub id: String,
    /// The time each frame took, in microseconds, in order.
    pub frames: Vec<u32>,
    /// A frame's share of the card and of the processor, in milliseconds, over the scene.
    pub card_ms: f32,
    pub processor_ms: f32,
    /// The clock the card ran at, in MHz, over the scene; 0 where Windows does not say.
    pub card_clock: u32,
    /// The pictures shown a second where frame generation adds to the title's frames.
    pub shown: Option<f32>,
    /// The draws of a frame.
    pub draws: u32,
    /// The most of the card's memory in use, in bytes, and what Windows gives the game of it.
    pub card_memory: u64,
    pub card_budget: u64,
    /// The most of the PC's memory in use, in bytes.
    pub memory: u64,
    /// The pipelines made while it was measured: each may have held a frame.
    pub compiled: u32,
}

/// What a stretch of frames comes to.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Figures {
    /// Frames a second.
    pub average: f32,
    /// The rate of the slowest hundredth and of the slowest thousandth of the frames (the mean of
    /// their times).
    pub low: f32,
    pub lowest: f32,
    /// The longest frame, in milliseconds.
    pub longest_ms: f32,
}

impl Figures {
    pub fn of(frames: impl Iterator<Item = u32>) -> Figures {
        let mut times: Vec<u32> = frames.collect();
        let total: f64 = times.iter().map(|&t| f64::from(t)).sum();
        if total <= 0.0 {
            return Figures::default();
        }
        times.sort_unstable_by(|a, b| b.cmp(a));
        let slowest = |share: f64| {
            let k = ((times.len() as f64 * share).ceil() as usize).clamp(1, times.len());
            let time: f64 = times[..k].iter().map(|&t| f64::from(t)).sum();
            (k as f64 * 1e6 / time) as f32
        };
        Figures {
            average: (times.len() as f64 * 1e6 / total) as f32,
            low: slowest(0.01),
            lowest: slowest(0.001),
            longest_ms: times[0] as f32 / 1000.0,
        }
    }
}

/// What kept a scene's frame rate where it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    Card,
    Processor,
    /// Both have about as much to do.
    Both,
}

impl Scene {
    pub fn figures(&self) -> Figures {
        Figures::of(self.frames.iter().copied())
    }

    /// What limited it, by how much of a frame the card and the processor were at work. `None`
    /// where that was not measured.
    pub fn limit(&self) -> Option<Limit> {
        let (card, processor) = (self.card_ms, self.processor_ms);
        if card <= 0.0 || processor <= 0.0 {
            return None;
        }
        Some(match card / processor {
            r if r > 1.05 => Limit::Card,
            r if r < 0.95 => Limit::Processor,
            _ => Limit::Both,
        })
    }
}

impl Report {
    /// The figures of every scene's frames together.
    pub fn figures(&self) -> Figures {
        Figures::of(self.scenes.iter().flat_map(|s| s.frames.iter().copied()))
    }

    /// The pipelines made while the scenes were measured.
    pub fn compiled(&self) -> u32 {
        self.scenes.iter().map(|s| s.compiled).sum()
    }

    /// Where the card did not keep its clock: how many scenes ran well below the fastest one's,
    /// the lowest of their clocks and that fastest, in MHz.
    pub fn slowed(&self) -> Option<(usize, u32, u32)> {
        let clocks = || self.scenes.iter().map(|s| s.card_clock).filter(|&c| c > 0);
        let most = clocks().max()?;
        let slow = clocks().filter(|&c| f64::from(c) < f64::from(most) * 0.96);
        Some((slow.clone().count(), slow.min()?, most))
    }

    /// Writes it into the data directory `data`; its file.
    pub fn write(&self, data: &Path) -> Result<PathBuf> {
        let folder = data.join(FOLDER);
        std::fs::create_dir_all(&folder)
            .with_context(|| format!("creating {}", folder.display()))?;
        let path = folder.join(format!("{}.json", self.taken));
        // Whole or not at all: a file cut short would be a result that cannot be read.
        let part = path.with_extension("part");
        std::fs::write(&part, serde_json::to_vec(self)?)
            .and_then(|()| std::fs::rename(&part, &path))
            .with_context(|| format!("writing {}", path.display()))?;
        Ok(path)
    }

    /// The results kept in the data directory `data`, the newest first. A file that is not one is
    /// left out.
    pub fn all(data: &Path) -> Vec<Report> {
        let Ok(entries) = std::fs::read_dir(data.join(FOLDER)) else {
            return Vec::new();
        };
        let mut reports: Vec<Report> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .filter_map(|p| {
                let mut report: Report = serde_json::from_slice(&std::fs::read(&p).ok()?).ok()?;
                // Its file's name is what it is deleted by.
                report.taken = p.file_stem()?.to_str()?.to_owned();
                Some(report)
            })
            .collect();
        reports.sort_by(|a, b| b.taken.cmp(&a.taken));
        reports
    }

    /// Deletes the result `taken` then from the data directory `data`.
    pub fn delete(data: &Path, taken: &str) -> std::io::Result<()> {
        std::fs::remove_file(data.join(FOLDER).join(format!("{taken}.json")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_figures_are_of_the_time_and_not_of_the_rates() {
        // 99 frames of 10 ms and one of 110 ms: 100 frames in 1.1 s.
        let frames = || std::iter::repeat_n(10_000, 99).chain([110_000]);
        let f = Figures::of(frames());
        assert!((f.average - 90.909).abs() < 0.01, "{f:?}");
        assert!((f.low - 9.0909).abs() < 0.01, "{f:?}");
        assert_eq!(f.low, f.lowest, "one frame is both");
        assert_eq!(f.longest_ms, 110.0);
        assert_eq!(Figures::of(std::iter::empty()), Figures::default());
    }

    #[test]
    fn a_scene_with_the_card_s_clock_down_is_told() {
        let run = |clocks: &[u32]| Report {
            scenes: clocks
                .iter()
                .map(|&card_clock| Scene {
                    card_clock,
                    ..Scene::default()
                })
                .collect(),
            ..Report::default()
        };
        assert_eq!(
            run(&[2350, 2530, 2775, 2760, 0]).slowed(),
            Some((2, 2350, 2775))
        );
        assert_eq!(run(&[2775, 2760]).slowed(), None);
        assert_eq!(run(&[0, 0]).slowed(), None);
    }

    #[test]
    fn the_limit_is_what_worked_longest() {
        let scene = |card_ms, processor_ms| Scene {
            card_ms,
            processor_ms,
            ..Scene::default()
        };
        assert_eq!(scene(16.0, 9.0).limit(), Some(Limit::Card));
        assert_eq!(scene(9.0, 16.0).limit(), Some(Limit::Processor));
        assert_eq!(scene(16.0, 16.2).limit(), Some(Limit::Both));
        assert_eq!(scene(0.0, 16.2).limit(), None);
    }

    #[test]
    fn a_report_is_read_back_as_it_was_written() {
        let data = std::env::temp_dir().join(format!("tempo-benchmarks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        assert!(Report::all(&data).is_empty(), "no folder");
        let report = |taken: &str| Report {
            taken: taken.to_owned(),
            output: [3840, 2160],
            settings: vec![("upscaler".to_owned(), "dlss".to_owned())],
            scenes: vec![Scene {
                id: "night".to_owned(),
                frames: vec![16_000, 17_000],
                shown: Some(118.5),
                ..Scene::default()
            }],
            ..Report::default()
        };
        let (older, newer) = (report("2026-12-24 18-05-10"), report("2026-12-24 19-00-00"));
        older.write(&data).unwrap();
        newer.write(&data).unwrap();
        std::fs::write(data.join(FOLDER).join("broken.json"), b"{").unwrap();
        assert_eq!(Report::all(&data), [newer.clone(), older]);
        Report::delete(&data, "2026-12-24 18-05-10").unwrap();
        assert_eq!(Report::all(&data), [newer]);
        // One of another version, with fewer fields.
        std::fs::write(data.join(FOLDER).join("2026-12-25 00-00-00.json"), b"{}").unwrap();
        assert_eq!(Report::all(&data)[0].taken, "2026-12-25 00-00-00");
        let _ = std::fs::remove_dir_all(&data);
    }
}
