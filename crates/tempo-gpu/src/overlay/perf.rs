//! The performance overlay, in a corner of the output
//! ([`super::show_in_corner`]), which the frame shows through. It has three
//! levels, and F9 (`tempo_hle`'s gameinput) goes from one to the next and then
//! to none ([`cycle`]):
//!
//! - compact: one strip of the title's frame rate and frame time, how busy
//!   the card and the processor are, the card's memory and the process's,
//!   and under them a tick for each of the last frames;
//! - standard: the rate, a graph of the last frames' times, the slowest
//!   hundredth of the last minute's frames, the card's and the processor's
//!   time a frame and how busy they are, the card's memory and the process's;
//! - detailed: the same column and, further down it, the slowest thousandth
//!   and the longest frame, the card's idle time and what a frame copies, the
//!   host pipelines made and being made, and the card's memory by what the
//!   layer keeps in it (`crate::hostmem`).
//!
//! The benchmark has a level of its own ([`film`]), whatever the player's is: the scene and how
//! far it is, the rate and the graph, the average and the lows of the scene's own frames, the
//! card's clock with its time, and the two memories.
//!
//! The level it starts at, its corner, its size and how much of the frame
//! shows through are rows of the settings (`tempo_game::settings`), which
//! give them here ([`ask_level`], [`ask_corner`], [`ask_scale`],
//! [`ask_opacity`]) at the start and when the menu changes one. While frame
//! generation runs, the rate it presents at stands after the title's.
//!
//! At no level, a present reads one atomic here. Shown, each of the title's
//! frames at the host's present notes its time ([`frame`]), and four times a
//! second the figures are read anew ([`Reading`]) from counts kept
//! elsewhere: atomics, the frame line's per-second figures ([`second`]) and
//! the system's memory queries; no lock of the submission path is taken.
//! The present that follows paints them ([`draw`]).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use super::Corner;

mod draw;

/// The overlay's size beside the corner panels' at the same scale: its text is smaller in
/// points than theirs, and is read during play. The shaders' panel is drawn at it too
/// (`super::progress`).
pub(super) const OWN: f32 = 7.0 / 6.0;

/// The most room the overlay takes across the output at its own size, in the corner panels'
/// points: the other panels at the top stand clear of it (`super::panels`).
pub(super) const WIDEST: u32 = draw::WIDEST;

/// What the overlay shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Level {
    Compact,
    Standard,
    Detailed,
    Benchmark,
}

/// The level shown: 0 none, 1 compact, 2 standard, 3 detailed, 4 the benchmark's.
static LEVEL: AtomicU32 = AtomicU32::new(0);
/// Its corner (0 top left, 1 top right, 2 bottom left, 3 bottom right), its
/// size as a part of the corner panels' own, and how opaque its ground is
/// (0 to 1), the last two as f32 bits.
static CORNER: AtomicU32 = AtomicU32::new(0);
static SCALE: AtomicU32 = AtomicU32::new(1.0f32.to_bits());
static OPACITY: AtomicU32 = AtomicU32::new(0.75f32.to_bits());
/// One of these changed since the overlay was last painted: the next frame
/// paints it anew.
static CHANGED: AtomicBool = AtomicBool::new(false);

/// How the overlay is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Look {
    pub(crate) level: Level,
    pub(crate) corner: Corner,
    pub(crate) scale: f32,
    pub(crate) opacity: f32,
}

fn look() -> Option<Look> {
    let level = match LEVEL.load(Ordering::Acquire) {
        0 => return None,
        1 => Level::Compact,
        2 => Level::Standard,
        3 => Level::Detailed,
        _ => Level::Benchmark,
    };
    Some(Look {
        level,
        corner: match CORNER.load(Ordering::Relaxed) {
            0 => Corner::TopLeft,
            1 => Corner::TopRight,
            2 => Corner::BottomLeft,
            _ => Corner::BottomRight,
        },
        scale: f32::from_bits(SCALE.load(Ordering::Relaxed)),
        opacity: f32::from_bits(OPACITY.load(Ordering::Relaxed)),
    })
}

