//! Host pipelines are made by workers, from the start on: every pipeline
//! the list of an earlier run names ([`listed`], `super::created`) and
//! every one the title creates is queued at once, and the title is kept at
//! its menu until the queue is empty ([`holding_input`]), with the count
//! across the top of the picture ([`progress`]). Translating a shader and
//! the host driver's compile take from milliseconds to seconds each, and
//! the title draws with any of its 84,000 pipelines with no word before:
//! made at the first draw, each held the title's thread for its making
//! (one session: 1,050 first uses in 19 minutes of play, 809 made by
//! title threads).
//!
//! A draw or dispatch whose pipeline is still not made (a first run has no
//! list, and the title creates its second batch 23 s before its world)
//! asks for it ahead of the queue and waits ([`ready`]).
//!
//! A graphics pipeline made before any draw asked for it is released as
//! soon as it is made ([`Pending::make`]): what its making leaves is its
//! cached blob on disk (`super::blobs`), compiled if the host had none or
//! refused the one it had, and the first draw with it makes it again from
//! that blob, in milliseconds, on the thread that asks ([`claim`]). Kept
//! alive, each of the 95,000 held its own cache of the driver's code and
//! its SPIR-V in the host's memory for the whole run (11.7 GB resident in
//! one run, the size of the blobs on disk), for the few thousand a
//! session draws with.
//!
//! A compute pipeline is kept from its making on, as the title holds its
//! own: it creates each of its few thousand before its world. They are the
//! slowest to make again from a blob, a thread that dispatches with one not
//! made makes it itself, and a dispatch dropped meanwhile loses what later
//! passes and frames read ([`Pending::lasting`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::Shader;
use super::host::{GraphicsState, HostPipeline};

/// What a host pipeline is made from, and the host pipeline once made.
pub(crate) struct Pending {
    shaders: Vec<Arc<Shader>>,
    pub(crate) graphics: Option<Box<GraphicsState>>,
    queue_state: AtomicU8,
    made: OnceLock<Option<HostPipeline>>,
    /// What identifies it across runs (shader containers and state).
    key: String,
    /// The frame a draw or dispatch first asked for it in ([`first_ask`]).
    asked: AtomicU64,
    /// It was made with nothing asking for it and released
    /// ([`Pending::make`]): the title's creation of it queues it no more
    /// ([`queue`]), the first draw or dispatch with it does.
    warmed: AtomicBool,
    /// Draws and dispatches dropped while it was being made: how many, the
    /// first and the last frame ([`note_dropped`]).
    #[cfg(feature = "diagnostics")]
    dropped: Mutex<Option<(u64, u64, u64)>>,
    /// The quad mask variant of this one's pipeline ([`Pending::quad_of`]),
    /// made with its graphics state.
    base: Option<Arc<Pending>>,
    /// bandaid (`TEMPO_PIPE_SKIP=colour`): the frame its first draw was skipped in (`u64::MAX`: none).
    skipped_since: AtomicU64,
    /// One of its shaders draws the title's shadows, by its name
    /// ([`Pending::draws_shadows`]); found at the first look.
    shadow: OnceLock<bool>,
}

// SAFETY: D3D12 objects are free-threaded; the graphics state (whose input
// elements point into its own names) is only read after creation.
unsafe impl Send for Pending {}
// SAFETY: as above.
unsafe impl Sync for Pending {}

impl Pending {
    pub(crate) fn new(shaders: Vec<Arc<Shader>>, graphics: Option<Box<GraphicsState>>) -> Pending {
        let key = key_of(
            shaders.iter().map(|s| (s.stage, s.hash.as_str())),
            graphics.as_deref(),
        );
        Pending {
            shaders,
            graphics,
            queue_state: AtomicU8::new(NOT_QUEUED),
            made: OnceLock::new(),
            key,
            asked: AtomicU64::new(u64::MAX),
            warmed: AtomicBool::new(false),
            skipped_since: AtomicU64::new(u64::MAX),
            #[cfg(feature = "diagnostics")]
            dropped: Mutex::new(None),
            base: None,
            shadow: OnceLock::new(),
        }
    }

    /// What the quad mask variant of `base`'s host pipeline is made from
    /// (`super::quad_pipeline`): the same shaders and graphics state, and a key
    /// of its own.
    pub(crate) fn quad_of(base: &Arc<Pending>) -> Pending {
        Pending {
            shaders: base.shaders.clone(),
            graphics: None,
            queue_state: AtomicU8::new(NOT_QUEUED),
            made: OnceLock::new(),
            key: quad_key(&base.key),
            asked: AtomicU64::new(u64::MAX),
            warmed: AtomicBool::new(false),
            skipped_since: AtomicU64::new(u64::MAX),
            #[cfg(feature = "diagnostics")]
            dropped: Mutex::new(None),
            base: Some(base.clone()),
            shadow: OnceLock::new(),
        }
    }

    /// What a variant of `base`'s host compute pipeline is made from
    /// (`super::rr_pipeline`, `super::lighter`): `program`, its program's
    /// variant, and a key of its own, by what the variant is.
    pub(crate) fn variant_of(base: &Pending, program: Arc<Shader>, what: &str) -> Pending {
        Pending {
            key: variant_key(&base.key, what),
            ..Pending::new(vec![program], None)
        }
    }

    /// What identifies it across runs ([`key_of`]).
    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    /// Makes the host pipeline, and keeps it if it is a compute pipeline,
    /// if a draw has asked for it or if it cannot be made (which is kept
    /// as the answer); a graphics pipeline nothing has asked for is
    /// released, its blob on disk, and stands as not queued again. That
    /// choice is made under the queue's lock, where a first ask queues it
    /// ([`start`]): an ask before the choice is seen by it, and one after
    /// finds the pipeline not queued.
    fn make(&self) {
        if self.made.get().is_some() {
            return;
        }
        let host = || match &self.base {
            None => HostPipeline::new(&self.shaders, self.graphics.as_deref(), false),
            Some(base) => {
                let made = HostPipeline::new(&self.shaders, base.graphics.as_deref(), true);
                if let Some(p) = &made {
                    tracing::debug!(shaders = ?self.shaders, pixel_stage_added = p.quad_stage, "quad mask variant: made");
                    #[cfg(feature = "diagnostics")]
                    crate::draw::quad_variant_made(p.quad_stage);
                }
                made
            }
        };
        // A graphics pipeline nothing has asked for is made only for its
        // blob (released below), so not at all when its blob is there
        // already (`super::blobs::unless_on_disk`): at a start after the
        // first, the listed ones were all read and created from their blobs
        // and released again, 102,687 in 43 to 47 s of the menu's hold
        // (two runs: 17 GB of blobs read). A draw asking for it
        // since makes it now; one asking later finds it released.
        // bandaid (hederbrian, larpcity/larp d241fd198, as larp-dilih 1.2.3 carries it): a quad mask
        // variant is kept once made, as a compute pipeline is: released after the menu's warming, each was made
        // again at its first draw and drawn whole with its base pipeline until then (dithered clouds flickering).
        let quad = self.base.is_some();
        let warming = !self.computes() && !quad && self.asked.load(Ordering::Relaxed) == u64::MAX;
        let (mut made, passed) = super::blobs::unless_on_disk(warming, host);
        if passed {
            let released = {
                let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
                let asked = self.asked.load(Ordering::Relaxed) != u64::MAX;
                if !asked {
                    self.warmed.store(true, Ordering::Relaxed);
                    self.queue_state.store(NOT_QUEUED, Ordering::Relaxed);
                }
                !asked
            };
            if released {
                let (lock, done) = &DONE;
                let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
                done.notify_all();
                return;
            }
            made = host();
        }
        // bandaid (`TEMPO_MESH_WARM=1`): a mesh pipeline made in play on a pipeline worker is drawn with once
        // into a list that never runs, so that the driver's compile of it happens here and not at its first draw.
        if let Some(p) = made.as_ref()
            && p.mesh
            && mesh_warm()
            && WORKER_THREAD.get()
            && !HOLD.load(Ordering::Relaxed)
        {
            warm_mesh(p);
        }
        let compute = made.is_some() && self.computes();
        let keep = made.is_none() || compute || quad || {
            let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
            let asked = self.asked.load(Ordering::Relaxed) != u64::MAX;
            if !asked {
                self.warmed.store(true, Ordering::Relaxed);
                self.queue_state.store(NOT_QUEUED, Ordering::Relaxed);
            }
            asked
        };
        if keep {
            let kept = if compute {
                &KEPT_COMPUTE
            } else {
                &KEPT_FOR_DRAWS
            };
            kept.fetch_add(u64::from(made.is_some()), Ordering::Relaxed);
            let _ = self.made.set(made);
            skip_ended(self);
        } else {
            RELEASED.fetch_add(1, Ordering::Relaxed);
            drop(made);
        }
        {
            let (lock, done) = &DONE;
            let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
            done.notify_all();
        }
        #[cfg(feature = "diagnostics")]
        if let Some((count, first, last)) = self
            .dropped
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            tracing::debug!(
                count,
                first,
                last,
                shaders = %self.named(),
                "pipeline: made after draws or dispatches with it were dropped while it was being made"
            );
        }
    }

    /// Whether it is a compute pipeline.
    fn computes(&self) -> bool {
        matches!(self.shaders.as_slice(), [only] if only.stage == "compute")
    }

    /// Whether what a draw or dispatch with it would have written can be
    /// lost for good when it is dropped ([`wait_lasting`]): a dispatch's
    /// results are read by later passes and frames, the title's
    /// decoration bake draws its characters' skin once, while it loads, and
    /// a far shadow cascade is drawn once and kept, so a caster skipped
    /// there stays missing until the cascade is drawn again
    /// ([`shadow_wait`]). A quad mask variant of a shadow pipeline is not:
    /// its draw falls back to the base pipeline meanwhile.
    fn lasting(&self) -> bool {
        self.computes()
            || self
                .shaders
                .iter()
                .any(|s| crate::draw::BAKE_PIXEL_SHADERS.contains(&s.hash.as_str()))
            || (self.base.is_none() && self.draws_shadows() && shadow_wait())
    }

    /// Whether one of its shaders draws the title's shadows: its name
    /// ([`entry_name`]) has `Shadow` in it. Found once, at the first look.
    fn draws_shadows(&self) -> bool {
        *self
            .shadow
            .get_or_init(|| self.shaders.iter().any(|s| shadow_named(&s.container)))
    }

    /// Its shaders with the title's names for them, from their containers
    /// (diagnostics).
    #[cfg(feature = "diagnostics")]
    fn named(&self) -> String {
        let named: Vec<String> = self
            .shaders
            .iter()
            .map(|s| {
                format!(
                    "{} {} {}",
                    s.stage,
                    s.hash,
                    entry_name(&s.container).unwrap_or("?")
                )
            })
            .collect();
        named.join(", ")
    }
}

/// What identifies a title pipeline across runs: its shaders, by stage and
/// container hash, and all its graphics state holds.
pub(crate) fn key_of<'a>(
    shaders: impl Iterator<Item = (&'a str, &'a str)>,
    graphics: Option<&GraphicsState>,
) -> String {
    let mut key = blake3::Hasher::new();
    for (stage, hash) in shaders {
        key.update(stage.as_bytes());
        key.update(hash.as_bytes());
    }
    key.update(
        graphics
            .map(|g| g.describe())
            .unwrap_or_default()
            .as_bytes(),
    );
    key.finalize().to_hex()[..32].to_owned()
}

