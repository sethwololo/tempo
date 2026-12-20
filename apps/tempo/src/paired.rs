//! `tempo paired <log>`: what a paired measurement (`TEMPO_AB`, `tempo_gpu::paired`) found.
//!
//! The run's windows are taken four by four as the layer alternated them (off, on, on, off or on,
//! off, off, on). A quartet gives, for each measure, one paired difference: the mean of its two on
//! windows less the mean of its two off windows, in which a steady drift of the scene cancels.
//! The switch's effect is the median of the quartets' differences, and what the run can say of it
//! is the median's interval by the sign test: the differences in order, the interval runs from the
//! k-th smallest to the k-th largest, k the largest for which a median outside it would have had
//! less than one chance in twenty of giving these quartets ([`interval`]; exact, and it asks
//! nothing of the noise's shape, only that the quartets be independent). The effect "clears zero"
//! when zero is outside the interval.
//!
//! A first rule compared the paired differences with the differences between the two windows of
//! one side, after PengVIn's replay measurements. Those hold the scene's drift, which the paired
//! difference cancels, and called a switch that was faster in 9 quartets of 10 noise
//! (`docs/notes/paired-measurement.md`).
//!
//! A quartet is left out when one of its windows is missing or short, or when its windows did not
//! show the same view (their draws a frame differ by more than [`SAME_VIEW`]).

use std::path::Path;

use anyhow::{Context, bail};
use tempo_gpu::paired::Window;

/// Windows of a quartet show the same view when the most draws a frame among them is at most this
/// many times the fewest.
const SAME_VIEW: f64 = 1.10;
/// A window of fewer frames than this is not measured.
const FRAMES_AT_LEAST: u32 = 30;
/// Fewer quartets than this have no interval: with five, even all on one side of zero is a
/// chance of one in sixteen.
const QUARTETS_AT_LEAST: usize = 6;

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

/// The interval of the median of `sorted` values by the sign test, as the places (from 0) of its
/// two ends: the widest-ranked pair for which a median outside would have given these values with
/// a chance under one in twenty (both tails). `None` for too few values to have one.
fn interval(n: usize) -> Option<(usize, usize)> {
    // The chance that k or fewer of n values fall below the median: the binomial's tail.
    let mut tail = 0.0;
    let mut term = 0.5f64.powi(n as i32);
    let mut ends = None;
    for k in 0..n / 2 {
        tail += term;
        if 2.0 * tail > 0.05 {
            break;
        }
        ends = Some((k, n - 1 - k));
        term *= (n - k) as f64 / (k + 1) as f64;
    }
    ends
}

/// What the quartets say of one measure.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Found {
    /// The paired differences' median, and how many of them are below zero.
    effect: f64,
    below: usize,
    /// The median's interval ([`interval`]), when there are quartets enough for one.
    between: Option<(f64, f64)>,
}

impl Found {
    /// Whether zero is outside the median's interval.
    fn clears(&self) -> bool {
        self.between
            .is_some_and(|(low, high)| low > 0.0 || high < 0.0)
    }
}

fn found(quartets: &[Quartet], measure: fn(&Window) -> f64) -> Found {
    let mut paired: Vec<f64> = quartets.iter().map(|q| q.paired(measure)).collect();
    paired.sort_by(f64::total_cmp);
    Found {
        effect: median(&paired),
        below: paired.iter().filter(|&&d| d < 0.0).count(),
        between: interval(paired.len()).map(|(low, high)| (paired[low], paired[high])),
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
            "{} quartets give no interval: {QUARTETS_AT_LEAST} at least (a longer run, or shorter windows)",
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
        let (low, high) = f.between.expect("quartets enough for an interval");
        writeln!(
            out,
            "  {}: between {low:+.3} and {high:+.3} ms (the median's interval by the sign test, 19 in 20)",
            if f.clears() {
                "clears zero"
            } else {
                "does not clear zero"
            },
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

    /// A noise of up to 0.05 ms either way, the same for a window whatever its side.
    fn noise(index: u64) -> f64 {
        let mixed = (index + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
        ((mixed & 0xFFFF) as f64 / 65535.0 - 0.5) * 0.1
    }

    #[test]
    fn the_median_is_the_middle_one() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), 2.5);
        assert_eq!(median(&[]), 0.0);
    }

    /// The sign test's interval: none under six values; the ends for some counts, as the
    /// binomial's tables give them.
    #[test]
    fn the_medians_interval_is_the_sign_tests() {
        for n in 0..6 {
            assert_eq!(interval(n), None, "{n}");
        }
        assert_eq!(interval(6), Some((0, 5)));
        assert_eq!(interval(8), Some((0, 7)));
        assert_eq!(interval(9), Some((1, 7)));
        assert_eq!(interval(10), Some((1, 8)));
        assert_eq!(interval(12), Some((2, 9)));
        assert_eq!(interval(15), Some((3, 11)));
        assert_eq!(interval(20), Some((5, 14)));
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
        assert!((f.effect + 0.4).abs() < 1e-9);
        assert_eq!(f.below, 8);
        let (low, high) = f.between.unwrap();
        assert!((low + 0.4).abs() < 1e-9 && (high + 0.4).abs() < 1e-9);
        assert!(f.clears());
    }

    /// A switch that takes `saved` ms off every on window moves every quartet's difference by as
    /// much: it clears zero once it is past the interval the noise alone gives, and not before.
    #[test]
    fn an_effect_inside_the_noises_interval_does_not_clear_zero_and_one_past_it_does() {
        let run = |saved: f64| {
            let run = windows(48, |i, on| 16.0 + noise(i) - if on { saved } else { 0.0 });
            let (q, _) = quartets(&run, Kept::default());
            assert_eq!(q.len(), 12);
            found(&q, |w| w.median_ms)
        };
        let (low, high) = run(0.0).between.unwrap();
        assert!(low < 0.0 && 0.0 < high, "the noise alone: {low} to {high}");
        assert!(!run(high / 2.0).clears());
        let past = run(high * 2.0);
        assert!(past.clears(), "{past:?}");
        let (low_past, high_past) = past.between.unwrap();
        assert!((low_past - (low - high * 2.0)).abs() < 1e-9 && high_past < 0.0);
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
        let presents = found(&q, |w| w.mean_ms);
        assert!(presents.effect == 0.0 && !presents.clears());
        let own = found(&q, own_ms);
        assert!(own.clears() && (own.effect + 0.4).abs() < 0.05, "{own:?}");
    }

    #[test]
    fn a_control_run_does_not_clear_zero() {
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
        assert!(text.contains("2 quartets give no interval"));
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
        assert!(text.contains("\n  clears zero: between -0."), "{text}");
    }
}