/// Shows the overlay at `level` (0 none, 1 compact, 2 standard, 3 detailed)
/// from the next of the title's frames on. A benchmark's run has its own.
pub fn ask_level(level: u32) {
    if !crate::benchmark::on() {
        put_level(level.min(3));
    }
}

fn put_level(level: u32) {
    // Under the sampler's lock, so that an overlay being read as it is
    // hidden is not shown after.
    let mut sampler = sampler::lock();
    LEVEL.store(level, Ordering::Release);
    CHANGED.store(true, Ordering::Release);
    if level == 0 {
        *sampler = None;
        super::hide_corner();
    }
}

/// The scene the benchmark films.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    /// Its name in the player's words, and which one it is of how many.
    pub name: String,
    pub number: usize,
    pub of: usize,
    pub seconds: f32,
}

static SCENE: std::sync::Mutex<Option<(Scene, std::time::Instant)>> = std::sync::Mutex::new(None);

/// Shows the benchmark's level for `scene`, whose frames begin with the next, or shows none.
pub(crate) fn film(scene: Option<Scene>) {
    // (a run by a script that has the overlay off has none here either)
    let off = |v: String| matches!(v.trim(), "off" | "0");
    let shows = scene.is_some() && !std::env::var("TEMPO_PERF_OVERLAY").is_ok_and(off);
    put_level(0);
    *SCENE.lock().unwrap_or_else(|e| e.into_inner()) =
        scene.map(|s| (s, std::time::Instant::now()));
    if shows {
        put_level(4);
    }
}

/// The next level: compact, standard, detailed, none.
pub fn cycle() {
    ask_level((LEVEL.load(Ordering::Acquire) + 1) % 4);
}

/// Stands the overlay in a corner: 0 top left, 1 top right, 2 bottom left,
/// 3 bottom right.
pub fn ask_corner(corner: u32) {
    CORNER.store(corner.min(3), Ordering::Relaxed);
    CHANGED.store(true, Ordering::Release);
}

/// Draws the overlay at `scale` times its own size (0.5 to 2).
pub fn ask_scale(scale: f32) {
    SCALE.store(scale.clamp(0.5, 2.0).to_bits(), Ordering::Relaxed);
    CHANGED.store(true, Ordering::Release);
}