/// Whether the title's name of the shader in `container` ([`entry_name`])
/// says it draws shadows: cascaded, cached, local and tiled
/// (`MS_VS_CascadeShadows_draw`, ...).
///
/// From Clancy (ka1qux, clancy-larp 88df448,
/// `crates/clancy-gpu/src/pipeline/make.rs`; GPL-3.0-or-later), after
/// vodka-rdna 35afbfb (VGLALALA's `LARP_SHADOW_WAIT`).
fn shadow_named(container: &[u8]) -> bool {
    entry_name(container).is_some_and(|n| n.contains("Shadow"))
}

/// `TEMPO_SHADOW_WAIT` (on; `0` turns it off): a draw of the title's
/// shadows ([`shadow_named`]) whose pipeline is still being made waits for
/// it as a dispatch does ([`Pending::lasting`]), instead of being skipped
/// (`TEMPO_COMPILE_ASYNC`, `TEMPO_PIPE_SKIP`). The cost: a short hitch the
/// first time such a pipeline is not ready. From Clancy 88df448, as
/// [`shadow_named`].
fn shadow_wait() -> bool {
    static SAID: std::sync::Once = std::sync::Once::new();
    let on = tempo_switch::flag!("TEMPO_SHADOW_WAIT", on);
    SAID.call_once(|| {
        tracing::info!(
            on,
            "pipelines: shadow draws wait for their pipeline, never skipped while it is made (TEMPO_SHADOW_WAIT)"
        );
    });
    on
}

/// The title's name of a shader (`PS_<name>_<hash>_Wrapped`), as its
/// container holds it (diagnostics, the refused-dispatch guard, and the
/// shadow programs).
pub(crate) fn entry_name(container: &[u8]) -> Option<&str> {
    const END: &[u8] = b"_Wrapped";
    let end = container.windows(END.len()).position(|w| w == END)? + END.len();
    let start = container[..end]
        .iter()
        .rposition(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
        .map_or(0, |i| i + 1);
    std::str::from_utf8(&container[start..end]).ok()
}

/// A draw or dispatch with `p` was dropped while it was being made
/// (diagnostics): its first such drop is said at once, with the shaders'
/// names; how many there were, and in which frames, when it is made. (The
/// frame lines' counts of drops by reason cover one second in five.)
#[cfg(feature = "diagnostics")]
pub(crate) fn note_dropped(p: &Pending) {
    let frame = crate::frame::current();
    let mut dropped = p.dropped.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((count, _, last)) = dropped.as_mut() {
        *count += 1;
        *last = frame;
        return;
    }
    *dropped = Some((1, frame, frame));
    drop(dropped);
    tracing::debug!(
        frame,
        lasting = p.lasting(),
        shaders = %p.named(),
        "pipeline: a draw or dispatch dropped while it is being made (the first with this pipeline)"
    );
}

/// Why a pipeline has no host pipeline (diagnostics): its shaders that do
/// not translate, else "refused" or "being made"; `None` if it has one.
#[cfg(feature = "diagnostics")]
pub(crate) fn missing(p: &Pending) -> Option<String> {
    match p.made.get() {
        Some(Some(_)) => None,
        None => Some("being made".into()),
        Some(None) => {
            let failed: Vec<String> = p
                .shaders
                .iter()
                .filter(|s| matches!(s.translated.get(), Some(None)))
                .map(|s| format!("{} {}", s.stage, s.hash))
                .collect();
            Some(if failed.is_empty() {
                format!("refused {:?}", p.shaders)
            } else {
                failed.join(" + ")
            })
        }
    }
}

/// Graphics pipelines kept for the draws that asked for them, compute
/// pipelines (all kept), and the graphics pipelines released as soon as
/// made because nothing had asked ([`Pending::make`]).
static KEPT_FOR_DRAWS: AtomicU64 = AtomicU64::new(0);
static KEPT_COMPUTE: AtomicU64 = AtomicU64::new(0);
static RELEASED: AtomicU64 = AtomicU64::new(0);

/// Signalled whenever a worker has made a pipeline.
static DONE: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

/// Waiting allowed per title frame, over all threads.
const WAIT_BUDGET: Duration = Duration::from_millis(500);

/// Pipelines queued and not made yet.
static WAITING: AtomicU64 = AtomicU64::new(0);

/// Pipelines queued and not made yet (for the frame line).
pub(crate) fn waiting() -> u64 {
    WAITING.load(Ordering::Relaxed)
}

/// Asks for the lines of `p` that [`lines`] and [`ready`] read.
pub(super) fn ahead(p: &Arc<Pending>) {
    let p = Arc::as_ptr(p);
    // SAFETY: the places alone; nothing is read.
    unsafe {
        crate::ahead::ask(&raw const (*p).asked as usize);
        // (The host pipeline lies in it: its state, and its lines' place and count.)
        let made = &raw const (*p).made as usize;
        for line in 0..size_of::<OnceLock<Option<HostPipeline>>>().div_ceil(64) + 1 {
            crate::ahead::ask(made + 64 * line);
        }
    }
}

/// The lines a bind of `p`'s host pipeline reads, if it is made (`crate::ahead`); those a draw of a
/// `planned` one does.
pub(super) fn lines(p: &Arc<Pending>, planned: bool) -> &[usize] {
    match p.made.get() {
        Some(Some(made)) if planned && !made.compute => made.own_lines(),
        Some(Some(made)) => made.lines(),
        _ => &[],
    }
}

/// The host pipeline if it is made (or is made within the frame's budget);
/// queues it on first use.
pub(crate) fn ready(p: &Arc<Pending>) -> Option<&HostPipeline> {
    let frame = crate::frame::current();
    if p.asked.load(Ordering::Relaxed) == u64::MAX
        && p.asked
            .compare_exchange(u64::MAX, frame, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        // bandaid (`TEMPO_PIPE_PRELOAD`): the next start makes it at the menu and keeps it.
        super::created::note_used(&p.key);
        if let Some(base) = &p.base {
            // The next start makes the variant with its pipeline ([`listed`]).
            super::created::note_quad(&base.key);
        }
    }
    if p.made.get().is_none() {
        start(p, REQUESTED);
        // bandaid (`TEMPO_PIPE_SKIP=colour`): a draw that writes colour targets alone is skipped while its pipeline
        // is made, the pipeline put at the front of the makers' queue.
        // (`TEMPO_CULL_FIRST`, larp-dilih 1.2.3) The culling chain is never skipped and waits however long:
        // its draws would read another frame's counts, and trees and objects flicker in and out.
        let cull = p.shaders.iter().any(|s| s.cull) && crate::cullfirst::on();
        // bandaid (`TEMPO_COMPILE_ASYNC=1`, larp-dilih 1.2.3's and DelusionFix's rule): any graphics draw but the
        // culling chain's and a pass over the screen is skipped while its pipeline is made.
        let graphics = p
            .graphics
            .as_deref()
            .or_else(|| p.base.as_ref().and_then(|b| b.graphics.as_deref()));
        if compile_async() && !cull && !p.lasting() && graphics.is_some_and(|g| !g.screen_pass()) {
            skipped(p, frame);
            bump(p);
            return None;
        }
        if pipe_skip() && !cull {
            match p.colour_only() {
                Ok(()) => {
                    skipped(p, frame);
                    bump(p);
                    return None;
                }
                // bandaid (`TEMPO_PIPE_SKIP=wide`): what colour mode waits for and wide mode does not: a draw that
                // writes depth or stencil, not a pass over the screen, not inside an occlusion query.
                Err(NotColour::Depth)
                    if pipe_skip_mode() == 2
                        && !QUERY_OPEN.get()
                        && p.graphics.as_deref().is_some_and(|g| !g.screen_pass())
                        && p.stores_known_none() =>
                {
                    SKIP[SKIP_WIDE].fetch_add(1, Ordering::Relaxed);
                    skipped(p, frame);
                    bump(p);
                    return None;
                }
                Err(why) => SKIP[SKIP_WAITED + why as usize].fetch_add(1, Ordering::Relaxed),
            };
        }
        if waits_for_all() || cull {
            wait_for(p, frame);
        } else {
            wait(p, frame);
            if p.made.get().is_none() && p.lasting() && p.asked.load(Ordering::Relaxed) == frame {
                wait_lasting(p, frame);
            }
        }
    }
    p.made.get()?.as_ref()
}

/// The host pipeline of `p` if it is made, asked for if not, never waited for: for a variant,
/// whose dispatch has the pipeline it is a variant of meanwhile.
pub(crate) fn if_made(p: &Arc<Pending>) -> Option<&HostPipeline> {
    if p.made.get().is_none() {
        start(p, REQUESTED);
    }
    p.made.get()?.as_ref()
}

/// Whether a draw or dispatch whose pipeline is being made waits for it,
/// however long that takes: nothing is dropped for a pipeline that is
/// being made. On where the title's watchdog can be fed
/// ([`feed_watchdog_at`]: this build of the title); otherwise the frame's
/// budget ([`wait`]) and the waits past it ([`wait_lasting`]).
///
/// Two cold runs dropped the first frames of work the title
/// sets up once and then carries from frame to frame (hair strands, the
/// sky's and the lights' caches), and stayed wrong minutes after every
/// pipeline was made (hair broken, the scene darker); a warm run,
/// same build, dropped almost nothing and was right. A warm run's late
/// pipeline is rare (18 first drops in all of it) and costs one load or
/// compile (a tenth of a second mostly; graphics ones are made on the
/// waiting thread), so it is waited for too.
fn waits_for_all() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = HEARTBEAT.load(Ordering::Relaxed) != 0;
        tracing::info!(
            on,
            "pipelines: draws and dispatches wait for every pipeline being made, however long (where the title's \
             watchdog is fed)"
        );
        on
    })
}

// ---------------------------------------------------------------- bandaid: TEMPO_PIPE_SKIP
//
// In parts of the world not seen before the title asks for pipelines no run asked for before (the preload list helps only the
// next start): a list then waits for the pipeline's making, 23-550 ms. `TEMPO_PIPE_SKIP=colour` (off by default):
// a draw whose pipeline is not made yet is skipped (dropped, as the frame budget's drops are), and the
// pipeline is put at the front of the makers' queue, ONLY when the draw writes colour targets alone: a graphics
// pipeline with no depth or stencil write, whose programs (translated already) store nothing to buffers or images,
// and that is no decoration bake. Every other draw, and every dispatch, waits as before (counted by why). The
// pipeline is listed for the next start as before, and drawn from the first frame it exists. Counted: draws skipped,
// pipelines skipped for, the frames each was missing (median and longest, over those made since the last line); the
// first 16 pipelines skipped for are said with their programs.

/// bandaid, `TEMPO_COMPILE_ASYNC` (on by default, `off` turns it off; on by default in larp-dilih 1.2.3 and DelusionFix too, whose
/// rule it is): a draw whose pipeline is not made yet is skipped while the workers make it (asked for ahead of the
/// queue), so no title thread waits for a compile, whatever the draw writes; the culling chain, compute and bakes
/// (`Pending::lasting`) and passes over the screen still wait. Wider than `TEMPO_PIPE_SKIP=wide`, which also waits
/// for a draw inside an occlusion query, one whose programs store through memory and one not translated yet.
fn compile_async() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = matches!(tempo_switch::value_or("TEMPO_COMPILE_ASYNC", "1").as_deref(), Some("1" | "on"));
        if on {
            tracing::info!("pipelines: a draw whose pipeline is not made yet is skipped while the workers make it (TEMPO_COMPILE_ASYNC=1)");
        }
        on
    })
}

/// `TEMPO_PIPE_SKIP=colour`, read once.
fn pipe_skip() -> bool {
    pipe_skip_mode() != 0
}

