//! `tempo paired <log>`: what a paired measurement (`TEMPO_AB`, `tempo_gpu::paired`) found.
//!
//! The run's windows are taken four by four as the layer alternated them (off, on, on, off or on,
//! off, off, on). A quartet gives, for each measure, one paired difference, the mean of its two
//! on windows less the mean of its two off windows, and two same-side differences, the later
//! window of a side less the earlier one, which hold the run's noise and none of the switch's
//! effect. The switch's effect is the median of the paired differences, and it "clears the noise"
//! when that median, less three times the differences' median absolute deviation, is beyond what
//! the same-side differences reach: the larger, of the two sides, of their median's size plus three
//! times their deviation. The same-side differences are of one window against one, so they spread
//! wider than the paired ones: the rule errs toward not clearing.
//!
//! A quartet is left out when one of its windows is missing or short, or when its windows did not
//! show the same view (their draws a frame differ by more than [`SAME_VIEW`]).
//!
//! The rule follows PengVIn's replay measurements (see `tempo_gpu::paired`).

use std::path::Path;

use anyhow::{Context, bail};
use tempo_gpu::paired::Window;

/// Windows of a quartet show the same view when the most draws a frame among them is at most this
/// many times the fewest.
const SAME_VIEW: f64 = 1.10;
/// A window of fewer frames than this is not measured.
const FRAMES_AT_LEAST: u32 = 30;
/// Fewer quartets than this say nothing of the noise.
const QUARTETS_AT_LEAST: usize = 4;

/// Which quartets of the run are measured.
#[derive(Clone, Copy, Default)]
pub struct Kept {
    /// The first and last window numbers taken (a quartet is taken whole or not at all).
    pub from: Option<u64>,
    pub to: Option<u64>,
    /// The draws a frame a quartet's windows have at least and at most, to keep one view.
    pub draws_from: Option<f64>,
    pub draws_to: Option<f64>,
}

/// Four windows in the run's order, two of each side.
#[derive(Clone, Debug)]
struct Quartet {
    windows: [Window; 4],
}

/// Why a quartet was left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Left {
    Incomplete,
    Sides,
    Short,
    Views,
    NotAsked,
}

impl Left {
    fn why(self) -> &'static str {
        match self {
            Left::Incomplete => "a window missing",
            Left::Sides => "not two windows of each side, the same side at both ends",
            Left::Short => "a window of too few frames",
            Left::Views => "windows of different views (draws a frame)",
            Left::NotAsked => "outside the windows or draws asked for",
        }
    }
}

impl Quartet {
    /// The windows of one side, in the run's order.
    fn side(&self, on: bool) -> [&Window; 2] {
        let mut of = self.windows.iter().filter(|w| w.on == on);
        [
            of.next().expect("two a side"),
            of.next().expect("two a side"),
        ]
    }

    /// The paired difference of a measure: on less off.
    fn paired(&self, measure: fn(&Window) -> f64) -> f64 {
        let mean = |on| self.side(on).map(measure).iter().sum::<f64>() / 2.0;
        mean(true) - mean(false)
    }

    /// The same-side difference of a measure: the later window less the earlier.
    fn same(&self, on: bool, measure: fn(&Window) -> f64) -> f64 {
        let [first, second] = self.side(on);
        measure(second) - measure(first)
    }

    fn draws(&self) -> f64 {
        self.windows.iter().map(|w| w.draws).sum::<f64>() / 4.0
    }
}