/// How opaque the overlay's ground is: 0 clear to 1 opaque.
pub fn ask_opacity(opacity: f32) {
    OPACITY.store(opacity.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    CHANGED.store(true, Ordering::Release);
}

/// Swap chain presents so far, on either path (the title's frames, and
/// frame generation's own with them).
static PRESENTS: AtomicU64 = AtomicU64::new(0);

/// Frames shown by a present beyond the one it was given: those Streamline's
/// frame generation adds to it (`crate::streamline::generation`).
pub(crate) fn presented_more(n: u64) {
    PRESENTS.fetch_add(n, Ordering::Relaxed);
}

/// A swap chain present was made.
pub(crate) fn presented() {
    PRESENTS.fetch_add(1, Ordering::Relaxed);
}

/// The pictures given to a swap chain so far.
pub(crate) fn presents() -> u64 {
    PRESENTS.load(Ordering::Relaxed)
}

/// The frame line's figures of its last second, as f32 bits (NaN before
/// the first): the card's busy share in percent, and the megabytes of title
/// memory a frame copied.
static BUSY: AtomicU32 = AtomicU32::new(u32::MAX);
static COPIED: AtomicU32 = AtomicU32::new(u32::MAX);
/// The frame line's clock of the card, per frame of its last second, as f32
/// bits (NaN before the first): the card's time (the frame's less the card's
/// idle), the processor's (the frame's less the submitting thread's wait for
/// the card), and the card's idle time (nothing of ours queued).
static GPU_MS: AtomicU32 = AtomicU32::new(u32::MAX);
static CPU_MS: AtomicU32 = AtomicU32::new(u32::MAX);
static IDLE_MS: AtomicU32 = AtomicU32::new(u32::MAX);

/// The frame line's figures of the second just counted (`host`'s meter):
/// also the frame's time and, per frame, the card's idle time and the
/// submitting thread's wait for the card, all in milliseconds.
pub(crate) fn second(
    busy_percent: f64,
    copied_mb: f64,
    frame_ms: f64,
    idle_ms: f64,
    stood_ms: f64,
) {
    BUSY.store((busy_percent as f32).to_bits(), Ordering::Relaxed);
    COPIED.store((copied_mb as f32).to_bits(), Ordering::Relaxed);
    if frame_ms > 0.0 {
        let idle = idle_ms.clamp(0.0, frame_ms);
        PLAYED.lock().unwrap_or_else(|e| e.into_inner()).add(
            frame_ms,
            frame_ms - idle,
            super::blurred(),
        );
        GPU_MS.store(((frame_ms - idle) as f32).to_bits(), Ordering::Relaxed);
        CPU_MS.store(
            ((frame_ms - stood_ms.clamp(0.0, frame_ms)) as f32).to_bits(),
            Ordering::Relaxed,
        );
        IDLE_MS.store((idle as f32).to_bits(), Ordering::Relaxed);
    }
}

/// The frames of the last minute of play, a stretch at a time (a frame's time and the card's
/// share of it, in milliseconds), without those the menu was open in: the title draws next to
/// nothing under it.
struct Play {
    stretches: std::collections::VecDeque<(f64, f64)>,
    /// The menu was open in the last one: the one after it may have some of that too.
    held: bool,
}

static PLAYED: std::sync::Mutex<Play> = std::sync::Mutex::new(Play {
    stretches: std::collections::VecDeque::new(),
    held: false,
});

impl Play {
    /// The meter counts one every five seconds: a minute of them, and half of one at the least
    /// to go by.
    const MOST: usize = 12;
    const LEAST: usize = 6;

    fn add(&mut self, frame_ms: f64, card_ms: f64, held: bool) {
        if !std::mem::replace(&mut self.held, held) && !held {
            if self.stretches.len() == Self::MOST {
                self.stretches.pop_front();
            }
            self.stretches.push_back((frame_ms, card_ms));
        }
    }

    /// The middle one's frames a second, and the card's time that one in ten went over.
    fn figures(&self) -> Option<(f64, f64)> {
        let n = self.stretches.len();
        if n < Self::LEAST {
            return None;
        }
        let sorted = |of: fn(&(f64, f64)) -> f64| {
            let mut all: Vec<f64> = self.stretches.iter().map(of).collect();
            all.sort_by(f64::total_cmp);
            all
        };
        Some((
            1000.0 / sorted(|s| s.0)[n / 2],
            sorted(|s| s.1)[(n * 9 / 10).min(n - 1)],
        ))
    }
}

/// The last minute of play: its frames a second and the card's time for a frame in milliseconds.
/// `None` before half a minute of it.
pub fn played() -> Option<(f64, f64)> {
    PLAYED.lock().unwrap_or_else(|e| e.into_inner()).figures()
}

/// What was played so far says nothing of what comes: an option changed.
pub fn play_anew() {
    let mut play = PLAYED.lock().unwrap_or_else(|e| e.into_inner());
    play.stretches.clear();
}

/// The process's processor time over the last half second or more, as a share of all the PC's processors in percent
/// (f32 bits, NaN before the second sample), and the sample it was measured from (when, processor time in 100 ns).
static CPU_SHARE: AtomicU32 = AtomicU32::new(u32::MAX);
static CPU_SAMPLE: std::sync::Mutex<Option<(std::time::Instant, u64)>> =
    std::sync::Mutex::new(None);

/// [`CPU_SHARE`], measured again when half a second has passed since its sample.
fn cpu_share() -> f32 {
    use windows_sys::Win32::Foundation::FILETIME;
    let now = std::time::Instant::now();
    let mut sample = CPU_SAMPLE.lock().unwrap_or_else(|e| e.into_inner());
    if sample.is_none_or(|(at, _)| now.duration_since(at).as_millis() >= 500) {
        let mut times = [FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        }; 4];
        let [created, exited, kernel, user] = &mut times;
        // SAFETY: a plain query of our own process.
        let ok = unsafe {
            windows_sys::Win32::System::Threading::GetProcessTimes(
                windows_sys::Win32::System::Threading::GetCurrentProcess(),
                created,
                exited,
                kernel,
                user,
            )
        } != 0;
        if ok {
            let v = |f: &FILETIME| u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime);
            let busy = v(&times[2]) + v(&times[3]);
            if let Some((at, before)) = *sample {
                let processors = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
                let wall = now.duration_since(at).as_secs_f64() * 1e7 * processors;
                let share = (busy.saturating_sub(before) as f64 / wall * 100.0).clamp(0.0, 100.0);
                CPU_SHARE.store((share as f32).to_bits(), Ordering::Relaxed);
            }
            *sample = Some((now, busy));
        }
    }
    f32::from_bits(CPU_SHARE.load(Ordering::Relaxed))
}