/// `TEMPO_PIPE_SKIP`: 0 off, 1 `colour`, 2 `wide` (bandaid, the rule of larp-dilih's `TEMPO_COMPILE_ASYNC`, DILIH's
/// idea: a draw that also writes depth or stencil is skipped too, unless it is a pass over the screen or inside an
/// occlusion query; compute, bakes and LUTs, draws whose programs store through views or by address, and draws whose
/// programs are not translated yet still wait).
fn pipe_skip_mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    *MODE.get_or_init(|| {
        let m = match tempo_switch::value_or("TEMPO_PIPE_SKIP", "wide").as_deref() {
            Some("colour") => 1,
            Some("wide") => 2,
            _ => 0,
        };
        match m {
            1 => tracing::info!("pipelines: a draw that writes colour targets alone is skipped while its pipeline is made (TEMPO_PIPE_SKIP=colour)"),
            2 => tracing::info!(
                "pipelines: a draw whose pipeline is being made is skipped meanwhile unless it is compute, a bake or LUT, a \
                 pass over the screen, inside an occlusion query, or its programs store or are not translated yet \
                 (TEMPO_PIPE_SKIP=wide; the rule of larp-dilih's TEMPO_COMPILE_ASYNC, DILIH)"
            ),
            _ => {}
        }
        m
    })
}

thread_local! {
    /// bandaid (`TEMPO_PIPE_SKIP=wide`): the draw being translated is inside an occlusion query of its list (set by
    /// the draw state before it asks for its pipeline).
    static QUERY_OPEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The draw about to ask for its pipeline is (`open`) inside an occlusion query of its list.
pub(crate) fn set_query_open(open: bool) {
    if pipe_skip_mode() == 2 {
        QUERY_OPEN.set(open);
    }
}

/// Why a draw is not skipped.
#[derive(Clone, Copy)]
enum NotColour {
    Compute = 0,
    Depth = 1,
    Stores = 2,
    Unknown = 3,
    Bake = 4,
}

const SKIP_DRAWS: usize = 0;
const SKIP_PIPES: usize = 1;
const SKIP_WAITED: usize = 2; // by `NotColour`, 5
/// bandaid (`TEMPO_PIPE_SKIP=wide`): draws skipped that write depth or stencil (of `SKIP_DRAWS`).
const SKIP_WIDE: usize = 7;
static SKIP: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
/// Frames a skipped-for pipeline was missing, of those made since the last line.
static MISSING: Mutex<Vec<u64>> = Mutex::new(Vec::new());

impl Pending {
    /// Whether its programs are translated and none stores through views or by address (`TEMPO_PIPE_SKIP=wide`).
    fn stores_known_none(&self) -> bool {
        self.shaders.iter().all(|s| matches!(s.translated.get(), Some(Some(t)) if !(t.stores || t.stores_by_address || t.stores_images)))
    }

    /// Whether a draw with it writes colour targets alone ([`pipe_skip`]), else why not.
    fn colour_only(&self) -> Result<(), NotColour> {
        let Some(graphics) = self.graphics.as_deref() else {
            return Err(NotColour::Compute);
        };
        if self.computes() {
            return Err(NotColour::Compute);
        }
        if self.lasting() {
            return Err(NotColour::Bake);
        }
        if graphics.writes_depth_or_stencil() {
            return Err(NotColour::Depth);
        }
        for s in &self.shaders {
            match s.translated.get() {
                Some(Some(t)) if !(t.stores || t.stores_by_address || t.stores_images) => {}
                Some(Some(_)) => return Err(NotColour::Stores),
                _ => return Err(NotColour::Unknown),
            }
        }
        Ok(())
    }
}

/// A draw with `p` was skipped in frame `frame` ([`pipe_skip`]).
fn skipped(p: &Pending, frame: u64) {
    SKIP[SKIP_DRAWS].fetch_add(1, Ordering::Relaxed);
    if p.skipped_since
        .compare_exchange(u64::MAX, frame, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
    {
        let n = SKIP[SKIP_PIPES].fetch_add(1, Ordering::Relaxed);
        if n < 16 {
            tracing::info!(
                frame,
                shaders = ?p.shaders,
                "pipelines: draws skipped while their pipeline is made (TEMPO_PIPE_SKIP, TEMPO_COMPILE_ASYNC; the first 16 pipelines said)"
            );
        }
    }
}

/// `p` was made: the frames it was missing, if a draw with it was skipped.
fn skip_ended(p: &Pending) {
    let since = p.skipped_since.load(Ordering::Relaxed);
    if since != u64::MAX {
        MISSING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(crate::frame::current().saturating_sub(since));
    }
}

/// bandaid (`TEMPO_PAR_WAITS`, `crate::parwaits::report`): the skips since the last line, over `frames` frames.
pub(crate) fn skip_report(frames: f64) {
    if first_draw() {
        tracing::info!(
            made_at_once = FIRST_DRAWN.load(Ordering::Relaxed),
            "bandaid pipelines created in play, so far (TEMPO_FIRST_DRAW=1)"
        );
    }
    if (!pipe_skip() && !compile_async()) || frames <= 0.0 {
        return;
    }
    let c: [f64; 8] = std::array::from_fn(|i| SKIP[i].swap(0, Ordering::Relaxed) as f64);
    let mut missing = std::mem::take(&mut *MISSING.lock().unwrap_or_else(|e| e.into_inner()));
    missing.sort_unstable();
    tracing::info!(
        "bandaid pipeline skips (TEMPO_PIPE_SKIP={}), over {frames:.0} frames: draws skipped {:.2} a frame ({:.2} of them writing depth or stencil), pipelines skipped for {:.0}; \
         of those made since, {} missing a median {} frames, the longest {}; waits that still happened, a frame: compute {:.3}, \
         depth or stencil {:.3}, stores {:.3}, not translated yet {:.3}, bake {:.3}",
        if compile_async() {
            "async"
        } else if pipe_skip_mode() == 2 {
            "wide"
        } else {
            "colour"
        },
        c[SKIP_DRAWS] / frames,
        c[SKIP_WIDE] / frames,
        c[SKIP_PIPES],
        missing.len(),
        missing.get(missing.len() / 2).copied().unwrap_or(0),
        missing.last().copied().unwrap_or(0),
        c[SKIP_WAITED] / frames,
        c[SKIP_WAITED + 1] / frames,
        c[SKIP_WAITED + 2] / frames,
        c[SKIP_WAITED + 3] / frames,
        c[SKIP_WAITED + 4] / frames,
    );
}

/// The title's watchdog heartbeat (0: not known for this build).
static HEARTBEAT: AtomicUsize = AtomicUsize::new(0);

/// The title's watchdog heartbeat is at `at` (`tempo_loader::watchdog_heartbeat`).
pub(crate) fn feed_watchdog_at(at: usize) {
    HEARTBEAT.store(at, Ordering::Relaxed);
    feeder();
}

/// Whether the watchdog is fed for the whole run and not only while a title
/// thread waits for a pipeline: with GPU-based validation on
/// (`TEMPO_D3D12_GBV` with the debug layer; `crate::host`). Validation
/// patches every shader, a pipeline's first use then takes a third of a
/// second to a second with no title thread in [`wait_for`], and the
/// world's first frame outlasts the watchdog's 30 seconds (one run
/// was ended by the watchdog). A frame's time under validation
/// says nothing the watchdog should judge. So with PIX's capture library
/// loaded (`TEMPO_PIX`, `crate::pix`): taking a GPU capture held a
/// submission for 17 s and more, no frame began meanwhile, and the watchdog
/// ended the title in both runs that tried (2026-12-11).
fn feeds_always() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        tempo_switch::flag!("TEMPO_D3D12_DEBUG") && tempo_switch::flag!("TEMPO_D3D12_GBV")
    }) || crate::pix::capturing()
}

/// Title threads waiting in [`wait_for`] now.
static IN_WAIT: AtomicU64 = AtomicU64::new(0);

/// A stretch of time in which title threads waited for pipelines
/// ([`wait_for`]), from the first wait to the last one's end with less
/// than a second between waits.
struct Episode {
    began: Instant,
    frame: u64,
    /// Library loads and compiles so far when it began, and those made by
    /// title threads ([`MADE_HERE`]).
    made: u64,
    here: u64,
    waits: u64,
    longest: Duration,
    /// When the last wait ended (`None` while one is under way).
    ended: Option<Instant>,
    /// When it was last said while under way ([`tell_episode`]).
    told: Option<Instant>,
}

static EPISODE: Mutex<Option<Episode>> = Mutex::new(None);

/// Library loads and compiles so far.
fn made_so_far() -> u64 {
    super::blobs::MADE.load(Ordering::Relaxed) + super::blobs::LOADED.load(Ordering::Relaxed)
}

