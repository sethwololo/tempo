//! The benchmark's side of the layer (`tempo benchmark`, `apps/tempo` `benchmark.rs`): the frames
//! of a scene are taken here as the title presents them, with what the frame-rate line
//! (`crate::host`'s meter) says each second of the card and the processor. While it runs
//! ([`on`]) the title's frames wait for no screen, and the player's pad and keys reach neither
//! the title nor the menu (`tempo_hle` `gameinput`).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, Once, PoisonError};
use std::time::{Duration, Instant};

use tempo_core::benchmark::{Scene, System};

pub use crate::overlay::perf::Scene as Shown;

static ON: AtomicBool = AtomicBool::new(false);
/// The output's width and height as of the last present, in one word.
static OUTPUT: AtomicU64 = AtomicU64::new(0);
/// The draws of a frame in the frame-rate line's last second.
static DRAWS: AtomicU32 = AtomicU32::new(0);
/// The card's clock as last read, in MHz.
static CLOCK: AtomicU32 = AtomicU32::new(0);
static TAKING: Mutex<Option<Taking>> = Mutex::new(None);

/// A scene being measured.
struct Taking {
    /// The first present after the start: the frames are counted from it.
    from: Option<Instant>,
    frames: Vec<u32>,
    drawn: u64,
    /// The host pipelines made by the start.
    made: u64,
    shown: u64,
    /// The seconds the frame-rate line gave: the first may hold frames of before the start and is
    /// let go. Their number, the card's and the processor's milliseconds of a frame, added up.
    seconds: u32,
    let_go: bool,
    card_ms: f64,
    processor_ms: f64,
    /// The card's clock in MHz as [`clock`] read it, added up, and how often it was read.
    clock: [u64; 2],
    card_memory: [u64; 2],
    memory: u64,
}

fn taking() -> MutexGuard<'static, Option<Taking>> {
    TAKING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// This run is a benchmark's. Before the title runs.
pub fn start() {
    ON.store(true, Relaxed);
}

/// Whether this run is a benchmark's.
pub fn on() -> bool {
    ON.load(Relaxed)
}

/// The output's size as of the last present.
pub fn output() -> [u32; 2] {
    let size = OUTPUT.load(Relaxed);
    [(size >> 32) as u32, size as u32]
}

/// The draws of a frame, over about the last second.
pub fn draws() -> u32 {
    DRAWS.load(Relaxed)
}

/// The card's clock in MHz as last read; 0 before that, or where Windows does not say.
pub(crate) fn clock_now() -> u32 {
    CLOCK.load(Relaxed)
}

/// The scene begun is not to be measured to its end.
pub fn leave() {
    *taking() = None;
    crate::overlay::perf::film(None);
}

/// The frames from the next present on are `scene`'s, whose figures show over them.
pub fn begin(scene: Shown) {
    static READER: Once = Once::new();
    READER.call_once(|| {
        let made = std::thread::Builder::new().name("tempo-card-clock".to_owned());
        if let Err(e) = made.spawn(clock) {
            tracing::warn!("benchmark: no thread to read the card's clock: {e}");
        }
    });
    *taking() = Some(Taking {
        from: None,
        frames: Vec::with_capacity(8192),
        drawn: 0,
        made: made(),
        shown: 0,
        seconds: 0,
        let_go: false,
        card_ms: 0.0,
        processor_ms: 0.0,
        clock: [0; 2],
        card_memory: [0; 2],
        memory: 0,
    });
    crate::overlay::perf::film(Some(scene));
}

/// The scene begun ends here: what it measured, under the name `id`; `None` where none was begun
/// or no frame was presented.
pub fn end(id: &str) -> Option<Scene> {
    let taken = taking().take()?;
    crate::overlay::perf::film(None);
    let from = taken.from?;
    let frames = taken.frames.len();
    if frames == 0 {
        return None;
    }
    let time: f64 = taken.frames.iter().map(|&t| f64::from(t)).sum::<f64>() / 1e6;
    let each = |total: f64| (total / f64::from(taken.seconds.max(1))) as f32;
    let shown = shown_to_a_present().map(|each| {
        let presents = crate::overlay::perf::presents().saturating_sub(taken.shown);
        (presents as f64 * each / from.elapsed().as_secs_f64().max(time)) as f32
    });
    Some(Scene {
        id: id.to_owned(),
        card_ms: each(taken.card_ms),
        processor_ms: each(taken.processor_ms),
        card_clock: (taken.clock[0] / taken.clock[1].max(1)) as u32,
        shown,
        draws: ((crate::draw::drawn() - taken.drawn) / frames as u64) as u32,
        card_memory: taken.card_memory[0],
        card_budget: taken.card_memory[1],
        memory: taken.memory,
        compiled: made().saturating_sub(taken.made) as u32,
        frames: taken.frames,
    })
}

/// `D3DKMT_OPENADAPTERFROMLUID`.
#[repr(C)]
struct Opened {
    luid: [u32; 2],
    adapter: u32,
}

/// `D3DKMT_QUERYADAPTERINFO`.
#[repr(C)]
struct Query {
    adapter: u32,
    kind: i32,
    data: *mut NodeClock,
    size: u32,
}

/// `D3DKMT_NODE_PERFDATA`: an engine of the card, and its clock in hertz among the rest.
#[repr(C)]
#[derive(Default)]
struct NodeClock {
    node: u32,
    card: u32,
    clock: u64,
    most: [u64; 2],
    volts: [u32; 3],
    latency: u64,
}

/// `KMTQAITYPE_NODEPERFDATA`.
const NODE_CLOCK: i32 = 61;

