//! NVIDIA DLSS, AMD FSR or Intel XeSS in place of the title's FidelityFX
//! upscaler, when the player picks one: the default is the title's own, and
//! `TEMPO_UPSCALER=off` keeps it for the run, at the render scale asked for
//! ([`ask_own_scale`]).
//!
//! The title calls FidelityFX through four imports of
//! `amd_fidelityfx_loader_xbox.dll`; `apps/tempo` puts [`create_context`],
//! [`destroy_context`], [`query`] and [`dispatch`] in their slots, so the
//! console's FidelityFX code never runs. The descriptions are FidelityFX's
//! public API (`ffx_api.h`, `ffx_upscale.h`). They are read here, once, for
//! every upscaler: what differs between them is a [`Runtime`] each
//! ([`crate::dlss`], [`crate::fsr`], [`crate::xess`]), which makes a
//! [`Context`] for a context of the title's and records a [`Frame`] into the
//! title's host list where its dispatch stands. The title picks the
//! FidelityFX path only on a Series S; `apps/tempo` detours its pick, after
//! [`Upscaler::prepare`] said one of the three is ready.
//!
//! Which upscaler answers, and at what part of the output size the title
//! renders for it, is asked for at any time ([`ask_upscaler`],
//! [`ask_scale`]: the layer's settings) and taken up
//! where the title takes up its own
//! settings: at its start and at its frame reset, which makes the
//! render-size targets, the upscaler and its context again from sizes it
//! asks for anew: every reset
//! destroys the title's FidelityFX context and makes it again (its callback
//! 18, "FidelityFX upscaler (FSR)"), so a change between two of ours is
//! a context of the other kind. The reset's
//! callback that sets those sizes is detoured ([`resetting`]) and what is
//! asked is taken there, so every size the reset reads is the new one and
//! none read before it is; outside a reset the title is answered as it was
//! at the last. A change asks the title for the reset by the request its
//! own settings raise, on the title's render thread as it begins a frame
//! ([`render_frame_begins`]). The thread matters: the render thread tests
//! the request twice at a frame's end, before and after it lets the update
//! thread go on. A reset found at the first test runs while the update
//! thread waits; one found only at the second runs while the update thread
//! builds the next frame, which is then recorded with pointers the reset
//! freed (the cascade shadows' shader instance, for one). Raised on the
//! render thread at its frame's begin, the request is there at the first test.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use tempo_core::vendor::Lack;
use tempo_theme::text::trf;
use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::draw::State;
use crate::host::HostList;
use crate::object::This;

/// A vendor's runtime that upscales in the title's place.
pub(crate) trait Runtime: Sync {
    /// Its name, as the player reads it.
    fn name(&self) -> &'static str;

    /// Makes it ready, once. Ok: the line to print; Err: why it is not used.
    fn prepare(&self) -> Result<String, String>;

    /// It can answer in this run.
    fn ready(&self) -> bool;

    /// Why it cannot, asked as it was found so.
    fn lack(&self) -> Lack;

    /// The version that answers, where it says one.
    fn version(&self) -> Option<String> {
        None
    }

    /// For the settings menu, while it is the one that answers: what runs.
    fn status(&self) -> String {
        in_use(&match self.version() {
            Some(version) => format!("{} {version}", self.name()),
            None => self.name().to_owned(),
        })
    }

    /// The part of the output to render at in place of `size`, where it refuses
    /// that size for an output of `output`; `None` where it takes it.
    fn scale_instead(&self, _size: (i32, i32), _output: (i32, i32)) -> Option<f64> {
        None
    }

    /// Its side of a context of the title's, and FidelityFX's result for it. A
    /// context is given whatever the result: one the runtime refused records
    /// nothing.
    fn create(&self, asked: &Asked) -> (Box<dyn Context>, u32);
}

/// A runtime's side of a context the title made.
pub(crate) trait Context: Send + Sync {
    /// The runtime's own answer to a query of the title's; `None` for ours
    /// ([`query`]).
    fn query(&self, _desc: *mut u8) -> Option<u32> {
        None
    }

    /// Records `frame` into the title's host list where its dispatch stands,
    /// and leaves the list's state as a foreign call's
    /// ([`State::after_foreign`]). Ok: the output is written; Err: counted and
    /// said by the runtime, and the output keeps what it had.
    fn record(&self, list: &HostList, state: &mut State, frame: &Frame) -> Result<(), ()>;
}

/// What the title asks a context for.
pub(crate) struct Asked {
    /// The title's `ffxCreateContextDescUpscale`.
    pub desc: *const u8,
    /// Its `FFX_UPSCALE_ENABLE_*` flags.
    pub flags: u32,
    pub max_render: [u32; 2],
    pub max_upscale: [u32; 2],
}

/// What a dispatch of the title's asks.
pub(crate) struct Frame {
    /// The title's `ffxDispatchDescUpscale`.
    pub desc: *const u8,
    pub color: This,
    pub depth: This,
    pub vectors: This,
    pub exposure: This,
    /// Its reactive mask and the FidelityFX state it is in.
    pub reactive: This,
    pub reactive_state: u32,
    pub output: This,
    /// In render pixels, as FidelityFX has it.
    pub jitter: [f32; 2],
    pub vectors_scale: [f32; 2],
    pub render: [u32; 2],
    pub upscale: [u32; 2],
    pub frame_ms: f32,
    pub pre_exposure: f32,
    pub reset: bool,
    /// The two plane distances (the title swaps them when its depth is
    /// inverted) and the vertical field of view, radians.
    pub planes: [f32; 2],
    pub fov: f32,
    /// The dispatch's own FidelityFX flags.
    pub flags: u32,
}

/// The ways the title's picture is made the output's size, by the settings'
/// numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Upscaler {
    /// The title's own (TAA2).
    Own = 0,
    Dlss = 1,
    Fsr = 2,
    /// DLSS Ray Reconstruction in Super Resolution's place ([`ask_rr`]).
    RayReconstruction = 3,
    Xess = 4,
}

impl Upscaler {
    /// Every one of the layer's that is readied by itself (Ray Reconstruction
    /// comes with DLSS).
    pub const OURS: [Upscaler; 3] = [Upscaler::Dlss, Upscaler::Fsr, Upscaler::Xess];
    const ALL: [Upscaler; 5] = [
        Upscaler::Own,
        Upscaler::Dlss,
        Upscaler::Fsr,
        Upscaler::RayReconstruction,
        Upscaler::Xess,
    ];

    /// The one of a setting's number.
    pub fn numbered(n: u32) -> Option<Upscaler> {
        Upscaler::ALL.into_iter().find(|u| *u as u32 == n)
    }