/// The run's quartets that can be measured, and how many were left out for each reason.
fn quartets(windows: &[Window], kept: Kept) -> (Vec<Quartet>, Vec<(Left, usize)>) {
    let mut taken = Vec::new();
    let mut left = std::collections::BTreeMap::new();
    let last = windows.iter().map(|w| w.index).max().unwrap_or(0);
    for q in 0..=last / 4 {
        let four: Vec<&Window> = (4 * q..4 * q + 4)
            .filter_map(|i| windows.iter().find(|w| w.index == i))
            .collect();
        if four.is_empty() {
            continue;
        }
        let draws = |pick: fn(f64, f64) -> f64| four.iter().map(|w| w.draws).reduce(pick);
        let (fewest, most) = (
            draws(f64::min).unwrap_or(0.0),
            draws(f64::max).unwrap_or(0.0),
        );
        let why = if four.len() < 4 {
            Some(Left::Incomplete)
        } else if kept.from.is_some_and(|from| 4 * q < from)
            || kept.to.is_some_and(|to| 4 * q + 3 > to)
            || kept.draws_from.is_some_and(|from| fewest < from)
            || kept.draws_to.is_some_and(|to| most > to)
        {
            Some(Left::NotAsked)
        } else if !(four[0].on == four[3].on
            && four[1].on == four[2].on
            && four[0].on != four[1].on)
        {
            Some(Left::Sides)
        } else if four.iter().any(|w| w.frames < FRAMES_AT_LEAST) {
            Some(Left::Short)
        } else if most > fewest * SAME_VIEW {
            Some(Left::Views)
        } else {
            None
        };
        match why {
            Some(why) => *left.entry(why).or_insert(0) += 1,
            None => taken.push(Quartet {
                windows: std::array::from_fn(|i| four[i].clone()),
            }),
        }
    }
    (taken, left.into_iter().collect())
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    (sorted[(n - 1) / 2] + sorted[n / 2]) / 2.0
}

/// The median, and the median absolute deviation from it.
fn spread(values: &[f64]) -> (f64, f64) {
    let middle = median(values);
    let away: Vec<f64> = values.iter().map(|v| (v - middle).abs()).collect();
    (middle, median(&away))
}

/// What the quartets say of one measure.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Found {
    /// The paired differences' median and deviation, and how many of them are below zero.
    effect: f64,
    deviation: f64,
    below: usize,
    /// What the same-side differences reach, off and on: their median's size plus three
    /// deviations.
    noise: [f64; 2],
}

impl Found {
    /// The effect's size at the least: its median's size less three deviations.
    fn at_least(&self) -> f64 {
        self.effect.abs() - 3.0 * self.deviation
    }

    fn bound(&self) -> f64 {
        self.noise[0].max(self.noise[1])
    }

    fn clears(&self) -> bool {
        self.at_least() > self.bound()
    }
}

fn found(quartets: &[Quartet], measure: fn(&Window) -> f64) -> Found {
    let paired: Vec<f64> = quartets.iter().map(|q| q.paired(measure)).collect();
    let (effect, deviation) = spread(&paired);
    let noise = [false, true].map(|on| {
        let same: Vec<f64> = quartets.iter().map(|q| q.same(on, measure)).collect();
        let (middle, deviation) = spread(&same);
        middle.abs() + 3.0 * deviation
    });
    Found {
        effect,
        deviation,
        below: paired.iter().filter(|&&d| d < 0.0).count(),
        noise,
    }
}

/// The measures of a window that are compared, each with its name.
const MEASURES: [(&str, fn(&Window) -> f64); 4] = [
    ("median ms between presents", |w| w.median_ms),
    ("mean ms between presents", |w| w.mean_ms),
    ("ms a frame not slept for the pace", own_ms),
    ("processor ms a frame", |w| w.cpu_ms),
];

/// The frame's own time: the mean between presents less what it slept for its pace (the driver's
/// sleep before the game tick, the wait for the frame clock's tick), which under the frame-rate
/// cap is what the frame had to spare.
fn own_ms(w: &Window) -> f64 {
    w.mean_ms - w.paced_ms
}

