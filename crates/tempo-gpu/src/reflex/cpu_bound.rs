//! Reflex while the processor limits the frame rate: the game tick goes
//! without the driver's sleep, and the driver's low latency mode is paused.
//!
//! With the card idle part of each frame there is no queue in front of it to
//! keep short, and the driver's sleep only delays the next frame. Left on
//! without the sleep, the driver makes up for it by blocking inside
//! `Present`, so the mode is paused with it (low latency and boost off) and
//! given back at the frame that ends the stretch. The markers go on, and with
//! them the driver's reports, which is what tells such a stretch: how long the
//! card ran each of the last frames' work against the time from frame to
//! frame. Frame generation, asked for or running, keeps the sleep on every
//! tick. Through Streamline ([`super::Driver`]) its sleep is still called
//! before a tick that goes without one, as NVIDIA's guide asks; with the mode
//! off it returns at once.
//!
//! `TEMPO_REFLEX_CPU_SLEEP`: `auto` (the default) as above, `always` the
//! sleep before every tick, `never` none and the mode paused from the first
//! tick.
//!
//! Ported from VODKA v0.8.0 and v0.8.1 (skuza-oss/vodka, a modified version
//! of larp, GPL-3.0-or-later), `crates/larp-gpu/src/reflex.rs` and the
//! frame's waits it counts in `crates/larp-gpu/src/host.rs` and
//! `crates/larp-gpu/src/frame.rs`: its commits b19a887, 7186ecb, 3a56f63,
//! 6dfbe0a, fd6dff4, e81d5d4 and 1d39bf6, by skuzadev; the busy share over
//! up to 16 reports, the busy card that has to last and the easing of the
//! calm frames from its v0.9.0-rc.2 commit ec055d6, by skuzadev. The
//! activation of the
//! frames on their way, which VODKA keeps under the same lock, is not here:
//! [`Pace`] holds what the pause and the readings need. What the driver's
//! reports were seen to hold here: `docs/notes/host-reflex-reports.md`.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use super::{ACTIVE, Api, Driver, GIVEN, LAST, Mode, REFUSED, version};

/// `NV_LATENCY_RESULT_PARAMS_V1::FrameReport`: what the driver saw of one
/// frame, by the number its markers carried.
#[repr(C)]
#[derive(Clone, Copy)]
struct FrameReport {
    frame: u64,
    input_sample: u64,
    /// Each pair a start and an end.
    simulation: [u64; 2],
    submit: [u64; 2],
    present: [u64; 2],
    driver: [u64; 2],
    os_queue: [u64; 2],
    gpu_start: u64,
    gpu_end: u64,
    /// From `gpu_start` to `gpu_end` without the idle stretches between.
    gpu_active_us: u32,
    /// From the `gpu_end` of the frame before to this one's.
    gpu_frame_us: u32,
    reserved: [u8; 120],
}

/// The reports as Streamline hands them on (`sl::ReflexReport`): the same
/// ones, NVAPI's.
impl From<&crate::streamline::abi::ReflexReport> for FrameReport {
    fn from(r: &crate::streamline::abi::ReflexReport) -> Self {
        Self {
            frame: r.frame_id,
            input_sample: r.input_sample_time,
            simulation: [r.sim_start_time, r.sim_end_time],
            submit: [r.render_submit_start_time, r.render_submit_end_time],
            present: [r.present_start_time, r.present_end_time],
            driver: [r.driver_start_time, r.driver_end_time],
            os_queue: [r.os_render_queue_start_time, r.os_render_queue_end_time],
            gpu_start: r.gpu_render_start_time,
            gpu_end: r.gpu_render_end_time,
            gpu_active_us: r.gpu_active_render_time_us,
            gpu_frame_us: r.gpu_frame_time_us,
            reserved: [0; 120],
        }
    }
}

impl FrameReport {
    const ZERO: Self = Self {
        frame: 0,
        input_sample: 0,
        simulation: [0; 2],
        submit: [0; 2],
        present: [0; 2],
        driver: [0; 2],
        os_queue: [0; 2],
        gpu_start: 0,
        gpu_end: 0,
        gpu_active_us: 0,
        gpu_frame_us: 0,
        reserved: [0; 120],
    };
}

/// `NV_LATENCY_RESULT_PARAMS_V1`: the newest finished frame is the last
/// report, and all are zero until the driver has enough of them.
#[repr(C)]
pub(super) struct LatencyResults {
    version: u32,
    reports: [FrameReport; REPORTS],
    reserved: [u8; 32],
}

const REPORTS: usize = 64;

impl LatencyResults {
    /// By NVAPI (`NvAPI_D3D_GetLatency`): its status, `None` with a driver
    /// that has no such call.
    fn by_nvapi(&mut self, api: &Api) -> Option<i32> {
        let latency = api.latency?;
        self.version = version::<LatencyResults>();
        // SAFETY: the host device and a structure of the version it names.
        Some(unsafe { latency(api.device as *mut c_void, self) })
    }

    /// By Streamline (`slReflexGetState`): its result.
    fn by_streamline(&mut self) -> i32 {
        use crate::streamline::{abi, reflex};
        let mut state = abi::ReflexState::default();
        let code = reflex::reports(&mut state);
        if abi::done(code) && state.latency_report_available {
            for (ours, theirs) in self.reports.iter_mut().zip(&state.frame_report) {
                *ours = theirs.into();
            }
        }
        if abi::done(code) { 0 } else { code }
    }
}

// The sizes and places a C++ compiler gives NVIDIA's `nvapi.h`.
const _: () = {
    use std::mem::offset_of;
    assert!(REPORTS == crate::streamline::abi::REFLEX_FRAME_REPORT_COUNT);
    assert!(size_of::<FrameReport>() == 240);
    assert!(offset_of!(FrameReport, simulation) == 16);
    assert!(offset_of!(FrameReport, submit) == 32);
    assert!(offset_of!(FrameReport, present) == 48);
    assert!(offset_of!(FrameReport, driver) == 64);
    assert!(offset_of!(FrameReport, os_queue) == 80);
    assert!(offset_of!(FrameReport, gpu_start) == 96);
    assert!(offset_of!(FrameReport, gpu_end) == 104);
    assert!(offset_of!(FrameReport, gpu_active_us) == 112);
    assert!(offset_of!(FrameReport, gpu_frame_us) == 116);
    assert!(offset_of!(FrameReport, reserved) == 120);
    assert!(size_of::<LatencyResults>() == 15_400 && align_of::<LatencyResults>() == 8);
    assert!(offset_of!(LatencyResults, reports) == 8);
    assert!(offset_of!(LatencyResults, reserved) == 15_368);
    assert!(version::<LatencyResults>() == 0x1_3C28);
};

/// `TEMPO_REFLEX_CPU_SLEEP`: the driver's sleep while the processor limits
/// the frame rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CpuSleep {
    /// None while [`CpuBound`] says so.
    Auto,
    /// Before every tick.
    Always,
    /// None, whatever the limit.
    Never,
}

fn parse_cpu_sleep(word: Option<&str>) -> CpuSleep {
    match word {
        Some("always") => CpuSleep::Always,
        Some("never") => CpuSleep::Never,
        _ => CpuSleep::Auto,
    }
}

fn cpu_sleep_policy() -> CpuSleep {
    parse_cpu_sleep(tempo_switch::word!(
        "TEMPO_REFLEX_CPU_SLEEP",
        ["auto", "always", "never"]
    ))
}

/// Whether a tick sleeps. `held`: frame generation paces the
/// frames by this sleep, so it stays in every policy.
const fn should_sleep(policy: CpuSleep, cpu_bound: bool, held: bool) -> bool {
    held || match policy {
        CpuSleep::Auto => !cpu_bound,
        CpuSleep::Always => true,
        CpuSleep::Never => false,
    }
}

/// What needs the sleep for its own pacing.
#[derive(Clone, Copy, Default)]
struct Pacing {
    /// Frames are generated now.
    generating: bool,
    /// Generated frames are asked for, also before the present that starts
    /// them, whichever the generator.
    asked: bool,
    /// XeSS frame generation was asked for when the host device was made.
    xess: bool,
}

impl Pacing {
    const fn holds(self) -> bool {
        self.generating || self.asked || self.xess
    }
}

fn sleep_held() -> bool {
    Pacing {
        generating: crate::framegen::running().is_some(),
        asked: crate::framegen::asked() != 0,
        xess: crate::xefg::on(),
    }
    .holds()
}

/// One presented frame's waits, in microseconds.
#[derive(Clone, Copy, Default)]
struct Load {
    /// The submitting thread stood waiting for the card.
    gpu_wait_us: u64,
    /// Inside the swap chain's `Present`, which blocks on a full queue.
    present_us: u64,
    /// The title's frame clock's waits (its frame cap).
    paced_us: u64,
}

