//! The scenes of the benchmark, as a text describes them (`scenes.txt`), and the way a scene's
//! camera goes.
//!
//! A scene is a line `scene <id>` and the lines after it:
//!
//! - `hour <0 to 23>`, and `hour-at <second> <0 to 23>` for one it changes to on the way;
//! - `weather <name>`: one of the title's, by its name;
//! - `puddles <0 to 1>`: how full they are, whatever the weather was before;
//! - `seconds <n>`: how long it is measured;
//! - `settle <n>`: how long its place is given to fill before that;
//! - `crowd <draws>`: the draws a frame has from its first place once its people are there, who
//!   are waited for past `settle`;
//! - `at <x> <y> <z> <heading> <pitch> [<second>]`: a place of the camera, where it looks in
//!   degrees (heading 0 is north, 90 west; pitch above the horizon), and when it is there. The
//!   first is there at the start and the last at the end; without its second, a place's is by
//!   how far along the way it lies.
//!
//! What follows a `#` is not read.

use std::f32::consts::PI;

/// What the benchmark runs, unless it is given another file.
pub const OWN: &str = include_str!("scenes.txt");

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub position: [f32; 3],
    /// In radians, as the title's cameras turn.
    pub heading: f32,
    pub pitch: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub id: String,
    pub hour: i32,
    /// The hours it changes to and when, in order.
    pub hours: Vec<(f32, i32)>,
    pub weather: String,
    pub puddles: Option<f32>,
    pub seconds: f32,
    pub settle: f32,
    pub crowd: Option<u32>,
    /// The way: each place and its second, in order, two at the least. Headings go on past a
    /// whole turn, so that from one to the next is the short way.
    way: Vec<(f32, Place)>,
}

impl Scene {
    /// Where the camera is `second` into the scene: a smooth line through the places.
    pub fn at(&self, second: f32) -> Place {
        let last = self.way.len() - 1;
        let second = second.clamp(0.0, self.seconds);
        let i = self
            .way
            .partition_point(|(t, _)| *t <= second)
            .clamp(1, last)
            - 1;
        let ((t0, a), (t1, b)) = (self.way[i], self.way[i + 1]);
        let span = t1 - t0;
        let t = ((second - t0) / span).clamp(0.0, 1.0);
        // Hermite's cubic between two places, with the slope at each from its neighbours.
        let (t2, t3) = (t * t, t * t * t);
        let between = |of: &dyn Fn(&Place) -> f32| {
            let slope = |k: usize| {
                let (before, after) = (self.way[k.saturating_sub(1)], self.way[(k + 1).min(last)]);
                (of(&after.1) - of(&before.1)) / (after.0 - before.0)
            };
            (2.0 * t3 - 3.0 * t2 + 1.0) * of(&a)
                + (t3 - 2.0 * t2 + t) * span * slope(i)
                + (3.0 * t2 - 2.0 * t3) * of(&b)
                + (t3 - t2) * span * slope(i + 1)
        };
        Place {
            position: std::array::from_fn(|k| between(&|p| p.position[k])),
            heading: between(&|p| p.heading),
            pitch: between(&|p| p.pitch),
        }
    }

    /// The camera's velocity `second` into the scene, in metres a second.
    pub fn velocity(&self, second: f32) -> [f32; 3] {
        const STEP: f32 = 0.25;
        let (a, b) = (self.at(second).position, self.at(second + STEP).position);
        std::array::from_fn(|k| (b[k] - a[k]) / STEP)
    }

    /// The hour it is `second` into the scene.
    pub fn hour_at(&self, second: f32) -> i32 {
        self.hours
            .iter()
            .rev()
            .find(|(from, _)| *from <= second)
            .map_or(self.hour, |(_, hour)| *hour)
    }

    fn new(id: &str) -> Scene {
        Scene {
            id: id.to_owned(),
            hour: 12,
            hours: Vec::new(),
            weather: "sunny".to_owned(),
            puddles: None,
            seconds: 12.0,
            settle: 10.0,
            crowd: None,
            way: Vec::new(),
        }
    }