#[link(name = "gdi32")]
unsafe extern "system" {
    fn D3DKMTOpenAdapterFromLuid(opened: *mut Opened) -> i32;
    fn D3DKMTQueryAdapterInfo(query: *const Query) -> i32;
}

/// Reads the clock of the card's first engine, the one that draws, each second into the scene
/// being measured, as the Task Manager does: a card whose driver saves power runs slower in one
/// run than in another ([notes/benchmark.md](../../../docs/notes/benchmark.md)). A reading takes
/// up to milliseconds, so it has a thread of its own.
fn clock() {
    let Some(luid) = crate::host::host_adapter_luid() else {
        return;
    };
    let mut opened = Opened {
        luid: [luid.LowPart, luid.HighPart as u32],
        adapter: 0,
    };
    // SAFETY: the structure is the one the call names, and lives through it.
    if unsafe { D3DKMTOpenAdapterFromLuid(&mut opened) } != 0 {
        return;
    }
    loop {
        let mut node = NodeClock::default();
        let query = Query {
            adapter: opened.adapter,
            kind: NODE_CLOCK,
            data: &mut node,
            size: size_of::<NodeClock>() as u32,
        };
        // SAFETY: as above; `data` is the structure this kind writes, of the size said.
        let said = unsafe { D3DKMTQueryAdapterInfo(&query) };
        if said != 0 || node.clock == 0 {
            tracing::info!("benchmark: Windows does not say the card's clock ({said:#x})");
            return;
        }
        let clock = node.clock / 1_000_000;
        CLOCK.store(clock as u32, Relaxed);
        if let Some(t) = &mut *taking() {
            t.clock[0] += clock;
            t.clock[1] += 1;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// The host pipelines compiled so far.
fn made() -> u64 {
    crate::pipeline::host_counts()[0]
}

/// The pipelines still to be made.
pub fn waiting() -> u64 {
    crate::pipeline::host_counts()[3]
}

/// Pictures shown for each present counted, while a generator adds some.
fn shown_to_a_present() -> Option<f64> {
    match crate::xefg::status() {
        Some((_, each)) => Some(f64::from(each)),
        None => (crate::dlssfg::generated_each() > 0).then_some(1.0),
    }
}

/// The title presented at `now` a frame of `size`, `took` after the one before.
pub(crate) fn frame(now: Instant, took: Option<Duration>, size: [u32; 2]) {
    if !on() {
        return;
    }
    OUTPUT.store(u64::from(size[0]) << 32 | u64::from(size[1]), Relaxed);
    let mut taking = taking();
    let Some(t) = &mut *taking else { return };
    match took {
        Some(took) if t.from.is_some() => {
            let us = took.as_micros().min(u128::from(u32::MAX)) as u32;
            t.frames.push(us);
        }
        _ => {
            t.from = Some(now);
            t.drawn = crate::draw::drawn();
            t.shown = crate::overlay::perf::presents();
        }
    }
}

/// The frame-rate line's last second: a frame took `frame_ms`, the card was idle for `idle_ms`
/// of it, the submitting thread waited `stood_ms` of it for the card, and it had `draws`.
pub(crate) fn second(frame_ms: f64, idle_ms: f64, stood_ms: f64, draws: u32) {
    if !on() {
        return;
    }
    DRAWS.store(draws, Relaxed);
    let mut taking = taking();
    let Some(t) = &mut *taking else { return };
    if !std::mem::replace(&mut t.let_go, true) {
        return;
    }
    t.seconds += 1;
    t.card_ms += frame_ms - idle_ms.clamp(0.0, frame_ms);
    t.processor_ms += frame_ms - stood_ms.clamp(0.0, frame_ms);
    if let Some([own, _]) = crate::host::host().and_then(|h| h.video_memory_groups()) {
        t.card_memory = [t.card_memory[0].max(own[1]), own[0]];
    }
    t.memory = t.memory.max(crate::host::private_resident());
}

/// The card's part and the memory of [`System`]; the processor and Windows are the caller's.
pub fn system() -> System {
    let adapter = crate::check::default_adapter();
    System {
        card: adapter
            .as_ref()
            .map_or_else(String::new, |a| a.name.clone()),
        driver: adapter
            .as_ref()
            .and_then(|a| Some(driver_name(a.vendor, a.driver?)))
            .unwrap_or_default(),
        card_memory: adapter.as_ref().map_or(0, |a| a.memory),
        memory: crate::host::installed_ram(),
        ..System::default()
    }
}

/// A driver's version as its vendor writes it: NVIDIA's is the last five digits of Windows'
/// (`32.0.15.9144` is 591.44); the others' is Windows' own.
fn driver_name(vendor: u32, [a, b, c, d]: [u16; 4]) -> String {
    if vendor == 0x10DE {
        let digits = u32::from(c % 10) * 10_000 + u32::from(d);
        return format!("{}.{:02}", digits / 100, digits % 100);
    }
    format!("{a}.{b}.{c}.{d}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_windows_fills_is_laid_out_as_it_says() {
        assert_eq!((size_of::<Opened>(), size_of::<Query>()), (12, 24));
        assert_eq!(size_of::<NodeClock>(), 56);
        assert_eq!(std::mem::offset_of!(NodeClock, clock), 8);
        assert_eq!(std::mem::offset_of!(NodeClock, latency), 48);
    }

    #[test]
    fn a_driver_s_version_is_as_its_vendor_writes_it() {
        assert_eq!(driver_name(0x10DE, [32, 0, 15, 9144]), "591.44");
        assert_eq!(driver_name(0x10DE, [32, 0, 16, 104]), "601.04");
        assert_eq!(driver_name(0x1002, [32, 0, 21025, 1024]), "32.0.21025.1024");
    }
}
