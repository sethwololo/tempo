//! A paired measurement inside one run: `TEMPO_AB=<switch>[:seconds[:settle]]` alternates an on/off switch
//! while the layer runs and says what each stretch of frames cost, so the two sides of a change are
//! measured in the same run, minutes apart at most, instead of in two runs.
//!
//! Why: two runs of the same program differ by more than most changes are worth. Measured here
//! (2026-12-20, 3840x2160, one view, `docs/notes/paired-measurement.md`): the median time between
//! presents of two identical runs differed by 0.4 to 0.5 ms, while inside one run the 5-second
//! windows of one view stayed within 0.05 to 0.2 ms of one another. A change worth 0.3 ms cannot be
//! told from nothing across runs and can inside one.
//!
//! How: the run is cut into windows of `seconds` (5 unless said, half a one at least), counted from the first
//! presented frame. The switch is held ([`tempo_switch::hold`]) off or on for each window in the order
//! off, on, on, off, then on, off, off, on, and so on ([`arm`]): the four windows of a quartet give one
//! paired difference in which a steady drift cancels, and the two orders take turns so neither side
//! always opens. The first second of a window ([`SETTLE`]) is not counted, for what the change of
//! side itself costs (a cache made anew, a pipeline compiled). Each window ends with one info line
//! ([`Window`], which also reads it back): the frames, the time between presents (median, mean, 99th
//! percentile), the time a frame slept for its pace, the process's processor time a frame, the
//! draws a frame (which tells one view from another), and how often the switch was read.
//! `tempo paired <log>` forms the quartets and says the effect and the interval the run gives
//! it.
//!
//! Under the title's frame-rate cap the time between presents says nothing once the cap is held:
//! it is the cap's interval whatever the frame cost. What the frame had to spare is then slept in
//! one of two places: the driver's sleep before the game tick, where Reflex is on
//! (`crate::reflex`), and the title's wait for the frame's origin, which sleeps to the frame
//! clock's next tick (`crate::frame`). The mean time between presents less the two is the time the
//! frame took on the processor's side, capped or not.
//!
//! What it can alternate: a switch read at each use with [`tempo_switch::Flag::get`] or
//! [`tempo_switch::flag!`], whose two paths may change places between frames. A reader that keeps
//! its answer does not follow, and the window's line then says the switch was read 0 times: such a
//! run is a control (the same side against itself), which is also how the instrument is checked.
//!
//! The quartet order follows PengVIn's replay measurements (GPL-3.0-or-later;
//! `crates/pengvin-gpu/examples/s01_pixel_replay.rs`), which alternate two pipelines in one
//! process; none of its code is here.

use std::time::{Duration, Instant};

/// The part of each window not counted, from its start, unless said.
pub const SETTLE: Duration = Duration::from_secs(1);

/// Whether the switch is on in window `n`: off, on, on, off in the even quartets and on, off, off,
/// on in the odd ones.
pub fn arm(n: u64) -> bool {
    let inner = matches!(n % 4, 1 | 2);
    inner != ((n / 4) % 2 == 1)
}

/// What `TEMPO_AB` asks: the switch, the window's length and the part of it not counted. `None`
/// with a warning for a value that names no switch.
fn asked(text: &str) -> Option<(String, Duration, Duration)> {
    let mut parts = text.split(':').map(str::trim);
    let name = parts.next().unwrap_or_default();
    let mut seconds = |unless: Duration, least: f64| match parts.next() {
        Some(said) => {
            let said = said
                .parse::<f64>()
                .ok()
                .filter(|s| (0.0..=3600.0).contains(s))?;
            Some(Duration::from_secs_f64(said.max(least)))
        }
        None => Some(unless),
    };
    let length = seconds(Duration::from_secs(5), 0.5);
    let settle = seconds(SETTLE.min(length.unwrap_or(SETTLE) / 2), 0.0);
    let whole = parts.next().is_none();
    let named = name.starts_with("TEMPO_")
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    match (named && whole, length, settle) {
        (true, Some(length), Some(settle)) if settle < length => {
            Some((name.to_owned(), length, settle))
        }
        _ => {
            tracing::warn!(
                "TEMPO_AB: {text:?} is not <switch>[:seconds[:settle]]; no paired measurement"
            );
            None
        }
    }
}