/// Episodes under a second, and their milliseconds (said in the
/// "host pipelines: all made" line).
static SHORT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Waits for `p` until it is made: on this thread if no worker has taken
/// it, else until the worker is done. The watchdog is fed meanwhile
/// ([`feeder`]).
///
/// A compute pipeline is made here too, not put at the front of the queue
/// for a worker: in one cold run a thread that waited hid the title's next
/// dispatch, so one pipeline was made at a time (240 compute
/// pipelines, one or two in flight, 7 of the 8 workers idle). With every
/// pipeline queued at creation ([`created`]) the workers are all busy, and
/// a pipeline put at the front waited for one of them to come free; made
/// here, the title's next need is a compiler of its own beside the
/// workers. (The budgeted waits leave compute to the workers: a compile
/// can take many seconds, and those waits can end.)
fn wait_for(p: &Arc<Pending>, frame: u64) {
    let _zone = tempo_tracy::zone!("pipeline: wait until made");
    feeder();
    if IN_WAIT.fetch_add(1, Ordering::Relaxed) == 0 {
        let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
        match episode.as_mut() {
            Some(e) => e.ended = None,
            None => {
                *episode = Some(Episode {
                    began: Instant::now(),
                    frame,
                    made: made_so_far(),
                    here: MADE_HERE.load(Ordering::Relaxed),
                    waits: 0,
                    longest: Duration::ZERO,
                    ended: None,
                    told: None,
                })
            }
        }
    }
    let started = Instant::now();
    if claim(p) {
        let _noted = crate::stall::doing(crate::stall::Doing::PipelineMake, frame);
        make_here(p);
    } else {
        let _noted = crate::stall::doing(crate::stall::Doing::PipelineWait, frame);
        let (lock, done) = &DONE;
        let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut said = Duration::from_secs(60);
        while p.made.get().is_none() {
            hand_priority(p, ABOVE_NORMAL);
            held = done
                .wait_timeout(held, Duration::from_secs(1))
                .unwrap_or_else(|e| e.into_inner())
                .0;
            if started.elapsed() >= said {
                said *= 2;
                tracing::warn!(
                    s = started.elapsed().as_secs(),
                    being_made = waiting(),
                    shaders = ?p.shaders,
                    "pipeline: a draw or dispatch is still waiting for it"
                );
            }
        }
    }
    let waited = started.elapsed();
    WAITED_US.fetch_add(waited.as_micros() as u64, Ordering::Relaxed);
    let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(e) = episode.as_mut() {
        e.waits += 1;
        e.longest = e.longest.max(waited);
        if IN_WAIT.fetch_sub(1, Ordering::Relaxed) == 1 {
            e.ended = Some(Instant::now());
        }
    } else {
        IN_WAIT.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Ends the episode if no wait is under way and the last ended a second
/// ago or more: said in a line if it took a second or more.
fn end_episode() {
    let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(e) = episode.as_ref() else { return };
    let Some(ended) = e.ended else { return };
    if IN_WAIT.load(Ordering::Relaxed) != 0 || ended.elapsed() < Duration::from_secs(1) {
        return;
    }
    let took = ended.duration_since(e.began);
    if took >= Duration::from_secs(1) {
        tracing::debug!(
            frames_begun_meanwhile = crate::frame::current().saturating_sub(e.frame),
            first_frame = e.frame,
            s = format_args!("{:.1}", took.as_secs_f64()),
            pipelines_made_meanwhile = made_so_far().saturating_sub(e.made),
            made_by_title_threads = MADE_HERE.load(Ordering::Relaxed).saturating_sub(e.here),
            waits = e.waits,
            longest_s = format_args!("{:.1}", e.longest.as_secs_f64()),
            still_being_made = waiting(),
            "pipelines: title threads waited for pipelines being made"
        );
    } else {
        SHORT[0].fetch_add(1, Ordering::Relaxed);
        SHORT[1].fetch_add(took.as_millis() as u64, Ordering::Relaxed);
    }
    *episode = None;
}

/// Says an episode under way every 30 s (its end is said by
/// [`end_episode`]; in one run it never ended, and no single wait reached
/// the minute that [`wait_for`] warns at): how long so far, the pipelines
/// made meanwhile (by anyone: loaded or compiled), and who is making what.
fn tell_episode() {
    const EVERY: Duration = Duration::from_secs(30);
    let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(e) = episode.as_mut() else { return };
    if e.told.unwrap_or(e.began).elapsed() < EVERY {
        return;
    }
    e.told = Some(Instant::now());
    let workers = WORKERS.load(Ordering::Relaxed);
    let busy = BUSY.load(Ordering::Relaxed);
    tracing::debug!(
        s = e.began.elapsed().as_secs(),
        first_frame = e.frame,
        frames_begun_meanwhile = crate::frame::current().saturating_sub(e.frame),
        pipelines_made_meanwhile = made_so_far().saturating_sub(e.made),
        made_by_title_threads = MADE_HERE.load(Ordering::Relaxed).saturating_sub(e.here),
        waits_ended = e.waits,
        title_threads_waiting = IN_WAIT.load(Ordering::Relaxed),
        title_threads_making = HERE_NOW.load(Ordering::Relaxed),
        workers_making = busy,
        workers_idle = workers.saturating_sub(busy),
        being_made = waiting(),
        "pipelines: title threads are waiting for pipelines being made (every 30 s while it lasts)"
    );
}

/// Starts, once, the thread that feeds the title's watchdog twice a second
/// while pipelines are queued or being made ([`WAITING`]) or a title thread
/// waits for one, or all the time ([`feeds_always`]) (its heartbeat changes,
/// as when the title advances: the watchdog ends the title after 30 seconds
/// without a change), and ends the wait episodes ([`end_episode`]).
///
/// While the queue is not empty, and not only while a title thread waits
/// in here: at its start the title maps its memory pool for some hundred
/// frames' worth of time without ending a frame, in no call of ours, and
/// that stretch grows with what the workers compile beside it (2.3 s with
/// every pipeline loaded from its blob in one run; with the blobs refused
/// and compiled anew, 88 s in another, and three more were ended by
/// the watchdog 30 s into it with no wait of ours under way).
fn feeder() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new().name("tempo-watchdog-feed".into()).spawn(|| {
            let mut fed = false;
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let at = HEARTBEAT.load(Ordering::Relaxed);
                if at != 0
                    && (WAITING.load(Ordering::Relaxed) != 0
                        || IN_WAIT.load(Ordering::Relaxed) != 0
                        || AT_PHASES.load(Ordering::Relaxed)
                        || feeds_always())
                {
                    // SAFETY: the heartbeat of this build of the title
                    // (`tempo_loader::watchdog_heartbeat`), an aligned
                    // 8-byte value in its mapped data; the title only
                    // stores times there and compares them.
                    unsafe { (*(at as *const AtomicU64)).fetch_add(1, Ordering::Relaxed) };
                    FEEDS.fetch_add(1, Ordering::Relaxed);
                    if !fed {
                        fed = true;
                        if feeds_always() {
                            tracing::info!("title's watchdog: fed for the whole run (GPU-based validation or PIX's capture library is on)");
                        } else {
                            tracing::info!("title's watchdog: fed while pipelines are being made");
                        }
                    }
                }
                end_episode();
                tell_episode();
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "title's watchdog: no thread to feed it");
        }
    });
}

/// Times the watchdog was fed ([`feeder`]).
static FEEDS: AtomicU64 = AtomicU64::new(0);

/// The waits past the frame's budget ([`wait_lasting`]) go only to work
/// the title asks for once (as first made they did not):
///
/// - Only in the frame a pipeline is first asked for. A program the title
///   runs every frame asks again in the next one and loses one frame's
///   output; one it runs once has no next frame. At world entry in one cold run
///   753 pipelines' lasting work and 562 others
///   were dropped in one frame; "made after drops" showed most of them
///   running every frame (CS_ComputeImposterTransform: 16,294 dispatches
///   dropped over 54 frames), and 15 of the 17 waits were lost, at
///   4 s a frame, until the 60 s the run had were gone.
/// - The pipeline waited for goes to the front of the queue: it waited
///   behind the 1,145 asked for before it, which a 4 s wait cannot outlast.
/// - In place of 60 s per run: waits bank a quarter of the time that
///   passes, up to this, so later once-work (a character baked as it
///   streams in) still finds some, and frames are held for no more than a
///   quarter of any long stretch.
const LASTING_BANK: Duration = Duration::from_secs(8);

/// Puts `p`, asked for and not taken by a worker yet, at the front of the queue.
fn bump(p: &Arc<Pending>) {
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if p.queue_state.load(Ordering::Relaxed) == REQUESTED {
        // The entry further back is passed over once a worker has taken it.
        queue.requested.push_front(p.clone());
    }
    drop(queue);
    // A worker that took it before the draw asked makes it at normal priority from here.
    hand_priority(p, NORMAL);
}

/// A draw or dispatch keeps what it would write when its pipeline is still
/// being made:
///
/// - A graphics pipeline no worker has taken yet is made by the title's
///   thread that waits for it, within the frame's wait ([`wait`]), not
///   behind the queued ones. In one run the workers were
///   at the compute programs a change had made new (1,757 queued), and the
///   decoration bake's first draw (`PS_BakeDecorations`) waited
///   its 500 ms for one of them to come free and was dropped: its pipeline
///   was made 0.8 s after its first bind, the driver's part in 11 ms.
///   Graphics pipelines took a driver at most 2.1 s in those runs
///   (90% under 0.45 s); compute pipelines up to 14 s (90% under 2.6 s),
///   and are left to the workers.
/// - A draw or dispatch whose loss lasts ([`Pending::lasting`]) waits on
///   past the frame's wait ([`wait_lasting`]).
///
/// Takes `p` from the queue for the calling thread to make, if it is queued
/// and no worker has taken it ([`Queue::pop`] passes it over then); whether
/// it did.
fn claim(p: &Pending) -> bool {
    let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    let state = p.queue_state.load(Ordering::Relaxed);
    if state != QUEUED && state != REQUESTED {
        return false;
    }
    p.queue_state.store(MAKING, Ordering::Relaxed);
    true
}

/// Makes `p` on this thread ([`claim`]ed): counted as a worker counts it,
/// and the last one made says the queue ran out as a worker would (in one run
/// title threads made the last ones of world entry, and the "all
/// made" line after it never came).
fn make_here(p: &Pending) {
    let _part = crate::tparts::part(crate::tparts::PIPE_HERE);
    HERE_NOW.fetch_add(1, Ordering::Relaxed);
    p.make();
    HERE_NOW.fetch_sub(1, Ordering::Relaxed);
    MADE_HERE.fetch_add(1, Ordering::Relaxed);
    finished();
}

/// Pipelines made by the title's threads that waited for them ([`claim`]).
static MADE_HERE: AtomicU64 = AtomicU64::new(0);
/// Title threads making a pipeline now ([`make_here`]), workers making one
/// now, and workers started ([`workers`]).
static HERE_NOW: AtomicU64 = AtomicU64::new(0);
static BUSY: AtomicU64 = AtomicU64::new(0);
static WORKERS: AtomicU64 = AtomicU64::new(0);

/// Pipelines being made now, by workers and by title threads.
pub(crate) fn making_now() -> u64 {
    BUSY.load(Ordering::Relaxed) + HERE_NOW.load(Ordering::Relaxed)
}

/// What all of a frame's waits past its budget may take ([`wait_lasting`]).
const LASTING_FRAME: Duration = Duration::from_secs(4);

/// Waits on for `p` after the frame's budget ([`wait`]) when what its draw
/// or dispatch writes would be lost for good: up to [`LASTING_FRAME`] for
/// all of a frame's such waits together, and what is banked
/// ([`LASTING_BANK`]), so no frame is held anywhere near the title's watchdog (about 30 s
/// without its main thread advancing, `tempo-loader` `hooks`). A compute
/// pipeline is waited for, not made here: one can take a driver many
/// seconds, and a wait can end.
fn wait_lasting(p: &Arc<Pending>, frame: u64) {
    let _zone = tempo_tracy::zone!("pipeline: wait past the frame's budget");
    /// The frame `frame_spent` is of; what was taken of it; what is
    /// banked ([`LASTING_BANK`]) and when that was last counted.
    struct Spent {
        frame: u64,
        frame_spent: Duration,
        bank: Option<(Duration, Instant)>,
    }
    static SPENT: Mutex<Spent> = Mutex::new(Spent {
        frame: u64::MAX,
        frame_spent: Duration::ZERO,
        bank: None,
    });
    let left = {
        let mut spent = SPENT.lock().unwrap_or_else(|e| e.into_inner());
        if spent.frame != frame {
            (spent.frame, spent.frame_spent) = (frame, Duration::ZERO);
        }
        let now = Instant::now();
        let (banked, at) = spent.bank.unwrap_or((LASTING_BANK, now));
        let room = (banked + now.duration_since(at) / 4).min(LASTING_BANK);
        spent.bank = Some((room, now));
        let left = LASTING_FRAME.saturating_sub(spent.frame_spent).min(room);
        spent.frame_spent += left;
        if let Some((banked, _)) = spent.bank.as_mut() {
            *banked = banked.saturating_sub(left);
        }
        left
    };
    if left.is_zero() {
        return;
    }
    let started = Instant::now();
    if !p.computes() && claim(p) {
        make_here(p);
    } else {
        bump(p);
        until_made(p, left);
    }
    WAITED_US.fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
    let waited = started.elapsed().min(left);
    {
        let mut spent = SPENT.lock().unwrap_or_else(|e| e.into_inner());
        if spent.frame == frame {
            spent.frame_spent = spent.frame_spent.saturating_sub(left - waited);
        }
        if let Some((banked, _)) = spent.bank.as_mut() {
            *banked = (*banked + (left - waited)).min(LASTING_BANK);
        }
    }
    let kept = p.made.get().is_some();
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tracing::debug!(
            frame,
            ms = waited.as_millis() as u64,
            kept,
            "pipeline: a draw or dispatch whose loss would last waited for it past the frame's budget (the first)"
        );
    });
    KEPT[usize::from(!kept)].fetch_add(1, Ordering::Relaxed);
    KEPT_MS.fetch_add(waited.as_millis() as u64, Ordering::Relaxed);
}

/// Waits past the frames' budgets ([`wait_lasting`]) that ended with the
/// pipeline made, and those that did not; and their milliseconds.
static KEPT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static KEPT_MS: AtomicU64 = AtomicU64::new(0);