    /// The runtime that does it; none for the title's own.
    fn runtime(self) -> Option<&'static dyn Runtime> {
        match self {
            Upscaler::Own => None,
            Upscaler::Dlss => Some(&crate::dlss::SUPER_RESOLUTION),
            Upscaler::RayReconstruction => Some(&crate::dlss::RAY_RECONSTRUCTION),
            Upscaler::Fsr => Some(&crate::fsr::Fsr),
            Upscaler::Xess => Some(&crate::xess::Xess),
        }
    }

    pub fn name(self) -> &'static str {
        self.runtime().map_or("the title's own", Runtime::name)
    }

    /// Makes its runtime ready. Ok: the line to print; Err: why it is not
    /// used, kept for [`Upscaler::lack`].
    pub fn prepare(self) -> Result<String, String> {
        let Some(runtime) = self.runtime() else {
            return Ok(String::new());
        };
        let prepared = runtime.prepare();
        // (Ray Reconstruction comes with DLSS, and may be missing where that is there)
        let with = (self == Upscaler::Dlss).then_some(Upscaler::RayReconstruction);
        for upscaler in [Some(self), with].into_iter().flatten() {
            if let Some(runtime) = upscaler.runtime().filter(|r| !r.ready()) {
                LACKS[upscaler as usize].get_or_init(|| runtime.lack());
            }
        }
        prepared
    }

    /// Why it cannot answer in this run, for the settings menu: as it was found at the start,
    /// since files put in later are for the next one. `None` where it can, or where the reason is
    /// neither ([`status`] says it is not there, the log why).
    pub fn lack(self) -> Option<Lack> {
        LACKS[self as usize].get().copied()
    }

    /// It can answer in this run.
    fn ready(self) -> bool {
        self.runtime().is_none_or(Runtime::ready)
    }

    /// One of ours that can be asked for in this run (for the settings menu).
    pub fn there(self) -> bool {
        live() && self != Upscaler::Own && self.lack().is_none()
    }
}

/// The title's upscaler is answered by one of the layer's where the host has
/// one (checked when the title loads; with none, the title keeps its own).
/// `TEMPO_UPSCALER=off` leaves the title's own.
pub fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("TEMPO_UPSCALER").map_or(true, |v| !v.trim().eq_ignore_ascii_case("off"))
    })
}

/// What is asked for: the upscaler (the title's own until the player picks
/// one), and the render size as a part of the output size (an `f32`'s bits).
static ASKED_UPSCALER: AtomicU32 = AtomicU32::new(Upscaler::Own as u32);
static ASKED_SCALE: AtomicU32 = AtomicU32::new(0x3F00_0000);
/// The same for the title's own upscaler ([`ask_own_scale`]); 0 for the title's own size.
static ASKED_OWN_SCALE: AtomicU32 = AtomicU32::new(0);

/// What the title is answered with: the scale's bits, the upscaler above
/// them ([`UPSCALER_SHIFT`]); nothing until the title first asks.
static TAKEN: AtomicU64 = AtomicU64::new(NOT_TAKEN);
const NOT_TAKEN: u64 = u64::MAX;
const UPSCALER_SHIFT: u32 = 32;

/// Why the upscalers whose runtime could not be readied in this run could not,
/// by their number.
static LACKS: [OnceLock<Lack>; Upscaler::ALL.len()] =
    [const { OnceLock::new() }; Upscaler::ALL.len()];

/// The title's request for its frame reset (`g_frame_reset_request`, a
/// byte), as an address; 0 where the reset is not hooked, and what is asked
/// later than the start is then for the next start.
static RESET_REQUEST: AtomicUsize = AtomicUsize::new(0);

/// The title's render thread tells its frames' begins
/// ([`render_frame_begins`]); without them the request is not raised.
static RENDER_THREAD: AtomicBool = AtomicBool::new(false);

/// A frame reset is asked for by something else than the upscaler ([`ask_reset`]).
static RESET_ASKED: AtomicBool = AtomicBool::new(false);

/// None of ours answers in this run.
static NOT_USED: AtomicBool = AtomicBool::new(false);

/// Both sides of the title's render size are multiples of this: it makes
/// targets of a half, a quarter and a sixteenth of the size rounding down
/// and counts the 16-pixel tiles they hold rounding up.
const GRID: i32 = 16;

/// The most [`GRID`] tiles one side of the render size may hold. The
/// title's tiled lighting packs a tile's position as `row << 8 | column`
/// and never masks the column, so column 256 spills into the next row's
/// column 0: every pixel right of (or below) 4096 is then never lit.
/// From Clancy (ka1qux, clancy-larp 31097b6, `crates/clancy-gpu/src/dlss.rs`;
/// GPL-3.0-or-later), whose report this is.
const MAX_TILES: i32 = 256;

/// The upscaler of what is asked or taken.
fn upscaler_of(taken: u64) -> Upscaler {
    Upscaler::numbered((taken >> UPSCALER_SHIFT) as u32).unwrap_or(Upscaler::Own)
}

/// The one the player picked, there or not.
fn picked() -> Upscaler {
    Upscaler::numbered(ASKED_UPSCALER.load(Relaxed)).unwrap_or(Upscaler::Own)
}

/// The upscaler asked for, as it can answer: one asked that is not ready
/// (the settings menu says so, the log why) is DLSS where it is ready, else FSR where it is,
/// else the title's own, so DLSS asked on an AMD or Intel card, a GeForce
/// GTX card (no DLSS) or a saved setting is FSR.
fn asked_upscaler() -> Upscaler {
    with_rr(
        pick(picked(), Upscaler::ready),
        ASKED_RR.load(Relaxed),
        Upscaler::ready,
    )
}

/// The one that answers for `asked`. The settings' pages go by the same rule
/// (`tempo_game::settings::Here`).
pub fn pick(asked: Upscaler, ready: impl Fn(Upscaler) -> bool) -> Upscaler {
    [asked, Upscaler::Dlss, Upscaler::Fsr]
        .into_iter()
        .find(|&u| ready(u))
        .unwrap_or(Upscaler::Own)
}

/// Whether Ray Reconstruction is asked for with DLSS ([`ask_rr`]).
static ASKED_RR: AtomicBool = AtomicBool::new(false);

/// `picked` with Ray Reconstruction where it is asked for, on DLSS where its
/// model is there; any other upscaler stays.
fn with_rr(picked: Upscaler, rr: bool, ready: impl Fn(Upscaler) -> bool) -> Upscaler {
    if picked == Upscaler::Dlss && rr && ready(Upscaler::RayReconstruction) {
        Upscaler::RayReconstruction
    } else {
        picked
    }
}

/// Asks for DLSS Ray Reconstruction in place of Super Resolution while DLSS
/// is the upscaler. From any thread, taken at the title's frame reset as a
/// change of upscaler is.
pub fn ask_rr(on: bool) {
    ASKED_RR.store(on, Relaxed);
}