pub(crate) use sampler::frame;

/// What the card's memory holds, as the overlay names it: the layer's pools
/// (`crate::hostmem`) by what a player would call them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    Streamed,
    Textures,
    /// The title's memory as the card reads it: the copies and the heaps fed
    /// from it.
    Mirror,
    Geometry,
    RayTracing,
    FrameGen,
    /// The small pools, and the memory no pool names.
    Other,
    /// The free space of the layer's heaps.
    Free,
}

impl Group {
    const ALL: [Group; 8] = [
        Group::Streamed,
        Group::Textures,
        Group::Mirror,
        Group::Geometry,
        Group::RayTracing,
        Group::FrameGen,
        Group::Other,
        Group::Free,
    ];

    fn of(pool: crate::hostmem::Pool) -> Group {
        use crate::hostmem::Pool;
        match pool {
            Pool::Streamed => Group::Streamed,
            Pool::Textures => Group::Textures,
            Pool::Copies | Pool::FedHeap => Group::Mirror,
            Pool::Geometry => Group::Geometry,
            Pool::RayTracing => Group::RayTracing,
            Pool::FrameGen => Group::FrameGen,
            Pool::Bind
            | Pool::Sharpen
            | Pool::Upload
            | Pool::ReadBack
            | Pool::Diagnostics
            | Pool::Aliased => Group::Other,
        }
    }
}

/// The card's memory.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Vram {
    /// In use by the process, the limit the layer aims to keep under
    /// (`crate::cardmem`), and the system's budget for the process.
    pub(crate) used: u64,
    pub(crate) target: u64,
    pub(crate) budget: u64,
    /// The PC's memory shared with the card, in use and its budget, once it
    /// is used.
    pub(crate) shared: Option<(u64, u64)>,
    /// What is in use, by group, in [`Group::ALL`]'s order; none of nothing.
    pub(crate) groups: Vec<(Group, u64)>,
}

/// The benchmark's scene at one refresh.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Filmed {
    pub(crate) name: String,
    pub(crate) number: usize,
    pub(crate) of: usize,
    /// How much of it is done, 0 to 1.
    pub(crate) done: f32,
    /// The rate of its frames so far.
    pub(crate) average: f32,
    /// The card's clock in MHz; 0 where it is not known.
    pub(crate) clock: u32,
}