/// Since the last presented frame: microseconds a submitting thread stood
/// waiting for the card, and those the title's frame waits slept.
static GPU_WAIT_US: AtomicU64 = AtomicU64::new(0);
static PACED_US: AtomicU64 = AtomicU64::new(0);

/// A submitting thread stood `us` waiting for the card.
pub(crate) fn waited_for_card(us: u64) {
    if us > 0 {
        GPU_WAIT_US.fetch_add(us, Relaxed);
    }
}

/// A frame wait of the title's slept `us`.
pub(crate) fn paced(us: u64) {
    if us > 0 {
        PACED_US.fetch_add(us, Relaxed);
    }
}

/// The card's busy share by the driver's reports of its last
/// [`SHARE_FRAMES`] finished frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reading {
    busy: u64,
    /// The newest report's frame, and how many numbers it is behind the last
    /// one presented: counted again at every frame ([`Reading::at`]).
    newest: u64,
    behind: u64,
}

impl Reading {
    /// This reading with `presented` as the last frame presented, while it
    /// still says something of the card.
    fn at(self, presented: u64) -> Result<Self, Unread> {
        // A number never presented wraps to a large distance.
        let behind = presented.wrapping_sub(self.newest);
        if behind > STALE {
            Err(Unread::Stale(behind))
        } else {
            Ok(Self { behind, ..self })
        }
    }
}

/// Why there is no [`Reading`]. The card counts as busy then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unread {
    /// Not asked yet.
    Not,
    NoFunction,
    /// NVAPI's status or Streamline's result.
    Refused(i32),
    /// Too few frames finished since the mode was turned on.
    Few,
    /// The newest report is this many frame numbers behind.
    Stale(u64),
    /// The newest report is still this frame's, as at the reading before.
    Frozen(u64),
    /// Reports out of order, twice for one frame, or of a frame that was not
    /// presented yet.
    Disordered,
    /// A report without the card's times.
    Untimed,
}

/// How far the newest report may be behind the last frame presented. The
/// driver's header wants some 90 frames for its 64 reports, which leaves
/// about this many on their way.
const STALE: u64 = 32;

/// The card's busy share from the driver's reports: how long it ran each
/// frame's work, without the gaps inside the frame, against the time from
/// frame to frame. Work sent in many small pieces all through a frame keeps
/// something on the queues nearly all the time, so the queues' fences show
/// a busy card where this does not.
///
/// The newest [`WINDOW`] reports have to be good. The share is the mean over
/// up to [`SHARE_FRAMES`], as far back as good reports go on: with the
/// processor at its limit the frames' lengths jitter so much that the mean of
/// only [`WINDOW`] of them shows a busy card every few seconds.
///
/// `since` is the last frame number from before the mode was given, and
/// `presented` the last frame presented.
fn gpu_busy(
    reports: &[FrameReport; REPORTS],
    since: u64,
    presented: u64,
) -> Result<Reading, Unread> {
    let newest = &reports[REPORTS - WINDOW..];
    if newest.iter().any(|r| r.frame <= since) {
        return Err(Unread::Few);
    }
    // Numbers may be left out (a frame that was never presented), not more.
    if newest.windows(2).any(|pair| pair[0].frame >= pair[1].frame)
        || newest.iter().any(|r| r.frame > presented)
    {
        return Err(Unread::Disordered);
    }
    let untimed = |r: &FrameReport| {
        r.gpu_start == 0 || r.gpu_end <= r.gpu_start || r.gpu_active_us == 0 || r.gpu_frame_us == 0
    };
    if newest.iter().any(untimed) {
        return Err(Unread::Untimed);
    }
    let mut from = REPORTS - WINDOW;
    while from > REPORTS - SHARE_FRAMES {
        let older = &reports[from - 1];
        if older.frame <= since || older.frame >= reports[from].frame || untimed(older) {
            break;
        }
        from -= 1;
    }
    let counted = &reports[from..];
    let sum = |of: fn(&FrameReport) -> u32| counted.iter().map(|r| u64::from(of(r))).sum::<u64>();
    let busy = sum(|r| r.gpu_active_us) * 100 / sum(|r| r.gpu_frame_us);
    Reading {
        busy: busy.min(100),
        newest: newest[WINDOW - 1].frame,
        behind: 0,
    }
    .at(presented)
}

/// Why the sleep stays, or comes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Keeps {
    /// Frame generation needs it ([`Pacing`]).
    Pacing = 0,
    /// Nothing is known of the card ([`Unread`]).
    Unread = 1,
    GpuBusy = 2,
    GpuWait = 3,
    Present = 4,
    /// The frame cap holds the frames back, whatever the card does.
    Cap = 5,
}

impl Keeps {
    /// Whether the card may be the limit, or is not known not to be.
    const fn card(self) -> bool {
        !matches!(self, Self::Pacing | Self::Cap)
    }
}

/// What a presented frame changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    /// The ticks go without the sleep from here.
    Begins,
    Ends(Keeps),
}

/// Tells the stretches in which the processor limits the frame rate.
///
/// The waits for the card alone cannot: the title waits for its frame fence
/// by reading its memory, and the driver's sleep keeps the queue short, so
/// the submitting thread seldom waits even with the card at its limit. The
/// card's busy share ([`gpu_busy`]) tells the two apart, and the waits only
/// end a stretch early. Going without the sleep takes [`CpuBound::need`]
/// frames in a row; the sleep is back at the first frame that waits, or
/// once the card was read as busy for [`BUSY_FRAMES`] in a row.
struct CpuBound {
    presents: [u64; WINDOW],
    at: usize,
    /// Frames in a row that let a stretch begin, and how many it takes.
    calm: u32,
    need: u32,
    /// Frames in a row with the card's share at the upper mark of
    /// [`BUSY_PERCENT`].
    busy: u32,
    /// How many more calm frames than busy ones the sleep had since `need`
    /// last changed ([`EASE_FRAMES`]).
    eased: u32,
    /// Frames of the stretch under way, `None` while the tick sleeps.
    without: Option<u32>,
    /// Frames per [`Keeps`] since the last line.
    kept: [u32; 6],
}

/// Frames from one call for the reports to the next.
const WINDOW: usize = 4;
/// The frames the card's busy share is a mean of.
const SHARE_FRAMES: usize = 16;
/// More than [`SHARE_FRAMES`]: one long frame with an idle card lowers every
/// share it is part of, and alone must not begin a stretch.
const CALM_FRAMES: u32 = 32;
const _: () = assert!(SHARE_FRAMES <= REPORTS && CALM_FRAMES as usize >= SHARE_FRAMES + 2 * WINDOW);
/// A busy card ends a stretch with the fourth reading in a row that shows it.
/// With the share's own delay the sleep is back about 30 frames after the
/// card became the limit.
const BUSY_FRAMES: u32 = 3 * WINDOW as u32 + 1;
/// A stretch the card ends before this many frames doubles what the next
/// one takes, up to [`CALM_MOST`]: a scene at the edge of both limits does
/// not switch back and forth. The frame cap says nothing of the card, so a
/// stretch it ends costs the next one nothing.
const SHORT_STRETCH: u32 = 240;
const CALM_MOST: u32 = 128;
/// This many more calm frames than busy ones with the sleep halve what the
/// next stretch takes, down to [`CALM_FRAMES`]: a busy scene that is over
/// does not hold back the rest of the session. Busy is from the lower mark of
/// [`BUSY_PERCENT`] here: the driver's sleep leaves gaps, and a card at its
/// limit then often shows only some 90 %.
const EASE_FRAMES: u32 = 128;
/// The card's busy share in percent, and a wait in microseconds: below the
/// first a stretch may begin, from the second on it ends.
const BUSY_PERCENT: [u64; 2] = [88, 96];
const WAIT_US: [u64; 2] = [500, 2_000];
const PRESENT_US: [u64; 2] = [2_000, 5_000];

impl CpuBound {
    const fn new() -> Self {
        Self {
            presents: [0; WINDOW],
            at: 0,
            calm: 0,
            need: CALM_FRAMES,
            busy: 0,
            eased: 0,
            without: None,
            kept: [0; 6],
        }
    }

    /// The mean `Present` of the last [`WINDOW`] frames.
    fn present_us(&self) -> u64 {
        self.presents.iter().sum::<u64>() / WINDOW as u64
    }

