//! The title's job workers on a PC: a worker that finds no job looks on for a
//! moment before it sleeps (`TEMPO_JOB_LOOK`, on by default from 12 logical
//! processors on).
//!
//! The title cuts a frame's work into thousands of small jobs, which the
//! workers of its two pools take out of queues. A worker that finds none
//! sleeps at once at an event of the system's, and whoever puts a job in
//! signals as many as its jobs keep busy, less those awake. On the console
//! both are cheap; here a sleep and a wake cost about what such a job does,
//! and the wake is paid by the thread that has the job, often the one the
//! frame waits for. A worker that looks on for `TEMPO_JOB_LOOK_US` (30)
//! microseconds first counts as awake meanwhile, so nobody wakes another
//! for what it will find. The switch is read at each use, so `TEMPO_AB` can
//! alternate it.
//!
//! Looking takes processor time from the title's other threads. Measured on
//! an 8-core PC, on and off in turn (2026-12-24): the mean frame is 0.49 ms
//! shorter with its 16 logical processors, 0.33 ms shorter with 12 of them
//! and 0.82 ms longer with 8, so with fewer than 12 a worker sleeps at once,
//! as the title has it.
//!
//! Between two looks it gives its processor to any thread that stands ready
//! for one: in a dense scene several do at every moment, and a worker with
//! nothing to do kept them out for as long as it looked. Against a pause of
//! the processor's, by turns (2026-12-25): 3.5 to 4 ms less processor time a
//! frame, and the frame 0.06 and 0.12 ms shorter with 16 logical processors,
//! 0.25 ms (0.01 to 0.45) with 12. With 8, looking stays a loss.
//!
//! After CoinTosser (`crates/hustler-pc/src/engine/jobs.rs`;
//! GPL-3.0-or-later).

use std::arch::x86_64::_rdtsc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use tempo_game::hooks::JobWorkers;
use windows_sys::Win32::System::Threading::SwitchToThread;

/// A pool of the title's workers, as far as it is read here.
#[repr(C)]
struct Pool {
    _workers: usize,
    queues: *const Queue,
    _number: u32,
    count: u32,
    /// The last queue's number, which is also the one it takes from first.
    last: i32,
    _left: u32,
    /// Nought when the title ends.
    runs: AtomicU32,
    _pad: u32,
    _helped_by: usize,
    /// Where its workers look when it has nothing.
    second: *const Pool,
}
const _: () = assert!(std::mem::offset_of!(Pool, second) == 0x30);

/// One of its queues, a ring of 2,048 places.
#[repr(C)]
struct Queue {
    put: AtomicU32,
    taken: AtomicU32,
    _places: [AtomicU32; 0x1800],
}
const _: () = assert!(size_of::<Queue>() == 0x6008);

/// The logical processors from which looking on is a gain (see above).
const ENOUGH_PROCESSORS: usize = 12;

impl Pool {
    fn queues(&self) -> &[Queue] {
        if self.queues.is_null() || !(0..16).contains(&self.last) {
            return &[];
        }
        // SAFETY: the title makes them with the pool, and they stay.
        unsafe { std::slice::from_raw_parts(self.queues, self.last as usize + 1) }
    }

    /// Only a look: the lines are everybody's until somebody puts something in.
    fn has_some(&self) -> bool {
        self.queues()
            .iter()
            .any(|q| q.put.load(Relaxed) != q.taken.load(Relaxed))
    }
}

struct Places {
    /// The function behind the worker's call for its next job.
    take: usize,
    /// How long a worker looks on, in ticks of the processor's clock, and
    /// how many of those a microsecond has.
    most: u64,
    a_microsecond: f64,
    /// How many may at the same time.
    at_once: u32,
    /// Whether the process has [`ENOUGH_PROCESSORS`].
    enough: bool,
}

/// How many look on now (on a line of its own: all of the workers write it).
#[repr(align(128))]
struct Alone(AtomicU32);
static LOOKING: Alone = Alone(AtomicU32::new(0));

static PLACES: OnceLock<Places> = OnceLock::new();

/// What a thread counts of its own: a count they shared would cost the
/// workers more than what it counts.
#[derive(Clone, Copy)]
enum What {
    /// Jobs found while looking on, looks that found none, and how long
    /// both took.
    Found,
    Nothing,
    Looked,
}
const WHATS: usize = What::Looked as usize + 1;

#[repr(align(128))]
#[derive(Default)]
struct Counts([AtomicU64; WHATS]);

static COUNTS: Mutex<Vec<&'static Counts>> = Mutex::new(Vec::new());

thread_local! {
    static MINE: &'static Counts = {
        let mine: &'static Counts = Box::leak(Box::default());
        COUNTS.lock().unwrap_or_else(PoisonError::into_inner).push(mine);
        mine
    };
}

fn count(what: What, n: u64) {
    MINE.with(|mine| {
        // Nobody else adds here; the report takes what it read off.
        mine.0[what as usize].fetch_add(n, Relaxed);
    });
}

fn ticks() -> u64 {
    // SAFETY: every processor of this kind has it.
    unsafe { _rdtsc() }
}