/// The overlay's figures at one refresh. A time is in milliseconds; a figure
/// not known yet is NaN.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Reading {
    /// The title's frames a second and a frame's time over the last second.
    pub(crate) rate: Option<(f32, f32)>,
    /// The rate the swap chain is given pictures at, while frame generation
    /// runs.
    pub(crate) shown: Option<f32>,
    /// The last frames' times, oldest first, and their median.
    pub(crate) times: Vec<f32>,
    pub(crate) median: f32,
    /// Of the last minute's frames: the mean time of the slowest hundredth,
    /// of the slowest thousandth, and the longest; none before enough frames.
    pub(crate) lows: Option<[f32; 3]>,
    /// The card's busy share in percent and the megabytes of title memory a
    /// frame copies.
    pub(crate) busy: f32,
    pub(crate) copied: f32,
    /// A frame's time on the card, on the processor, and the card's idle
    /// time.
    pub(crate) gpu: f32,
    pub(crate) cpu: f32,
    pub(crate) idle: f32,
    /// The process's share of all the PC's processors, in percent.
    pub(crate) cpu_share: f32,
    /// The process's private memory in the PC's physical memory.
    pub(crate) ram: u64,
    /// The PC's physical memory.
    pub(crate) ram_of: u64,
    pub(crate) vram: Option<Vram>,
    /// Host pipelines made and loaded so far, those being made now and
    /// those queued behind them.
    pub(crate) pipelines: u64,
    pub(crate) making: u64,
    pub(crate) queued: u64,
    pub(crate) filmed: Option<Filmed>,
}

/// The card's memory by group: `pools` (the layer's, with their bytes) and
/// the free space of its heaps, with what of `used` no pool names counted
/// with the small pools; in [`Group::ALL`]'s order, so that a group keeps its
/// place while the figures change, none of nothing.
fn groups(pools: &[(crate::hostmem::Pool, u64)], free: u64, used: u64) -> Vec<(Group, u64)> {
    let named: u64 = pools.iter().map(|p| p.1).sum::<u64>() + free;
    let mut bytes = [0u64; Group::ALL.len()];
    for &(pool, b) in pools {
        bytes[Group::of(pool) as usize] += b;
    }
    bytes[Group::Other as usize] += used.saturating_sub(named);
    bytes[Group::Free as usize] += free;
    Group::ALL
        .into_iter()
        .map(|g| (g, bytes[g as usize]))
        .filter(|g| g.1 > 0)
        .collect()
}

mod sampler {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::time::{Duration, Instant};

    use super::{
        BUSY, CHANGED, COPIED, CPU_MS, Filmed, GPU_MS, IDLE_MS, LEVEL, Ordering, PRESENTS, Reading,
        SCENE, Vram, cpu_share, draw, groups, look,
    };
    use crate::hostmem::Place;

    /// The frames kept for the graph, which draws as many of the last as its
    /// width has room for.
    const GRAPH: usize = 360;
    /// How often the figures are read anew.
    const REFRESH: Duration = Duration::from_millis(250);
    /// The frames the rate and the time are of: the last second's.
    const RATE_OVER_MS: f32 = 1000.0;
    /// The frames the lows and the longest frame are of: the last minute's.
    const LOWS_OVER_MS: f32 = 60_000.0;
    /// The lows have a figure from this many frames on.
    const LOWS_LEAST: usize = 100;
    /// The samples of the presents' count the presented rate is over (the
    /// last second's, at [`REFRESH`]).
    const PRESENT_SAMPLES: usize = 5;

    /// What the figures are read from, kept while the overlay shows.
    pub(super) struct Sampler {
        last: Instant,
        /// The last frames' times, milliseconds, oldest first.
        times: VecDeque<f32>,
        /// The times of the last [`LOWS_OVER_MS`] of frames, oldest first,
        /// and their sum.
        minute: VecDeque<f32>,
        minute_ms: f32,
        refreshed: Option<Instant>,
        /// The presents' count at the last refreshes, oldest first.
        presents: VecDeque<(Instant, u64)>,
    }

    static SAMPLER: Mutex<Option<Sampler>> = Mutex::new(None);