    /// What speaks for the sleep at this frame. The cap comes last: with a
    /// busy card too, the card is the reason. In a stretch a busy card alone
    /// has to last ([`BUSY_FRAMES`]), the waits do not.
    fn keeps(&self, load: Load, busy: Option<u64>, held: bool) -> Option<Keeps> {
        let level = usize::from(self.without.is_some());
        if held {
            return Some(Keeps::Pacing);
        }
        let Some(busy) = busy else {
            return Some(Keeps::Unread);
        };
        let waits = [
            (load.gpu_wait_us >= WAIT_US[level], Keeps::GpuWait),
            (self.present_us() >= PRESENT_US[level], Keeps::Present),
            (load.paced_us >= WAIT_US[level], Keeps::Cap),
        ]
        .into_iter()
        .find_map(|(over, why)| over.then_some(why));
        if busy < BUSY_PERCENT[level] || (waits.is_none() && level == 1 && self.busy < BUSY_FRAMES)
        {
            return waits;
        }
        Some(Keeps::GpuBusy)
    }

    /// A frame with the sleep, and what spoke for it. A wait, a pacer or an
    /// unknown card says nothing here.
    fn ease(&mut self, keeps: Option<Keeps>) {
        match keeps {
            None => self.eased += 1,
            Some(Keeps::GpuBusy) => self.eased = self.eased.saturating_sub(1),
            Some(_) => {}
        }
        if self.eased >= EASE_FRAMES {
            self.eased = 0;
            self.need = (self.need / 2).max(CALM_FRAMES);
        }
    }

    /// A frame was presented, with the card's busy share as last read
    /// (`None`: not known). Whether a stretch began or ended with it.
    fn frame(&mut self, load: Load, busy: Option<u64>, held: bool) -> Option<Change> {
        self.presents[self.at] = load.present_us;
        self.at = (self.at + 1) % WINDOW;
        let full = busy.is_some_and(|busy| busy >= BUSY_PERCENT[1]);
        self.busy = if full { self.busy.saturating_add(1) } else { 0 };
        let keeps = self.keeps(load, busy, held);
        if let Some(why) = keeps {
            self.kept[why as usize] += 1;
        }
        let Some(frames) = self.without else {
            self.calm = if keeps.is_none() { self.calm + 1 } else { 0 };
            self.ease(keeps);
            if self.calm < self.need {
                return None;
            }
            self.calm = 0;
            self.without = Some(0);
            return Some(Change::Begins);
        };
        let Some(why) = keeps else {
            let frames = frames.saturating_add(1);
            self.without = Some(frames);
            if frames >= SHORT_STRETCH {
                self.need = CALM_FRAMES;
            }
            return None;
        };
        if why.card() && frames < SHORT_STRETCH {
            self.need = (self.need * 2).min(CALM_MOST);
        }
        self.eased = 0;
        self.without = None;
        Some(Change::Ends(why))
    }
}

/// What the driver's reports are held against, kept with [`Pace`].
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Stamp {
    /// Counts each time a mode was given to the driver: on, off, or on with
    /// another boost. 0 before the first. Nothing read or concluded in one
    /// generation counts in another.
    generation: u64,
    /// The last frame number given before this generation.
    since: u64,
    /// The highest frame number whose present has begun.
    presented: u64,
}

/// The driver's mode as this module follows it, under one lock with the
/// calls that pause it and give it back; [`super::give`] makes its own call
/// to the driver under the same lock.
pub(super) struct Pace {
    /// Whether the driver has the mode on, as [`ACTIVE`] (which is read
    /// without the lock).
    active: bool,
    stamp: Stamp,
    /// The driver's low latency mode is off for now, with the mode still on
    /// for everything else ([`Pace::pace`]).
    paused: bool,
}

static PACE: Mutex<Pace> = Mutex::new(Pace::new());

pub(super) fn pace() -> MutexGuard<'static, Pace> {
    PACE.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Pace {
    const fn new() -> Self {
        Self {
            active: false,
            stamp: Stamp {
                generation: 0,
                since: 0,
                presented: 0,
            },
            paused: false,
        }
    }

    /// A mode was given to the driver, which has it on or not (`active`),
    /// with `last` the last number given to a frame. Any mode given, also
    /// another boost, starts a new generation ([`Stamp`]), and with it
    /// [`WATCH`] and [`CPU_BOUND`] anew: the reports of the frames on their
    /// way do not count.
    pub(super) fn given(&mut self, active: bool, last: u64) {
        self.active = active;
        self.stamp.generation += 1;
        self.stamp.since = last;
        self.paused = false;
    }

    /// The present of `frame` has begun.
    pub(super) fn presented(&mut self, frame: u64) {
        self.stamp.presented = self.stamp.presented.max(frame);
    }

    /// Whether ticks sleep now ([`should_sleep`]), with the
    /// driver's low latency mode paused while they do not and back, with
    /// `boost`, when they do. No mode is given by that: the generation
    /// stays, so the readings and the verdict that led here go on.
    /// `verdict` is [`CPU_BOUND`]'s, read under this lock so that a thread
    /// with an older one cannot undo a newer.
    ///
    /// A call the driver refused is made again at the next tick. Until then
    /// the sleep goes by the mode the driver really has.
    fn pace(
        &mut self,
        driver: Driver,
        boost: bool,
        policy: CpuSleep,
        verdict: u64,
        held: bool,
    ) -> bool {
        let sleeps = should_sleep(policy, cpu_bound_in(verdict, self.stamp.generation), held);
        if self.active && sleeps == self.paused {
            if driver.give_mode(sleeps, sleeps && boost) == 0 {
                self.paused = !sleeps;
            } else {
                REFUSED.fetch_add(1, Relaxed);
            }
        }
        !self.paused
    }
}

/// [`CpuBound`] with the driver's reports it goes by, for one generation of
/// the mode ([`Stamp`]).
struct Watch {
    generation: u64,
    bound: CpuBound,
    /// As of the last frame: too old a reading is none, also between two
    /// calls.
    reading: Result<Reading, Unread>,
    /// The newest report's frame at the last usable call.
    seen: u64,
    /// Frames until the reports are read again: one call returns the last
    /// [`REPORTS`], so every [`WINDOW`] frames is enough.
    next: usize,
    /// Reports up to this frame number are from before the generation.
    since: u64,
    /// Since the last line: readings, those that gave a busy share, the sum
    /// of these shares, and the calls' microseconds and the longest.
    readings: u64,
    usable: u64,
    busy_sum: u64,
    read_us: u64,
    read_longest_us: u64,
    /// Kept here: large for the stack of a title's thread.
    results: LatencyResults,
}

static WATCH: Mutex<Watch> = Mutex::new(Watch::new());

impl Watch {
    const fn new() -> Self {
        Self {
            generation: 0,
            bound: CpuBound::new(),
            reading: Err(Unread::Not),
            seen: 0,
            next: 0,
            since: 0,
            readings: 0,
            usable: 0,
            busy_sum: 0,
            read_us: 0,
            read_longest_us: 0,
            results: LatencyResults {
                version: 0,
                reports: [FrameReport::ZERO; REPORTS],
                reserved: [0; 32],
            },
        }
    }

    /// Starts anew for `generation` (0: for none, with nothing to follow):
    /// nothing measured before, and no report up to `since`, counts in it.
    fn reset(&mut self, generation: u64, since: u64) {
        self.generation = generation;
        self.bound = CpuBound::new();
        self.reading = Err(Unread::Not);
        self.seen = 0;
        self.next = 0;
        self.since = self.since.max(since);
    }

    /// One presented frame: whether a stretch began or ended with it, in
    /// [`Watch::generation`]. `stamp` gives [`Pace`]'s stamp as it is when
    /// asked. The mode can change during the driver's call, so it is asked
    /// again after it, and a reading from across a change is dropped.
    fn frame(
        &mut self,
        driver: Driver,
        load: Load,
        held: bool,
        stamp: impl Fn() -> Stamp,
    ) -> Option<Change> {
        let now = stamp();
        if self.generation != now.generation {
            self.reset(now.generation, now.since);
        }
        if self.due() {
            self.read(driver, now.presented);
            let after = stamp();
            if self.generation != after.generation {
                self.reset(after.generation, after.since);
                return None;
            }
        }
        self.reading = self.reading.and_then(|r| r.at(now.presented));
        self.bound
            .frame(load, self.reading.ok().map(|r| r.busy), held)
    }

    /// One more frame. Whether the reports are read at it.
    fn due(&mut self) -> bool {
        let due = self.next == 0;
        self.next = if due { WINDOW - 1 } else { self.next - 1 };
        due
    }

    /// Reads the reports, with `presented` as the last frame presented.
    fn read(&mut self, driver: Driver, presented: u64) {
        // Nothing of an earlier call is taken for this one's.
        self.results.reports.fill(FrameReport::ZERO);
        let before = Instant::now();
        let status = match driver {
            Driver::Nvapi(api) => self.results.by_nvapi(api),
            Driver::Streamline => Some(self.results.by_streamline()),
        };
        let Some(status) = status else {
            self.reading = Err(Unread::NoFunction);
            return;
        };
        let us = before.elapsed().as_micros() as u64;
        self.read_us += us;
        self.read_longest_us = self.read_longest_us.max(us);
        self.readings += 1;
        self.reading = if status == 0 {
            gpu_busy(&self.results.reports, self.since, presented)
        } else {
            Err(Unread::Refused(status))
        };
        let Ok(reading) = self.reading else { return };
        // A stretch begins only with reports that go on. One under way may
        // outlast a call without a new report, until the last is too old.
        if reading.newest <= self.seen && self.bound.without.is_none() {
            self.reading = Err(Unread::Frozen(reading.newest));
            return;
        }
        self.seen = self.seen.max(reading.newest);
        self.usable += 1;
        self.busy_sum += reading.busy;
    }
}