/// One window's measurement, as its log line says it.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// The window's number in the run, from 0.
    pub index: u64,
    /// The switch alternated, and whether it was on in this window.
    pub switch: String,
    pub on: bool,
    /// The frames counted and the seconds they span.
    pub frames: u32,
    pub seconds: f64,
    /// The time between presents, in milliseconds.
    pub median_ms: f64,
    pub mean_ms: f64,
    pub p99_ms: f64,
    /// The time a frame slept for its pace, in milliseconds: the driver's sleep before the game
    /// tick and the wait for the frame clock's tick.
    pub paced_ms: f64,
    /// The process's processor time (user and kernel) a frame, in milliseconds.
    pub cpu_ms: f64,
    /// The host's draws a frame.
    pub draws: f64,
    /// Reads of the switch that the hold answered.
    pub reads: u64,
}

/// The words a window's line starts with, after the log's own prefix.
const MARK: &str = "paired window ";

impl std::fmt::Display for Window {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{MARK}{} (TEMPO_AB): {} {}; {} frames in {:.2} s, present to present median {:.3} ms, mean {:.3}, 99th \
             {:.3}; slept for the pace {:.3} ms a frame; processor {:.3} ms a frame; draws {:.1} a frame; switch read \
             {} times",
            self.index,
            self.switch,
            if self.on { "on" } else { "off" },
            self.frames,
            self.seconds,
            self.median_ms,
            self.mean_ms,
            self.p99_ms,
            self.paced_ms,
            self.cpu_ms,
            self.draws,
            self.reads,
        )
    }
}

impl Window {
    /// The window a log line tells of, if it is a window's line.
    pub fn parse(line: &str) -> Option<Window> {
        let rest = &line[line.find(MARK)? + MARK.len()..];
        // The number that follows `label`, up to the next space, comma or semicolon.
        fn after<T: std::str::FromStr>(text: &str, label: &str) -> Option<T> {
            let at = &text[text.find(label)? + label.len()..];
            let end = at.find([' ', ',', ';']).unwrap_or(at.len());
            at[..end].parse().ok()
        }
        let (index, rest) = rest.split_once(" (TEMPO_AB): ")?;
        let (side, rest) = rest.split_once("; ")?;
        let (switch, on) = side.split_once(' ')?;
        let on = match on {
            "on" => true,
            "off" => false,
            _ => return None,
        };
        let (frames, _) = rest.split_once(" frames in ")?;
        Some(Window {
            index: index.parse().ok()?,
            switch: switch.to_owned(),
            on,
            frames: frames.parse().ok()?,
            seconds: after(rest, " frames in ")?,
            median_ms: after(rest, "median ")?,
            mean_ms: after(rest, "mean ")?,
            p99_ms: after(rest, "99th ")?,
            paced_ms: after(rest, "slept for the pace ")?,
            cpu_ms: after(rest, "processor ")?,
            draws: after(rest, "draws ")?,
            reads: after(rest, "switch read ")?,
        })
    }
}

/// The counters a window's line is made from, as they stood at one moment.
#[derive(Clone, Copy, Default)]
pub(crate) struct Counts {
    /// The process's processor time so far, in microseconds.
    pub cpu_us: u64,
    /// The time slept for the frames' pace so far, in microseconds.
    pub paced_us: u64,
    /// Draws run on the host so far.
    pub draws: u64,
    /// Reads of the held switch answered so far.
    pub reads: u64,
}

impl Counts {
    fn now() -> Counts {
        Counts {
            cpu_us: process_us(),
            paced_us: crate::frame::paced_us() + crate::reflex::slept_us(),
            draws: crate::draw::drawn(),
            reads: tempo_switch::held_reads(),
        }
    }
}

/// The process's processor time so far, user and kernel, in microseconds.
fn process_us() -> u64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: our own process and four valid out pointers.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    let us = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) / 10;
    us(user) + us(kernel)
}

/// The run's paired measurement, owned by the frame meter.
pub(crate) struct Paired {
    switch: String,
    length: Duration,
    settle: Duration,
    /// The window under way: its number, when it began, and, once its first second has passed,
    /// when counting began and the counters then.
    index: u64,
    began: Option<Instant>,
    counting: Option<(Instant, Counts)>,
    /// The times between presents counted in it, in microseconds.
    times: Vec<u32>,
}

impl Paired {
    /// The measurement `TEMPO_AB` asks for, if it asks for one.
    pub(crate) fn from_switch() -> Option<Paired> {
        let (switch, length, settle) = asked(tempo_switch::text!("TEMPO_AB")?)?;
        tracing::info!(
            "paired measurement (TEMPO_AB): {switch} alternates every {} s from the first frame (off, on, on, off, \
             then on, off, off, on), the first {} s of each window not counted",
            length.as_secs_f64(),
            settle.as_secs_f64()
        );
        Some(Paired::new(switch, length, settle))
    }