/// Waits until `p` is made or `left` has passed.
fn until_made(p: &Pending, left: Duration) {
    let started = Instant::now();
    hand_priority(p, ABOVE_NORMAL);
    let (lock, done) = &DONE;
    let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
    while p.made.get().is_none() {
        let rest = left.saturating_sub(started.elapsed());
        if rest.is_zero() {
            break;
        }
        held = done
            .wait_timeout(held, rest)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}

/// The key of the quad mask variant of the pipeline with `key`.
fn quad_key(key: &str) -> String {
    blake3::hash(format!("{key} quad mask").as_bytes()).to_hex()[..32].to_owned()
}

/// The key of the variant ([`Pending::variant_of`]) `what` of the pipeline with `key`.
fn variant_key(key: &str, what: &str) -> String {
    blake3::hash(format!("{key} {what}").as_bytes()).to_hex()[..32].to_owned()
}

/// Title pipelines by key: the title's creation of one the list named
/// gets the one queued or made already, and so does a second creation of
/// the same.
static SHARED: Mutex<Option<HashMap<String, Arc<Pending>>>> = Mutex::new(None);

/// The one pipeline with `p`'s key.
pub(crate) fn shared(p: Pending) -> Arc<Pending> {
    let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    shared
        .get_or_insert_with(HashMap::new)
        .entry(p.key.clone())
        .or_insert_with(|| Arc::new(p))
        .clone()
}

/// Hands `p` to the workers unless it is queued or made, or one of its
/// shaders is skipped (`TEMPO_SKIP_PIPELINES`).
fn queue(p: &Arc<Pending>) {
    // One made and released already has its blob: its first draw makes it.
    if p.warmed.load(Ordering::Relaxed) {
        return;
    }
    // bandaid (`TEMPO_WARM=used`): a graphics pipeline no draw of an earlier run asked for is made at its first draw.
    if !p.computes() && warm_used().is_some_and(|used| !used.contains(&p.key)) {
        WARM_PASSED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if super::skipped_shader(&p.shaders).is_none() && !p.shaders.is_empty() {
        start(p, QUEUED);
    }
}

/// At the title's creation of a pipeline: the one with its key, queued for
/// the workers. The first creation starts the listed ones ([`listed`]).
pub(crate) fn created(p: Pending) -> Arc<Pending> {
    static LISTED: std::sync::Once = std::sync::Once::new();
    LISTED.call_once(listed);
    CREATED[usize::from(p.computes())].fetch_add(1, Ordering::Relaxed);
    let p = shared(p);
    if first_draw()
        && !HOLD.load(Ordering::Relaxed)
        && LISTED_QUEUED.load(Ordering::Relaxed)
        && p.made.get().is_none()
        && !p.shaders.is_empty()
        && super::skipped_shader(&p.shaders).is_none()
        && p.asked
            .compare_exchange(u64::MAX, 0, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        // Kept when made, as a preloaded one is, so its first draw finds it; and listed for the next start's menu.
        super::created::note_used(&p.key);
        FIRST_DRAWN.fetch_add(1, Ordering::Relaxed);
        start(&p, REQUESTED);
    } else {
        queue(&p);
    }
    p
}

/// bandaid, `TEMPO_FIRST_DRAW=1` (off by default; larp-dilih 1.2.3's rule): a pipeline the title creates in play
/// (after the menu's hold) is asked for at once, ahead of the queue, and kept when made, so its first draw finds it
/// made instead of waiting on a title thread while it is made, or loading its blob there.
fn first_draw() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("TEMPO_FIRST_DRAW")
            .is_ok_and(|v| matches!(v.trim(), "1" | "on" | "verify"));
        if on {
            tracing::info!(
                "pipelines: creations in play are made at once and kept (TEMPO_FIRST_DRAW=1)"
            );
        }
        on
    })
}

/// bandaid, `TEMPO_WARM=used` (the default, larp-dilih's default rule, `warm --used`; `all` or `off` makes every one): the start makes every
/// compute pipeline and only the graphics pipelines (and quad mask variants) a draw of an earlier run asked for
/// (the `TEMPO_PIPE_PRELOAD` file); the others, listed or created by the title, are made at their first draw. With
/// every listed one queued, a start made some 102,000 pipelines (most read back from their blobs) over its first
/// 40 s on every worker, where some 4,000 are drawn with. `None` when off, or without a preload file (then all, as
/// before).
fn warm_used() -> Option<&'static HashSet<String>> {
    static USED: OnceLock<Option<HashSet<String>>> = OnceLock::new();
    USED.get_or_init(|| {
        if tempo_switch::value_or("TEMPO_WARM", "used").as_deref() != Some("used") {
            return None;
        }
        if super::created::preload_file().is_none() {
            tracing::warn!("pipelines: TEMPO_WARM=used without TEMPO_PIPE_PRELOAD: every listed pipeline made at the start");
            return None;
        }
        let used = super::created::used();
        tracing::info!(
            used = used.len(),
            "pipelines: the start makes compute pipelines and the graphics ones earlier runs drew with; the rest at their \
             first draw (TEMPO_WARM=used)"
        );
        Some(used)
    })
    .as_ref()
}

/// Graphics pipelines not queued at the start ([`warm_used`]).
static WARM_PASSED: AtomicU64 = AtomicU64::new(0);

/// Creations in play made at once ([`first_draw`]).
static FIRST_DRAWN: AtomicU64 = AtomicU64::new(0);

/// Queues every pipeline the list of earlier runs names
/// (`super::created`), on a thread of its own, and starts the progress
/// ([`progress`]). The title creates its first pipelines in its first
/// seconds, before its menu; from then the workers have the whole set, the
/// second batch included, which the title itself creates only when its
/// world loads.
///
/// With each listed pipeline the quad mask variant ([`Pending::quad_of`])
/// if it draws to a target set a variant was drawn with. The title sets a
/// quad sample mask for the fading draws of its G-buffer draw lists, LOD
/// cross-fades and entity alpha, and one title pipeline serves its masked
/// and unmasked draws:
/// which pipelines fade is said only at the draw, but a creation
/// says what it draws to. In one run 382 of the 451 pipelines with a
/// variant drew to the two six-target sets, which 6,924 of the listed
/// creations do.
fn listed() {
    HOLD.store(true, Ordering::Relaxed);
    let spawned = std::thread::Builder::new()
        .name("tempo-pipelines-listed".into())
        .spawn(|| {
            queue_listed();
            LISTED_QUEUED.store(true, Ordering::Relaxed);
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "pipelines: no thread to queue the listed ones");
        LISTED_QUEUED.store(true, Ordering::Relaxed);
    }
    progress();
}