/// The generation ([`Stamp`]) whose ticks go without the driver's sleep
/// ([`CpuBound`]), 0 for none. It says nothing in any other generation, so a
/// verdict stored late, after the mode changed, has no effect.
static CPU_BOUND: AtomicU64 = AtomicU64::new(0);

/// Whether `verdict` ([`CPU_BOUND`]) is of `generation`.
const fn cpu_bound_in(verdict: u64, generation: u64) -> bool {
    generation != 0 && verdict == generation
}

/// Whether [`CpuBound`] has a say in the sleep: with the mode on and in the
/// automatic policy.
fn follows_cpu_bound() -> bool {
    ACTIVE.load(Relaxed) && cpu_sleep_policy() == CpuSleep::Auto
}

/// A frame of the title's was presented, with `present_us` inside the swap
/// chain's `Present`.
pub(crate) fn frame_presented(present_us: u64) {
    frame_load(Load {
        gpu_wait_us: GPU_WAIT_US.swap(0, Relaxed),
        present_us,
        paced_us: PACED_US.swap(0, Relaxed),
    });
}

fn frame_load(load: Load) {
    if cpu_sleep_policy() != CpuSleep::Auto {
        return;
    }
    let mut watch = WATCH.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(driver) = super::driver().filter(|_| follows_cpu_bound()) else {
        CPU_BOUND.store(0, Relaxed);
        watch.reset(0, LAST.load(Relaxed));
        return;
    };
    // Lock order: [`WATCH`], then [`Pace`].
    let Some(change) = watch.frame(driver, load, sleep_held(), || pace().stamp) else {
        return;
    };
    CPU_BOUND.store(
        if change == Change::Begins {
            watch.generation
        } else {
            0
        },
        Relaxed,
    );
    // Now, not at the next tick: a busy card has its low latency mode back
    // for the frames already on their way.
    sleeps_now(driver);
    let reading = watch.reading;
    let present_us = watch.bound.present_us();
    match change {
        Change::Begins => tracing::info!(
            ?reading,
            present_us,
            "Reflex: the processor limits the frame rate; low latency mode paused, game ticks go without the driver's sleep"
        ),
        Change::Ends(why) => tracing::info!(
            ?why,
            ?reading,
            present_us,
            gpu_wait_us = load.gpu_wait_us,
            paced_us = load.paced_us,
            next = watch.bound.need,
            "Reflex: low latency mode resumed, the driver's sleep is back before each game tick"
        ),
    }
}

/// [`Pace::pace`] as things stand: whether the ticks sleep.
pub(super) fn sleeps_now(driver: Driver) -> bool {
    let held = sleep_held();
    let mut pace = pace();
    // [`super::give`] changes it under this lock.
    let boost = GIVEN.load(Relaxed) == Mode::Boost as u8;
    pace.pace(
        driver,
        boost,
        cpu_sleep_policy(),
        CPU_BOUND.load(Relaxed),
        held,
    )
}