    fn new(switch: String, length: Duration, settle: Duration) -> Paired {
        Paired {
            switch,
            length,
            settle,
            index: 0,
            began: None,
            counting: None,
            times: Vec::new(),
        }
    }

    /// Counts a presented frame, `took` after the one before: holds the switch for the window it
    /// opens, and says the window it ends.
    pub(crate) fn frame(&mut self, now: Instant, took: Option<Duration>) {
        if let Some(window) = self.step(now, took, Counts::now) {
            tracing::info!("{window}");
        }
        if self.began == Some(now) {
            tempo_switch::hold(&self.switch, arm(self.index));
        }
    }

    /// [`Paired::frame`] without the switch and the log: the window this frame ends, if it ends
    /// one. `self.began == Some(now)` after it when the frame opened a window. `counts` is asked
    /// only at the two frames of a window that need the counters.
    fn step(
        &mut self,
        now: Instant,
        took: Option<Duration>,
        counts: impl Fn() -> Counts,
    ) -> Option<Window> {
        let Some(began) = self.began else {
            self.began = Some(now);
            return None;
        };
        match self.counting {
            // The frame that crosses the settling time is the mark: counting starts after it.
            None if now - began >= self.settle => self.counting = Some((now, counts())),
            None => {}
            Some(_) => {
                if let Some(took) = took {
                    self.times
                        .push(took.as_micros().min(u128::from(u32::MAX)) as u32);
                }
            }
        }
        if now - began < self.length {
            return None;
        }
        let window = self.counting.take().and_then(|(since, at)| {
            let mut times = std::mem::take(&mut self.times);
            let window = measured(
                self.index,
                &self.switch,
                &mut times,
                (now - since).as_secs_f64(),
                at,
                counts(),
            );
            times.clear();
            self.times = times;
            window
        });
        self.index += 1;
        self.began = Some(now);
        window
    }
}

