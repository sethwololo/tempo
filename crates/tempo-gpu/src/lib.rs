//! D3D12.X on host D3D12.
//!
//! D3D12.X records commands from code inlined into the title, which writes
//! packets into the command list while its put pointer is below a limit and
//! calls the list's method otherwise. Our lists keep the limits at zero, so
//! every command arrives here as a call, to be run on host D3D12. The
//! title's GPU addresses are CPU addresses (console memory is unified).
//!
//! [`device`] is the device object titles create, [`dxgi`] its adapter side,
//! [`resource`] heaps and resources, [`fence`] fences, [`queue`] command
//! queues, [`list`] command allocators and lists, [`descriptor`]
//! descriptor heaps, [`root`] root signatures, [`query`] query heaps,
//! [`signature`] command signatures, [`pipeline`] pipeline states,
//! [`frame`] frame pacing, [`object`] what all console graphics objects
//! share, [`console`] which console model the title sees. The host side,
//! the host device, its queues and the swap chain the title's frames are
//! presented to, is `host`; [`overlay`] draws the layer's panels over them.

#[cfg(feature = "aftermath")]
mod aftermath;
mod ahead;
mod allocators;
mod behind;
mod defer;
pub mod framewaits;
mod front;
mod noteprobe;
mod parwaits;
mod submitzones;
mod tparts;
pub use front::{
    DEMAND_RAISED, background_section, background_thread, demand_on, smt_title_place,
    throughput_thread, waited_thread,
};
mod askwhy;
mod barriers;
mod bufahead;
mod byteviews;
pub mod cardmem;
mod copyslab;
mod heapahead;
mod heapcopies;
mod heaps;
mod hlsl;
mod hostmem;
mod hoststall;
mod made;
mod pix;
mod sparse;
mod texheap;
// bandaid (`TEMPO_THREADS_AUTO=1`): pool sizes from the host's topology, from larp-dilih 1.1 (DropItLikeItsHot's `cpu_budget`).
pub mod cpus;
mod poolheap;
// bandaid (`TEMPO_DRIVER_CACHE_TRIM`): NVIDIA's mapped shader cache out of our working set, from larp-dilih 1.1.
mod drivercache;
pub mod heapfeed;
// bandaid: the fed heap's copies read from title memory in place (`TEMPO_INPLACE`, on by default).
pub mod benchmark;
mod bufobj;
pub mod bvh;
pub mod camera;
pub mod capture;
pub mod cardzones;
pub mod check;
pub mod console;
#[cfg(feature = "diagnostics")]
mod constcheck;
pub mod copyback;
#[cfg(feature = "diagnostics")]
mod copystat;
/// The diagnostics build's counting allocator, for the binary to wrap its
/// own in.
#[cfg(feature = "diagnostics")]
pub use copystat::Counting;
/// `TEMPO_CULL_FIRST` (on): the title's culling chain is never skipped (larp-dilih 1.2.3, from DILIH).
pub(crate) mod cullfirst;
pub mod descriptor;
pub mod device;
pub mod directstorage;
pub mod dlss;
mod draw;
pub mod dxgi;
pub mod fence;
pub mod ffx;
mod fillclose;
mod fillwords;
mod finals;
mod formatviews;
pub mod frame;
pub mod framegen;
mod fsr;
mod fsrfg;
mod gbuffer;
mod halves;
pub mod hdr;
mod host;
mod hotcount;
pub mod hud_layout;
pub mod indirect;
pub mod inplace;
pub mod list;
#[cfg(feature = "diagnostics")]
mod loopreport;
mod memory;
pub mod memprobe;
/// Streamed mip levels on the card, under handles (in the title's memory's place).
pub mod mips;
pub mod native;
#[cfg(feature = "diagnostics")]
mod nullviews;
/// `TEMPO_CVV=1`: card memory the CPU maps through NVAPI where Windows offers no GPU upload heaps (larp-dilih 1.2.3, by feng).
pub mod nvapi;
pub mod nvprofile;
pub mod object;
mod output_mode;
pub mod overlay;
mod own;
mod own_shaders;
pub mod pager;
pub mod paired;
/// What ends the host's render passes, counted.
#[cfg(feature = "diagnostics")]
mod passes;
#[cfg(feature = "diagnostics")]
pub mod passrec;
#[cfg(feature = "diagnostics")]
mod pickwatch;
pub mod pieces;
pub mod pipeline;
pub mod planes;
mod postfx;
mod primitive;
pub mod query;
pub mod queue;
mod queues;
pub mod reflex;
pub mod regions;
mod residency;
pub mod resource;
pub mod root;
pub mod rootsize;
mod rrdecode;
mod rrglass;
mod rrhit;
mod rroutliers;
pub mod rrsignal;
mod rt;
mod safecopy;
mod sampler;
pub mod shader_cache;
pub mod shader_replace;
mod shadow;
pub mod sharpen;
/// Diagnostics: what each host descriptor shows, and those that show a destroyed object.
mod shows;
pub mod signature;
#[cfg(feature = "diagnostics")]
mod skinstat;
/// The title's freed view slots, held back from its pool while lists in flight can name them.
pub mod slotfree;
mod staging;
/// Diagnostics: the slots a material's texture-index table names, by what each names.
#[cfg(feature = "diagnostics")]
pub mod tableslots;
pub mod texevents;
#[cfg(feature = "diagnostics")]
mod texlevels;
mod texture;
pub mod texture_packs;
mod titleviews;
pub mod tonemap;
pub(crate) mod xefg;
mod xess;
// Frame generation from larp-dilih 1.2.3 (GPL-3.0-or-later): MVFG, the layer's own from the title's motion
// vectors; the title's picture without its interface; the card's maker for what only NVIDIA's cards have.
pub(crate) mod hudless;
mod mvfg;
mod stall;
mod start_screen;
pub mod streamed;
pub mod streamline;
pub mod tablefill;
pub mod upscale;
pub mod vendor;
mod vmcalls;
mod watch;
pub mod wcdemand;
pub mod wcheap;
#[cfg(feature = "diagnostics")]
mod writers;