/// For the settings menu: how Ray Reconstruction stands against what was
/// asked; empty with nothing to say.
pub fn rr_status() -> String {
    if !ASKED_RR.load(Relaxed) || pick(picked(), Upscaler::ready) != Upscaler::Dlss {
        return String::new();
    }
    if Upscaler::RayReconstruction.ready() {
        status()
    } else if Upscaler::RayReconstruction.lack().is_some() {
        String::new()
    } else {
        not_available("Ray Reconstruction")
    }
}

/// For the settings menu: `what` was asked for and cannot be had.
pub(crate) fn not_available(what: &str) -> String {
    trf("status.not_available", &[&what])
}

/// For the settings menu: `what` runs.
pub(crate) fn in_use(what: &str) -> String {
    trf("status.in_use", &[&what])
}

fn asked_for() -> u64 {
    let upscaler = asked_upscaler();
    let scale = match upscaler {
        Upscaler::Own => &ASKED_OWN_SCALE,
        _ => &ASKED_SCALE,
    };
    u64::from(scale.load(Relaxed)) | u64::from(upscaler as u32) << UPSCALER_SHIFT
}

/// Asks for the upscaler of a setting's number; `None` (or any other number)
/// for the default, the title's own. Ray Reconstruction's, the earlier way to
/// ask for it, is DLSS with it asked for ([`ask_rr`]). From any thread, taken
/// at the title's frame reset (module comment).
pub fn ask_upscaler(which: Option<u32>) {
    let mut which = which.and_then(Upscaler::numbered).unwrap_or(Upscaler::Own);
    if which == Upscaler::RayReconstruction {
        ask_rr(true);
        which = Upscaler::Dlss;
    }
    ASKED_UPSCALER.store(which as u32, Relaxed);
}

/// Asks for a render size of `scale` of the output size (to the title's
/// grid: [`render_size`]); from any thread, taken at the title's frame
/// reset.
pub fn ask_scale(scale: f64) {
    ASKED_SCALE.store((scale as f32).to_bits(), Relaxed);
}

/// Asks for a render size of `scale` of the output size while the title's
/// own upscaler is the one; `None` for the title's own, two thirds. The
/// title has a scaling mode for it among its settings, but puts its
/// upscaler's two thirds over the size it makes of that mode, so the mode
/// alone changes nothing (docs/notes/title-render-size.md). From any thread,
/// taken at the title's frame reset.
pub fn ask_own_scale(scale: Option<f64>) {
    ASKED_OWN_SCALE.store(scale.map_or(0, |s| (s as f32).to_bits()), Relaxed);
}

/// The title's frame reset is hooked ([`resetting`] is called from it) and
/// its request is the byte at `request`.
pub fn reset_hooked(request: usize) {
    RESET_REQUEST.store(request, Relaxed);
}

/// The begin of the render thread's frames is hooked
/// ([`render_frame_begins`] is called from it).
pub fn render_thread_hooked() {
    RENDER_THREAD.store(true, Relaxed);
}

/// Asks for the title's frame reset, for a change the title itself takes for none; nothing where
/// the reset or the render thread's frames are not hooked. From any thread.
pub fn ask_reset() {
    RESET_ASKED.store(true, Relaxed);
}

/// None of ours can answer in this run ([`status`] says so of one asked for).
pub fn not_used() {
    NOT_USED.store(true, Relaxed);
}

/// What is asked for is taken while the title runs.
pub fn live() -> bool {
    !NOT_USED.load(Relaxed) && RESET_REQUEST.load(Relaxed) != 0 && RENDER_THREAD.load(Relaxed)
}

/// For the settings menu: how the upscaler stands against what was asked
/// for: one asked that cannot be had, and which answers (with its version);
/// empty with nothing to say. The log says why one is not there. The menu
/// itself says of one that lacks files or a card for it ([`Upscaler::lack`]).
pub fn status() -> String {
    let (asked, none) = (picked(), NOT_USED.load(Relaxed));
    let mut said = Vec::new();
    if (none && asked != Upscaler::Own || !asked.ready()) && asked.lack().is_none() {
        said.push(not_available(asked.name()));
    }
    let taken = TAKEN.load(Relaxed);
    if !none
        && taken != NOT_TAKEN
        && taken == asked_for()
        && let Some(runtime) = upscaler_of(taken).runtime()
    {
        said.push(runtime.status());
    }
    said.join(" ")
}

/// What the title is answered with: at its first question what is asked,
/// from then on what its last frame reset took ([`resetting`]).
fn taken() -> u64 {
    let asked = asked_for();
    match TAKEN.compare_exchange(NOT_TAKEN, asked, Relaxed, Relaxed) {
        Ok(_) => asked,
        Err(taken) => taken,
    }
}

/// The title's render thread begins a frame: while what is asked is not
/// what the title was answered with, or a reset is asked for
/// ([`ask_reset`]), its request for the frame reset is raised, here and on this thread so that the frame's end finds it at its
/// first test (module comment), and at every frame until the reset has
/// taken it.
pub fn render_frame_begins() {
    let request = RESET_REQUEST.load(Relaxed);
    let taken = TAKEN.load(Relaxed);
    let asked = taken != asked_for() || RESET_ASKED.load(Relaxed);
    if request != 0 && taken != NOT_TAKEN && asked {
        // SAFETY: the title's global in its mapped image, a byte its own
        // code sets to 1 (`frame_reset_request`) and reads on its update
        // and render threads.
        unsafe { (request as *mut u8).write_volatile(1) };
    }
}

/// The upscaler that answers as the title was last told, or as asked
/// before it was told anything.
fn answering() -> Upscaler {
    upscaler_of(match TAKEN.load(Relaxed) {
        NOT_TAKEN => asked_for(),
        taken => taken,
    })
}

/// One of ours is that one (for the settings menu).
pub(crate) fn on() -> bool {
    answering() != Upscaler::Own
}

/// The title's frame reset is about to set its output and render size, the
/// first thing it makes again: what is asked is taken from here on.
pub fn resetting() {
    crate::slotfree::frame_reset();
    RESET_ASKED.store(false, Relaxed);
    let asked = asked_for();
    let was = TAKEN.swap(asked, Relaxed);
    if was != asked {
        tracing::info!(
            upscaler = upscaler_of(asked).name(),
            scale = f32::from_bits(asked as u32),
            "upscaler: the settings' choice taken at the title's frame reset (a scale of 0: the title's own, two thirds)"
        );
    }
}

/// One of ours answers in place of the title's own upscaler (for the
/// detour of its pick): the layer answers the title's FidelityFX path.
pub fn answers() -> bool {
    upscaler_of(taken()) != Upscaler::Own
}