/// Queues every pipeline the list of earlier runs names, with its quad
/// mask variant where [`listed`] says; returns how many were queued.
fn queue_listed() -> u64 {
    let began = Instant::now();
    let list = super::created::list();
    let containers = super::created::containers();
    let with_variant = super::created::quads();
    // bandaid (`TEMPO_PIPE_PRELOAD`): the ones asked for in play before are made now and kept.
    let used = super::created::used();
    let mut preloaded = 0u64;
    let target_sets: HashSet<String> = list
        .iter()
        .filter(|listed| with_variant.contains(&listed.key()))
        .filter_map(|listed| Some(listed.graphics()?.target_set()))
        .collect();
    let [mut queued, mut variants, mut without_shader] = [0u64; 3];
    for listed in &list {
        let shaders: Option<Vec<Arc<Shader>>> = listed
            .shaders
            .iter()
            .map(|(stage, hash)| {
                containers
                    .get(hash)
                    .map(|container| super::shader(stage, container))
            })
            .collect();
        let Some(shaders) = shaders else {
            without_shader += 1;
            continue;
        };
        let graphics = listed.graphics();
        let variant = graphics
            .as_ref()
            .is_some_and(|g| target_sets.contains(&g.target_set()));
        let p = shared(Pending::new(shaders, graphics));
        if used.contains(&p.key)
            && p.asked
                .compare_exchange(u64::MAX, 0, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            preloaded += 1;
        }
        queue(&p);
        queued += 1;
        if variant {
            let q = shared(Pending::quad_of(&p));
            if used.contains(&q.key)
                && q.asked
                    .compare_exchange(u64::MAX, 0, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
            {
                preloaded += 1;
            }
            queue(&q);
            variants += 1;
        }
    }
    tracing::info!(
        listed = list.len(),
        queued,
        quad_mask_variants = variants,
        their_target_sets = target_sets.len(),
        without_a_stored_shader = without_shader,
        preloaded,
        preload_keys = used.len(),
        not_queued_until_drawn = WARM_PASSED.load(Ordering::Relaxed),
        ms = began.elapsed().as_millis() as u64,
        "pipelines: those of the title's creations in earlier runs are queued"
    );
    queued + variants
}

/// Makes every pipeline the list of earlier runs names, as a run's start
/// does while the title's menu shows ([`listed`]), but with no title: the
/// translations and blobs go to the cache, for the next run to read
/// (`tempo precompile`). One whose blob is on disk is not made again. Calls
/// `report(made, of)` about four times a second while they are made, and
/// returns how many were queued once all are made and their blobs written.
pub(crate) fn make_listed(mut report: impl FnMut(u64, u64)) -> u64 {
    // Counted as the progress over the game counts a batch: made since the
    // start, of those and the ones still waiting.
    let before = FINISHED.load(Ordering::Relaxed);
    let queued = queue_listed();
    loop {
        let waiting = WAITING.load(Ordering::Relaxed);
        let made = FINISHED.load(Ordering::Relaxed).saturating_sub(before);
        report(made, made + waiting);
        if waiting == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    super::save_pipeline_cache();
    queued
}

/// Whether [`listed`] has queued all it had.
static LISTED_QUEUED: AtomicBool = AtomicBool::new(false);

/// Whether the title is kept at its menu ([`holding_input`]).
static HOLD: AtomicBool = AtomicBool::new(false);

/// Whether the title gets no input yet: from its first creation of a
/// pipeline until the workers' queue has been empty for [`HOLD_EMPTY`]
/// with the listed pipelines queued. The title's menu shows and its world
/// does not start; the menu's own first batch is created within 4 s of
/// the first creation (58,003 graphics pipelines), far
/// faster than the workers make it, so a queue that long empty has no
/// more coming before a button is pressed. Held once: the pipelines the title creates
/// later (the second batch of a first run, with no list; tens in play)
/// are made beside the title.
pub fn holding_input() -> bool {
    HOLD.load(Ordering::Relaxed)
}

const HOLD_EMPTY: Duration = Duration::from_secs(3);

/// Whether the title stands in [`wait_until_all_made`] (its watchdog is
/// fed meanwhile, [`feeder`]).
static AT_PHASES: AtomicBool = AtomicBool::new(false);

/// Returns when no pipeline is queued or being made: called on the
/// title's thread where the title itself waits for all its pipeline jobs,
/// at the end of the routine that builds its render phases
/// (`frame_render_phases_create`).
/// That routine's constructors create the
/// title's second batch, some 23,500 pipelines, after the start is
/// pressed, and then wait with no limit for the console's compiles; here
/// a creation returns at once, so that wait is over at once and the world
/// started 23 s later with the batch still being made. In a run whose
/// list named the batch ([`listed`]) the queue is empty by then, and this
/// returns at once; in a first run the title stands on its loading screen
/// until the batch is made, the count at the top ([`progress`]).
pub fn wait_until_all_made() {
    let began = Instant::now();
    let waiting = WAITING.load(Ordering::Relaxed);
    feeder();
    AT_PHASES.store(true, Ordering::Relaxed);
    while WAITING.load(Ordering::Relaxed) > 0 {
        std::thread::sleep(Duration::from_millis(50));
    }
    AT_PHASES.store(false, Ordering::Relaxed);
    crate::drivercache::startup_made();
    tracing::info!(
        queued_at_its_start = waiting,
        ms = began.elapsed().as_millis() as u64,
        "pipelines: the title's render phases are built, it was held until every queued pipeline was made"
    );
}

/// Pipelines made of those ever queued (by workers and by title threads).
static FINISHED: AtomicU64 = AtomicU64::new(0);

/// The microseconds title threads spent waiting for pipelines to be made
/// (or making them), over all three waits: in the frame's budget
/// ([`wait`]), past it ([`wait_lasting`]) and until made ([`wait_for`]).
static WAITED_US: AtomicU64 = AtomicU64::new(0);

/// Since the start: pipelines the title created, pipelines made (by
/// workers and by title threads), and the microseconds title threads waited
/// for them ([`WAITED_US`]). Read at each present for the line of a frame
/// that took long (`crate::host`).
pub(crate) fn counts() -> [u64; 3] {
    [
        CREATED[0].load(Ordering::Relaxed) + CREATED[1].load(Ordering::Relaxed),
        FINISHED.load(Ordering::Relaxed),
        WAITED_US.load(Ordering::Relaxed),
    ]
}

/// One left the queue made.
fn finished() {
    FINISHED.fetch_add(1, Ordering::Relaxed);
    if WAITING.fetch_sub(1, Ordering::Relaxed) == 1 {
        say_drained();
    }
}

/// Starts the thread that shows the queue's progress in the top right
/// corner of the picture while pipelines are being made, "made / of" for
/// the batch since the queue was last empty (while the title is held, and
/// later for a batch of [`SHOWN_FROM`] or more), and that ends the hold.
fn progress() {
    /// A batch smaller than this after the hold is not shown: a handful
    /// made in play would flash the bar.
    const SHOWN_FROM: u64 = 10;
    let spawned = std::thread::Builder::new()
        .name("tempo-pipelines-progress".into())
        .spawn(|| {
            // What was finished when the batch began, and since when the queue is empty.
            let mut batch_from = FINISHED.load(Ordering::Relaxed);
            let mut empty_since: Option<Instant> = None;
            let mut shown = false;
            // The metronome beats from the thread's start.
            let from = Instant::now();
            let mut tick = Duration::from_millis(250);
            loop {
                std::thread::sleep(tick);
                tick = Duration::from_millis(250);
                let waiting = WAITING.load(Ordering::Relaxed);
                let made = FINISHED.load(Ordering::Relaxed).saturating_sub(batch_from);
                let of = made + waiting;
                let hold = HOLD.load(Ordering::Relaxed);
                if waiting == 0 {
                    let since = *empty_since.get_or_insert_with(Instant::now);
                    if hold
                        && LISTED_QUEUED.load(Ordering::Relaxed)
                        && since.elapsed() >= HOLD_EMPTY
                    {
                        HOLD.store(false, Ordering::Relaxed);
                        crate::drivercache::startup_made();
                        tracing::info!(
                            made,
                            "pipelines: every queued one is made, the title gets its input"
                        );
                    }
                    if !HOLD.load(Ordering::Relaxed) {
                        batch_from = FINISHED.load(Ordering::Relaxed);
                        if std::mem::take(&mut shown) {
                            crate::overlay::progress::hide();
                        }
                        continue;
                    }
                } else {
                    empty_since = None;
                }
                if hold || of >= SHOWN_FROM {
                    tick = tick.min(crate::overlay::progress::NEEDLE_EVERY);
                    shown = true;
                    crate::overlay::progress::show(made, of, from.elapsed());
                }
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "pipelines: no thread for their progress, the title is not held at its menu");
        HOLD.store(false, Ordering::Relaxed);
    }
}

/// Title pipelines created (with shaders): graphics and mesh, compute.
static CREATED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Waits for `p` while frame `frame` has budget left ([`WAIT_BUDGET`]).
///
/// The frame's budget is one for all threads together: a thread that
/// waits takes what is left of it and gives back what it did not use.
/// Counted only when a wait had ended, the budget was one per thread: each
/// of the title's five recording threads began its first wait of a frame
/// with nothing counted yet and waited the whole half second, 2.5 s of
/// waiting in every frame in which pipelines were being made (several runs:
/// "2504 ms waiting for pipelines" in each such frame).
fn wait(p: &Pending, frame: u64) {
    let _zone = tempo_tracy::zone!("pipeline: wait in the frame's budget");
    // The frame the budget belongs to, and what was waited of it (or is
    // taken by a thread waiting now).
    static SPENT: Mutex<(u64, Duration)> = Mutex::new((u64::MAX, Duration::ZERO));
    let left = {
        let mut spent = SPENT.lock().unwrap_or_else(|e| e.into_inner());
        if spent.0 != frame {
            *spent = (frame, Duration::ZERO);
        }
        let left = WAIT_BUDGET.saturating_sub(spent.1);
        spent.1 += left;
        left
    };
    if left.is_zero() {
        return;
    }
    let started = Instant::now();
    // (A graphics pipeline takes a driver well under the budget mostly;
    // one made here can take longer, and the frame's budget is spent then.)
    if !p.computes() && claim(p) {
        make_here(p);
    } else {
        until_made(p, left);
    }
    WAITED_US.fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
    let waited = started.elapsed().min(left);
    {
        let mut spent = SPENT.lock().unwrap_or_else(|e| e.into_inner());
        // A frame that began meanwhile has its own budget.
        if spent.0 == frame {
            spent.1 = spent.1.saturating_sub(left - waited);
        }
    }
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(
        crate::copystat::C::PipelineWaitUs,
        started.elapsed().as_micros() as u64,
    );
}

/// Where a pipeline stands with the makers.
const NOT_QUEUED: u8 = 0;
/// Listed, or created by the title, and asked for by nothing yet.
const QUEUED: u8 = 1;
/// A draw or dispatch asks for it now ([`ready`]): ahead of the queued.
const REQUESTED: u8 = 2;
const MAKING: u8 = 3;

struct Queue {
    queued: VecDeque<Arc<Pending>>,
    requested: VecDeque<Arc<Pending>>,
}

impl Queue {
    const fn new() -> Self {
        Self {
            queued: VecDeque::new(),
            requested: VecDeque::new(),
        }
    }

    /// Queues a pipeline, or puts a queued one among those asked for.
    /// Returns whether it is new to the queue, or `None` if nothing changed.
    fn push(&mut self, p: &Arc<Pending>, priority: u8) -> Option<bool> {
        let prev = p.queue_state.load(Ordering::Relaxed);
        if prev >= priority {
            return None;
        }
        p.queue_state.store(priority, Ordering::Relaxed);
        if priority == REQUESTED {
            self.requested.push_back(p.clone());
        } else {
            self.queued.push_back(p.clone());
        }
        Some(prev == NOT_QUEUED)
    }

    /// The next pipeline to make, and whether a draw or dispatch asked for it.
    fn pop(&mut self) -> Option<(Arc<Pending>, bool)> {
        // A requested entry can have been claimed by a title thread ([`claim`]).
        let requested = std::iter::from_fn(|| self.requested.pop_front())
            .find(|p| p.queue_state.load(Ordering::Relaxed) == REQUESTED);
        let asked = requested.is_some();
        // A queued entry can have been asked for since, and claimed.
        let p = requested.or_else(|| {
            std::iter::from_fn(|| self.queued.pop_front())
                .find(|p| p.queue_state.load(Ordering::Relaxed) == QUEUED)
        })?;
        p.queue_state.store(MAKING, Ordering::Relaxed);
        Some((p, asked))
    }
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue::new());
static AVAILABLE: Condvar = Condvar::new();

/// Queues `p`, or puts it ahead of the queued for a draw that asks. Queue
/// changes and worker claims happen under the same lock.
fn start(p: &Arc<Pending>, priority: u8) {
    // An ask looks under the lock ([`Queue::push`]): a worker may be about
    // to release the pipeline it is making ([`Pending::make`]).
    if priority != REQUESTED && p.queue_state.load(Ordering::Relaxed) >= priority {
        return;
    }
    if !workers() {
        if p.queue_state.swap(MAKING, Ordering::Relaxed) == NOT_QUEUED {
            p.make();
        }
        return;
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(new) = queue.push(p, priority) {
        if new {
            PEAK.fetch_max(
                WAITING.fetch_add(1, Ordering::Relaxed) + 1,
                Ordering::Relaxed,
            );
        }
        AVAILABLE.notify_one();
    }
}

fn next() -> (Arc<Pending>, bool) {
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(popped) = queue.pop() {
            return popped;
        }
        queue = AVAILABLE.wait(queue).unwrap_or_else(|e| e.into_inner());
    }
}

// ---------------------------------------------------------------- the priority a worker makes a pipeline at
//
// The workers run below the title's threads ([`workers`]). In play that is the wrong way round for a
// pipeline a draw or dispatch asked for: the draw is skipped, or its thread stands in [`wait_for`] or
// [`until_made`], while the worker that makes its pipeline gets a processor only when no thread of normal
// priority wants one (the title, the translating threads and the streaming workers take nine cores'
// worth of a frame here). So:
// - a pipeline taken from the asked line is made at normal priority, outside the start's bulk compile;
// - a thread that waits for a pipeline a worker is making hands that worker its own standing: above
//   normal until the pipeline is made ([`hand_priority`]); a skipped draw hands it normal.
// The worker goes back to its own priority when the pipeline is made. `TEMPO_PIPE_INHERIT=0`: neither.
//
// After vodka v0.7.6 (`crates/larp-gpu/src/pipeline/make.rs`: `boost_pipeline_owner`, `donate_priority`
// and `PipelineOwnerGuard`, its commit 19c68e6 for stalls while driving; GPL-3.0-or-later), written for
// this queue: one table of the workers under one lock in place of its slots with epochs.

const BELOW_NORMAL: i32 = -1;
const NORMAL: i32 = 0;
const ABOVE_NORMAL: i32 = 1;

/// A worker as [`hand_priority`] finds it.
struct WorkerSlot {
    /// The worker's thread (a handle that may set its priority), 0 before it registers.
    thread: isize,
    /// The pipeline it is making (its address), 0 between pipelines.
    making: usize,
    /// The worker's own priority, and the one it runs at now.
    own: i32,
    now: i32,
}

static SLOTS: Mutex<Vec<WorkerSlot>> = Mutex::new(Vec::new());

fn inherits() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("TEMPO_PIPE_INHERIT").map_or(true, |v| v.trim() != "0"))
}

/// The priority a worker whose own is `own` makes a pipeline at: normal at least for one a draw or
/// dispatch asked for, outside the start's bulk compile (where every worker makes what the title waits
/// for, and the compiles beside each other are held by memory, [`wait_for_memory_headroom`]).
fn making_level(own: i32, asked: bool, bulk: bool) -> i32 {
    if asked && !bulk { own.max(NORMAL) } else { own }
}

fn set_priority(thread: isize, level: i32) {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Threading::{SetThreadPriority, THREAD_PRIORITY};
    // SAFETY: a live thread handle of this process that may set its priority.
    let _ = unsafe { SetThreadPriority(HANDLE(thread as *mut _), THREAD_PRIORITY(level)) };
}

/// Registers the calling worker as slot `i`, running at `own`.
fn slot_register(slots: &Mutex<Vec<WorkerSlot>>, i: usize, own: i32) {
    use windows::Win32::System::Threading::{
        GetCurrentThreadId, OpenThread, THREAD_QUERY_INFORMATION, THREAD_SET_INFORMATION,
    };
    // SAFETY: plain calls; the handle is kept for the process's life (workers never end).
    let thread = unsafe {
        OpenThread(
            THREAD_SET_INFORMATION | THREAD_QUERY_INFORMATION,
            false,
            GetCurrentThreadId(),
        )
    }
    .map_or(0, |h| h.0 as isize);
    let mut slots = slots.lock().unwrap_or_else(|e| e.into_inner());
    if slots.len() <= i {
        slots.resize_with(i + 1, || WorkerSlot {
            thread: 0,
            making: 0,
            own: BELOW_NORMAL,
            now: BELOW_NORMAL,
        });
    }
    slots[i] = WorkerSlot {
        thread,
        making: 0,
        own,
        now: own,
    };
}

/// Worker `i`'s own priority is `own` from now on (between pipelines).
fn slot_own(slots: &Mutex<Vec<WorkerSlot>>, i: usize, own: i32) {
    let mut slots = slots.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(slot) = slots.get_mut(i) {
        slot.own = own;
        slot.now = own;
    }
}

/// Worker `i` begins to make `p` at `level` (its own priority or more).
fn slot_begin(slots: &Mutex<Vec<WorkerSlot>>, i: usize, p: &Pending, level: i32) {
    let mut slots = slots.lock().unwrap_or_else(|e| e.into_inner());
    let Some(slot) = slots.get_mut(i) else { return };
    slot.making = std::ptr::from_ref(p) as usize;
    if slot.thread != 0 && level != slot.now {
        set_priority(slot.thread, level);
        slot.now = level;
    }
}

/// Worker `i` has made its pipeline: back to its own priority.
fn slot_end(slots: &Mutex<Vec<WorkerSlot>>, i: usize) {
    let mut slots = slots.lock().unwrap_or_else(|e| e.into_inner());
    let Some(slot) = slots.get_mut(i) else { return };
    slot.making = 0;
    if slot.thread != 0 && slot.now != slot.own {
        set_priority(slot.thread, slot.own);
        slot.now = slot.own;
    }
}

/// The worker that is making `p`, if one is, runs at `level` at least until `p` is made.
fn hand_priority_in(slots: &Mutex<Vec<WorkerSlot>>, p: &Pending, level: i32) {
    let p = std::ptr::from_ref(p) as usize;
    let mut slots = slots.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(slot) = slots.iter_mut().find(|s| s.making == p)
        && slot.thread != 0
        && slot.now < level
    {
        set_priority(slot.thread, level);
        slot.now = level;
    }
}

/// [`hand_priority_in`] for the workers, where `p` is still being made (`TEMPO_PIPE_INHERIT`).
fn hand_priority(p: &Pending, level: i32) {
    if inherits() && p.queue_state.load(Ordering::Relaxed) == MAKING {
        hand_priority_in(&SLOTS, p, level);
    }
}

/// bandaid, `TEMPO_MESH_WARM` (on by default, `off` turns it off): see [`warm_mesh`]. In a heavy scene a frame of 2.9 s
/// and one of 0.8 s were a translating thread inside `DispatchMesh`, in the driver, for a mesh pipeline the title
/// had made in play: the driver compiles a mesh pipeline at its first draw, not at its creation.
fn mesh_warm() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = tempo_switch::flag!("TEMPO_MESH_WARM", on);
        if on {
            tracing::info!("pipelines: mesh pipelines made in play are drawn with once on the worker that made them (TEMPO_MESH_WARM=1)");
        }
        on
    })
}