/// A window's measurement from the times between its presents (sorted here) and the counters at
/// its two ends; `None` for a window with no frame counted.
fn measured(
    index: u64,
    switch: &str,
    times: &mut [u32],
    seconds: f64,
    from: Counts,
    to: Counts,
) -> Option<Window> {
    if times.is_empty() {
        return None;
    }
    times.sort_unstable();
    let frames = times.len();
    let at = |share: f64| f64::from(times[((frames - 1) as f64 * share).round() as usize]) / 1e3;
    let a_frame = |count: u64| count as f64 / frames as f64;
    Some(Window {
        index,
        switch: switch.to_owned(),
        on: arm(index),
        frames: frames as u32,
        seconds,
        median_ms: at(0.5),
        mean_ms: times.iter().map(|&t| f64::from(t)).sum::<f64>() / 1e3 / frames as f64,
        p99_ms: at(0.99),
        paced_ms: a_frame(to.paced_us.saturating_sub(from.paced_us)) / 1e3,
        cpu_ms: a_frame(to.cpu_us.saturating_sub(from.cpu_us)) / 1e3,
        draws: a_frame(to.draws.saturating_sub(from.draws)),
        reads: to.reads.saturating_sub(from.reads),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sides_take_turns_so_each_quartet_and_each_pair_of_quartets_is_balanced() {
        let order: Vec<bool> = (0..16).map(arm).collect();
        let (f, t) = (false, true);
        assert_eq!(order[..8], [f, t, t, f, t, f, f, t]);
        assert_eq!(order[8..], order[..8]);
        for quartet in order.chunks(4) {
            // Two windows a side, and the same side at both ends: a steady drift cancels.
            assert_eq!(quartet.iter().filter(|&&on| on).count(), 2);
            assert_eq!(quartet[0], quartet[3]);
            assert_eq!(quartet[1], quartet[2]);
            assert_ne!(quartet[0], quartet[1]);
        }
    }

    #[test]
    fn what_the_switch_asks_is_a_name_a_length_and_what_is_not_counted() {
        let s = Duration::from_secs_f64;
        let x = |length, settle| Some(("TEMPO_TEST_X".to_owned(), s(length), s(settle)));
        assert_eq!(asked("TEMPO_TEST_X"), x(5.0, 1.0));
        assert_eq!(
            asked(" TEMPO_TEST_X_2 : 8 "),
            Some(("TEMPO_TEST_X_2".to_owned(), s(8.0), s(1.0)))
        );
        assert_eq!(asked("TEMPO_TEST_X:1"), x(1.0, 0.5));
        assert_eq!(asked("TEMPO_TEST_X:1.2:0.2"), x(1.2, 0.2));
        assert_eq!(asked("TEMPO_TEST_X:0"), x(0.5, 0.25));
        for bad in [
            "x",
            "TEMPO_TEST_X:",
            "TEMPO_TEST_X:fast",
            "TEMPO_TEST_X:-1",
            "TEMPO_TEST_X:2:2",
            "TEMPO_TEST_X:5:1:1",
            "TEMPO_x",
            "OTHER_X",
            ":5",
        ] {
            assert_eq!(asked(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_windows_line_reads_back_as_the_window() {
        let window = Window {
            index: 12,
            switch: "TEMPO_TEST_X".to_owned(),
            on: true,
            frames: 241,
            seconds: 4.01,
            median_ms: 16.612,
            mean_ms: 16.701,
            p99_ms: 18.21,
            paced_ms: 0.125,
            cpu_ms: 31.204,
            draws: 5123.4,
            reads: 9120,
        };
        let line = format!("2026-12-20T21:38:36.337562Z  INFO tempo_gpu::host: {window}");
        assert_eq!(Window::parse(&line), Some(window.clone()));
        let off = Window {
            on: false,
            reads: 0,
            ..window
        };
        assert_eq!(Window::parse(&off.to_string()), Some(off));
        assert_eq!(
            Window::parse("times between presents over 300 frames"),
            None
        );
        assert_eq!(
            Window::parse("paired window 3 (TEMPO_AB): TEMPO_TEST_X up; 2"),
            None
        );
    }

    /// Frames 10 ms apart through three windows of 2 s: each window counts the frames after its
    /// first second, between the counters taken at its two ends.
    #[test]
    fn a_window_counts_the_frames_after_its_first_second_and_the_next_begins_where_it_ends() {
        let mut paired = Paired::new("TEMPO_TEST_X".to_owned(), Duration::from_secs(2), SETTLE);
        let start = Instant::now();
        let tick = Duration::from_millis(10);
        // The counters as a function of the frame: 20 ms of processor time and 7 draws a frame.
        let frame = std::cell::Cell::new(0u64);
        let counts = || Counts {
            cpu_us: frame.get() * 20_000,
            paced_us: frame.get() * 1_500,
            draws: frame.get() * 7,
            reads: frame.get() * 3,
        };
        let mut windows = Vec::new();
        let mut opened = Vec::new();
        for i in 0..=600u64 {
            frame.set(i);
            let now = start + tick * i as u32;
            let took = (i > 0).then_some(tick);
            windows.extend(paired.step(now, took, counts));
            if paired.began == Some(now) {
                opened.push((i, paired.index));
            }
        }
        // Windows open at frames 0, 200, 400 and 600.
        assert_eq!(opened, [(0, 0), (200, 1), (400, 2), (600, 3)]);
        assert_eq!(windows.len(), 3);
        for (n, w) in windows.iter().enumerate() {
            assert_eq!((w.index, w.on), (n as u64, arm(n as u64)));
            // Frame 100 of the window is the mark; frames 101 to 200 are counted.
            assert_eq!(w.frames, 100);
            assert!((w.seconds - 1.0).abs() < 1e-9);
            assert_eq!((w.median_ms, w.mean_ms, w.p99_ms), (10.0, 10.0, 10.0));
            assert_eq!((w.cpu_ms, w.draws, w.reads), (20.0, 7.0, 300));
            assert_eq!(w.paced_ms, 1.5);
        }
    }

    #[test]
    fn a_window_with_no_frame_after_its_first_second_has_no_line() {
        let mut paired = Paired::new("TEMPO_TEST_X".to_owned(), Duration::from_secs(2), SETTLE);
        let start = Instant::now();
        let s = Duration::from_secs;
        assert_eq!(paired.step(start, None, Counts::default), None);
        // One frame three seconds later: it is the mark and the end at once.
        assert_eq!(paired.step(start + s(3), Some(s(3)), Counts::default), None);
        assert_eq!((paired.index, paired.began), (1, Some(start + s(3))));
        // A frame half a second into the next window, then the one that ends it.
        assert_eq!(
            paired.step(start + s(3) + s(1) / 2, Some(s(1) / 2), Counts::default),
            None
        );
        assert_eq!(paired.step(start + s(6), Some(s(3)), Counts::default), None);
        assert_eq!(paired.index, 2);
    }
}