/// The render size on the path one of ours answers for an output of `width` x
/// `height`: each side the scale taken, held to what the title's lighting
/// reaches ([`held_scale`]), of the output's, to the nearest line of the
/// title's grid ([`GRID`]) that is not past the output's; at the scale the
/// runtime needs instead where it refuses that size.
pub fn render_size(width: i32, height: i32) -> (i32, i32) {
    let taken = taken();
    let asked = f64::from(f32::from_bits(taken as u32));
    let scale = held_scale(width, height, asked);
    let size = sized(upscaler_of(taken), (width, height), asked);
    if scale < asked {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::info!(
                asked,
                scale,
                output = format_args!("{width}x{height}"),
                render = format_args!("{}x{}", size.0, size.1),
                "upscaler: render size held to 4096 pixels a side, the widest the title's tiled lighting covers (said once)"
            );
        }
    }
    size
}

/// [`render_size`] for `upscaler` at the scale `asked`.
pub(crate) fn sized(upscaler: Upscaler, output: (i32, i32), asked: f64) -> (i32, i32) {
    let at = |scale| {
        let scale = held_scale(output.0, output.1, scale);
        (render_side(output.0, scale), render_side(output.1, scale))
    };
    let size = at(asked);
    let instead = upscaler
        .runtime()
        .and_then(|runtime| runtime.scale_instead(size, output));
    let Some(scale) = instead else {
        return size;
    };
    static SAID: AtomicBool = AtomicBool::new(false);
    let size = at(scale);
    if !SAID.swap(true, Relaxed) {
        tracing::info!(
            asked,
            scale,
            output = format_args!("{}x{}", output.0, output.1),
            render = format_args!("{}x{}", size.0, size.1),
            "upscaler: {} refuses the size asked for this output (said once)",
            upscaler.name()
        );
    }
    size
}

/// `scale`, lowered where needed so that neither side of the render size
/// holds more than [`MAX_TILES`] tiles. Both sides share the one scale, so
/// the picture keeps its aspect ratio. From Clancy 31097b6, as [`MAX_TILES`].
fn held_scale(width: i32, height: i32, scale: f64) -> f64 {
    let longest = f64::from(width.max(height).max(1));
    scale.min(f64::from(MAX_TILES * GRID) / longest)
}

/// One side of [`render_size`]: `scale` of `output`, to the nearest line
/// of the grid not past it (DLAA, 1.0, at 1080 lines: 1072).
pub(crate) fn render_side(output: i32, scale: f64) -> i32 {
    let lines = (f64::from(output) * scale / f64::from(GRID) + 0.5).floor() as i32;
    lines.min(output / GRID).max(1) * GRID
}

/// The render size of the title's own upscaler for an output of `width` x
/// `height`: `title`'s, or the part taken ([`ask_own_scale`]) on the title's
/// grid, as [`render_size`].
pub fn own_render_size(title: (i32, i32), width: i32, height: i32) -> (i32, i32) {
    let taken = taken();
    let scale = match upscaler_of(taken) {
        Upscaler::Own => f64::from(f32::from_bits(taken as u32)),
        _ => 0.0,
    };
    own_sized(title, width, height, scale)
}

/// [`own_render_size`] at the scale `asked`, 0 for the title's own.
fn own_sized(title: (i32, i32), width: i32, height: i32, asked: f64) -> (i32, i32) {
    if asked <= 0.0 {
        return title;
    }
    let scale = held_scale(width, height, asked);
    (render_side(width, scale), render_side(height, scale))
}

/// The size the title's own upscaler gives: `title`'s, never below what it renders at (the
/// title's own rule, on the render size `rendered`).
///
/// With the output changed while the title runs, all of the output's `width` x `height`: a
/// picture below it the title scales up to the output's size after its upscaler, and that puts
/// it at the output's size in a corner of its back buffers, which keep the size they had at the
/// start; one at the output's size it stretches over all of them (docs/notes/title-render-size.md).
pub fn own_upscaled_size(
    title: (i32, i32),
    rendered: (i32, i32),
    width: i32,
    height: i32,
) -> (i32, i32) {
    if crate::output_mode::moved_from().is_some() {
        (width, height)
    } else {
        (title.0.max(rendered.0), title.1.max(rendered.1))
    }
}

/// The sizes the title was given, said when they change for an output's size
/// (it asks for more than one output's in a frame): what it renders at, what
/// its upscaler makes of it, and the output's. `None` for an upscaled size
/// that is the output's (ours).
pub fn sizes(render: (i32, i32), upscaled: Option<(i32, i32)>, output: (i32, i32)) {
    type Size = (i32, i32);
    static SAID: Mutex<BTreeMap<Size, [Size; 2]>> = Mutex::new(BTreeMap::new());
    let upscaled = upscaled.unwrap_or(output);
    let now = [render, upscaled];
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if said.insert(output, now) != Some(now) {
        tracing::info!(
            render = format_args!("{}x{}", render.0, render.1),
            upscaled = format_args!("{}x{}", upscaled.0, upscaled.1),
            output = format_args!("{}x{}", output.0, output.1),
            "render size: what the title renders at, what its upscaler makes of it, and the output"
        );
    }
}

/// The title's mode pick went through the detour: `picked` is what the
/// title's function gave, `answered` what the title is told.
pub fn mode_picked(picked: u32, answered: u32) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if picked != answered && !SAID.swap(true, Relaxed) {
        tracing::debug!(
            picked,
            answered,
            "upscaler: the title's pick (6 its own, 7 FidelityFX) answered with the other"
        );
    }
    FORCED.fetch_add(u64::from(picked != answered), Relaxed);
}

// FidelityFX API constants (`ffx_api.h`, `ffx_upscale.h`).
pub(crate) const FFX_OK: u32 = 0;
pub(crate) const FFX_ERROR: u32 = 1;
const FFX_UNKNOWN_DESCTYPE: u32 = 2;
const FFX_PARAMETER: u32 = 6;
const CREATE_UPSCALE: u64 = 0x0001_0000;
const DISPATCH_UPSCALE: u64 = 0x0001_0001;
const QUERY_PHASE_COUNT: u64 = 0x0001_0004;
const QUERY_JITTER_OFFSET: u64 = 0x0001_0005;
const QUERY_GPU_MEMORY: u64 = 0x0001_0008;
/// `FFX_UPSCALE_ENABLE_*` create flags.
pub(crate) const FFX_HDR: u32 = 1 << 0;
pub(crate) const FFX_DISPLAY_RESOLUTION_MV: u32 = 1 << 1;
pub(crate) const FFX_MV_JITTERED: u32 = 1 << 2;
pub(crate) const FFX_DEPTH_INVERTED: u32 = 1 << 3;
pub(crate) const FFX_AUTO_EXPOSURE: u32 = 1 << 5;

/// A context the title made: what it was asked for and the runtime's side.
struct Made {
    flags: u32,
    upscaler: Upscaler,
    context: Box<dyn Context>,
}