    /// Gives every place its second and every heading its turn; what is wrong with it otherwise.
    fn finish(&mut self, times: &[Option<f32>]) -> Result<(), String> {
        if self.way.len() < 2 {
            return Err("fewer than two places".to_owned());
        }
        if !(1.0..=600.0).contains(&self.seconds) {
            return Err(format!("{} seconds", self.seconds));
        }
        let last = self.way.len() - 1;
        let mut times = times.to_vec();
        times[0] = Some(0.0);
        times[last] = Some(self.seconds);
        // Between two places with a second, the others by the way's length (a metre at the least
        // each, for a camera that turns where it stands).
        let length = |k: usize| {
            let (a, b) = (self.way[k].1.position, self.way[k + 1].1.position);
            (0..3)
                .map(|i| (b[i] - a[i]).powi(2))
                .sum::<f32>()
                .sqrt()
                .max(1.0)
        };
        let mut from = 0;
        for to in 1..=last {
            let (Some(t0), Some(t1)) = (times[from], times[to]) else {
                continue;
            };
            let whole: f32 = (from..to).map(length).sum();
            let mut gone = 0.0;
            for k in from + 1..to {
                gone += length(k - 1);
                times[k] = Some(t0 + (t1 - t0) * gone / whole);
            }
            from = to;
        }
        for (k, time) in times.iter().enumerate() {
            self.way[k].0 = time.unwrap_or_default();
            if k > 0 {
                let (before, now) = (self.way[k - 1].1.heading, self.way[k].1.heading);
                let turn = (now - before + PI).rem_euclid(2.0 * PI) - PI;
                self.way[k].1.heading = before + turn;
            }
        }
        if self.way.windows(2).any(|w| w[1].0 <= w[0].0) {
            return Err("its places' seconds do not rise".to_owned());
        }
        if self.hours.windows(2).any(|w| w[1].0 <= w[0].0) {
            return Err("its hours' seconds do not rise".to_owned());
        }
        Ok(())
    }
}