pub use host::{
    alt_enter, ask_vsync, dress_window, each_second, on_defer_workers, on_every_report, on_failure,
    on_frame_thread, on_report, on_window_input, window_input,
};
pub use hostmem::title_wc_heap;
pub use output_mode::{moved_from, set_present_size};
pub use parwaits::{
    WAIT_EXEC_XLATE, WAIT_STORAGE, extra as par_extra, thread_role, wait_by_thread,
};
pub use titleviews::title_memory_view;
/// For the runtime's changes of mapping (`tempo-hle` xmem): `f`, a call
/// that maps (`unmap` false) or takes away (true) a view of title memory,
/// timed with our own memory-map calls in diagnostics builds.
pub fn mapping_call<T>(unmap: bool, f: impl FnOnce() -> T) -> T {
    let _zone = if unmap {
        tempo_tracy::zone!("title memory: unmap a view")
    } else {
        tempo_tracy::zone!("title memory: map a view")
    };
    vmcalls::timed(f, |_| {
        if unmap {
            vmcalls::Vm::Unmap
        } else {
            vmcalls::Vm::Map
        }
    })
}
/// The runtime's memory-map calls other than mapping a view into a
/// placeholder and taking one away ([`mapping_call`]).
#[derive(Clone, Copy)]
pub enum MappingCall {
    /// Splitting a placeholder around a range before mapping a view there,
    /// or joining the placeholders a range lies over.
    Split,
}
/// For the runtime's other memory-map calls: `f`, a call of kind `kind`,
/// timed with our own memory-map calls in diagnostics builds; `ok` says
/// whether it did what it was asked (a split that failed is counted apart).
pub fn mapping_call_of<T>(
    kind: MappingCall,
    f: impl FnOnce() -> T,
    ok: impl FnOnce(&T) -> bool,
) -> T {
    let _zone = match kind {
        MappingCall::Split => tempo_tracy::zone!("title memory: split a placeholder"),
    };
    vmcalls::timed(f, |r| match kind {
        MappingCall::Split if ok(r) => vmcalls::Vm::Split,
        MappingCall::Split => vmcalls::Vm::SplitFailed,
    })
}
/// Diagnostics, for the runtime's changes of mapping: counts `n` under
/// `what` (0 scattered mappings, 1 their pages, 2 their runs of addresses
/// that follow one another, 3 pages mapped where they are shown already,
/// 4 placeholder splits not made as the range was known to be one
/// placeholder, 5 of those mappings failing all the same).
pub fn mapping_note(what: usize, n: u64) {
    #[cfg(feature = "diagnostics")]
    vmcalls::mapping_note(what, n);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (what, n);
}
/// Where a change of title memory's mapping comes from ([`mapping_change`]).
#[derive(Clone, Copy)]
pub enum MappingOrigin {
    /// `XMemMapPhysicalPages` called by `XMemMapPhysicalPagesScatter`, page
    /// by page.
    Scatter,
    /// `XMemMapPhysicalPages` called by the title, returning to `at`; the
    /// title's image is at `image` (0 unknown).
    Title { at: usize, image: usize },
}
/// Diagnostics: one change of title memory's mapping from `origin`, mapping
/// (`map`) or clearing `pages` pages.
pub fn mapping_change(origin: MappingOrigin, map: bool, pages: u64) {
    #[cfg(feature = "diagnostics")]
    vmcalls::mapping_change(origin, map, pages);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (origin, map, pages);
}
pub use watch::{
    ViewShort, kernel_write_begins, kernel_wrote, title_memory_reading, title_memory_remapped,
    title_memory_remapping, title_memory_view_again, title_memory_view_call, title_memory_view_cut,
    title_memory_view_short,
};

/// bandaid: frames since its lines were last written (`crate::host`).
pub(crate) static PAR_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// bandaid (test runs only): draws a frame in the last frame line's stretch, for the input
/// script's `TEMPO_PAR_INPUT_UNTIL_DRAWS` (after tempo-rec's helper of the same kind).
pub static PAR_DRAWS_A_FRAME: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// bandaid: a storage request of `bytes` destination bytes finished (counted per frame with `TEMPO_PAR_WAITS=1`).
pub fn par_storage(bytes: u64) {
    parwaits::storage(bytes);
}

/// bandaid: the input script did `n` steps (1000: the world reached) in this frame (`TEMPO_PAR_WAITS=1`).
pub fn par_input(n: u64) {
    parwaits::input(n);
}

/// A switch that is on unless set to `0` (larp-dilih 1.2.3's defaults-on switches).
pub(crate) fn switch_on(name: &str) -> bool {
    std::env::var(name).map_or(true, |v| v.trim() != "0")
}