/// Since the start: the detour's answers that were not the title's.
static FORCED: AtomicU64 = AtomicU64::new(0);
/// Since the last report: resets asked, dispatches in a list with no host
/// list, and queries by type (phase count, jitter, memory, other).
static RESETS: AtomicU64 = AtomicU64::new(0);
static SKIPPED: AtomicU64 = AtomicU64::new(0);
static QUERIES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// The last dispatch's render and output size.
static SIZES: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
/// The jitter passed since the last report: x and y, least and most.
static JITTER: Mutex<Option<[f32; 4]>> = Mutex::new(None);
/// Diagnostics: the pre-exposure passed since the last report, least and
/// most, and how many were not finite.
#[cfg(feature = "diagnostics")]
static PRE_EXPOSURE: Mutex<Option<([f32; 2], u64)>> = Mutex::new(None);

/// Diagnostics: what a dispatch asks, as far as it stays the same from
/// frame to frame: the five resources (colour, depth, motion vectors,
/// exposure, output), the render and output sizes, a reset, and whether
/// the pre-exposure and the frame's time are finite and above 0.
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Named {
    resources: [usize; 5],
    sizes: [u32; 4],
    reset: bool,
    sound: [bool; 2],
}

/// Diagnostics: a line at each dispatch that asks something other than the
/// one before it ([`Named`]), the first 200: the log then has the frame at
/// which the title changed a resource, asked a reset or passed a value no
/// evaluation can use (a picture that goes black and stays so after a
/// change of scene is one of these, or is not the upscaler's).
#[cfg(feature = "diagnostics")]
fn note(now: Named, pre_exposure: f32, frame_ms: f32) {
    static LAST: Mutex<Option<Named>> = Mutex::new(None);
    static SAID: AtomicU64 = AtomicU64::new(0);
    {
        let mut p = PRE_EXPOSURE.lock().unwrap_or_else(|e| e.into_inner());
        let p = p.get_or_insert(([f32::MAX, f32::MIN], 0));
        if pre_exposure.is_finite() {
            p.0 = [p.0[0].min(pre_exposure), p.0[1].max(pre_exposure)];
        } else {
            p.1 += 1;
        }
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if *last == Some(now) {
        return;
    }
    let first = last.is_none();
    *last = Some(now);
    drop(last);
    if first || SAID.fetch_add(1, Relaxed) >= 200 {
        return;
    }
    let [colour, depth, vectors, exposure, output] = now.resources;
    tracing::debug!(
        frame = crate::frame::current(),
        colour = format_args!("{colour:#x}"),
        depth = format_args!("{depth:#x}"),
        motion_vectors = format_args!("{vectors:#x}"),
        exposure = format_args!("{exposure:#x}"),
        output = format_args!("{output:#x}"),
        render = format_args!("{}x{}", now.sizes[0], now.sizes[1]),
        upscale = format_args!("{}x{}", now.sizes[2], now.sizes[3]),
        reset = now.reset,
        pre_exposure,
        frame_ms,
        "upscaler: a dispatch asks other than the one before it"
    );
}

fn header_type(desc: *const u8) -> u64 {
    // SAFETY: the title passes a description, its type first.
    unsafe { desc.cast::<u64>().read_unaligned() }
}

fn read<T: Copy>(desc: *const u8, offset: usize) -> T {
    // SAFETY: a field of the description the title passed, by the layout
    // of `ffx_upscale.h`.
    unsafe { desc.add(offset).cast::<T>().read_unaligned() }
}

/// `ffxCreateContext(context, description, allocator)`: a context for the
/// upscaler taken, fixed for its life; with the title's own taken (the title
/// took the FidelityFX path itself), for the first of ours that is there.
/// A context is written whatever the runtime answered: the title does not
/// test the result (`gctx_ffx_fsr_create_context_q`).
/// # Safety
/// The title's pointers, as FidelityFX's API has them: a context slot it
/// owns and a description chain of the type its header names.
pub unsafe extern "system" fn create_context(
    context: *mut *mut c_void,
    desc: *const u8,
    _alloc: *const c_void,
) -> u32 {
    let _zone = tempo_tracy::zone!("upscaler: create context");
    if context.is_null() || desc.is_null() {
        return FFX_PARAMETER;
    }
    if header_type(desc) != CREATE_UPSCALE {
        once_unknown("create", header_type(desc));
        return FFX_UNKNOWN_DESCTYPE;
    }
    let taken = upscaler_of(taken());
    let (upscaler, runtime) = match taken.runtime() {
        Some(runtime) => (taken, runtime),
        None if Upscaler::Fsr.ready() && !Upscaler::Dlss.ready() => {
            (Upscaler::Fsr, &crate::fsr::Fsr as &dyn Runtime)
        }
        None => (
            Upscaler::Dlss,
            &crate::dlss::SUPER_RESOLUTION as &dyn Runtime,
        ),
    };
    let asked = Asked {
        desc,
        flags: read(desc, 0x10),
        max_render: [read(desc, 0x14), read(desc, 0x18)],
        max_upscale: [read(desc, 0x1C), read(desc, 0x20)],
    };
    // The G-buffer is watched only for ray reconstruction.
    crate::gbuffer::watch(upscaler == Upscaler::RayReconstruction);
    let (context_made, code) = runtime.create(&asked);
    tracing::info!(
        upscaler = runtime.name(),
        flags = format_args!("{:#x}", asked.flags),
        hdr = asked.flags & FFX_HDR != 0,
        depth_inverted = asked.flags & FFX_DEPTH_INVERTED != 0,
        auto_exposure = asked.flags & FFX_AUTO_EXPOSURE != 0,
        max_render = format_args!("{}x{}", asked.max_render[0], asked.max_render[1]),
        max_upscale = format_args!("{}x{}", asked.max_upscale[0], asked.max_upscale[1]),
        "upscaler: the title made its FidelityFX context"
    );
    let made = Box::new(Made {
        flags: asked.flags,
        upscaler,
        context: context_made,
    });
    // SAFETY: the title's slot for the context.
    unsafe { context.write(Box::into_raw(made).cast()) };
    code
}

/// `ffxDestroyContext(context, allocator)`.
/// # Safety
/// The title's pointers, as FidelityFX's API has them: a context slot it
/// owns and a description chain of the type its header names.
pub unsafe extern "system" fn destroy_context(
    context: *mut *mut c_void,
    _alloc: *const c_void,
) -> u32 {
    if context.is_null() {
        return FFX_PARAMETER;
    }
    // SAFETY: the title's slot, holding what `create_context` wrote.
    let ctx = unsafe { context.read() };
    if ctx.is_null() {
        return FFX_PARAMETER;
    }
    // SAFETY: made by `create_context`; the title destroys it once.
    drop(unsafe { Box::from_raw(ctx.cast::<Made>()) });
    // SAFETY: the title's slot.
    unsafe { context.write(std::ptr::null_mut()) };
    tracing::debug!("upscaler: the title destroyed its FidelityFX context");
    FFX_OK
}

/// The phases of the sub-pixel jitter at these widths: as FSR, 8 times the ratio of pixel areas,
/// then up to a count in step with the 32 frames the noise of the title's global illumination
/// repeats in (a power of two, past 32 a multiple of it). Out of step (18 phases with DLSS at
/// quality) the two make a beat of hundreds of frames, light that drifts
/// (`docs/notes/upscaler-jitter.md`).
fn jitter_phases(render: u32, display: u32) -> i32 {
    let count = (8.0f32 * (display as f32 / render as f32).powf(2.0)) as u32;
    let in_step = if count <= 32 {
        count.next_power_of_two()
    } else {
        count.next_multiple_of(32)
    };
    in_step as i32
}

/// FSR's Halton number (`ffx_fsr3upscaler.cpp` `halton`).
fn halton(index: i32, base: i32) -> f32 {
    let (mut f, mut result) = (1.0f32, 0.0f32);
    let mut current = index;
    while current > 0 {
        f /= base as f32;
        result += f * (current % base) as f32;
        current = (current as f32 / base as f32).floor() as i32;
    }
    result
}

/// `ffxQuery(context, description)`: the runtime's own answer where it has
/// one ([`Context::query`]), else answered here.
/// # Safety
/// The title's pointers, as FidelityFX's API has them: a context slot it
/// owns and a description chain of the type its header names.
pub unsafe extern "system" fn query(context: *mut *mut c_void, desc: *mut u8) -> u32 {
    if desc.is_null() {
        return FFX_PARAMETER;
    }
    // SAFETY: the title's slot, holding what `create_context` wrote.
    let ctx = if context.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { context.read() }
    };
    if !ctx.is_null() {
        // SAFETY: made by `create_context`, alive until the title destroys
        // it.
        let made = unsafe { &*ctx.cast::<Made>() };
        if let Some(code) = made.context.query(desc) {
            let i = match header_type(desc) {
                QUERY_PHASE_COUNT => 0,
                QUERY_JITTER_OFFSET => 1,
                _ => 2,
            };
            QUERIES[i].fetch_add(1, Relaxed);
            return code;
        }
    }
    let desc = desc.cast_const();
    match header_type(desc) {
        QUERY_PHASE_COUNT => {
            QUERIES[0].fetch_add(1, Relaxed);
            let render: u32 = read(desc, 0x10);
            let display: u32 = read(desc, 0x14);
            let out: *mut i32 = read(desc, 0x18);
            if render == 0 || out.is_null() {
                return FFX_PARAMETER;
            }
            let count = jitter_phases(render, display);
            // SAFETY: the title's out pointer.
            unsafe { out.write(count) };
            FFX_OK
        }
        QUERY_JITTER_OFFSET => {
            QUERIES[1].fetch_add(1, Relaxed);
            let index: i32 = read(desc, 0x10);
            let count: i32 = read(desc, 0x14);
            let (x, y): (*mut f32, *mut f32) = (read(desc, 0x18), read(desc, 0x20));
            if count <= 0 || x.is_null() || y.is_null() {
                return FFX_PARAMETER;
            }
            let i = index.rem_euclid(count) + 1;
            // SAFETY: the title's out pointers.
            unsafe {
                x.write(halton(i, 2) - 0.5);
                y.write(halton(i, 3) - 0.5);
            }
            FFX_OK
        }
        QUERY_GPU_MEMORY => {
            QUERIES[2].fetch_add(1, Relaxed);
            let out: *mut u64 = read(desc, 0x10);
            if out.is_null() {
                return FFX_PARAMETER;
            }
            // SAFETY: `FfxApiEffectMemoryUsage`: total, aliasable.
            unsafe {
                out.write_unaligned(0);
                out.add(1).write_unaligned(0);
            }
            FFX_OK
        }
        other => {
            QUERIES[3].fetch_add(1, Relaxed);
            once_unknown("query", other);
            FFX_UNKNOWN_DESCTYPE
        }
    }
}