thread_local! {
    /// This is a pipeline worker.
    static WORKER_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The worker's list for [`warm_mesh`] and its allocator's lease.
    static WARM_LIST: std::cell::RefCell<Option<(crate::allocators::Lease, windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList)>> =
        const { std::cell::RefCell::new(None) };
}

/// Mesh pipelines warmed, and their ms.
static WARMED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Records a mesh dispatch with `p` into this worker's own list, which is closed and never run (`TEMPO_MESH_WARM`).
fn warm_mesh(p: &HostPipeline) {
    use windows::core::Interface;
    let Some(host) = crate::host::host() else {
        return;
    };
    let began = Instant::now();
    WARM_LIST.with_borrow_mut(|slot| {
        let opened = match slot.take() {
            Some((lease, list)) => {
                drop(lease);
                crate::allocators::open(crate::allocators::DIRECT, &list).map(|lease| (lease, list))
            }
            None => crate::allocators::create(crate::allocators::DIRECT, &host.device),
        };
        let Ok((lease, list)) = opened else { return };
        // SAFETY: an open list of ours that is closed below and never executed; live objects.
        // This is the pipeline's first bind, so it takes the same turn as a title list's
        // (`super::host::FirstBind`).
        unsafe {
            list.SetGraphicsRootSignature(&p.root);
            p.first_bind
                .run(p.pso.as_raw() as usize, || list.SetPipelineState(&p.pso));
            if let Ok(l6) =
                list.cast::<windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList6>()
            {
                l6.DispatchMesh(1, 1, 1);
            }
            let _ = list.Close();
        }
        lease.closed();
        *slot = Some((lease, list));
    });
    WARMED[0].fetch_add(1, Ordering::Relaxed);
    WARMED[1].fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
    let n = WARMED[0].load(Ordering::Relaxed);
    if n <= 16 || n.is_power_of_two() {
        tracing::info!(
            warmed = n,
            ms_so_far = WARMED[1].load(Ordering::Relaxed) / 1000,
            this_ms = began.elapsed().as_millis() as u64,
            "pipelines: a mesh pipeline made in play drawn with once on its worker (TEMPO_MESH_WARM=1)"
        );
    }
}

/// How many workers make pipelines: three quarters of the logical
/// processors, 2 to 24. A worker is busy for the whole of a compile (the
/// driver's compiler runs on the calling thread), and the whole set is
/// made while the title stands at its menu ([`holding_input`]), where it
/// has little to do itself. On a 32-thread PC (16 cores) the
/// driver's compiles run side by side, at a cost each: the 176 compute
/// pipelines over 0.2 s that one run made one or two at a time took 344 s
/// there, 427 s with eight in flight (1.24 times as long each)
/// and 710 s with 24 (an offline warm of that time on an empty cache, our
/// translation on the same threads, 2.06 times): 8 / 1.24 = 6.5 and
/// 24 / 2.06 = 11.7 compiles' worth at once. Offline, 32 threads made the
/// 83,579 listed pipelines anew in 253 s.
///
/// On an AMD card before RDNA 4 the rule's count is held at
/// [`AMD_BEFORE_RDNA4_WORKERS`]; a count asked for is taken as it is.
fn worker_count() -> usize {
    let logical = std::thread::available_parallelism().map_or(4, |n| n.get());
    // bandaid (`TEMPO_THREADS_AUTO=1`; larp-dilih 1.1 `cpus.rs`): the same rule over the process's own processors.
    let auto = || {
        if crate::cpus::auto() {
            crate::cpus::threads(crate::cpus::Pool::Pipelines)
        } else {
            (logical * 3 / 4).clamp(2, 24)
        }
    };
    // `TEMPO_PRELOAD_THREADS` (or `TEMPO_PRELOAD_CPU`; larp-dilih 1.2.3 `worker_count`): a count, or low / medium /
    // high / max of the processors, for more compiles side by side on a cold cache; unset or unread: the rule above.
    let asked = std::env::var("TEMPO_PRELOAD_THREADS")
        .or_else(|_| std::env::var("TEMPO_PRELOAD_CPU"))
        .ok();
    let held = crate::vendor::amd_before_rdna4();
    let workers = preload_threads(asked.as_deref(), logical)
        .unwrap_or_else(|| held_at(auto(), held.then_some(AMD_BEFORE_RDNA4_WORKERS)));
    tracing::info!(
        workers,
        asked = asked.as_deref().unwrap_or(""),
        amd_before_rdna4 = held,
        "host pipeline workers: started"
    );
    workers
}

/// The most workers the rule gives on an AMD card before RDNA 4 (the RX 6000
/// and 7000 series; `crate::vendor::amd_before_rdna4`): each is a compile in
/// the driver at once, and funk-larp reports that driver's compiler
/// (`amdxc64.dll`) crashing with several side by side on an RX 6800 XT and
/// an RX 7800 XT, for which it lowered its own limit from eight to four. Not
/// seen here: this PC's card is NVIDIA's.
/// From funk-larp v1.8.0 (its 91adcd8, `WIN_AMD_NON_RDNA4_CAP` in
/// `crates/larp-gpu/src/pipeline/make.rs`; the limit of eight before it
/// after san-amd, as it says).
const AMD_BEFORE_RDNA4_WORKERS: usize = 4;

/// `workers`, or `most` where there is a limit and it is less.
fn held_at(workers: usize, most: Option<usize>) -> usize {
    most.map_or(workers, |most| workers.min(most))
}

#[cfg(test)]
#[test]
fn the_rules_workers_are_held_only_where_there_is_a_limit() {
    assert_eq!(held_at(24, None), 24);
    assert_eq!(held_at(24, Some(AMD_BEFORE_RDNA4_WORKERS)), 4);
    assert_eq!(held_at(2, Some(AMD_BEFORE_RDNA4_WORKERS)), 2);
}

/// The workers `TEMPO_PRELOAD_THREADS` asks for on a host of `logical` processors, or `None` (unset or unread).
fn preload_threads(asked: Option<&str>, logical: usize) -> Option<usize> {
    match asked?.trim().to_ascii_lowercase().as_str() {
        "low" => Some((logical / 4).max(1)),
        "medium" | "med" => Some((logical / 2).max(2)),
        "high" => Some((logical * 3 / 4).clamp(2, 24)),
        "max" | "full" => Some(logical.clamp(2, 32)),
        n => n.parse::<usize>().ok().map(|v| v.clamp(1, 32)),
    }
}

#[cfg(test)]
#[test]
fn preload_threads_reads_words_and_counts() {
    assert_eq!(preload_threads(None, 16), None);
    assert_eq!(preload_threads(Some("max"), 16), Some(16));
    assert_eq!(preload_threads(Some(" High "), 16), Some(12));
    assert_eq!(preload_threads(Some("medium"), 16), Some(8));
    assert_eq!(preload_threads(Some("low"), 16), Some(4));
    assert_eq!(preload_threads(Some("20"), 16), Some(20));
    assert_eq!(preload_threads(Some("99"), 16), Some(32));
    assert_eq!(preload_threads(Some("junk"), 16), None);
    assert_eq!(preload_threads(Some("max"), 64), Some(32));
}

/// The PC's memory left in bytes: what Windows can still commit, and physical memory free.
fn memory_headroom() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: plain data the call fills in.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: a sized structure.
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some((m.ullAvailPageFile, m.ullAvailPhys))
}

/// The memory left under which the bulk compile goes on with [`THROTTLED_WORKERS`] only.
const MEMORY_LOW_BYTES: u64 = 2 << 30;
/// The workers that keep compiling while memory is low.
const THROTTLED_WORKERS: usize = 2;

/// Whether the bulk compile of a start is on: the menu's hold, or the wait at the phases.
fn bulk_building() -> bool {
    HOLD.load(Ordering::Relaxed) || AT_PHASES.load(Ordering::Relaxed)
}