/// The log's line of what the automatic policy went by since the last
/// (`unslept`: the ticks that went without the sleep).
pub(super) fn line(unslept: u64) {
    if !follows_cpu_bound() {
        return;
    }
    let mut watch = WATCH.lock().unwrap_or_else(PoisonError::into_inner);
    let [pacing, unread, busy, wait, present, cap] = std::mem::take(&mut watch.bound.kept);
    let readings = std::mem::take(&mut watch.readings);
    let usable = std::mem::take(&mut watch.usable);
    let gpu_busy = std::mem::take(&mut watch.busy_sum) / usable.max(1);
    let read_us = std::mem::take(&mut watch.read_us) / readings.max(1);
    let longest_us = std::mem::take(&mut watch.read_longest_us);
    let (last, next) = (watch.reading, watch.bound.need);
    let text = format!(
        "Reflex auto since the last line: the GPU {gpu_busy}% busy by the driver's reports ({usable} of {readings} readings usable, \
         {read_us} us each, the longest {longest_us} us); ticks without a sleep {unslept}; frames that kept the sleep: frame \
         generation {pacing}, no reading {unread}, a busy GPU {busy}, waits for the GPU {wait}, a blocked present \
         {present}, the frame cap {cap}"
    );
    // In the log while ticks went without the sleep, else with the debug lines.
    if unslept > 0 {
        tracing::info!(?last, next, "{text}");
    } else {
        tracing::debug!(?last, next, "{text}");
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Marker, SleepMode};
    use super::*;

    #[test]
    fn cpu_sleep_policy_never_takes_the_sleep_from_generation() {
        for (word, policy) in [
            (None, CpuSleep::Auto),
            (Some("auto"), CpuSleep::Auto),
            (Some("always"), CpuSleep::Always),
            (Some("never"), CpuSleep::Never),
        ] {
            assert_eq!(parse_cpu_sleep(word), policy, "{word:?}");
        }
        for policy in [CpuSleep::Auto, CpuSleep::Always, CpuSleep::Never] {
            assert!(should_sleep(policy, true, true) && should_sleep(policy, false, true));
        }
        assert!(
            should_sleep(CpuSleep::Auto, false, false)
                && !should_sleep(CpuSleep::Auto, true, false)
        );
        assert!(
            should_sleep(CpuSleep::Always, true, false)
                && !should_sleep(CpuSleep::Never, false, false)
        );
    }

    #[test]
    fn a_generator_asked_for_holds_the_sleep_before_its_first_present() {
        let none = Pacing::default();
        assert!(!none.holds());
        for pacing in [
            Pacing {
                asked: true,
                ..none
            },
            Pacing { xess: true, ..none },
            Pacing {
                generating: true,
                ..none
            },
        ] {
            assert!(pacing.holds());
            assert!(should_sleep(CpuSleep::Auto, true, pacing.holds()));
            assert!(should_sleep(CpuSleep::Never, true, pacing.holds()));
        }
    }

    const FREE: Load = Load {
        gpu_wait_us: 0,
        present_us: 400,
        paced_us: 0,
    };

    /// The frames until `state` changes with the card `busy`, at most `most`.
    fn until(state: &mut CpuBound, load: Load, busy: u64, most: u32) -> Option<(u32, Change)> {
        (1..=most).find_map(|n| state.frame(load, Some(busy), false).map(|to| (n, to)))
    }

    /// A state that went without the sleep just now.
    fn begun() -> CpuBound {
        let mut s = CpuBound::new();
        assert_eq!(
            until(&mut s, FREE, 50, 40),
            Some((CALM_FRAMES, Change::Begins))
        );
        s
    }

    /// Full reports up to frame `newest`, each `active` of 25,000 us, as a
    /// frame sent in pieces: the card's first and last work are far apart.
    fn reports(newest: u64, active: u32) -> [FrameReport; REPORTS] {
        std::array::from_fn(|i| {
            let frame = newest + 1 + i as u64 - REPORTS as u64;
            let gpu_end = 1_000_000 + frame * 25_000;
            FrameReport {
                frame,
                gpu_start: gpu_end - 24_500,
                gpu_end,
                gpu_active_us: active,
                gpu_frame_us: 25_000,
                ..FrameReport::ZERO
            }
        })
    }

    #[test]
    fn latency_results_match_the_header_byte_for_byte() {
        assert_eq!(size_of::<LatencyResults>(), 8 + 64 * 240 + 32);
        assert_eq!(version::<LatencyResults>(), 1 << 16 | 15_400);
        // The busy fields of the newest report, by their place in memory.
        let mut results = LatencyResults {
            version: 0,
            reports: [FrameReport::ZERO; REPORTS],
            reserved: [0; 32],
        };
        results.reports[63].gpu_active_us = 0x1234_5678;
        results.reports[63].gpu_frame_us = 0x0BAD_CAFE;
        // SAFETY: inside the structure, at fields of this type.
        let word = |at: usize| unsafe {
            (&raw const results)
                .cast::<u8>()
                .add(at)
                .cast::<u32>()
                .read()
        };
        assert_eq!(word(8 + 63 * 240 + 112), 0x1234_5678);
        assert_eq!(word(8 + 63 * 240 + 116), 0x0BAD_CAFE);
    }

    #[test]
    fn busy_share_is_active_time_whatever_the_span_of_a_split_frame() {
        // 98 % of the frame lies between the first and the last piece.
        assert_eq!(
            gpu_busy(&reports(200, 8_750), 0, 203),
            Ok(Reading {
                busy: 35,
                newest: 200,
                behind: 3
            })
        );
        assert_eq!(
            gpu_busy(&reports(200, 24_250), 0, 200),
            Ok(Reading {
                busy: 97,
                newest: 200,
                behind: 0
            })
        );
        // Overlapping frames never give more than a whole card.
        assert_eq!(
            gpu_busy(&reports(200, 40_000), 0, 200).map(|r| r.busy),
            Ok(100)
        );
        // Only the newest reports count, each by its length.
        let mut mixed = reports(200, 25_000);
        for (r, frame) in mixed[REPORTS - SHARE_FRAMES..]
            .iter_mut()
            .zip([10_000, 10_000, 10_000, 70_000].into_iter().cycle())
        {
            (r.gpu_active_us, r.gpu_frame_us) = (5_000, frame);
        }
        assert_eq!(gpu_busy(&mixed, 0, 200).map(|r| r.busy), Ok(20));
    }

    #[test]
    fn the_share_goes_back_only_as_far_as_good_reports_do() {
        // The newest four full, the others at a fifth.
        let mut jitter = reports(200, 5_000);
        for r in &mut jitter[REPORTS - WINDOW..] {
            r.gpu_active_us = 25_000;
        }
        let busy =
            |reports: &[FrameReport; REPORTS], since| gpu_busy(reports, since, 200).map(|r| r.busy);
        assert_eq!(busy(&jitter, 0), Ok(40));
        // Frames from before the mode was given do not count.
        assert_eq!(busy(&jitter, 196), Ok(100));
        assert_eq!(busy(&jitter, 192), Ok(60));
        // Nor anything from a bad report back.
        let spoils: [fn(&mut FrameReport); 3] = [
            |r| r.gpu_start = 0,
            |r| r.gpu_frame_us = 0,
            |r| r.frame = 500,
        ];
        for spoil in spoils {
            let mut bad = jitter;
            spoil(&mut bad[REPORTS - WINDOW - 1]);
            assert_eq!(busy(&bad, 0), Ok(100));
        }
    }

    #[test]
    fn reports_that_say_nothing_sure_give_no_busy_share() {
        let good = reports(200, 5_000);
        assert_eq!(
            gpu_busy(&[FrameReport::ZERO; REPORTS], 0, 200),
            Err(Unread::Few)
        );
        assert!(gpu_busy(&good, 0, 200 + STALE).is_ok());
        assert_eq!(
            gpu_busy(&good, 0, 201 + STALE),
            Err(Unread::Stale(STALE + 1))
        );
        // Frames from before the mode was turned on again.
        assert_eq!(gpu_busy(&good, 197, 201), Err(Unread::Few));
        assert!(gpu_busy(&good, 196, 201).is_ok());
        let spoils: [fn(&mut FrameReport); 5] = [
            // An end alone is no time on the card.
            |r| r.gpu_start = 0,
            |r| r.gpu_active_us = 0,
            |r| r.gpu_frame_us = 0,
            |r| r.gpu_end = r.gpu_start,
            |r| (r.gpu_active_us, r.gpu_start, r.gpu_end) = (0, 0, 0),
        ];
        for spoil in spoils {
            for at in REPORTS - WINDOW..REPORTS {
                let mut bad = good;
                spoil(&mut bad[at]);
                assert_eq!(gpu_busy(&bad, 0, 200), Err(Unread::Untimed));
            }
        }
    }

    #[test]
    fn an_unknown_card_keeps_or_returns_the_sleep() {
        let mut s = CpuBound::new();
        assert!((0..2000).all(|_| s.frame(FREE, None, false).is_none()));
        assert_eq!(s.kept[Keeps::Unread as usize], 2000);
        assert_eq!(
            begun().frame(FREE, None, false),
            Some(Change::Ends(Keeps::Unread))
        );
    }

    #[test]
    fn reports_are_read_at_every_fourth_frame_and_at_once_after_a_reset() {
        let mut w = Watch::new();
        let due: Vec<bool> = (0..9).map(|_| w.due()).collect();
        assert_eq!(
            due,
            [true, false, false, false, true, false, false, false, true]
        );
        w.reading = Ok(Reading {
            busy: 10,
            newest: 70,
            behind: 1,
        });
        w.reset(3, 77);
        assert!(w.due());
        assert_eq!(
            (w.generation, w.reading, w.since),
            (3, Err(Unread::Not), 77)
        );
    }

    #[test]
    fn reports_out_of_order_twice_or_of_the_future_give_no_busy_share() {
        let good = reports(200, 5_000);
        let window = |frames: [u64; WINDOW], presented| {
            let mut reports = good;
            for (r, frame) in reports[REPORTS - WINDOW..].iter_mut().zip(frames) {
                r.frame = frame;
            }
            gpu_busy(&reports, 0, presented)
        };
        // A frame that was never presented leaves its number out.
        assert!(window([195, 197, 198, 200], 201).is_ok());
        for frames in [
            [200, 199, 198, 197],
            [197, 199, 198, 200],
            [197, 198, 198, 200],
            [200; 4],
            [201, 198, 199, 200],
        ] {
            assert_eq!(window(frames, 201), Err(Unread::Disordered), "{frames:?}");
        }
        // Reports of frames not presented yet, the newest or all of them.
        assert_eq!(window([197, 198, 199, 200], 199), Err(Unread::Disordered));
        assert_eq!(
            window([197, 198, 199, u64::MAX], 200),
            Err(Unread::Disordered)
        );
        assert_eq!(gpu_busy(&good, 0, 100), Err(Unread::Disordered));
    }

    thread_local! {
        /// What [`told`] answers: the newest report's frame, and each
        /// frame's active microseconds of 25,000.
        static TELLS: std::cell::Cell<(u64, u32)> = const { std::cell::Cell::new((0, 0)) };
        /// The modes [`told`] was given, low latency and boost, and the
        /// status it answers them with.
        static MODES: std::cell::RefCell<Vec<(u8, u8)>> = const { std::cell::RefCell::new(Vec::new()) };
        static MODE_STATUS: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    }

    unsafe extern "C" fn sleep(_: *mut c_void) -> i32 {
        0
    }

    unsafe extern "C" fn marker(_: *mut c_void, _: *mut Marker) -> i32 {
        0
    }

    /// A driver whose reports are [`TELLS`].
    fn told() -> Api {
        unsafe extern "C" fn mode(_: *mut c_void, mode: *mut SleepMode) -> i32 {
            // SAFETY: the caller's structure.
            let mode = unsafe { &*mode };
            assert_eq!(
                (mode.version, mode.use_markers, mode.minimum_interval_us),
                (0x1_002C, 1, 0)
            );
            MODES.with_borrow_mut(|modes| modes.push((mode.low_latency, mode.boost)));
            MODE_STATUS.get()
        }
        unsafe extern "C" fn latency(_: *mut c_void, results: *mut LatencyResults) -> i32 {
            let (newest, active) = TELLS.get();
            // SAFETY: the caller's structure.
            unsafe { (*results).reports = reports(newest, active) };
            0
        }
        Api {
            device: 0,
            set_sleep_mode: mode,
            sleep,
            marker,
            latency: Some(latency),
        }
    }

    /// Presents frame `n` of `stamp`'s generation, with a driver whose
    /// newest report is `newest`, at a fifth of the card's time.
    fn present(w: &mut Watch, stamp: Stamp, n: u64, newest: u64) -> Option<Change> {
        TELLS.set((newest, 5_000));
        w.frame(Driver::Nvapi(&told()), FREE, false, || Stamp {
            presented: n,
            ..stamp
        })
    }

    /// A watch in a stretch without the sleep, at its frame 232.
    fn without_sleep(stamp: Stamp) -> Watch {
        let mut w = Watch::new();
        let begins: Vec<u64> = (201..=232)
            .filter(|&n| present(&mut w, stamp, n, n - 1).is_some())
            .collect();
        assert_eq!(begins, [232]);
        assert!(w.bound.without.is_some());
        w
    }

    const FIRST: Stamp = Stamp {
        generation: 1,
        since: 0,
        presented: 0,
    };

    #[test]
    fn a_mode_given_again_between_two_presents_starts_the_watch_anew() {
        // Off and on, or another boost: both only show in the generation.
        let mut w = without_sleep(FIRST);
        let again = Stamp {
            generation: 3,
            since: 233,
            presented: 0,
        };
        // The driver's reports still end with a frame from before.
        assert_eq!(present(&mut w, again, 234, 233), None);
        assert_eq!(
            (w.generation, w.since, w.reading),
            (3, 233, Err(Unread::Few))
        );
        assert!(w.bound.without.is_none() && w.bound.calm == 0);
        // Only a whole window of frames from after counts.
        for n in 235..=238 {
            assert_eq!(present(&mut w, again, n, n - 1), None);
        }
        assert_eq!(
            (w.reading, w.bound.calm),
            (
                Ok(Reading {
                    busy: 20,
                    newest: 237,
                    behind: 1
                }),
                1
            )
        );
        // A mode given with the same numbers is a generation of its own.
        assert_eq!(
            present(
                &mut w,
                Stamp {
                    generation: 4,
                    ..again
                },
                239,
                238
            ),
            None
        );
        assert_eq!((w.generation, w.bound.calm), (4, 1));
    }

    #[test]
    fn a_reading_under_way_while_the_mode_changes_is_dropped() {
        let mut w = without_sleep(FIRST);
        TELLS.set((232, 5_000));
        // The first frame at which the reports are read again.
        assert_eq!(w.next, 0);
        let asked = std::cell::Cell::new(0);
        let change = w.frame(Driver::Nvapi(&told()), FREE, false, || {
            asked.set(asked.get() + 1);
            if asked.get() == 1 {
                Stamp {
                    presented: 233,
                    ..FIRST
                }
            } else {
                Stamp {
                    generation: 3,
                    since: 234,
                    presented: 233,
                }
            }
        });
        assert_eq!((change, asked.get()), (None, 2));
        assert_eq!(
            (w.generation, w.since, w.reading),
            (3, 234, Err(Unread::Not))
        );
        assert!(w.bound.without.is_none() && w.bound.calm == 0 && w.due());
    }

    #[test]
    fn a_verdict_stored_after_the_mode_changed_has_no_effect() {
        // Before the first mode is given nothing is CPU-bound.
        assert!(!cpu_bound_in(0, 0));
        assert!(cpu_bound_in(1, 1) && !cpu_bound_in(0, 1));
        let mut p = Pace::new();
        p.given(true, 0);
        let verdict = p.stamp.generation;
        assert!(cpu_bound_in(verdict, p.stamp.generation));
        // Another boost: the verdict does not stay.
        p.given(true, 9);
        assert_eq!(p.stamp.since, 9);
        assert!(!cpu_bound_in(verdict, p.stamp.generation));
        // Off and on again: no earlier generation comes back.
        for (active, last) in [(false, 12), (true, 14)] {
            p.given(active, last);
            assert!(!cpu_bound_in(verdict, p.stamp.generation));
        }
        assert_eq!((p.stamp.generation, p.stamp.since), (4, 14));
    }

    /// [`Watch`], [`Pace`] and the verdict between them, as [`frame_load`]
    /// and the tick drive them on [`told`]'s driver.
    struct Paced {
        w: Watch,
        p: Pace,
        verdict: u64,
        boost: bool,
        last: u64,
    }

    impl Paced {
        /// With the mode just given, and nothing presented yet.
        fn on(boost: bool) -> Self {
            MODES.take();
            MODE_STATUS.set(0);
            let mut p = Pace::new();
            p.given(true, 200);
            Self {
                w: Watch::new(),
                p,
                verdict: 0,
                boost,
                last: 200,
            }
        }

        /// In a stretch the processor limits.
        fn paused(boost: bool) -> Self {
            let mut s = Self::on(boost);
            assert!((0..100).any(|_| s.frame(FREE, 5_000) == Some(Change::Begins)));
            assert_eq!(MODES.take(), [(0, 0)]);
            s
        }

        fn pace(&mut self, policy: CpuSleep, held: bool) -> bool {
            self.p.pace(
                Driver::Nvapi(&told()),
                self.boost,
                policy,
                self.verdict,
                held,
            )
        }

        /// Presents the next frame with the one before it reported.
        fn frame(&mut self, load: Load, active: u32) -> Option<Change> {
            TELLS.set((self.last, active));
            self.last += 1;
            self.p.presented(self.last);
            let stamp = self.p.stamp;
            let change = self.w.frame(Driver::Nvapi(&told()), load, false, || stamp);
            if let Some(change) = change {
                self.verdict = if change == Change::Begins {
                    self.w.generation
                } else {
                    0
                };
                self.pace(CpuSleep::Auto, false);
            }
            change
        }
    }

    #[test]
    fn a_cpu_bound_stretch_pauses_the_driver_and_nothing_else() {
        let mut s = Paced::on(true);
        let stamp = s.p.stamp;
        assert!((0..100).any(|_| s.frame(FREE, 5_000) == Some(Change::Begins)));
        assert!(!s.pace(CpuSleep::Auto, false));
        // Every frame after still counts in the same watch and is read.
        let usable = s.w.usable;
        for n in 1..=SHORT_STRETCH {
            assert_eq!(s.frame(FREE, 5_000), None);
            assert!(!s.pace(CpuSleep::Auto, false));
            assert_eq!(s.w.bound.without, Some(n));
        }
        assert!(s.w.usable >= usable + u64::from(SHORT_STRETCH) / WINDOW as u64);
        // Given once, not at every tick.
        assert_eq!(MODES.take(), [(0, 0)]);
        assert_eq!(
            (s.p.active, s.p.stamp.generation, s.p.stamp.since),
            (true, stamp.generation, stamp.since)
        );
        assert_eq!((s.w.generation, s.w.since), (stamp.generation, stamp.since));
    }

    #[test]
    fn whatever_ends_a_stretch_gives_the_driver_its_mode_back_at_that_frame() {
        let ends = |load: Load, active: u32, boost: bool| {
            let mut s = Paced::paused(boost);
            let generation = s.p.stamp.generation;
            let why = (0..5 * WINDOW).find_map(|_| s.frame(load, active));
            assert_eq!(MODES.take(), [(1, u8::from(boost))]);
            assert!(s.pace(CpuSleep::Auto, false) && !s.p.paused);
            assert_eq!(
                (s.p.stamp.generation, s.w.generation),
                (generation, generation)
            );
            why
        };
        for boost in [false, true] {
            assert_eq!(
                ends(FREE, 24_000, boost),
                Some(Change::Ends(Keeps::GpuBusy))
            );
            assert_eq!(
                ends(
                    Load {
                        gpu_wait_us: 2_000,
                        ..FREE
                    },
                    5_000,
                    boost
                ),
                Some(Change::Ends(Keeps::GpuWait))
            );
            assert_eq!(
                ends(
                    Load {
                        present_us: 20_000,
                        ..FREE
                    },
                    5_000,
                    boost
                ),
                Some(Change::Ends(Keeps::Present))
            );
            assert_eq!(
                ends(
                    Load {
                        paced_us: 2_000,
                        ..FREE
                    },
                    5_000,
                    boost
                ),
                Some(Change::Ends(Keeps::Cap))
            );
            // The driver fills its reports no longer while paused.
            assert_eq!(ends(FREE, 0, boost), Some(Change::Ends(Keeps::Unread)));
        }
        // Generation asked for since: the tick does not wait for a present.
        let mut s = Paced::paused(true);
        assert!(s.pace(CpuSleep::Auto, true));
        assert_eq!(MODES.take(), [(1, 1)]);
    }

    #[test]
    fn never_pauses_at_the_first_tick_and_always_not_at_all() {
        let mut s = Paced::on(true);
        assert!(!s.pace(CpuSleep::Never, false));
        assert!(!s.pace(CpuSleep::Never, false));
        assert!(s.pace(CpuSleep::Never, true));
        assert_eq!(MODES.take(), [(0, 0), (1, 1)]);
        s.verdict = s.p.stamp.generation;
        assert!(s.pace(CpuSleep::Always, false));
        assert!(MODES.take().is_empty());
        // With the mode off the driver is left alone.
        s.p.given(false, s.last);
        s.pace(CpuSleep::Never, false);
        assert!(MODES.take().is_empty());
    }

    #[test]
    fn a_mode_given_while_paused_ends_the_pause_with_its_verdict() {
        let mut s = Paced::paused(false);
        // [`super::super::give`] has just given the driver another boost, as
        // a whole mode.
        s.boost = true;
        s.p.given(true, s.last);
        assert!(s.pace(CpuSleep::Auto, false));
        assert!(MODES.take().is_empty());
    }

    #[test]
    fn the_sleep_goes_by_the_mode_the_driver_took() {
        let mut s = Paced::on(false);
        s.verdict = s.p.stamp.generation;
        MODE_STATUS.set(-1);
        assert!(s.pace(CpuSleep::Auto, false));
        MODE_STATUS.set(0);
        assert!(!s.pace(CpuSleep::Auto, false));
        s.verdict = 0;
        MODE_STATUS.set(-1);
        assert!(!s.pace(CpuSleep::Auto, false));
        MODE_STATUS.set(0);
        assert!(s.pace(CpuSleep::Auto, false));
        assert_eq!(MODES.take(), [(0, 0), (0, 0), (1, 0), (1, 0)]);
    }

    #[test]
    fn only_a_begun_present_counts_as_presented() {
        let mut p = Pace::new();
        p.given(true, 0);
        assert_eq!(p.stamp.presented, 0);
        p.presented(1);
        assert_eq!(p.stamp.presented, 1);
        // A present of an earlier number does not take it back.
        p.presented(0);
        assert_eq!(p.stamp.presented, 1);
    }

    #[test]
    fn a_cached_reading_ages_at_every_frame_between_two_calls() {
        let mut w = without_sleep(FIRST);
        // The driver answers with the same frame from here on. The stretch
        // outlasts that only up to the limit, also between two calls.
        let newest = w.seen;
        let ends: Vec<_> = (233..=300)
            .filter_map(|n| present(&mut w, FIRST, n, newest).map(|to| (n, to)))
            .collect();
        assert_eq!(ends, [(newest + STALE + 1, Change::Ends(Keeps::Unread))]);
        // One call, then frame numbers that run ahead before the next.
        let mut w = Watch::new();
        present(&mut w, FIRST, 201, 200);
        assert_eq!((w.reading.map(|r| r.behind), w.bound.calm), (Ok(1), 1));
        present(&mut w, FIRST, 201 + STALE, 200);
        assert_eq!(
            (w.next, w.reading, w.bound.calm),
            (2, Err(Unread::Stale(STALE + 1)), 0)
        );
    }

    #[test]
    fn reports_that_do_not_go_on_never_begin_a_stretch() {
        let mut w = Watch::new();
        for n in 201..=400 {
            assert_eq!(present(&mut w, FIRST, n, 200), None, "{n}");
            assert!(w.bound.calm <= WINDOW as u32, "{n}");
        }
        // Nor do reports that go back.
        let mut w = Watch::new();
        for n in 201..=300 {
            assert_eq!(present(&mut w, FIRST, n, 400 - n), None, "{n}");
        }
        // The first call counts, the second finds the same frame.
        let mut w = Watch::new();
        for n in 201..=205 {
            present(&mut w, FIRST, n, 200);
        }
        assert_eq!((w.reading, w.bound.calm), (Err(Unread::Frozen(200)), 0));
        // With new reports it begins after the usual count.
        let begins: Vec<u64> = (206..=250)
            .filter(|&n| present(&mut w, FIRST, n, n - 1).is_some())
            .collect();
        assert_eq!(begins, [208 + u64::from(CALM_FRAMES)]);
    }

    #[test]
    fn a_driver_without_reports_or_that_refuses_them_gives_no_reading() {
        unsafe extern "C" fn mode(_: *mut c_void, _: *mut SleepMode) -> i32 {
            0
        }
        unsafe extern "C" fn refuses(_: *mut c_void, results: *mut LatencyResults) -> i32 {
            // SAFETY: the caller's structure. Filled, and still refused.
            unsafe { (*results).reports = reports(200, 5_000) };
            -9
        }
        unsafe extern "C" fn empty(_: *mut c_void, results: *mut LatencyResults) -> i32 {
            // SAFETY: the caller's structure.
            i32::from(unsafe { (*results).version } != 0x1_3C28)
        }
        let mut api = Api {
            device: 0,
            set_sleep_mode: mode,
            sleep,
            marker,
            latency: None,
        };
        let mut w = Watch::new();
        w.read(Driver::Nvapi(&api), 200);
        assert_eq!((w.reading, w.readings), (Err(Unread::NoFunction), 0));
        api.latency = Some(refuses);
        w.read(Driver::Nvapi(&api), 200);
        assert_eq!(w.reading, Err(Unread::Refused(-9)));
        // What the refused call left is not taken for the next one's.
        api.latency = Some(empty);
        w.read(Driver::Nvapi(&api), 200);
        assert_eq!(w.reading, Err(Unread::Few));
        assert_eq!((w.readings, w.usable), (2, 0));
    }

    #[test]
    fn cpu_bound_frames_drop_the_sleep_and_a_busy_card_returns_it() {
        let mut s = begun();
        // Between the two thresholds it stays as it is.
        assert_eq!(until(&mut s, FREE, 92, 1000), None);
        assert_eq!(
            until(&mut s, FREE, 96, 1000),
            Some((BUSY_FRAMES, Change::Ends(Keeps::GpuBusy)))
        );
        assert_eq!(until(&mut s, FREE, 92, 1000), None);
        // A GPU-bound frame under the driver's sleep: nothing waits for it.
        assert_eq!(until(&mut CpuBound::new(), FREE, 97, 2000), None);
    }

    #[test]
    fn one_waiting_frame_returns_the_sleep_at_once_and_restarts_the_count() {
        for (waited, why) in [
            (
                Load {
                    gpu_wait_us: 2_000,
                    ..FREE
                },
                Keeps::GpuWait,
            ),
            (
                Load {
                    paced_us: 2_000,
                    ..FREE
                },
                Keeps::Cap,
            ),
        ] {
            let mut s = begun();
            assert_eq!(s.frame(waited, Some(50), false), Some(Change::Ends(why)));
            // A wait every few frames never lets it go again.
            for _ in 0..200 {
                assert_eq!(until(&mut s, FREE, 50, CALM_FRAMES - 1), None);
                assert_eq!(s.frame(waited, Some(50), false), None);
            }
        }
    }

    #[test]
    fn the_frame_cap_ends_a_stretch_without_a_longer_wait_for_the_next() {
        let capped = Load {
            paced_us: 2_270,
            ..FREE
        };
        let mut s = CpuBound::new();
        for _ in 0..20 {
            assert_eq!(
                until(&mut s, FREE, 25, 40),
                Some((CALM_FRAMES, Change::Begins))
            );
            assert_eq!(
                s.frame(capped, Some(25), false),
                Some(Change::Ends(Keeps::Cap))
            );
            assert_eq!(s.need, CALM_FRAMES);
        }
        // At the cap with a busy card, the card is the reason.
        let mut s = begun();
        assert_eq!(
            s.frame(capped, Some(97), false),
            Some(Change::Ends(Keeps::GpuBusy))
        );
        assert_eq!(s.need, 2 * CALM_FRAMES);
        // A wait for the card costs the next stretch too.
        let mut s = begun();
        assert!(
            s.frame(
                Load {
                    gpu_wait_us: 2_000,
                    ..FREE
                },
                Some(25),
                false
            )
            .is_some()
        );
        assert_eq!(s.need, 2 * CALM_FRAMES);
    }

    #[test]
    fn presents_held_by_the_screen_keep_the_sleep() {
        let blocked = Load {
            present_us: 6_000,
            ..FREE
        };
        assert_eq!(until(&mut CpuBound::new(), blocked, 50, 1000), None);
        assert_eq!(
            until(&mut begun(), blocked, 50, 10).map(|r| r.1),
            Some(Change::Ends(Keeps::Present))
        );
    }

    #[test]
    fn generation_returns_the_sleep_without_a_penalty() {
        let mut s = CpuBound::new();
        assert!((0..1000).all(|_| s.frame(FREE, Some(40), true).is_none()));
        assert_eq!(
            until(&mut s, FREE, 40, 40),
            Some((CALM_FRAMES, Change::Begins))
        );
        assert_eq!(
            s.frame(FREE, Some(40), true),
            Some(Change::Ends(Keeps::Pacing))
        );
        assert_eq!(s.need, CALM_FRAMES);
    }

    #[test]
    fn a_scene_at_the_edge_of_both_limits_switches_ever_less() {
        // Idle under the sleep, busy without it: the worst case.
        let mut s = CpuBound::new();
        let mut switches = 0;
        for _ in 0..10_000 {
            let busy = if s.without.is_some() { 97 } else { 70 };
            switches += u32::from(s.frame(FREE, Some(busy), false).is_some());
        }
        assert_eq!(s.need, CALM_MOST);
        assert!(switches < 160, "{switches}");
        // A long stretch clears it.
        assert!(until(&mut s, FREE, 50, 2 * CALM_MOST).is_some() || s.without.is_some());
        until(&mut s, FREE, 50, SHORT_STRETCH + 1);
        assert_eq!(s.need, CALM_FRAMES);
    }

    #[test]
    fn a_busy_card_has_to_last_but_a_wait_does_not() {
        let mut s = begun();
        // Busy readings with one between them that is not.
        for _ in 0..50 {
            assert_eq!(until(&mut s, FREE, 99, BUSY_FRAMES - 1), None);
            assert_eq!(until(&mut s, FREE, 95, 1), None);
        }
        assert_eq!(s.need, CALM_FRAMES);
        assert_eq!(
            until(&mut s, FREE, 99, BUSY_FRAMES),
            Some((BUSY_FRAMES, Change::Ends(Keeps::GpuBusy)))
        );
        // Any wait, a pacer or no reading ends it at the first frame, also
        // while the card is not known to stay busy.
        let waited = Load {
            gpu_wait_us: 2_000,
            ..FREE
        };
        let blocked = Load {
            present_us: 20_000,
            ..FREE
        };
        let capped = Load {
            paced_us: 2_000,
            ..FREE
        };
        for (load, busy, held, why) in [
            (waited, Some(99), false, Keeps::GpuBusy),
            (waited, Some(80), false, Keeps::GpuWait),
            (blocked, Some(99), false, Keeps::GpuBusy),
            (blocked, Some(80), false, Keeps::Present),
            (capped, Some(80), false, Keeps::Cap),
            (FREE, Some(99), true, Keeps::Pacing),
            (FREE, None, false, Keeps::Unread),
        ] {
            assert_eq!(begun().frame(load, busy, held), Some(Change::Ends(why)));
        }
    }

    #[test]
    fn a_longer_wait_eases_unless_the_card_stays_busy() {
        let most = || CpuBound {
            need: CALM_MOST,
            ..CpuBound::new()
        };
        // The card at its limit, unknown, waited for or capped: no easing.
        let mut s = most();
        assert_eq!(until(&mut s, FREE, 98, 5_000), None);
        assert!((0..5_000).all(|_| s.frame(FREE, None, false).is_none()));
        let waited = Load {
            gpu_wait_us: 2_000,
            ..FREE
        };
        assert_eq!(until(&mut s, waited, 50, 5_000), None);
        let capped = Load {
            paced_us: 2_000,
            ..FREE
        };
        assert_eq!(until(&mut s, capped, 50, 5_000), None);
        assert_eq!(s.need, CALM_MOST);
        // Shares that never stay low for long enough: eased all the same.
        let mut s = most();
        let begins = (1..=1_000).find(|n| {
            let busy = if n % 40 == 0 { 90 } else { 82 };
            s.frame(FREE, Some(busy), false).is_some()
        });
        assert!(
            begins.is_some_and(|n| n <= 2 * EASE_FRAMES + 2 * 40),
            "{begins:?}"
        );
    }

    #[test]
    fn a_card_the_sleep_holds_under_its_limit_does_not_switch_back_and_forth() {
        // With the sleep some 90 % and now and then less, without it full.
        let mut s = CpuBound::new();
        let mut changes = Vec::new();
        for n in 0..20_000 {
            let busy = match n % 100 {
                _ if s.without.is_some() => 98,
                0..40 => 86,
                _ => 92,
            };
            changes.extend(s.frame(FREE, Some(busy), false));
        }
        assert_eq!(changes, [Change::Begins, Change::Ends(Keeps::GpuBusy)]);
        assert_eq!(s.need, 2 * CALM_FRAMES);
    }

    /// [`Watch`] on a driver that reports each frame by itself, as the card
    /// and the processor made it.
    struct Route {
        w: Watch,
        presented: u64,
    }

    thread_local! {
        static REPORTED: std::cell::RefCell<std::collections::VecDeque<FrameReport>> =
            const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    }

    impl Route {
        fn new() -> Self {
            REPORTED.take();
            Self {
                w: Watch::new(),
                presented: 0,
            }
        }

        /// `frames` more, each with its length and the card's active time in
        /// microseconds by its place. The newest report is of the frame
        /// before the one presented. The changes these frames made, by place.
        fn drive(&mut self, frames: u64, of: impl Fn(u64) -> (u32, u32)) -> Vec<(u64, Change)> {
            unsafe extern "C" fn latency(_: *mut c_void, results: *mut LatencyResults) -> i32 {
                REPORTED.with_borrow(|reported| {
                    for (i, r) in reported.iter().enumerate() {
                        // SAFETY: the caller's structure.
                        unsafe { (*results).reports[REPORTS - reported.len() + i] = *r };
                    }
                });
                0
            }
            let api = Api {
                latency: Some(latency),
                ..told()
            };
            let mut changes = Vec::new();
            for n in 1..=frames {
                self.presented += 1;
                let presented = self.presented;
                let stamp = || Stamp {
                    generation: 1,
                    since: 0,
                    presented,
                };
                changes.extend(
                    self.w
                        .frame(Driver::Nvapi(&api), FREE, false, stamp)
                        .map(|change| (n, change)),
                );
                let (gpu_frame_us, gpu_active_us) = of(n);
                let gpu_end = 1_000_000 + presented * 25_000;
                REPORTED.with_borrow_mut(|reported| {
                    if reported.len() == REPORTS {
                        reported.pop_front();
                    }
                    reported.push_back(FrameReport {
                        frame: presented,
                        gpu_start: gpu_end - 24_500,
                        gpu_end,
                        gpu_active_us,
                        gpu_frame_us,
                        ..FrameReport::ZERO
                    });
                });
            }
            changes
        }
    }

    /// Frames of 20 ms the card limits, and of 25 ms at 82 % of its time.
    const CARD: (u32, u32) = (20_000, 19_600);
    const PROCESSOR: (u32, u32) = (25_000, 20_500);

    /// [`PROCESSOR`]'s frames, 6 ms shorter or longer in turn, with four in a
    /// row at 99 % of the card every `every` frames.
    fn jitter(every: u64) -> impl Fn(u64) -> (u32, u32) {
        move |n| match (n % every, n % 2) {
            (0..4, _) => (20_700, 20_500),
            (_, 0) => (22_000, 18_000),
            _ => (28_000, 22_000),
        }
    }

    #[test]
    fn a_cpu_bound_route_with_short_busy_spikes_stays_without_the_sleep() {
        for every in [40, 90, 171] {
            let mut r = Route::new();
            let begins = r.drive(200, jitter(every));
            assert!(
                matches!(begins[..], [(n, Change::Begins)] if n <= 100),
                "{begins:?}"
            );
            // Minutes of it, with a spike seen whole by a call now and then.
            assert_eq!(r.drive(10_000, jitter(every)), []);
            assert_eq!(r.w.bound.need, CALM_FRAMES);
        }
    }

    #[test]
    fn a_burst_of_under_half_a_second_does_not_return_the_sleep() {
        for every in [97, 98, 99, 100] {
            let mut r = Route::new();
            r.drive(200, |_| PROCESSOR);
            // Long enough to fill the share, not to stay there.
            let mut most = 0;
            for _ in 0..40 {
                assert_eq!(r.drive(18, |_| CARD), []);
                most = most.max(r.w.reading.unwrap().busy);
                assert_eq!(r.drive(every - 18, |_| PROCESSOR), []);
            }
            assert!(most >= BUSY_PERCENT[1], "{most}");
        }
    }

    #[test]
    fn a_card_at_its_limit_has_the_sleep_back_within_a_second_and_keeps_it() {
        let mut r = Route::new();
        // From the start: never without it.
        assert_eq!(r.drive(5_000, |_| CARD), []);
        assert!(matches!(
            r.drive(400, |_| PROCESSOR)[..],
            [(_, Change::Begins)]
        ));
        let ends = r.drive(5_000, |_| CARD);
        // 50 frames are a second.
        assert!(
            matches!(ends[..], [(n, Change::Ends(Keeps::GpuBusy))] if (16..=40).contains(&n)),
            "{ends:?}"
        );
    }

    #[test]
    fn one_long_frame_never_takes_the_sleep_from_a_card_at_its_limit() {
        // 200 ms in which the card did one frame's work, every few seconds.
        for at in 0..4 {
            let hitches = |n: u64| {
                if n % 101 == at {
                    (200_000, 19_600)
                } else {
                    CARD
                }
            };
            assert_eq!(Route::new().drive(5_000, hitches), []);
        }
    }

    #[test]
    fn a_route_back_from_the_card_to_the_processor_is_not_held_back() {
        let mut r = Route::new();
        r.drive(400, |_| PROCESSOR);
        // Short stretches, each ended by a busy card: the longest wait.
        for _ in 0..8 {
            r.drive(60, |_| CARD);
            r.drive(CALM_MOST.into(), |_| PROCESSOR);
        }
        r.drive(500, |_| CARD);
        assert!(r.w.bound.without.is_none());
        assert_eq!(r.w.bound.need, CALM_MOST);
        let begins = r.drive(600, jitter(90));
        assert!(
            matches!(begins[..], [(n, Change::Begins)] if n <= 300),
            "{begins:?}"
        );
        r.drive(SHORT_STRETCH.into(), jitter(90));
        assert_eq!(r.w.bound.need, CALM_FRAMES);
        // One busy scene of ten seconds costs far less.
        r.drive(500, |_| CARD);
        let begins = r.drive(600, |_| PROCESSOR);
        assert!(
            matches!(begins[..], [(n, Change::Begins)] if n <= 60),
            "{begins:?}"
        );
    }
}