fn once_unknown(call: &str, kind: u64) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::warn!(
            call,
            kind = format_args!("{kind:#x}"),
            "upscaler: a FidelityFX description of a kind not answered (said once)"
        );
    }
}

/// A title resource's host copy, made readable as a draw's shader view is
/// (`draw.rs` `readable`): the title hands its upscaler inputs in a layout
/// shaders read them in.
pub(crate) fn input<'a>(list: &HostList, resource: This) -> Option<&'a ID3D12Resource> {
    const NON_PIXEL_SHADER_RESOURCE: u32 = 0x40;
    if resource.is_null() {
        return None;
    }
    let aliased = crate::resource::alias_of(resource)
        .is_some_and(|source| crate::texture::alias(list, resource, source));
    #[cfg(feature = "diagnostics")]
    if !aliased
        && let Some(t) = crate::resource::host_resource(resource)
        && crate::texture::title_written(t)
    {
        crate::texture::used(resource);
    }
    #[cfg(not(feature = "diagnostics"))]
    let _ = aliased;
    crate::list::uses(list, resource, NON_PIXEL_SHADER_RESOURCE);
    crate::resource::host_resource(resource)
}

/// The output's host copy: the title hands its upscaler an output in the
/// unordered access layout.
pub(crate) fn output<'a>(list: &HostList, resource: This) -> Option<&'a ID3D12Resource> {
    const UNORDERED_ACCESS: u32 = 0x8;
    if resource.is_null() {
        return None;
    }
    crate::list::uses(list, resource, UNORDERED_ACCESS);
    crate::resource::host_resource(resource)
}

/// Where a dispatch names the title's reactive mask (the fifth
/// `FfxApiResource`), and where that resource's state is.
const MASK_OFFSET: usize = 0xD8;
const MASK_STATE: usize = MASK_OFFSET + std::mem::offset_of!(crate::ffx::Resource, state);
const _: () = assert!(MASK_STATE == 0x100);