/// From vodka (skuza-oss/vodka 5120b1b and 901ec6c, GPL-3.0-or-later): during the bulk compile
/// of a start, the workers past the first two wait while Windows has under 2 GiB left to commit
/// or under 2 GiB of physical memory free, until both are back over 3 GiB or the bulk compile
/// ends. The driver's compiles take 400 to 600 MB each, and on a PC of many processors they ran
/// the commit out or sent it to the page file. Called before a worker takes a pipeline, so no
/// pipeline taken waits.
fn wait_for_memory_headroom(worker: usize) {
    const RESUME_BYTES: u64 = 3 << 30;
    const SAMPLE_STRIDE: u64 = 8;

    static CHECKS: AtomicU64 = AtomicU64::new(0);
    static THROTTLED: AtomicBool = AtomicBool::new(false);
    static WARNED: AtomicBool = AtomicBool::new(false);

    if worker < THROTTLED_WORKERS {
        return;
    }
    let already = THROTTLED.load(Ordering::Relaxed);
    if !already
        && !CHECKS
            .fetch_add(1, Ordering::Relaxed)
            .is_multiple_of(SAMPLE_STRIDE)
    {
        return;
    }
    let Some((mut commit, mut phys)) = memory_headroom() else {
        return;
    };
    if !already && commit >= MEMORY_LOW_BYTES && phys >= MEMORY_LOW_BYTES {
        return;
    }
    THROTTLED.store(true, Ordering::Relaxed);
    if !WARNED.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            avail_commit_mb = commit >> 20,
            avail_phys_mb = phys >> 20,
            "host pipeline workers: little memory left; the bulk compile goes on with 2 workers until it is back"
        );
    }
    while (commit < RESUME_BYTES || phys < RESUME_BYTES) && bulk_building() {
        std::thread::sleep(Duration::from_millis(100));
        match memory_headroom() {
            Some((c, p)) => {
                commit = c;
                phys = p;
            }
            None => break,
        }
    }
    THROTTLED.store(false, Ordering::Relaxed);
}

/// Starts the workers ([`worker_count`]) on first use.
fn workers() -> bool {
    static RUNNING: OnceLock<bool> = OnceLock::new();
    *RUNNING.get_or_init(|| {
        let mut running = false;
        let workers = worker_count();
        for i in 0..workers {
            let spawned = std::thread::Builder::new()
                .name(format!("tempo-pipelines-{i}"))
                .spawn(move || {
                    // Below the title's own threads (loading, recording).
                    // SAFETY: a plain call on our own thread.
                    unsafe {
                        use windows::Win32::System::Threading::*;
                        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                        // (bandaid: not `TEMPO_YIELD`'s: at the menu's hold these threads are what the title waits
                        // for; yielded, the world came 35-50 s later.)
                    }
                    // bandaid (`TEMPO_YIELD_PIPES=1`, off by default): once the menu's hold is over, the worker also
                    // prefers the host's lowest efficiency class (`crate::front::background_thread`): in play its
                    // makings (warming, late pipelines) leave the title's processors alone; at the hold, where the
                    // title waits for it, it is as before.
                    let yield_pipes = tempo_switch::flag!("TEMPO_YIELD_PIPES");
                    // bandaid (`TEMPO_PIPE_PRIO=normal`, off by default): once the menu's hold is over a
                    // worker runs at normal priority: in play a pipeline it makes is one a draw waits for (one
                    // new pipeline held a frame 2.9 s).
                    let normal_in_play =
                        std::env::var("TEMPO_PIPE_PRIO").is_ok_and(|v| v.trim() == "normal");
                    let mut yielded = false;
                    let mut raised = false;
                    WORKER_THREAD.set(true);
                    let inherits = inherits();
                    if inherits {
                        slot_register(&SLOTS, i, BELOW_NORMAL);
                    }
                    loop {
                        if bulk_building() {
                            wait_for_memory_headroom(i);
                        }
                        let asked = Instant::now();
                        let (p, asked_for) = next();
                        if yield_pipes && !yielded && !HOLD.load(Ordering::Relaxed) {
                            yielded = true;
                            crate::front::background_thread_anyway();
                        }
                        if normal_in_play
                            && !raised
                            && !HOLD.load(Ordering::Relaxed)
                            && LISTED_QUEUED.load(Ordering::Relaxed)
                        {
                            raised = true;
                            // SAFETY: a plain call on our own thread.
                            unsafe {
                                use windows::Win32::System::Threading::*;
                                let _ =
                                    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL);
                            }
                            if inherits {
                                slot_own(&SLOTS, i, NORMAL);
                            }
                        }
                        let began = Instant::now();
                        BUSY.fetch_add(1, Ordering::Relaxed);
                        if inherits {
                            let own = if raised { NORMAL } else { BELOW_NORMAL };
                            let level = making_level(own, asked_for, bulk_building());
                            slot_begin(&SLOTS, i, &p, level);
                        }
                        p.make();
                        if inherits {
                            slot_end(&SLOTS, i);
                        }
                        BUSY.fetch_sub(1, Ordering::Relaxed);
                        let ns = |d: Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
                        WORKER_NS[0].fetch_add(ns(began - asked), Ordering::Relaxed);
                        WORKER_NS[1].fetch_add(ns(began.elapsed()), Ordering::Relaxed);
                        finished();
                    }
                });
            if let Err(e) = spawned {
                tracing::warn!(error = %e, "host pipeline workers: one not started");
            } else {
                WORKERS.fetch_add(1, Ordering::Relaxed);
                running = true;
            }
        }
        running
    })
}

/// The workers' time since the start, in ns: waiting for a pipeline to
/// make, and making them (of which the translations' and the host's are
/// `TRANSLATION_NS` and the blobs' counts). Read by [`say_drained`].
static WORKER_NS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The most pipelines waiting at once since the workers last ran out.
static PEAK: AtomicU64 = AtomicU64::new(0);

/// The workers ran out of work: the "host pipelines: all made" line, after
/// a batch of 10 or more.
fn say_drained() {
    use super::blobs::{LOADED, MADE};
    if PEAK.swap(0, Ordering::Relaxed) >= 10 {
        tracing::debug!(
            made = MADE.load(Ordering::Relaxed),
            loaded = LOADED.load(Ordering::Relaxed),
            made_by_title_threads = MADE_HERE.load(Ordering::Relaxed),
            kept_for_draws = KEPT_FOR_DRAWS.load(Ordering::Relaxed),
            kept_compute = KEPT_COMPUTE.load(Ordering::Relaxed),
            released_unasked = RELEASED.load(Ordering::Relaxed),
            not_made_blob_on_disk = super::blobs::PASSED_OVER.load(Ordering::Relaxed),
            lasting_waits_kept = KEPT[0].load(Ordering::Relaxed),
            lasting_waits_lost = KEPT[1].load(Ordering::Relaxed),
            lasting_wait_ms = KEPT_MS.load(Ordering::Relaxed),
            created_graphics = CREATED[0].load(Ordering::Relaxed),
            created_compute = CREATED[1].load(Ordering::Relaxed),
            short_wait_episodes = SHORT[0].load(Ordering::Relaxed),
            short_wait_episode_ms = SHORT[1].load(Ordering::Relaxed),
            watchdog_feeds = FEEDS.load(Ordering::Relaxed),
            resident_gb = format_args!("{:.1}", crate::host::private_resident() as f64 / 1e9),
            workers_waiting_s = WORKER_NS[0].load(Ordering::Relaxed) / 1_000_000_000,
            workers_making_s = WORKER_NS[1].load(Ordering::Relaxed) / 1_000_000_000,
            translating_s = super::TRANSLATION_NS[0].load(Ordering::Relaxed) / 1_000_000_000,
            waiting_for_translations_s =
                super::TRANSLATION_NS[1].load(Ordering::Relaxed) / 1_000_000_000,
            "host pipelines: all made"
        );
    }
}

/// Whether the host refused `p` for good (no host pipeline will be made).
pub(crate) fn refused(p: &Pending) -> bool {
    matches!(p.made.get(), Some(None))
}

#[cfg(test)]
mod priority_tests {
    use super::*;

    /// From Clancy 88df448: shadow programs are found by the title's name in the container.
    #[test]
    fn shadow_programs_are_found_by_the_titles_name() {
        assert!(shadow_named(
            b"\0\x07MS_VS_CascadeShadows_draw_0123456789abcdef_Wrapped\0rest"
        ));
        assert!(shadow_named(b"PS_LocalShadowTiles_0123_Wrapped"));
        assert!(!shadow_named(b"\0PS_DeferredLighting_0123_Wrapped\0Shadow"));
        assert!(!shadow_named(b"no name here: Shadow"));
    }

    #[test]
    fn a_pipeline_asked_for_in_play_is_made_at_normal_priority_at_least() {
        // (own, asked, bulk) -> level
        assert_eq!(making_level(BELOW_NORMAL, false, false), BELOW_NORMAL);
        assert_eq!(making_level(BELOW_NORMAL, true, false), NORMAL);
        assert_eq!(making_level(BELOW_NORMAL, true, true), BELOW_NORMAL);
        assert_eq!(making_level(BELOW_NORMAL, false, true), BELOW_NORMAL);
        assert_eq!(making_level(NORMAL, true, false), NORMAL);
        assert_eq!(making_level(NORMAL, false, false), NORMAL);
    }

    /// A worker is raised only while it makes the pipeline someone waits for, by that pipeline alone,
    /// never lowered by a hand-over, and is back at its own priority when the pipeline is made.
    #[test]
    fn a_waiter_hands_its_standing_to_the_worker_that_makes_its_pipeline() {
        use windows::Win32::System::Threading::{
            GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        std::thread::spawn(|| {
            // SAFETY: a plain query of this thread.
            let priority = || unsafe { GetThreadPriority(GetCurrentThread()) };
            // As a worker starts: below normal.
            // SAFETY: a plain call on this thread.
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) }.unwrap();
            let slots = Mutex::new(Vec::new());
            let hand = |p: &Pending, level| {
                std::thread::scope(|s| {
                    s.spawn(|| hand_priority_in(&slots, p, level))
                        .join()
                        .unwrap();
                });
            };
            let mine = Pending::new(Vec::new(), None);
            let other = Pending::new(Vec::new(), None);
            slot_register(&slots, 1, BELOW_NORMAL);
            // Between pipelines nothing is handed over.
            hand(&mine, ABOVE_NORMAL);
            assert_eq!(slots.lock().unwrap()[1].now, BELOW_NORMAL);

            slot_begin(&slots, 1, &mine, BELOW_NORMAL);
            assert_eq!(priority(), BELOW_NORMAL);
            hand(&other, ABOVE_NORMAL);
            assert_eq!(priority(), BELOW_NORMAL);
            hand(&mine, NORMAL);
            assert_eq!(priority(), NORMAL);
            hand(&mine, ABOVE_NORMAL);
            assert_eq!(priority(), ABOVE_NORMAL);
            hand(&mine, NORMAL);
            assert_eq!(priority(), ABOVE_NORMAL);
            slot_end(&slots, 1);
            assert_eq!(priority(), BELOW_NORMAL);
            hand(&mine, ABOVE_NORMAL);
            assert_eq!(priority(), BELOW_NORMAL);

            // One asked for in play: normal while it is made, the worker's own after.
            slot_begin(&slots, 1, &mine, making_level(BELOW_NORMAL, true, false));
            assert_eq!(priority(), NORMAL);
            slot_end(&slots, 1);
            assert_eq!(priority(), BELOW_NORMAL);

            // A worker whose own priority is normal stays there.
            slot_own(&slots, 1, NORMAL);
            slot_begin(&slots, 1, &mine, making_level(NORMAL, false, false));
            hand(&mine, ABOVE_NORMAL);
            slot_end(&slots, 1);
            assert_eq!(slots.lock().unwrap()[1].now, NORMAL);
        })
        .join()
        .unwrap();
    }
}