/// The scenes `text` describes.
pub fn read(text: &str) -> Result<Vec<Scene>, String> {
    let mut scenes: Vec<Scene> = Vec::new();
    let mut times: Vec<Option<f32>> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default();
        let mut words = line.split_whitespace();
        let Some(word) = words.next() else { continue };
        let words: Vec<&str> = words.collect();
        let wrong = |what: &str| format!("line {}: {what}", n + 1);
        let numbers = || -> Result<Vec<f32>, String> {
            words
                .iter()
                .map(|w| w.parse::<f32>().ok().filter(|v| v.is_finite()))
                .collect::<Option<_>>()
                .ok_or_else(|| wrong("not a number"))
        };
        let hour = |v: f32| (0.0..24.0).contains(&v).then_some(v as i32);
        if word == "scene" {
            let [id] = words[..] else {
                return Err(wrong("a scene has one name"));
            };
            if let Some(scene) = scenes.last_mut() {
                scene
                    .finish(&times)
                    .map_err(|e| format!("scene {}: {e}", scene.id))?;
            }
            times.clear();
            scenes.push(Scene::new(id));
            continue;
        }
        let Some(scene) = scenes.last_mut() else {
            return Err(wrong("before the first scene"));
        };
        match (word, &words[..]) {
            ("weather", [name]) => scene.weather = (*name).to_owned(),
            ("weather", _) => return Err(wrong("a weather is one name")),
            _ => match (word, &numbers()?[..]) {
                ("hour", &[h]) => {
                    scene.hour = hour(h).ok_or_else(|| wrong("not an hour of the day"))?;
                }
                ("hour-at", &[second, h]) => {
                    let h = hour(h).ok_or_else(|| wrong("not an hour of the day"))?;
                    scene.hours.push((second, h));
                }
                ("puddles", &[v]) if (0.0..=1.0).contains(&v) => scene.puddles = Some(v),
                ("seconds", &[v]) => scene.seconds = v,
                ("settle", &[v]) => scene.settle = v,
                ("crowd", &[v]) if v >= 1.0 => scene.crowd = Some(v as u32),
                ("at", &[x, y, z, heading, pitch, ref second @ ..]) if second.len() < 2 => {
                    times.push(second.first().copied());
                    scene.way.push((
                        0.0,
                        Place {
                            position: [x, y, z],
                            heading: heading.to_radians(),
                            pitch: pitch.to_radians(),
                        },
                    ));
                }
                _ => return Err(wrong("not a line of a scene")),
            },
        }
    }
    if let Some(scene) = scenes.last_mut() {
        scene
            .finish(&times)
            .map_err(|e| format!("scene {}: {e}", scene.id))?;
    }
    if scenes.is_empty() {
        return Err("no scene".to_owned());
    }
    Ok(scenes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_scenes_can_be_read_and_each_has_a_name() {
        let scenes = read(OWN).unwrap();
        assert!(scenes.len() > 1);
        for scene in &scenes {
            let id = format!("benchmark.scenes.{}", scene.id);
            assert!(tempo_hle::benchmark::has_text(&id), "no text {id}");
            assert_eq!(
                scenes.iter().filter(|s| s.id == scene.id).count(),
                1,
                "{} twice",
                scene.id
            );
        }
        // And no name is left from a scene that is gone.
        let texts = include_str!("../../../../crates/tempo-theme/locales/en.json");
        assert_eq!(
            texts.matches("\"benchmark.scenes.").count(),
            scenes.len(),
            "names of scenes"
        );
    }

    #[test]
    fn the_camera_goes_through_its_places_at_their_seconds() {
        let text = "scene a # the first\nseconds 10\nhour 20\nhour-at 5 21\n\
                    at 0 0 1 350 0\nat 30 0 1 10 -10\nat 40 0 1 20 0\n";
        let scene = &read(text).unwrap()[0];
        assert_eq!(scene.at(0.0).position, [0.0, 0.0, 1.0]);
        assert_eq!(scene.at(10.0).position, [40.0, 0.0, 1.0]);
        // The second place is three quarters along.
        let middle = scene.at(7.5);
        assert!((middle.position[0] - 30.0).abs() < 1e-3, "{middle:?}");
        assert!((middle.pitch.to_degrees() + 10.0).abs() < 1e-3);
        // From 350 to 10 degrees is 20, not back over 340.
        assert!((middle.heading.to_degrees() - 370.0).abs() < 1e-3);
        assert!((scene.velocity(3.0)[0] - 4.0).abs() < 1.0);
        assert_eq!([4.9, 5.0, 9.0].map(|s| scene.hour_at(s)), [20, 21, 21]);
        // A camera that stands and turns.
        let text = "scene b\nat 1 1 1 0 0\nat 1 1 1 90 0\n";
        let scene = &read(text).unwrap()[0];
        assert!((scene.at(6.0).heading.to_degrees() - 45.0).abs() < 1.0);
    }

    #[test]
    fn a_line_that_is_none_is_named() {
        for (text, said) in [
            ("", "no scene"),
            ("hour 3", "line 1: before the first scene"),
            ("scene a\nat 1 2 3 4", "line 2: not a line of a scene"),
            ("scene a\nat 1 2 x 4 5", "line 2: not a number"),
            ("scene a\nat 1 2 3 4 5", "scene a: fewer than two places"),
            ("scene a\nhour 24", "line 2: not an hour of the day"),
            ("scene a\npuddles 2", "line 2: not a line of a scene"),
            (
                "scene a\nat 1 2 3 4 5\nat 1 2 3 4 5 9\nat 1 2 3 4 5 8\nat 1 2 3 4 5",
                "scene a: its places' seconds do not rise",
            ),
        ] {
            assert_eq!(read(text).unwrap_err(), said);
        }
    }
}