/// `ffxDispatch(context, description)`: the title's description read once,
/// and recorded by the context's runtime where the title's list stands.
/// # Safety
/// The title's pointers, as FidelityFX's API has them: a context slot it
/// owns and a description chain of the type its header names.
pub unsafe extern "system" fn dispatch(context: *mut *mut c_void, desc: *const u8) -> u32 {
    let _zone = tempo_tracy::zone!("upscaler: evaluate");
    if context.is_null() || desc.is_null() {
        return FFX_PARAMETER;
    }
    if header_type(desc) != DISPATCH_UPSCALE {
        once_unknown("dispatch", header_type(desc));
        return FFX_UNKNOWN_DESCTYPE;
    }
    // SAFETY: the title's slot, holding what `create_context` wrote.
    let made = unsafe { context.read() };
    if made.is_null() {
        return FFX_PARAMETER;
    }
    // SAFETY: made by `create_context`, alive until the title destroys it.
    let made = unsafe { &*made.cast::<Made>() };
    let title_list = read::<usize>(desc, 0x10) as This;
    let frame = Frame::of(desc);
    note_dispatch(&frame, made.upscaler);
    let mut code = FFX_ERROR;
    let mut ran = false;
    crate::list::with_state(title_list, |list, state| {
        ran = true;
        if made.context.record(list, state, &frame).is_err() {
            return;
        }
        code = FFX_OK;
        RESETS.fetch_add(u64::from(frame.reset), Relaxed);
        // The frame's depth, motion vectors and camera, for the frame
        // generated at its present.
        crate::framegen::dispatched(
            list,
            title_list,
            &crate::framegen::Dispatched {
                depth: frame.depth,
                vectors: frame.vectors,
                render: frame.render,
                upscale: frame.upscale,
                vectors_scale: frame.vectors_scale,
                jitter: frame.jitter,
                reset: frame.reset,
                planes: frame.planes,
                fov: frame.fov,
                depth_inverted: made.flags & FFX_DEPTH_INVERTED != 0,
                vectors_jittered: made.flags & FFX_MV_JITTERED != 0,
                vectors_at_output: made.flags & FFX_DISPLAY_RESOLUTION_MV != 0,
            },
        );
    });
    if !ran {
        SKIPPED.fetch_add(1, Relaxed);
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                list = format_args!("{:#x}", title_list as usize),
                upscaler = made.upscaler.name(),
                "upscaler: a dispatch recorded nothing; the list the title named has no host list, and the output keeps \
                 what it had (said once; counted)"
            );
        }
    }
    code
}

impl Frame {
    /// The title's `ffxDispatchDescUpscale`, read by its layout.
    fn of(desc: *const u8) -> Frame {
        // `FfxApiResource`: the resource first, 0x30 bytes each.
        let resource = |offset: usize| read::<usize>(desc, offset) as This;
        Frame {
            desc,
            color: resource(0x18),
            depth: resource(0x48),
            vectors: resource(0x78),
            exposure: resource(0xA8),
            reactive: resource(MASK_OFFSET),
            reactive_state: read(desc, MASK_STATE),
            output: resource(0x138),
            jitter: [read(desc, 0x168), read(desc, 0x16C)],
            vectors_scale: [read(desc, 0x170), read(desc, 0x174)],
            render: [read(desc, 0x178), read(desc, 0x17C)],
            upscale: [read(desc, 0x180), read(desc, 0x184)],
            frame_ms: read(desc, 0x190),
            pre_exposure: read(desc, 0x194),
            reset: read::<u8>(desc, 0x198) != 0,
            planes: [read(desc, 0x19C), read(desc, 0x1A0)],
            fov: read(desc, 0x1A4),
            flags: read(desc, 0x1AC),
        }
    }
}

/// What a dispatch asks, for the report and, where it is news, the log.
fn note_dispatch(frame: &Frame, upscaler: Upscaler) {
    for (i, v) in frame.render.iter().chain(&frame.upscale).enumerate() {
        SIZES[i].store(*v, Relaxed);
    }
    let [x, y] = frame.jitter;
    {
        let mut j = JITTER.lock().unwrap_or_else(|e| e.into_inner());
        let j = j.get_or_insert([f32::MAX, f32::MIN, f32::MAX, f32::MIN]);
        *j = [j[0].min(x), j[1].max(x), j[2].min(y), j[3].max(y)];
    }
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::debug!(
            render = format_args!("{}x{}", frame.render[0], frame.render[1]),
            upscale = format_args!("{}x{}", frame.upscale[0], frame.upscale[1]),
            jitter = format_args!("{x} {y}"),
            motion_scale = format_args!("{} {}", frame.vectors_scale[0], frame.vectors_scale[1]),
            frame_ms = frame.frame_ms,
            pre_exposure = frame.pre_exposure,
            reset = frame.reset,
            exposure_given = !frame.exposure.is_null(),
            upscaler = upscaler.name(),
            "upscaler: the title's first upscaler dispatch"
        );
    }
    #[cfg(feature = "diagnostics")]
    note(
        Named {
            resources: [
                frame.color,
                frame.depth,
                frame.vectors,
                frame.exposure,
                frame.output,
            ]
            .map(|r| r as usize),
            sizes: [
                frame.render[0],
                frame.render[1],
                frame.upscale[0],
                frame.upscale[1],
            ],
            reset: frame.reset,
            sound: [frame.pre_exposure, frame.frame_ms].map(|v| v.is_finite() && v > 0.0),
        },
        frame.pre_exposure,
        frame.frame_ms,
    );
    // Which masks the title names, said when that changes (the menus'
    // dispatches name none): the reactive mask, then the transparency
    // and composition mask.
    static NAMED: AtomicU32 = AtomicU32::new(u32::MAX);
    let composition = read::<usize>(frame.desc, MASK_OFFSET + 0x30) != 0;
    let named = u32::from(!frame.reactive.is_null()) | u32::from(composition) << 1;
    if NAMED.swap(named, Relaxed) != named {
        tracing::info!(
            reactive = !frame.reactive.is_null(),
            reactive_state = format_args!("{:#x}", frame.reactive_state),
            composition,
            composition_state = format_args!("{:#x}", read::<u32>(frame.desc, MASK_STATE + 0x30)),
            upscaler = upscaler.name(),
            "upscaler: the masks the title's dispatch names (said when it changes)"
        );
    }
}

/// The report's line (diagnostics builds): what was counted since the last.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    if !Upscaler::OURS.into_iter().any(Upscaler::ready) {
        return;
    }
    let per = |v: &AtomicU64| v.swap(0, Relaxed) as f64 / frames;
    let jitter = JITTER.lock().unwrap_or_else(|e| e.into_inner()).take();
    let jitter = jitter.map_or("none".to_owned(), |j| {
        format!("x {:.3}..{:.3}, y {:.3}..{:.3}", j[0], j[1], j[2], j[3])
    });
    let s: Vec<u32> = SIZES.iter().map(|v| v.load(Relaxed)).collect();
    let pre = PRE_EXPOSURE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    let pre = pre.map_or("none".to_owned(), |(p, bad)| {
        format!("{}..{}, {bad} not finite", p[0], p[1])
    });
    tracing::debug!(
        "  upscaler (TEMPO_UPSCALER) per frame: {}; {}; {}; {:.2} resets, {:.2} dispatches with no host list; queries {:.2} \
         phase counts, {:.2} jitters, {:.2} memory, {:.2} other; jitter passed {jitter}; pre-exposure passed {pre}; \
         last render {}x{}, output {}x{}; since the start {} mode picks answered with FidelityFX",
        crate::dlss::report(frames),
        crate::fsr::report(frames),
        crate::xess::report(frames),
        per(&RESETS),
        per(&SKIPPED),
        per(&QUERIES[0]),
        per(&QUERIES[1]),
        per(&QUERIES[2]),
        per(&QUERIES[3]),
        s[0],
        s[1],
        s[2],
        s[3],
        FORCED.load(Relaxed),
    );
}