/// The report of a run's windows, as text.
fn report(windows: &[Window], kept: Kept) -> anyhow::Result<String> {
    use std::fmt::Write;
    let Some(first) = windows.first() else {
        bail!("no paired window in the log: was the run made with TEMPO_AB=<switch>?");
    };
    let switch = &first.switch;
    let (quartets, left) = quartets(windows, kept);
    let mut out = String::new();
    writeln!(
        out,
        "{switch}: {} windows, {} quartets measured",
        windows.len(),
        quartets.len()
    )?;
    for (why, n) in &left {
        writeln!(out, "  left out: {n} with {}", why.why())?;
    }
    if quartets.is_empty() {
        return Ok(out);
    }
    let reads: u64 = quartets
        .iter()
        .flat_map(|q| &q.windows)
        .map(|w| w.reads)
        .sum();
    if reads == 0 {
        writeln!(
            out,
            "  nothing read the switch at its use in these windows: both sides ran the same code (a control)"
        )?;
    } else {
        writeln!(
            out,
            "  the switch was read {:.0} times a window",
            reads as f64 / (4 * quartets.len()) as f64
        )?;
    }

    writeln!(out)?;
    writeln!(
        out,
        "{:>7} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}   (median ms between presents; on - off of the frame's own ms \
         and of the processor's)",
        "windows", "draws", "off", "on", "on - off", "own", "processor"
    )?;
    for q in &quartets {
        let ms = |on| q.side(on).map(|w| w.median_ms).iter().sum::<f64>() / 2.0;
        writeln!(
            out,
            "{:>3}-{:<3} {:>9.0} {:>9.3} {:>9.3} {:>+9.3} {:>+9.3} {:>+9.3}",
            q.windows[0].index,
            q.windows[3].index,
            q.draws(),
            ms(false),
            ms(true),
            q.paired(|w| w.median_ms),
            q.paired(own_ms),
            q.paired(|w| w.cpu_ms),
        )?;
    }

    writeln!(out)?;
    if quartets.len() < QUARTETS_AT_LEAST {
        writeln!(
            out,
            "{} quartets say nothing of the noise: {QUARTETS_AT_LEAST} at least (a longer run, or shorter windows)",
            quartets.len()
        )?;
        return Ok(out);
    }
    for (name, measure) in MEASURES {
        let f = found(&quartets, measure);
        let base = median(
            &quartets
                .iter()
                .flat_map(|q| q.side(false))
                .map(measure)
                .collect::<Vec<_>>(),
        );
        writeln!(
            out,
            "{name}: on is {:+.3} ms ({:+.1}% of {:.3}); below zero in {} of {} quartets",
            f.effect,
            100.0 * f.effect / base,
            base,
            f.below,
            quartets.len()
        )?;
        writeln!(
            out,
            "  {}: at least {:.3} ms (deviation {:.3}) against a same-side noise of {:.3} ms (off {:.3}, on {:.3})",
            if f.clears() {
                "clears the noise"
            } else {
                "does not clear the noise"
            },
            f.at_least().max(0.0),
            f.deviation,
            f.bound(),
            f.noise[0],
            f.noise[1]
        )?;
    }
    Ok(out)
}