fn a_microsecond() -> f64 {
    let (at, from) = (Instant::now(), ticks());
    while at.elapsed() < Duration::from_millis(2) {
        std::hint::spin_loop();
    }
    (ticks() - from) as f64 / (at.elapsed().as_secs_f64() * 1e6)
}

/// In place of the title's function where a worker asks its own pool.
unsafe extern "system" fn next(pool: *const Pool) -> usize {
    let places = PLACES.get().expect("there before the title runs");
    // SAFETY: the function this stands in for.
    let take: Take = unsafe { std::mem::transmute(places.take) };
    // SAFETY: the argument this was called with.
    let job = unsafe { take(pool) };
    // A pool with one worker has work now and then: that one sleeps.
    // SAFETY: the pool this was called with.
    let pool = unsafe { &*pool };
    if job != 0 || pool.count <= 1 || !looks(places.enough) {
        return job;
    }
    let job = if LOOKING.0.fetch_add(1, Relaxed) < places.at_once {
        // SAFETY: `take` takes a job out of a pool.
        unsafe { look_on(places, pool, take) }
    } else {
        0
    };
    LOOKING.0.fetch_sub(1, Relaxed);
    job
}

type Take = unsafe extern "system" fn(*const Pool) -> usize;

/// Whether a worker looks on: what the switch says, else whether the process
/// has `enough` processors.
fn looks(enough: bool) -> bool {
    if enough {
        tempo_switch::flag!("TEMPO_JOB_LOOK", on)
    } else {
        tempo_switch::flag!("TEMPO_JOB_LOOK")
    }
}

/// There was nothing in `pool`: looks there and in its second one until
/// there is something, or the time is over (nought).
///
/// # Safety
/// `take` takes a job out of a pool.
unsafe fn look_on(places: &Places, pool: &Pool, take: Take) -> usize {
    // SAFETY: the title's own, or none.
    let second = unsafe { pool.second.as_ref() };
    let begun = ticks();
    let (found, gone) = 'look: loop {
        for from in [Some(pool), second].into_iter().flatten() {
            if from.has_some() {
                // SAFETY: by contract. Somebody else may have been quicker.
                let job = unsafe { take(from) };
                if job != 0 {
                    break 'look (job, ticks().saturating_sub(begun));
                }
            }
        }
        let gone = ticks().saturating_sub(begun);
        if gone >= places.most || pool.runs.load(Relaxed) == 0 {
            break (0, gone);
        }
        // SAFETY: a plain call. It comes back at once where nobody is ready.
        unsafe { SwitchToThread() };
    };
    let what = if found != 0 {
        What::Found
    } else {
        What::Nothing
    };
    count(what, 1);
    count(What::Looked, gone);
    found
}

/// What the looks came to, for the log (`TEMPO_PAR_WAITS`).
fn report(frames: f64) {
    let Some(places) = PLACES.get() else { return };
    let counts = COUNTS.lock().unwrap_or_else(PoisonError::into_inner);
    let of = |what: What| {
        let all = counts.iter().map(|c| c.0[what as usize].swap(0, Relaxed));
        all.sum::<u64>() as f64 / frames.max(1.0)
    };
    let (found, nothing, looked) = (of(What::Found), of(What::Nothing), of(What::Looked));
    if found + nothing > 0.0 && tempo_switch::flag!("TEMPO_PAR_WAITS") {
        tracing::info!(
            "title's job workers, a frame: {found:.0} jobs found while looking on (TEMPO_JOB_LOOK), {nothing:.0} looks for \
             nothing, {:.2} ms of looking",
            looked / places.a_microsecond / 1e3
        );
    }
}

/// Puts it in place in the image at `base`, if it is a build we have the
/// table for. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    const WITHOUT: &str = "its workers sleep and wake as the title has it";
    let Some(w) = tempo_game::hooks::hooks(blake3_hex).and_then(|h| h.job_workers) else {
        tracing::warn!("hook: none for this build (job workers): {WITHOUT}");
        return;
    };
    match place(&w, base) {
        Ok(()) => {
            tempo_gpu::each_second(report);
            tracing::debug!("hook: the title's job workers at title+{:#x}", w.ask.rva);
        }
        Err(e) => tracing::warn!("hook: the title's job workers not placed: {e}; {WITHOUT}"),
    }
}

fn place(w: &JobWorkers, base: usize) -> Result<(), String> {
    let take = w.ask.callee().ok_or("not a call")?;
    let micros = tempo_switch::number!("TEMPO_JOB_LOOK_US", u32)
        .unwrap_or(30)
        .min(1_000);
    let a_microsecond = a_microsecond().max(1.0);
    let _ = PLACES.set(Places {
        take: base + take,
        most: (f64::from(micros) * a_microsecond) as u64,
        a_microsecond,
        at_once: tempo_switch::number!("TEMPO_JOB_LOOK_MOST", u32).unwrap_or(64),
        enough: tempo_gpu::cpus::usable() >= ENOUGH_PROCESSORS,
    });
    // SAFETY: the table is for this exact image (its hash), mapped at `base`,
    // and no title code runs yet; `next` takes and gives what the function
    // it stands in for does.
    unsafe { tempo_loader::call_site(base + w.ask.rva, &w.ask.bytes, next as *const () as usize) }
        .map_err(|e| format!("title+{:#x}: {e}", w.ask.rva))
}