    pub(super) fn lock() -> MutexGuard<'static, Option<Sampler>> {
        SAMPLER.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One of the title's frames reached the host's present (on either
    /// path).
    pub(crate) fn frame() {
        if LEVEL.load(Ordering::Relaxed) == 0 {
            return;
        }
        let mut held = lock();
        let Some(look) = look() else {
            return;
        };
        let now = Instant::now();
        let s = held.get_or_insert_with(|| Sampler {
            last: now,
            times: VecDeque::with_capacity(GRAPH + 1),
            minute: VecDeque::new(),
            minute_ms: 0.0,
            refreshed: None,
            presents: VecDeque::with_capacity(PRESENT_SAMPLES + 1),
        });
        if s.refreshed.is_some() {
            let ms = now.duration_since(s.last).as_secs_f32() * 1000.0;
            s.times.push_back(ms);
            if s.times.len() > GRAPH {
                s.times.pop_front();
            }
            s.minute.push_back(ms);
            s.minute_ms += ms;
            while s.minute.len() > 1 && s.minute_ms - s.minute[0] >= LOWS_OVER_MS {
                s.minute_ms -= s.minute.pop_front().unwrap_or(0.0);
            }
        }
        s.last = now;
        let changed = CHANGED.swap(false, Ordering::AcqRel);
        if !changed
            && s.refreshed
                .is_some_and(|at| now.duration_since(at) < REFRESH)
        {
            return;
        }
        // (a change of the look alone paints the figures as they stand, and leaves the
        // presents' samples a refresh apart)
        if !changed || s.refreshed.is_none() {
            s.presents
                .push_back((now, PRESENTS.load(Ordering::Relaxed)));
            if s.presents.len() > PRESENT_SAMPLES {
                s.presents.pop_front();
            }
        }
        s.refreshed = Some(now);
        let reading = s.reading();
        super::super::show_in_corner(Arc::new(move |width, height| {
            (draw::paint(&reading, look, (width, height)), look.corner)
        }));
    }

    /// The mean of the slowest `share` of `slowest` (times, longest first; at least one).
    fn low(slowest: &[f32], share: f32) -> f32 {
        let k = ((slowest.len() as f32 * share).ceil() as usize).clamp(1, slowest.len());
        slowest[..k].iter().sum::<f32>() / k as f32
    }

    impl Sampler {
        fn reading(&self) -> Reading {
            // What the swap chain was given, while frame generation runs.
            let each = crate::framegen::generated_each();
            // (Intel's swap chain shows its own frames: the presents times what it shows to each)
            let xess = crate::xefg::status().map(|(_, shown_each)| shown_each);
            let shown = match (self.presents.front(), self.presents.back()) {
                (Some(&(t0, c0)), Some(&(t1, c1))) if (each > 0 || xess.is_some()) && t1 > t0 => {
                    let rate = (c1 - c0) as f64 / t1.duration_since(t0).as_secs_f64();
                    Some(match xess {
                        Some(shown_each) => rate * f64::from(shown_each),
                        None => rate,
                    } as f32)
                }
                _ => None,
            };
            let (mut n, mut sum) = (0u32, 0.0f32);
            for &ms in self.times.iter().rev() {
                if sum >= RATE_OVER_MS {
                    break;
                }
                (n, sum) = (n + 1, sum + ms);
            }
            let mut sorted: Vec<f32> = self.times.iter().copied().collect();
            sorted.sort_by(f32::total_cmp);
            // The last minute's frames: the slowest hundredth and the
            // slowest thousandth of them, each as the mean of those
            // frames' times (at least one frame), and the longest.
            let mut slowest: Vec<f32> = self.minute.iter().copied().collect();
            slowest.sort_by(|a, b| b.total_cmp(a));
            let [busy, copied, cpu, gpu, idle] = [&BUSY, &COPIED, &CPU_MS, &GPU_MS, &IDLE_MS]
                .map(|v| f32::from_bits(v.load(Ordering::Relaxed)));
            // The card's own memory in use, the target the layer aims to
            // stay under (`crate::cardmem`) and the budget, that memory by
            // the layer's pools, and the PC's memory shared with the card
            // once it is used.
            let vram = crate::host::host()
                .and_then(|h| h.video_memory_groups())
                .map(|g| {
                    let a = crate::hostmem::now();
                    Vram {
                        used: g[0][1],
                        target: crate::cardmem::figures().map_or(g[0][0], |f| f.target()),
                        budget: g[0][0],
                        shared: (g[1][1] >= 1 << 29).then_some((g[1][1], g[1][0])),
                        groups: groups(
                            &a.largest(Place::Card),
                            a.free[Place::Card as usize],
                            g[0][1],
                        ),
                    }
                });
            // Host pipelines made and loaded so far; and those being made
            // now and those queued behind them (the queue's count holds
            // both).
            let [made, loaded, making, waiting] = crate::pipeline::host_counts();
            Reading {
                rate: (n > 0).then(|| (n as f32 * 1000.0 / sum, sum / n as f32)),
                shown,
                times: self.times.iter().copied().collect(),
                median: sorted.get(sorted.len() / 2).copied().unwrap_or(0.0),
                lows: (slowest.len() >= LOWS_LEAST)
                    .then(|| [low(&slowest, 0.01), low(&slowest, 0.001), slowest[0]]),
                busy,
                copied,
                gpu,
                cpu,
                idle,
                cpu_share: cpu_share(),
                ram: crate::host::private_resident(),
                ram_of: crate::host::installed_ram(),
                vram,
                pipelines: made + loaded,
                making: if waiting > 0 { making } else { 0 },
                queued: waiting.saturating_sub(making),
                filmed: SCENE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .map(|(scene, began)| Filmed {
                        name: scene.name.clone(),
                        number: scene.number,
                        of: scene.of,
                        done: (began.elapsed().as_secs_f32() / scene.seconds).min(1.0),
                        average: self.minute.len() as f32 * 1000.0 / self.minute_ms,
                        clock: crate::benchmark::clock_now(),
                    }),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn a_low_is_the_mean_of_the_slowest_share_and_of_one_frame_at_least() {
            let slowest: Vec<f32> = (1..=200).rev().map(|n| n as f32).collect();
            assert_eq!(super::low(&slowest, 0.01), 199.5);
            assert_eq!(super::low(&slowest, 0.001), 200.0);
            assert_eq!(super::low(&[7.0], 0.01), 7.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_minute_is_what_was_played_with_the_menu_closed() {
        let mut play = Play {
            stretches: std::collections::VecDeque::new(),
            held: false,
        };
        for _ in 0..Play::LEAST - 1 {
            play.add(20.0, 15.0, false);
        }
        assert_eq!(play.figures(), None);
        // The menu open, and the stretch it closes in.
        play.add(4.0, 1.0, true);
        play.add(9.0, 6.0, false);
        assert_eq!(play.figures(), None);
        play.add(20.0, 15.0, false);
        assert_eq!(play.figures(), Some((50.0, 15.0)));
        for _ in 0..Play::MOST - 2 {
            play.add(16.0, 10.0, false);
        }
        play.add(40.0, 30.0, false);
        play.add(40.0, 30.0, false);
        assert_eq!(play.stretches.len(), Play::MOST);
        assert_eq!(play.figures(), Some((62.5, 30.0)));
    }
    use crate::hostmem::Pool;

    #[test]
    fn the_key_goes_through_the_levels_and_then_to_none() {
        ask_level(0);
        let mut seen = Vec::new();
        for _ in 0..5 {
            cycle();
            seen.push(look().map(|l| l.level));
        }
        ask_level(0);
        assert_eq!(
            seen,
            [
                Some(Level::Compact),
                Some(Level::Standard),
                Some(Level::Detailed),
                None,
                Some(Level::Compact)
            ]
        );
    }

    #[test]
    fn the_card_s_memory_is_grouped_and_what_no_pool_names_is_with_the_rest() {
        let pools = [
            (Pool::Streamed, 4000),
            (Pool::Copies, 700),
            (Pool::FedHeap, 500),
            (Pool::Upload, 30),
            (Pool::Bind, 20),
        ];
        assert_eq!(
            groups(&pools, 300, 6000),
            [
                (Group::Streamed, 4000),
                (Group::Mirror, 1200),
                (Group::Other, 500),
                (Group::Free, 300),
            ]
        );
        // Less in use than the pools hold (the two are read apart): nothing unnamed.
        assert_eq!(
            groups(&[(Pool::Textures, 10)], 0, 5),
            [(Group::Textures, 10)]
        );
        assert!(groups(&[], 0, 0).is_empty());
    }
}