pub fn run(log: &Path, kept: Kept) -> anyhow::Result<()> {
    let bytes = std::fs::read(log).with_context(|| format!("reading {}", log.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let windows: Vec<Window> = text.lines().filter_map(Window::parse).collect();
    print!("{}", report(&windows, kept)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempo_gpu::paired::arm;

    /// A run of `n` windows whose median is `ms(index, on)`, of 5,000 draws a frame.
    fn windows(n: u64, ms: impl Fn(u64, bool) -> f64) -> Vec<Window> {
        (0..n)
            .map(|index| Window {
                index,
                switch: "TEMPO_TEST_X".to_owned(),
                on: arm(index),
                frames: 240,
                seconds: 4.0,
                median_ms: ms(index, arm(index)),
                mean_ms: ms(index, arm(index)),
                p99_ms: 20.0,
                paced_ms: 0.0,
                cpu_ms: 30.0,
                draws: 5000.0,
                reads: 100,
            })
            .collect()
    }

    /// A small noise that repeats: the same for a window whatever its side.
    fn noise(index: u64) -> f64 {
        [0.03, -0.02, 0.01, -0.04, 0.02, 0.0, -0.01, 0.04][(index * 5 % 8) as usize]
    }

    #[test]
    fn the_median_and_the_deviation_are_the_middle_ones() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), 2.5);
        assert_eq!(spread(&[1.0, 2.0, 3.0, 4.0, 100.0]), (3.0, 1.0));
        assert_eq!(median(&[]), 0.0);
    }

    #[test]
    fn a_steady_drift_cancels_in_a_quartet_and_the_effect_is_found() {
        // 16 ms, falling 0.05 ms a window, and 0.4 ms less with the switch on.
        let run = windows(32, |i, on| {
            16.0 - 0.05 * i as f64 - if on { 0.4 } else { 0.0 }
        });
        let (quartets, left) = quartets(&run, Kept::default());
        assert_eq!((quartets.len(), left.len()), (8, 0));
        let f = found(&quartets, |w| w.median_ms);
        assert!((f.effect + 0.4).abs() < 1e-9 && f.deviation < 1e-9);
        assert_eq!(f.below, 8);
        // The same-side differences hold the drift, three windows of it between the outer two
        // and one between the inner two: a median of 0.10 and a deviation of 0.05.
        assert!((f.bound() - 0.25).abs() < 1e-9);
        assert!(f.clears());
    }

    #[test]
    fn an_effect_the_size_of_the_noise_does_not_clear_it_and_a_larger_one_does() {
        let small = windows(48, |i, on| 16.0 + noise(i) - if on { 0.03 } else { 0.0 });
        let (q, _) = quartets(&small, Kept::default());
        assert!(!found(&q, |w| w.median_ms).clears());
        let large = windows(48, |i, on| 16.0 + noise(i) - if on { 0.5 } else { 0.0 });
        let (q, _) = quartets(&large, Kept::default());
        let f = found(&q, |w| w.median_ms);
        assert!(f.clears(), "{f:?}");
        assert!((f.effect + 0.5).abs() < 0.05);
    }

    /// Under the cap the time between presents is the cap's interval on both sides; what the
    /// switch saves is slept for the tick, and the frame's own time shows it.
    #[test]
    fn under_the_frame_rate_cap_the_effect_is_in_the_frames_own_time() {
        let mut run = windows(32, |_, _| 16.667);
        for w in &mut run {
            // 12 ms of work a frame, 0.4 ms less with the switch on, and a little noise.
            let work = 12.0 + noise(w.index) - if w.on { 0.4 } else { 0.0 };
            w.paced_ms = w.mean_ms - work;
        }
        let (q, _) = quartets(&run, Kept::default());
        let between = found(&q, |w| w.mean_ms);
        assert!(between.effect == 0.0 && !between.clears());
        let own = found(&q, own_ms);
        assert!(own.clears() && (own.effect + 0.4).abs() < 0.05, "{own:?}");
    }

    #[test]
    fn a_control_run_does_not_clear_its_own_noise() {
        let run = windows(48, |i, _| 16.0 + noise(i));
        let (q, _) = quartets(&run, Kept::default());
        assert!(!found(&q, |w| w.median_ms).clears());
    }

    #[test]
    fn quartets_of_two_views_short_windows_or_missing_ones_are_left_out() {
        let mut run = windows(24, |_, _| 16.0);
        run[5].draws = 9000.0; // quartet 1: another view in one window
        run[9].frames = 3; // quartet 2: a short window
        run.remove(14); // quartet 3: a window missing
        for w in &mut run[15..19] {
            w.draws = 2000.0; // quartet 4: a lighter view, whole
        }
        let (taken, left) = quartets(&run, Kept::default());
        let firsts: Vec<u64> = taken.iter().map(|q| q.windows[0].index).collect();
        assert_eq!(firsts, [0, 16, 20]);
        assert_eq!(
            left,
            [(Left::Incomplete, 1), (Left::Short, 1), (Left::Views, 1)]
        );
        // Only the heavier view, from window 4 on.
        let kept = Kept {
            from: Some(4),
            draws_from: Some(4000.0),
            ..Kept::default()
        };
        let (taken, left) = quartets(&run, kept);
        let firsts: Vec<u64> = taken.iter().map(|q| q.windows[0].index).collect();
        assert_eq!(firsts, [20]);
        assert!(left.contains(&(Left::NotAsked, 2)), "{left:?}");
    }

    #[test]
    fn the_report_names_the_switch_says_a_control_and_asks_for_four_quartets() {
        let mut run = windows(8, |i, on| 16.0 + noise(i) - if on { 0.5 } else { 0.0 });
        let text = report(&run, Kept::default()).unwrap();
        assert!(text.starts_with("TEMPO_TEST_X: 8 windows, 2 quartets measured"));
        assert!(text.contains("2 quartets say nothing of the noise"));
        for w in &mut run {
            w.reads = 0;
        }
        assert!(report(&run, Kept::default()).unwrap().contains("a control"));
        assert!(report(&[], Kept::default()).is_err());
        let long = windows(32, |i, on| 16.0 + noise(i) - if on { 0.5 } else { 0.0 });
        let text = report(&long, Kept::default()).unwrap();
        assert!(
            text.contains("median ms between presents: on is -0.5"),
            "{text}"
        );
        assert!(text.contains("clears the noise"));
    }
}