#[cfg(test)]
mod tests {
    use super::Upscaler::*;
    use super::*;

    /// Never fewer phases than the ratio asks for, and always in step with 32 frames.
    #[test]
    fn the_jitters_phases_are_in_step_with_the_lights_noise() {
        let phases = |ratio: f32| jitter_phases((3840.0 * ratio) as u32, 3840);
        // DLAA, ultra quality, quality, balanced, performance, ultra performance.
        let got = [1.0, 0.77, 2.0 / 3.0, 0.58, 0.5, 1.0 / 3.0].map(phases);
        assert_eq!(got, [8, 16, 32, 32, 32, 96]);
        for width in 1280..=3840u32 {
            let n = jitter_phases(width, 3840);
            assert!(n >= (8.0 * (3840.0 / width as f32).powi(2)) as i32);
            assert!(n % 32 == 0 || 32 % n == 0, "{width}: {n}");
        }
    }

    #[test]
    fn an_upscaler_not_there_falls_back_to_fsr() {
        // An AMD or Intel card: no NGX, Fsr's runtime there.
        let fsr_only = |u: Upscaler| u == Fsr || u == Own;
        for asked in [Dlss, RayReconstruction, Fsr] {
            assert_eq!(pick(asked, fsr_only), Fsr);
        }
        assert_eq!(pick(Own, fsr_only), Own);
        // NVIDIA: the title's own by default, RR only when asked, RR without its model is Dlss.
        let all = |_: Upscaler| true;
        assert_eq!(pick(Own, all), Own);
        assert_eq!(pick(RayReconstruction, all), RayReconstruction);
        assert_eq!(pick(Fsr, all), Fsr);
        assert_eq!(
            pick(RayReconstruction, |u: Upscaler| u != RayReconstruction),
            Dlss
        );
        // Neither: the title's own.
        assert_eq!(pick(Dlss, |u: Upscaler| u == Own), Own);
    }

    #[test]
    fn rr_is_dlss_with_its_switch() {
        // The earlier name for it asks for Dlss and turns the switch on.
        ask_rr(false);
        ask_upscaler(Some(RayReconstruction as u32));
        assert_eq!(super::picked(), Dlss);
        assert!(ASKED_RR.load(Relaxed));
        ask_rr(false);
        ask_upscaler(Some(9));
        assert_eq!(super::picked(), Own);
        assert_eq!(RayReconstruction.name(), "DLSS Ray Reconstruction");
        // Only Dlss takes it, and only where its model is there.
        let all = |_: Upscaler| true;
        assert_eq!(with_rr(Dlss, true, all), RayReconstruction);
        assert_eq!(with_rr(Dlss, false, all), Dlss);
        assert_eq!(with_rr(Fsr, true, all), Fsr);
        assert_eq!(with_rr(Xess, true, all), Xess);
        assert_eq!(
            with_rr(Dlss, true, |u: Upscaler| u != RayReconstruction),
            Dlss
        );
    }

    #[test]
    fn upscaler_picked_by_what_is_ready() {
        let gtx = |u| u == Fsr || u == Own;
        let rtx = |_| true;
        let none = |u| u == Own;
        assert_eq!(pick(Own, rtx), Own);
        assert_eq!(pick(Dlss, rtx), Dlss);
        assert_eq!(pick(Dlss, gtx), Fsr);
        assert_eq!(pick(Dlss, none), Own);
        assert_eq!(pick(Fsr, none), Own);
    }
}

/// From Clancy 31097b6 (`crates/clancy-gpu/src/dlss.rs`), without its native
/// sizes off the grid.
#[cfg(test)]
mod lit_tiles_tests {
    use super::{GRID, MAX_TILES, held_scale, own_sized, render_side};

    /// The render size for an output at the scale asked for.
    fn sized(width: i32, height: i32, scale: f64) -> (i32, i32) {
        let scale = held_scale(width, height, scale);
        (render_side(width, scale), render_side(height, scale))
    }

    #[test]
    fn no_side_of_the_render_size_passes_the_lit_tiles() {
        assert_eq!(sized(5120, 1440, 1.0), (4096, 1152));
        assert_eq!(sized(5120, 2880, 1.0), (4096, 2304));
        assert_eq!(sized(7680, 2160, 2.0 / 3.0), (4096, 1152));
        for (width, height) in [
            (5120, 1440),
            (5120, 2160),
            (5120, 2880),
            (7680, 2160),
            (7680, 4320),
            (2160, 5120),
            (4100, 2304),
        ] {
            for scale in [1.0, 0.95, 0.81, 0.8, 0.77, 0.58, 1.0 / 3.0] {
                let (w, h) = sized(width, height, scale);
                let last = [(w - 1) / GRID, (h - 1) / GRID];
                assert!(
                    last.iter().all(|&t| t < MAX_TILES),
                    "{width}x{height} at {scale}: {w}x{h}"
                );
                // The packed position of the last tile unpacks to itself.
                let packed = last[1] << 8 | last[0];
                assert_eq!(
                    [packed & 0xff, packed >> 8],
                    last,
                    "{width}x{height} at {scale}"
                );
            }
        }
    }

    #[test]
    fn the_titles_own_upscaler_renders_at_the_part_asked_for() {
        let title = (2560, 1440);
        let at = |scale| own_sized(title, 3840, 2160, scale);
        assert_eq!(at(0.0), title); // nothing asked: the title's own
        assert_eq!(at(1.0), (3840, 2160));
        assert_eq!(at(f64::from(2.0f32 / 3.0)), title);
        assert_eq!(at(0.5), (1920, 1088)); // 1080 lines to the title's grid
        assert_eq!(own_sized((0, 0), 5120, 1440, 1.0), (4096, 1152));
    }

    #[test]
    fn outputs_the_lighting_covers_keep_the_scale_asked_for() {
        assert_eq!(sized(5120, 1440, f64::from(0.77f32)), (3936, 1104));
        assert_eq!(sized(5120, 1440, f64::from(2.0f32 / 3.0)), (3408, 960));
        assert_eq!(sized(5120, 1440, 0.5), (2560, 720));
        for (width, height) in [
            (1920, 1080),
            (2560, 1440),
            (3440, 1440),
            (3840, 2160),
            (4096, 2160),
        ] {
            for scale in [1.0, 0.77, 0.5] {
                assert_eq!(held_scale(width, height, scale), scale);
            }
        }
    }
}
