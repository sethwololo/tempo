//! Frame generation between the title's presented frames, by one of three
//! generators: NVIDIA's DLSS frame generation ([`streamlined`], through
//! NVIDIA Streamline, [`crate::streamline`]), AMD's FSR frame generation
//! ([`crate::fsrfg`]) and the layer's own ([`crate::mvfg`]). (Intel's has a
//! swap chain and a way of its own: [`crate::xefg`].) How many frames are
//! generated to each of the title's (none, or one, two or three: 2x to 4x)
//! and by which generator are asked for at any time ([`ask`],
//! [`ask_generator`], from the layer's settings: at the start and from its
//! menu), within what the generator offers ([`offered`]); off until asked.
//! Unless one is named, DLSS generates where the card has it, else FSR where
//! AMD's runtime does. Any generator works with any of the layer's
//! upscalers: all answer the title's upscaler dispatch, which gives frame
//! generation its inputs.
//!
//! They differ in who shows the frames. With DLSS, Streamline does: the swap
//! chain is its own, it is told what of a frame it needs, and the title's
//! present, made as it always is, becomes the generated frames and the
//! title's own, each shown at its time. Its swap chain is another one than
//! the one without generated frames, so the host makes it anew where that
//! changes ([`through_streamline`]). With the others the layer shows them:
//! the generator writes into pictures of ours, and a thread of ours shows
//! them (below). All need the same three things of each of the title's
//! frames:
//!
//! - its depth and motion vectors, which the title names in its upscaler
//!   dispatch and may write again before its present: [`dispatched`] copies
//!   them, in the title's list where the dispatch stands, into textures of
//!   ours;
//! - its camera, read from the title's viewport record at the same point
//!   ([`crate::camera`]);
//! - its final picture, which is what the title presents: [`present`].
//!
//! The title records a frame's dispatch, submits its lists and presents on
//! different threads, and it records the next frame while this one is still
//! to be presented; so what [`dispatched`] gathers waits by title list until
//! that list is submitted ([`submitted`], on the thread that also presents).
//!
//! Where the layer shows them, at a present the frames between the last
//! picture and this one are generated on a list of ours and the first is shown
//! at once; the others and the title's own picture, kept in a texture of ours,
//! are shown at even steps of the title's frame time by a thread of ours
//! ([`pacer`]). The title's present call never waits for any of it.
//!
//! Where the title presents more planes than its picture (`crate::planes`:
//! its interface, of another size), frames are generated from the picture
//! alone, at its own size. The other planes are copied into textures of
//! ours at the present, since the title draws into its own again before
//! the last of the frame's pictures is shown, and every picture shown is
//! drawn over the window with those copies blended over it: the generated
//! ones carry the interface of the frame they lead up to, and no interface
//! goes through the generation.
//!
//! A count asked for is taken at the title's next present ([`switch`]),
//! the one point where nothing of ours is between two of its frames but
//! what still waits to be shown of the last, which every present catches
//! up with:
//!
//! - on: the presenting side ([`Presenting`]) is made there and the pacer
//!   started; inputs gathered before are let go, so the first frame generated
//!   to is one whose dispatch was copied after; the feature is made at the
//!   first frame with inputs;
//! - off: what waits of the last frame is caught up with, our lists are
//!   waited for, and the presenting side, the feature, our pictures and
//!   input copies are released; the title's presents go the plain way, as
//!   in a run that never had frame generation;
//! - from one count to another: our pictures are made again for the new count
//!   and the next evaluation starts anew;
//! - from one generator to the other: the other's feature is made at the
//!   next frame with inputs, and the one before goes once the lists that
//!   named it have run; the generation starts anew.
//!
//! A generator given up after failures ([`give_up`]) goes off at the next
//! present and stays off: a count asked of it later is not taken, and
//! [`offered`] says why. A feature a generator refuses to make is not asked
//! of it again for the same picture, render size and flags; it steps aside
//! meanwhile, and the other does not take over.

mod streamlined;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once, OnceLock};
use std::time::{Duration, Instant};

use tempo_core::vendor::Lack;
use tempo_theme::text::{tr, trf};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_FENCE_FLAG_NONE, D3D12_HEAP_FLAG_NONE,
    D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
    D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_FLAG_NONE,
    D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE,
    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
    D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET,
    D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATES, ID3D12CommandAllocator,
    ID3D12Fence, ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain3;
use windows::core::Interface;

use crate::camera::{self, Camera, View, single};
use crate::host::{Host, HostList, transition};
use crate::object::This;

/// The most frames generated to one of the title's (a 4x rate).
const MOST_GENERATED: u32 = 3;

/// The state our input copies are in between the lists that use them.
const INPUT_REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;

/// The state our pictures (the kept frame and the generated ones) are in
/// between the lists that use them: the two they are shown from, a copy
/// where a picture has the window's size and nothing lies over it, a draw
/// where not.
const PICTURE_REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATES(
    D3D12_RESOURCE_STATE_COPY_SOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0,
);

/// The state our copies of the planes over the picture are in between the
/// lists that use them: the one they are drawn from.
const OVER_REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;

/// Evaluations that fail in a row before a generator is given up for the
/// run.
const FAILURES_TO_GIVE_UP: u32 = 8;

/// The frames FSR generates to one of the title's: the one between two of
/// them (`frame-interpolation.md`).
const FSR_MOST: u32 = 1;

/// What generates the frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generator {
    /// NVIDIA's, through Streamline, which also shows the frames
    /// ([`streamlined`]).
    Dlss,
    /// AMD's, through its FidelityFX runtime ([`crate::fsrfg`]).
    Fsr,
    /// The layer's own, from the title's motion vectors ([`crate::mvfg`]).
    Mvfg,
}

/// The generators.
const GENERATORS: usize = 3;

impl Generator {
    const ALL: [Generator; GENERATORS] = [Generator::Dlss, Generator::Fsr, Generator::Mvfg];

    fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            Generator::Dlss => "DLSS",
            Generator::Fsr => "FSR",
            Generator::Mvfg => "MVFG",
        }
    }
}

/// The count last given to [`ask`].
static ASKED: AtomicU32 = AtomicU32::new(0);

/// The generator last given to [`ask_generator`]: 1 DLSS, 2 FSR, 3 MVFG, 0 the
/// default.
static ASKED_GENERATOR: AtomicU32 = AtomicU32::new(0);

/// [`prepare`]'s findings by generator: the most frames it generates to one
/// of the title's, or why it is not there.
static OFFERED: [OnceLock<Result<u32, String>>; GENERATORS] =
    [const { OnceLock::new() }; GENERATORS];

/// The versions of FSR frame generation AMD's runtime offers on the card,
/// newest first; and the one it runs for the last context made.
static FSR_VERSIONS: OnceLock<Vec<String>> = OnceLock::new();
static FSR_RUNS: Mutex<Option<String>> = Mutex::new(None);

/// Why a generator was given up for the run, once it was.
static GAVE_UP: [OnceLock<String>; GENERATORS] = [const { OnceLock::new() }; GENERATORS];

/// Why a generator [`prepare`] found not there is not, where files or the card are why; Intel's
/// ([`crate::xefg`]) after the others.
static LACKS: [OnceLock<Lack>; GENERATORS + 1] = [const { OnceLock::new() }; GENERATORS + 1];
const XESS: usize = GENERATORS;

/// Frame generation does without [`prepare`] only where the layer does not
/// answer the title's upscaler.
const NO_UPSCALER: &str = "the layer does not answer the title's upscaler, and the frame's depth and motion vectors come from its dispatch";

const NO_CAMERA_HOOK: &str = "no hook for this build (the title's viewport records): no camera";

/// What [`prepare`] found for `generator`; DLSS's most as the driver has it
/// now, which it may say only once it generates.
fn found(generator: Generator) -> Option<Result<u32, String>> {
    let found = OFFERED[generator.index()].get()?;
    Some(match generator {
        Generator::Dlss => found.clone().and_then(|_| available_dlss()),
        _ => found.clone(),
    })
}

/// `generator` can generate in this run.
fn can(generator: Generator) -> bool {
    GAVE_UP[generator.index()].get().is_none() && matches!(found(generator), Some(Ok(_)))
}

/// Why `generator` cannot generate in this run, for the settings menu: as it was found at the
/// start. `None` where it can, or where the reason is neither (one given up after failures, no
/// camera for this build of the title): [`status`] says it is not there, the log why.
pub fn lack(generator: Generator) -> Option<Lack> {
    LACKS[generator.index()].get().copied()
}

/// The same of XeSS's: that it is refused by the card is known only once it was asked for at a
/// start.
pub fn xess_lack() -> Option<Lack> {
    let refused = crate::xefg::refused().then_some(Lack::Card);
    LACKS[XESS].get().copied().or(refused)
}

/// The settings menu itself says why no frames are generated: of the generator asked for, and of
/// those that would stand in for it.
fn told() -> bool {
    let lacks = |generator| lack(generator).is_some();
    let neither = lacks(Generator::Dlss) && lacks(Generator::Fsr);
    match ASKED_GENERATOR.load(Relaxed) {
        1 if crate::vendor::vendor() == crate::vendor::NVIDIA => lacks(Generator::Dlss),
        2 => lacks(Generator::Fsr),
        3 => false,
        5 => neither && xess_lack().is_some(),
        _ => neither,
    }
}

/// The most frames `generator` can generate to one of the title's, or why
/// it cannot in this run.
fn offered_by(generator: Generator) -> Result<u32, String> {
    if let Some(why) = GAVE_UP[generator.index()].get() {
        return Err(format!("given up for the rest of the run: {why}"));
    }
    found(generator).unwrap_or_else(|| Err(NO_UPSCALER.to_owned()))
}

/// The swap chain's back buffers for frame generation that shows up to
/// `most` generated frames and the title's own for each of its frames:
/// two where it is one (2x) or none, else one more than the frames shown
/// per frame of the title (3x: 4, 4x: 5), so that presents at even steps
/// do not wait on a buffer the screen still holds.
fn buffers_for(most: u32) -> u32 {
    if most > 1 { most + 2 } else { 2 }
}

/// The swap chain's back buffers with Streamline's frame generation: the two
/// of one without, and one more. (What it shows the generated frames from is
/// its own.)
const STREAMLINE_BUFFERS: u32 = 3;

/// The swap chain's back buffers by what generates in this run ([`prepare`]
/// runs before the swap chain is made).
pub(crate) fn swap_chain_buffers() -> u32 {
    if through_streamline() {
        return STREAMLINE_BUFFERS;
    }
    // MVFG makes up to 4x on any card: its count where it is the one named.
    buffers_for(if ASKED_GENERATOR.load(Relaxed) == 3 {
        found(Generator::Mvfg).and_then(Result::ok).unwrap_or(1)
    } else {
        1
    })
}

/// DLSS is to generate frames: the swap chain has to be one of its own
/// ([`crate::streamline::generation::load`]), and Reflex on.
pub(crate) fn through_streamline() -> bool {
    let (generator, count) = wanted();
    generator == Generator::Dlss && count > 0 && !crate::xefg::on()
}

/// The generator [`ask_generator`] named; unless it named one, DLSS where it
/// can generate, else FSR where it can.
fn chosen() -> Generator {
    let nvidia = crate::vendor::vendor() == crate::vendor::NVIDIA;
    pick(ASKED_GENERATOR.load(Relaxed), nvidia, can)
}

/// The generator for the one `asked` for by its number, by whether the card is NVIDIA's and which
/// `can` generate. The settings' pages go by the same rule (`tempo_game::settings::Here`).
pub fn pick(asked: u32, nvidia: bool, can: impl Fn(Generator) -> bool) -> Generator {
    match asked {
        1 if nvidia => Generator::Dlss,
        2 => Generator::Fsr,
        3 => Generator::Mvfg,
        // DLSS asked on another card (AMD, Intel), where it is not there: FSR's
        _ if !can(Generator::Dlss) && can(Generator::Fsr) => Generator::Fsr,
        _ => Generator::Dlss,
    }
}

/// The generator that generates when frames are asked for, and the most
/// frames it can generate to one of the title's; or why there is no frame
/// generation in this run (no upscaler of the layer's, no camera hook, no
/// Streamline, no AMD runtime, given up after failures, ...).
pub fn offered() -> Result<(Generator, u32), String> {
    let generator = chosen();
    offered_by(generator)
        .map(|most| (generator, most))
        .map_err(|why| {
            if ASKED_GENERATOR.load(Relaxed) == 0 {
                let fsr = offered_by(Generator::Fsr).err().unwrap_or_default();
                format!("DLSS: {why}; FSR: {fsr}")
            } else {
                format!("{}: {why}", generator.name())
            }
        })
}

/// Asks for `count` frames generated to each of the title's (0: off), from
/// any thread at any time; taken at the title's next present. What will be
/// generated: `count` within what [`offered`] says, 0 where it offers none.
pub fn ask(count: u32) -> u32 {
    ASKED.store(count.min(MOST_GENERATED), Relaxed);
    wanted().1
}

/// Asks for a generator (1 DLSS, 2 FSR, 3 MVFG, 5 XeSS; `None`: the default,
/// DLSS where it can generate, else FSR), from any thread at any time; taken
/// at the title's next present. XeSS only generates where it was asked for
/// when the host device was made ([`crate::xefg`], whose swap chain it is;
/// asked without it, the default generates).
pub fn ask_generator(which: Option<u32>) {
    ASKED_GENERATOR.store(which.unwrap_or_default(), Relaxed);
}

/// The pictures XeSS is to show for each of the title's (2 to 4) where it is
/// the generator asked for and frames are to be generated, else 0. Read
/// once, when the host device is made ([`crate::xefg`]).
pub(crate) fn asked_xess_multiplier() -> u32 {
    if ASKED_GENERATOR.load(Relaxed) != 5 {
        return 0;
    }
    match asked() {
        n @ 1..=3 => n + 1,
        _ => 0,
    }
}

/// For the settings menu: how frame generation stands against what was
/// asked for, and which generator generates; empty while none is asked for.
pub fn status() -> String {
    use crate::upscale::{in_use, not_available};
    if crate::xefg::presents() {
        let mut said = vec![tr("status.xess_until_the_game_closes").to_owned()];
        if let Some((version, shown)) = crate::xefg::status() {
            said.insert(0, in_use(&format!("XeSS {version} {shown}x")));
        }
        if let Some((_, most)) = crate::xefg::capped() {
            said.push(trf("status.its_most", &[&most]));
        }
        return said.join(" ");
    }
    let asked = asked();
    // (without the layer's upscaler, whose dispatch gives the inputs, the option is not listed:
    // as the title was last told, without fixing what it is told first)
    if asked == 0 || !crate::upscale::on() {
        return String::new();
    }
    let Ok((generator, most)) = offered() else {
        if told() {
            return String::new();
        }
        return not_available(match ASKED_GENERATOR.load(Relaxed) {
            0 => tr("settings.frame_generation.label"),
            _ => chosen().name(),
        });
    };
    let count = asked.min(most);
    let mut said = Vec::new();
    if (running(), generated_each()) == (Some(generator), count) {
        let name = match generator {
            Generator::Fsr => format!("FSR {}", fsr_version()),
            _ => generator.name().to_owned(),
        };
        said.push(in_use(&format!("{name} {}x", count + 1)));
    }
    if asked > most {
        said.push(trf("status.its_most", &[&(most + 1)]));
    }
    said.join(" ")
}

/// The version of FSR frame generation that runs: the one AMD's runtime
/// named for the last context made, else the newest it offers, which it
/// makes unless told otherwise.
fn fsr_version() -> String {
    held(&FSR_RUNS).clone().unwrap_or_else(|| {
        FSR_VERSIONS
            .get()
            .and_then(|v| v.first())
            .map_or_else(|| "?".to_owned(), |v| format!("{v} (offered)"))
    })
}

/// What was asked for: frames generated to each of the title's (0: off).
pub fn asked() -> u32 {
    ASKED.load(Relaxed)
}

/// The generator asked for, and the count asked for within what it offers.
fn wanted() -> (Generator, u32) {
    let generator = chosen();
    match found(generator) {
        Some(Ok(most)) if can(generator) => (generator, asked().min(most)),
        _ => (generator, 0),
    }
}

/// The frames generated to each of the title's as of its last present (0:
/// off), and the generator (its index and one; 0: off); changed only by
/// [`switch`], under the lock of [`PRESENTING`], which holds a presenting
/// side exactly while they are not 0.
static GENERATED_EACH: AtomicU32 = AtomicU32::new(0);
static RUNNING: AtomicU32 = AtomicU32::new(0);

/// The frames generated to each of the title's now (0: off).
pub fn generated_each() -> u32 {
    GENERATED_EACH.load(Relaxed)
}

/// The generator that generates now.
pub fn running() -> Option<Generator> {
    Generator::ALL
        .into_iter()
        .find(|g| g.index() as u32 + 1 == RUNNING.load(Relaxed))
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Asks each generator whether it is there, and keeps the answers for
/// [`offered`]: Streamline, set up when the host device was made, and AMD's
/// runtime, once [`crate::ffx::prepare`] loaded it.
/// The lines to print: each generator's answer, and what frame generation
/// starts with.
pub fn prepare() -> Vec<String> {
    let mut lines = Vec::new();
    for generator in Generator::ALL {
        let found = OFFERED[generator.index()]
            .get_or_init(|| match generator {
                Generator::Dlss => available_dlss(),
                Generator::Fsr => available_fsr(),
                Generator::Mvfg => available_mvfg(),
            })
            .clone();
        // (without the camera none can, whatever its files)
        if found.is_err() && camera::is_read() {
            LACKS[generator.index()].get_or_init(|| match generator {
                Generator::Dlss => crate::dlss::lack(),
                _ => tempo_core::vendor::FSR.lack(),
            });
        }
        let name = generator.name();
        lines.push(match found {
            Ok(most) => format!(
                "frame generation by {name} available: at most {most} generated to each frame of the title ({}x){}",
                most + 1,
                match generator {
                    Generator::Dlss | Generator::Mvfg => String::new(),
                    Generator::Fsr => format!("; versions {}", FSR_VERSIONS.get().map_or(String::new(), |v| v.join(", "))),
                }
            ),
            Err(why) => format!("frame generation by {name} not there: {why}"),
        });
    }
    if tempo_core::vendor::XESS.lack() == Lack::Files {
        LACKS[XESS].get_or_init(|| Lack::Files);
    }
    let ((generator, start), asked) = (wanted(), asked());
    let name = generator.name();
    lines.push(format!(
        "frame generation {}; changed in the layer's menu, made at the first present it is on for",
        match start {
            0 => "off at the start".to_owned(),
            n if n < asked => format!(
                "by {name} at the start, {n} generated to each frame ({}x; asked {}x)",
                n + 1,
                asked + 1
            ),
            n => format!(
                "by {name} at the start, {n} generated to each frame ({}x)",
                n + 1
            ),
        },
    ));
    lines
}

/// The most frames DLSS generates to one of the title's, or why it is not
/// there.
fn available_dlss() -> Result<u32, String> {
    if !camera::is_read() {
        return Err(NO_CAMERA_HOOK.to_owned());
    }
    crate::streamline::generation::offered().map(|most| most.min(MOST_GENERATED))
}

/// The layer's own generator needs only the frame's inputs, which come with
/// the title's upscaler dispatch.
fn available_mvfg() -> Result<u32, String> {
    if !camera::is_read() {
        return Err(NO_CAMERA_HOOK.to_owned());
    }
    Ok(crate::mvfg::MOST)
}

/// The most frames FSR generates to one of the title's, or why it is not
/// there: AMD's runtime, and a version of its frame generation for the card.
fn available_fsr() -> Result<u32, String> {
    crate::ffx::prepare().map_err(|why| format!("AMD's FidelityFX runtime is not there: {why}"))?;
    if !camera::is_read() {
        return Err(NO_CAMERA_HOOK.to_owned());
    }
    let versions: Vec<String> = crate::ffx::versions(crate::ffx::CREATE_FRAMEGENERATION)
        .into_iter()
        .map(|(_, name)| name)
        .collect();
    if versions.is_empty() {
        return Err("AMD's FidelityFX runtime offers no frame generation on this card".to_owned());
    }
    let _ = FSR_VERSIONS.set(versions);
    Ok(FSR_MOST)
}

/// What the layer's answer to the title's upscaler dispatch (DLSS's or
/// FSR's) knows of the frame.
pub(crate) struct Dispatched {
    /// The title's depth and motion vector textures.
    pub depth: This,
    pub vectors: This,
    pub render: [u32; 2],
    pub upscale: [u32; 2],
    pub vectors_scale: [f32; 2],
    /// As passed to the upscaler, in render pixels.
    pub jitter: [f32; 2],
    pub reset: bool,
    /// The two plane distances of the description (the title swaps them
    /// when its depth is inverted) and its vertical field of view, radians.
    pub planes: [f32; 2],
    pub fov: f32,
    pub depth_inverted: bool,
    pub vectors_jittered: bool,
    pub vectors_at_output: bool,
}

/// Our copies of a frame's depth and motion vectors. Whoever names them in
/// a list holds a share until the list has run.
struct InputCopies {
    depth: ID3D12Resource,
    vectors: ID3D12Resource,
    /// Width, height and format of the title's two textures.
    made_for: [(u64, u32, i32); 2],
}

/// A frame's inputs, from its dispatch to its present.
pub(crate) struct Inputs {
    copies: Arc<InputCopies>,
    render: [u32; 2],
    /// The part of the motion vector texture the frame uses.
    vectors_size: [u32; 2],
    vectors_scale: [f32; 2],
    jitter: [f32; 2],
    reset: bool,
    planes: [f32; 2],
    fov: f32,
    depth_inverted: bool,
    vectors_jittered: bool,
    vectors_at_output: bool,
    camera: Option<Camera>,
}

impl Inputs {
    /// The title's camera, if it is the dispatch's ([`View::of`]).
    fn view(&self) -> Option<View> {
        let view = self
            .camera
            .as_ref()
            .and_then(|camera| View::of(camera, self.planes, self.fov, self.depth_inverted));
        static SAID: AtomicBool = AtomicBool::new(false);
        if view.is_none() && !SAID.swap(true, Relaxed) {
            tracing::warn!(
                camera = ?self.camera,
                planes = ?self.planes,
                fov = self.fov,
                "frame generation: the title's viewport record is not the camera of its upscaler dispatch (no \
                 record, axes not of length one and at right angles, or other planes or field of view); such frames \
                 are presented as they are (said once; counted)"
            );
        }
        view
    }
}

/// Pairs of copies taken in turn, one a frame ([`input_copies`]).
const COPY_SETS: usize = 4;

/// Our copies, all made for the same two textures of the title, and the
/// next to write. A frame's copies are written while the work of an
/// earlier frame may still read its own: Streamline's frame generation
/// reads its tags on the card in work of its own, on its own queue and
/// later than the present when frames run long, and a pair written again
/// under that read races it across queues. Taken in turn, a pair is
/// written again only [`COPY_SETS`] frames after it was last given.
struct CopySets {
    sets: Vec<Arc<InputCopies>>,
    next: usize,
}

static COPIES: Mutex<CopySets> = Mutex::new(CopySets {
    sets: Vec::new(),
    next: 0,
});

/// Inputs by the title list their dispatch was recorded into, until that
/// list is submitted; and whether there are any.
static PENDING: Mutex<Vec<(usize, Inputs)>> = Mutex::new(Vec::new());
static PENDING_ANY: AtomicBool = AtomicBool::new(false);

/// The inputs of the dispatch last submitted, until a present takes them.
static SUBMITTED: Mutex<Option<Inputs>> = Mutex::new(None);

// Since the last report.
/// By generator ([`Generator::index`]).
static GENERATED: [AtomicU64; GENERATORS] = [const { AtomicU64::new(0) }; GENERATORS];
static PRESENTED: AtomicU64 = AtomicU64::new(0);
static TITLE_FRAMES: AtomicU64 = AtomicU64::new(0);
/// As [`PRESENTED`], [`TITLE_FRAMES`] and [`DROPPED`] (by the layer's own
/// presenting), never reset: for [`say_running`].
static PRESENTS_RUN: AtomicU64 = AtomicU64::new(0);
static FRAMES_RUN: AtomicU64 = AtomicU64::new(0);
static DROPPED_RUN: AtomicU64 = AtomicU64::new(0);

/// `n` generated pictures let go unshown.
fn dropped(n: u64) {
    DROPPED.fetch_add(n, Relaxed);
    DROPPED_RUN.fetch_add(n, Relaxed);
}
/// By generator.
static FAILED: [AtomicU64; GENERATORS] = [const { AtomicU64::new(0) }; GENERATORS];
static NO_INPUTS: AtomicU64 = AtomicU64::new(0);
static NO_CAMERA: AtomicU64 = AtomicU64::new(0);
static STEPPED_ASIDE: AtomicU64 = AtomicU64::new(0);
static RESETS: AtomicU64 = AtomicU64::new(0);
static LATE: AtomicU64 = AtomicU64::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static COPIED: AtomicU64 = AtomicU64::new(0);
static UNSUBMITTED: AtomicU64 = AtomicU64::new(0);
/// Since the start; by generator.
static FEATURES: AtomicU64 = AtomicU64::new(0);
static COPIES_MADE: AtomicU64 = AtomicU64::new(0);

fn describe(texture: &ID3D12Resource) -> (D3D12_RESOURCE_DESC, (u64, u32, i32)) {
    // SAFETY: a live resource.
    let desc = unsafe { texture.GetDesc() };
    (desc, (desc.Width, desc.Height, desc.Format.0))
}

/// A texture of ours like `desc`, in `state`.
pub(crate) fn texture(
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    let host = crate::host::host()?;
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    match unsafe {
        host.device.par_made(2).CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            desc,
            state,
            None,
            &mut made,
        )
    } {
        Ok(()) => made.inspect(|t| {
            crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &heap, t);
            crate::residency::set_resource(&host.device, t, crate::residency::Priority::Critical);
        }),
        Err(e) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(
                    error = %e,
                    width = desc.Width,
                    height = desc.Height,
                    format = desc.Format.0,
                    "frame generation: a texture of ours could not be made (said once)"
                );
            }
            None
        }
    }
}

/// Our copies for a depth and a motion vector texture of the title: the
/// ones there are if they fit, else new ones.
fn input_copies(depth: &ID3D12Resource, vectors: &ID3D12Resource) -> Option<Arc<InputCopies>> {
    let (depth_desc, depth_key) = describe(depth);
    let (vectors_desc, vectors_key) = describe(vectors);
    let mut slot = held(&COPIES);
    if slot
        .sets
        .first()
        .is_some_and(|c| c.made_for != [depth_key, vectors_key])
    {
        // Made for other textures: let go here; whoever still holds a pair
        // keeps it ([`streamlined`], the lists).
        slot.sets.clear();
        slot.next = 0;
    }
    if slot.sets.len() >= COPY_SETS {
        let at = slot.next % COPY_SETS;
        slot.next = at + 1;
        return Some(slot.sets[at].clone());
    }
    // As the title's, less what only its own use needs: a copy is written
    // by copies and read by the feature.
    let like = |mut desc: D3D12_RESOURCE_DESC| {
        desc.Alignment = 0;
        desc.Flags &= D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
        desc
    };
    let made = Arc::new(InputCopies {
        depth: texture(&like(depth_desc), INPUT_REST)?,
        vectors: texture(&like(vectors_desc), INPUT_REST)?,
        made_for: [depth_key, vectors_key],
    });
    COPIES_MADE.fetch_add(1, Relaxed);
    tracing::debug!(
        depth = format_args!("{}x{} format {}", depth_key.0, depth_key.1, depth_key.2),
        motion_vectors = format_args!(
            "{}x{} format {}",
            vectors_key.0, vectors_key.1, vectors_key.2
        ),
        "frame generation: copies of the frame's depth and motion vectors made"
    );
    slot.sets.push(made.clone());
    slot.next = slot.sets.len() % COPY_SETS;
    Some(made)
}

/// The title's upscaler dispatch was answered on `list`, the host side of
/// `title_list`: the frame's depth and motion vectors are copied where the
/// dispatch stands, and its camera is read.
pub(crate) fn dispatched(list: &HostList, title_list: This, d: &Dispatched) {
    if generated_each() == 0 && !crate::xefg::presents() {
        return;
    }
    let _zone = tempo_tracy::zone!("frame generation: copy the frame's inputs");
    let (Some(depth), Some(vectors)) = (
        crate::resource::host_resource(d.depth),
        crate::resource::host_resource(d.vectors),
    ) else {
        return;
    };
    let Some(copies) = input_copies(depth, vectors) else {
        return;
    };
    const COPY_SOURCE: u32 = 0x800;
    crate::list::uses(list, d.depth, COPY_SOURCE);
    crate::list::uses(list, d.vectors, COPY_SOURCE);
    // SAFETY: an open host list; the title's two textures in the layouts
    // it hands them to its upscaler in, which shaders read and so a copy
    // may (`crate::barriers`); our two, which every list leaves in their
    // state of rest.
    unsafe {
        list.list.ResourceBarrier(&[
            transition(&copies.depth, INPUT_REST, D3D12_RESOURCE_STATE_COPY_DEST),
            transition(&copies.vectors, INPUT_REST, D3D12_RESOURCE_STATE_COPY_DEST),
        ]);
        list.list.CopyResource(&copies.depth, depth);
        list.list.CopyResource(&copies.vectors, vectors);
        list.list.ResourceBarrier(&[
            transition(&copies.depth, D3D12_RESOURCE_STATE_COPY_DEST, INPUT_REST),
            transition(&copies.vectors, D3D12_RESOURCE_STATE_COPY_DEST, INPUT_REST),
        ]);
    }
    list.hold(Box::new(copies.clone()));
    COPIED.fetch_add(1, Relaxed);
    let inputs = Inputs {
        copies,
        render: d.render,
        vectors_size: if d.vectors_at_output {
            d.upscale
        } else {
            d.render
        },
        vectors_scale: d.vectors_scale,
        jitter: d.jitter,
        reset: d.reset,
        planes: d.planes,
        fov: d.fov,
        depth_inverted: d.depth_inverted,
        vectors_jittered: d.vectors_jittered,
        vectors_at_output: d.vectors_at_output,
        camera: camera::read(),
    };
    let key = title_list as usize;
    let mut pending = held(&PENDING);
    // A list recorded again without having been submitted, and lists the
    // title threw away.
    pending.retain(|(k, _)| *k != key);
    if pending.len() >= 8 {
        pending.remove(0);
        UNSUBMITTED.fetch_add(1, Relaxed);
    }
    pending.push((key, inputs));
    PENDING_ANY.store(true, Relaxed);
}

/// The title submits `lists`, in this order, on the thread that presents:
/// on the card's queue now, or held by their queue and run by the next
/// present at the latest (`crate::queue::release_held`).
pub(crate) fn submitted(lists: &[This]) {
    if let Some(inputs) = taken(lists) {
        given(inputs);
    }
}

/// The inputs of the last upscaler dispatch among `lists`, which the title
/// submits in this order, taken from those that wait for their list. For a
/// submission another thread does later (`crate::behind`): that thread hands
/// them to [`given`] when it does the submission, so the present behind it
/// in the line finds its own frame's inputs and not those of a frame the
/// title has submitted since.
pub(crate) fn taken(lists: &[This]) -> Option<Inputs> {
    if !PENDING_ANY.load(Relaxed) {
        return None;
    }
    let mut pending = held(&PENDING);
    let mut last: Option<Inputs> = None;
    for &list in lists {
        if let Some(i) = pending.iter().position(|(k, _)| *k == list as usize) {
            let (_, mut inputs) = pending.remove(i);
            inputs.reset |= last.as_ref().is_some_and(|earlier| earlier.reset);
            last = Some(inputs);
        }
    }
    PENDING_ANY.store(!pending.is_empty(), Relaxed);
    last
}

/// The submission [`taken`] took `inputs` from is done: they are the next
/// present's.
pub(crate) fn given(mut inputs: Inputs) {
    let mut submitted = held(&SUBMITTED);
    // A dispatch no present took: its reset still counts.
    inputs.reset |= submitted.as_ref().is_some_and(|earlier| earlier.reset);
    *submitted = Some(inputs);
}

/// What XeSS frame generation ([`crate::xefg`]) takes of the frame the title presents next.
pub(crate) struct XefgInputs {
    pub(crate) depth: ID3D12Resource,
    pub(crate) vectors: ID3D12Resource,
    pub(crate) vectors_size: [u32; 2],
    pub(crate) vectors_scale: [f32; 2],
    pub(crate) jitter: [f32; 2],
    pub(crate) reset: bool,
    pub(crate) depth_inverted: bool,
    pub(crate) vectors_jittered: bool,
    pub(crate) vectors_at_output: bool,
    /// World to camera, and camera to clip without jitter.
    pub(crate) camera: Option<([[f32; 4]; 4], [[f32; 4]; 4])>,
}

/// The inputs of the frame submitted last, taken. Our copies rest in [`XEFG_INPUT_STATE`] between lists.
pub(crate) fn take_for_xefg() -> Option<XefgInputs> {
    let i = held(&SUBMITTED).take()?;
    let camera = i
        .view()
        .map(|v| (single(&v.from_world), single(&v.to_clip)));
    Some(XefgInputs {
        depth: i.copies.depth.clone(),
        vectors: i.copies.vectors.clone(),
        vectors_size: i.vectors_size,
        vectors_scale: i.vectors_scale,
        jitter: i.jitter,
        reset: i.reset,
        depth_inverted: i.depth_inverted,
        vectors_jittered: i.vectors_jittered,
        vectors_at_output: i.vectors_at_output,
        camera,
    })
}

/// The state our input copies rest in between lists.
pub(crate) const XEFG_INPUT_STATE: D3D12_RESOURCE_STATES = INPUT_REST;

/// A list of ours and its allocator, and our fence's value behind its
/// last run.
struct OwnList {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    sent: u64,
}

/// Lists of ours that run on the graphics queue, and what they name.
struct OwnLists {
    fence: ID3D12Fence,
    /// The value last signalled behind a list of ours.
    sent: u64,
    lists: Vec<OwnList>,
    /// Things lists of ours name, each until our fence passes its value.
    retiring: Vec<(u64, Box<dyn std::any::Any + Send>)>,
}

impl OwnLists {
    fn new(host: &Host) -> Option<OwnLists> {
        // SAFETY: plain object creation.
        let fence = unsafe {
            host.device
                .par_made(8)
                .CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE)
        }
        .ok()?;
        Some(OwnLists {
            fence,
            sent: 0,
            lists: Vec::new(),
            retiring: Vec::new(),
        })
    }

    /// Records with `record` into a list of ours whose last run has
    /// finished (a new one if none has), runs it on the graphics queue and
    /// signals our fence behind it. False if there was no list or it did
    /// not run.
    fn run(&mut self, host: &Host, record: impl FnOnce(&ID3D12GraphicsCommandList)) -> bool {
        // SAFETY: our fence.
        let finished = unsafe { self.fence.GetCompletedValue() };
        self.retiring.retain(|(value, _)| *value > finished);
        let index = match self.lists.iter().position(|l| l.sent <= finished) {
            Some(i) => i,
            None => {
                // SAFETY: plain object creation.
                let made = unsafe {
                    (|| -> windows::core::Result<OwnList> {
                        let allocator: ID3D12CommandAllocator = host
                            .device
                            .par_made(1)
                            .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                        let list: ID3D12GraphicsCommandList =
                            host.device.par_made(0).CreateCommandList(
                                0,
                                D3D12_COMMAND_LIST_TYPE_DIRECT,
                                &allocator,
                                None,
                            )?;
                        list.Close()?;
                        Ok(OwnList {
                            allocator,
                            list,
                            sent: 0,
                        })
                    })()
                };
                match made {
                    Ok(list) => {
                        self.lists.push(list);
                        self.lists.len() - 1
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "frame generation: no host list");
                        return false;
                    }
                }
            }
        };
        let own = &mut self.lists[index];
        // SAFETY: the list's last run has finished; `record` records into
        // an open list; the list is closed before it runs.
        let ran = unsafe {
            (|| -> windows::core::Result<()> {
                own.allocator.Reset()?;
                own.list.Reset(&own.allocator, None)?;
                record(&own.list);
                own.list.Close()?;
                host.run_own(&own.list, &self.fence, self.sent + 1)
            })()
        };
        match ran {
            Ok(()) => {
                self.sent += 1;
                own.sent = self.sent;
                true
            }
            Err(e) => {
                tracing::warn!(error = %e, "frame generation: a list of ours did not run");
                false
            }
        }
    }

    /// Keeps `thing` until the list of ours run last has finished.
    fn retire(&mut self, thing: Box<dyn std::any::Any + Send>) {
        self.retiring.push((self.sent, thing));
    }

    /// Waits until every list of ours has run (bounded: a removed device
    /// never signals).
    fn wait(&self) {
        let until = Instant::now() + Duration::from_secs(2);
        // SAFETY: our fence.
        while unsafe { self.fence.GetCompletedValue() } < self.sent && Instant::now() < until {
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

/// The pictures of ours a frame goes through: the title's own, kept until
/// it is shown, and the generated ones; and our copies of the planes the
/// title lays over its picture, each with the format it is read in.
struct Pictures {
    kept: ID3D12Resource,
    generated: Vec<ID3D12Resource>,
    over: Vec<(ID3D12Resource, DXGI_FORMAT)>,
    made_for: (u32, u32, i32),
    /// Width, height and format of each of the title's planes over it.
    over_for: Vec<(u64, u32, i32)>,
}

/// What a generator's feature is made for: one is made again when any of
/// it changes.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Made {
    generator: Generator,
    /// The pictures' width, height and format.
    picture: (u32, u32, i32),
    render: [u32; 2],
    /// FSR's creation flags ([`crate::fsrfg::flags`]); 0 for MVFG.
    flags: u32,
}

/// A generator's feature.
struct Feature {
    of: Of,
    made_for: Made,
}

enum Of {
    Fsr(crate::fsrfg::Context),
    Mvfg(crate::mvfg::Context),
}

/// One of our pictures to show.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Generated(usize),
    Kept,
}

/// A late pacer cannot display pictures at deadlines already passed.
/// Keep the newest one due, but never skip the title's own picture.
fn take_due(waiting: &mut VecDeque<(Instant, Shown)>, now: Instant) -> Option<(Shown, u64)> {
    let mut skipped = 0;
    while let Some(&(at, shown)) = waiting.front() {
        if at > now {
            break;
        }
        waiting.pop_front();
        if shown == Shown::Kept || waiting.front().is_none_or(|&(next, _)| next > now) {
            return Some((shown, skipped));
        }
        skipped += 1;
    }
    None
}

#[cfg(test)]
#[test]
fn late_pacer_skips_only_superseded_generated_pictures() {
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    let batch = || {
        VecDeque::from([
            (at(8), Shown::Generated(1)),
            (at(16), Shown::Generated(2)),
            (at(24), Shown::Kept),
        ])
    };
    let mut q = batch();
    assert!(take_due(&mut q, at(7)).is_none());
    for (ms, want) in [
        (8, Shown::Generated(1)),
        (16, Shown::Generated(2)),
        (24, Shown::Kept),
    ] {
        assert!(take_due(&mut q, at(ms)) == Some((want, 0)));
    }
    let mut q = batch();
    assert!(take_due(&mut q, at(17)) == Some((Shown::Generated(2), 1)));
    assert!(take_due(&mut q, at(24)) == Some((Shown::Kept, 0)));
    let mut q = batch();
    assert!(take_due(&mut q, at(40)) == Some((Shown::Kept, 2)));
    assert!(q.is_empty());
}

#[cfg(test)]
#[test]
fn a_count_past_what_the_card_generates_is_said() {
    // The fallback is said where something is generated, less than asked.
    assert_eq!(capped_key(Generator::Dlss, 3, 3), 0);
    assert_eq!(capped_key(Generator::Dlss, 1, 1), 0);
    assert_eq!(capped_key(Generator::Dlss, 3, 0), 0);
    let rtx40 = capped_key(Generator::Dlss, 3, 1);
    assert_ne!(rtx40, 0);
    assert_ne!(rtx40, capped_key(Generator::Dlss, 2, 1));
    assert_ne!(rtx40, capped_key(Generator::Fsr, 3, 1));
}

#[cfg(test)]
#[test]
fn generators_by_their_settings_number() {
    // The settings' frame_generator values: 1 dlss, 2 fsr, 3 mvfg.
    for (n, g) in [
        (1, Generator::Dlss),
        (2, Generator::Fsr),
        (3, Generator::Mvfg),
    ] {
        assert_eq!(Generator::ALL[n - 1], g);
        assert_eq!(g.index() + 1, n);
    }
    assert_eq!(crate::mvfg::MOST, MOST_GENERATED);
}

#[cfg(test)]
#[test]
fn swap_chain_has_a_buffer_for_each_shown_picture() {
    // 2x (and no frame generation): the two buffers as before.
    assert_eq!(buffers_for(0), 2);
    assert_eq!(buffers_for(1), 2);
    // 3x and 4x: the frames shown per frame of the title, and one more.
    assert_eq!(buffers_for(2), 4);
    assert_eq!(buffers_for(3), 5);
}

/// Everything the presenting side has, under one lock: the thread that
/// presents the title's frames and [`pacer`] take turns.
struct Presenting {
    swap_chain: IDXGISwapChain3,
    /// The size and format of the swap chain's buffers.
    window: ([u32; 2], DXGI_FORMAT),
    own: OwnLists,
    pictures: Option<Arc<Pictures>>,
    feature: Option<Arc<Feature>>,
    /// What a feature that could not be made was asked for: not asked again.
    refused: Option<Made>,
    /// The pictures still to show of the title's last frame, with their times.
    waiting: VecDeque<(Instant, Shown)>,
    /// The title's last present, and the time between its presents.
    last: Option<Instant>,
    interval: Duration,
    /// The next evaluation starts anew: the frame before it was not given
    /// to the feature.
    anew: bool,
    /// The time between the title's last two presents.
    step: Duration,
    failures: u32,
    /// The first generated picture of the title's last frame, until the card
    /// has made it: our fence's value behind it, and the title's present.
    /// The pictures that wait are shown at their steps from when it is made
    /// ([`pacer`]), not from the present: it is shown the moment it is made,
    /// a generation's time after the present, and the title's own picture,
    /// ready long before its time, would otherwise follow it by that much
    /// less than a step (short and long steps in turn).
    anchor: Option<(u64, Instant)>,
}

// SAFETY: host objects that are free-threaded (a swap chain, a fence, lists
// used by whoever holds the lock) and plain values.
unsafe impl Send for Presenting {}

static PRESENTING: Mutex<Option<Presenting>> = Mutex::new(None);

/// Told when [`Presenting::waiting`] gains a picture.
static WAITING: Condvar = Condvar::new();

impl Presenting {
    fn new(
        host: &Host,
        swap_chain: &IDXGISwapChain3,
        window: ([u32; 2], DXGI_FORMAT),
    ) -> Option<Presenting> {
        Some(Presenting {
            swap_chain: swap_chain.clone(),
            window,
            own: OwnLists::new(host)?,
            pictures: None,
            feature: None,
            refused: None,
            waiting: VecDeque::new(),
            last: None,
            interval: Duration::from_micros(33_333),
            anew: true,
            step: Duration::from_micros(33_333),
            failures: 0,
            anchor: None,
        })
    }

    /// Shows one of our pictures: put into the swap chain's buffer on a
    /// list of ours, with the planes over it, then presented.
    fn show(&mut self, host: &Host, shown: Shown) {
        let Some(pictures) = self.pictures.clone() else {
            return;
        };
        let source = match shown {
            Shown::Kept => &pictures.kept,
            Shown::Generated(i) => &pictures.generated[i],
        };
        // SAFETY: our swap chain.
        let back = unsafe {
            let index = self.swap_chain.GetCurrentBackBufferIndex();
            self.swap_chain.GetBuffer::<ID3D12Resource>(index)
        };
        let Ok(back) = back else { return };
        let (size, format) = self.window;
        // Copied where it has the window's size, drawn stretched where not.
        let whole = [pictures.made_for.0, pictures.made_for.1] == size
            && !crate::planes::exposure_active()
            && crate::planes::picture_part(size) == crate::planes::Part::whole(size);
        // The layer's panel over the picture, if one shows: its buffer.
        let mut panel = None;
        let ran = self.own.run(host, |list| {
            let mut state = D3D12_RESOURCE_STATE_PRESENT;
            let to = |state: &mut D3D12_RESOURCE_STATES, next: D3D12_RESOURCE_STATES| {
                if *state != next {
                    // SAFETY: an open list of ours and the swap chain's
                    // current buffer, in the state the list left it in.
                    unsafe { list.ResourceBarrier(&[transition(&back, *state, next)]) };
                    *state = next;
                }
            };
            // SAFETY: an open list of ours, the swap chain's current buffer
            // and textures of ours in their states of rest.
            unsafe {
                if whole {
                    to(&mut state, D3D12_RESOURCE_STATE_COPY_DEST);
                    list.CopyResource(&back, source);
                }
                if !whole || !pictures.over.is_empty() {
                    to(&mut state, D3D12_RESOURCE_STATE_RENDER_TARGET);
                    let made_for = DXGI_FORMAT(pictures.made_for.2);
                    // `TEMPO_PLANE_COMPOSITE=1`: the scene and one interface plane in one draw.
                    let composed = !whole
                        && match &pictures.over[..] {
                            [(ui, viewed)] => crate::planes::record_composite(
                                host,
                                list,
                                &back,
                                size,
                                format,
                                (source, made_for),
                                (ui, *viewed),
                            ),
                            _ => false,
                        };
                    if !composed {
                        if !whole {
                            crate::planes::record(
                                host, list, &back, size, format, source, made_for, false,
                            );
                        }
                        for (plane, viewed) in &pictures.over {
                            crate::planes::record(
                                host, list, &back, size, format, plane, *viewed, true,
                            );
                        }
                    }
                }
                if crate::overlay::shown() {
                    to(&mut state, D3D12_RESOURCE_STATE_COPY_DEST);
                    panel = crate::overlay::record(host, list, &back, format, size[0], size[1]);
                }
                to(&mut state, D3D12_RESOURCE_STATE_PRESENT);
            }
        });
        if let Some(panel) = panel {
            // Until that list has run (or at once, if it did not).
            self.own.retire(Box::new(panel));
        }
        if ran {
            self.present();
        }
    }

    fn present(&self) {
        let _zone = tempo_tracy::zone!("frame generation: swap chain Present");
        // SAFETY: our swap chain, whose current buffer a list on the queue writes.
        let (interval, flags) = crate::host::present_how();
        crate::host::presented(unsafe { self.swap_chain.Present(interval, flags) });
        PRESENTED.fetch_add(1, Relaxed);
        PRESENTS_RUN.fetch_add(1, Relaxed);
    }

    /// The title's next frame is here: of what still waits, the generated
    /// pictures are let go and the title's own picture is shown now.
    fn catch_up(&mut self, host: &Host) {
        self.anchor = None;
        let waiting = std::mem::take(&mut self.waiting);
        for (_, shown) in waiting {
            match shown {
                Shown::Generated(_) => {
                    dropped(1);
                }
                Shown::Kept => {
                    LATE.fetch_add(1, Relaxed);
                    self.show(host, Shown::Kept);
                }
            }
        }
    }

    /// Our pictures for a frame of this size and format, with `count`
    /// generated ones, and our copies for the planes `over` it.
    fn pictures_for(
        &mut self,
        size: [u32; 2],
        format: DXGI_FORMAT,
        count: usize,
        over: &[Over],
    ) -> Option<Arc<Pictures>> {
        let key = (size[0], size[1], format.0);
        let (over_descs, over_for): (Vec<_>, Vec<_>) =
            over.iter().map(|plane| describe(&plane.0.texture)).unzip();
        if let Some(p) = self
            .pictures
            .as_ref()
            .filter(|p| p.made_for == key && p.generated.len() == count && p.over_for == over_for)
        {
            return Some(p.clone());
        }
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let kept = texture(&desc, PICTURE_REST)?;
        let generated = (0..count)
            .map(|_| texture(&desc, PICTURE_REST))
            .collect::<Option<Vec<_>>>()?;
        // As the title's, less what only its own use needs: a copy is
        // written by copies and read by the draw.
        let over = over_descs
            .into_iter()
            .zip(over)
            .map(|(mut desc, plane)| {
                desc.Alignment = 0;
                desc.Flags = D3D12_RESOURCE_FLAG_NONE;
                Some((texture(&desc, OVER_REST)?, plane.1))
            })
            .collect::<Option<Vec<_>>>()?;
        let made = Arc::new(Pictures {
            kept,
            generated,
            over,
            made_for: key,
            over_for,
        });
        if let Some(old) = self.pictures.replace(made.clone()) {
            self.own.retire(Box::new(old));
        }
        Some(made)
    }
}

/// Makes the feature `made` names.
fn make_feature(made: Made) -> Option<Feature> {
    let _zone = tempo_tracy::zone!("frame generation: make the feature");
    let (picture, render) = (made.picture, made.render);
    // (What the feature takes of the card is in no pool of the account:
    // the system's figures around its making say it.)
    let memory = |when| {
        if let Some(host) = crate::host::host() {
            host.log_video_memory(when);
        }
    };
    memory("right before the frame generation feature is made");
    let of = match made.generator {
        // Streamline makes its own: never asked here.
        Generator::Dlss => None,
        generator @ Generator::Fsr => match crate::fsrfg::Context::make(
            [picture.0, picture.1],
            DXGI_FORMAT(picture.2),
            render,
            made.flags,
        ) {
            Ok(context) => Some(Of::Fsr(context)),
            Err(why) => {
                tracing::error!(
                    picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
                    render = format_args!("{}x{}", render[0], render[1]),
                    flags = format_args!("{:#x}", made.flags),
                    "{} frame generation: {why}; the title's frames are presented as they are",
                    generator.name()
                );
                None
            }
        },
        Generator::Mvfg => {
            match crate::mvfg::Context::make([picture.0, picture.1], DXGI_FORMAT(picture.2), render)
            {
                Ok(context) => Some(Of::Mvfg(context)),
                Err(why) => {
                    tracing::error!(
                        picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
                        render = format_args!("{}x{}", render[0], render[1]),
                        "MVFG frame generation: {why}; the title's frames are presented as they are"
                    );
                    None
                }
            }
        }
    };
    memory("right after the frame generation feature is made");
    let of = of?;
    FEATURES.fetch_add(1, Relaxed);
    match &of {
        Of::Fsr(context) => {
            if made.generator == Generator::Fsr {
                *held(&FSR_RUNS) = Some(context.provider.clone());
            }
            tracing::info!(
                picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
                render = format_args!("{}x{}", render[0], render[1]),
                flags = format_args!("{:#x}", made.flags),
                version = %context.provider,
                card_memory_mb = context.memory / (1 << 20),
                "{} frame generation: context made",
                made.generator.name()
            );
        }
        Of::Mvfg(context) => tracing::info!(
            picture = format_args!("{}x{} format {}", picture.0, picture.1, picture.2),
            render = format_args!("{}x{}", render[0], render[1]),
            card_memory_mb = context.memory / (1 << 20),
            generated_each = generated_each(),
            "MVFG frame generation: context made"
        ),
    }
    Some(Feature { of, made_for: made })
}

/// A plane the title lays over its picture (a title texture's host copy)
/// and the format it is read in.
pub(crate) type Over<'a> = (&'a crate::resource::HostTexture, DXGI_FORMAT);

/// `generator` goes off at the title's next present ([`switch`]) and stays
/// off: what failed would fail again.
fn give_up(generator: Generator, why: std::fmt::Arguments) {
    if GAVE_UP[generator.index()].set(why.to_string()).is_ok() {
        let after = if ASKED_GENERATOR.load(Relaxed) == 0 {
            "the other generator takes over where it can"
        } else {
            "the title's frames are presented as they are"
        };
        tracing::error!(
            "{} frame generation is off for the rest of the run: {why}; {after}",
            generator.name()
        );
    }
}

/// Inputs gathered so far are let go: no present takes them.
fn forget_inputs() {
    held(&PENDING).clear();
    PENDING_ANY.store(false, Relaxed);
    *held(&SUBMITTED) = None;
    let mut copies = held(&COPIES);
    copies.sets.clear();
    copies.next = 0;
}

/// Takes up `wanted`, the generator and count asked for, at this present
/// of the title's where they are not the ones in use (the module's comment
/// says what each change does); the count in use after.
fn switch(
    presenting: &mut Option<Presenting>,
    host: &Host,
    swap_chain: &IDXGISwapChain3,
    window: ([u32; 2], DXGI_FORMAT),
    (generator, wanted): (Generator, u32),
) -> u32 {
    let current = generated_each();
    if wanted == current && (wanted == 0 || running() == Some(generator)) {
        return current;
    }
    if wanted == 0 {
        if let Some(mut p) = presenting.take() {
            // The last frame's own picture before the caller presents this
            // one; then nothing of ours runs when all of it is released.
            p.catch_up(host);
            p.own.wait();
        }
        forget_inputs();
        GENERATED_EACH.store(0, Relaxed);
        RUNNING.store(0, Relaxed);
        tracing::info!("frame generation: off; the title's frames are presented as they are");
        return 0;
    }
    match presenting {
        Some(p) => {
            p.anew = true;
            p.failures = 0;
        }
        None => {
            // Of frames before it was on, and maybe of one long before.
            forget_inputs();
            let Some(made) = Presenting::new(host, swap_chain, window) else {
                give_up(generator, format_args!("no fence"));
                return 0;
            };
            *presenting = Some(made);
            static PACER: Once = Once::new();
            PACER.call_once(|| {
                let _ = std::thread::Builder::new()
                    .name("tempo-frame-pacer".into())
                    .spawn(pacer);
            });
        }
    }
    GENERATED_EACH.store(wanted, Relaxed);
    RUNNING.store(generator.index() as u32 + 1, Relaxed);
    tracing::info!(
        generated_each = wanted,
        "{} frame generation: on, {wanted} generated to each frame of the title ({}x)",
        generator.name(),
        wanted + 1
    );
    wanted
}

static MENU: OnceLock<fn() -> bool> = OnceLock::new();

/// Sets what says whether a menu of the title's covers the screen.
pub fn set_menu(shows: fn() -> bool) {
    let _ = MENU.set(shows);
}

/// Whether a menu covers the screen, the title's or the layer's.
fn behind_a_menu() -> bool {
    crate::overlay::blurred() || MENU.get().is_some_and(|shows| shows())
}

/// The title presents `shown` (a title texture's host copy of `size`)
/// with the planes `over` it, in a window of `window`; `format` is the
/// swap chain's, which fits `shown`. True: its picture is shown by us,
/// after the frames generated before it. False: the caller presents it as
/// it always did (`plain`: it has to, the frame is read back at once), and
/// nothing of ours waits to be shown.
#[allow(clippy::too_many_arguments)]
pub(crate) fn present(
    host: &Host,
    swap_chain: &IDXGISwapChain3,
    shown: &crate::resource::HostTexture,
    over: &[Over],
    size: [u32; 2],
    window: [u32; 2],
    format: DXGI_FORMAT,
    plain: bool,
) -> bool {
    // The frame's colour without the interface: this present's texture joins the
    // ring of textures the title presents, and the first copy submitted for it
    // since its last present, if any, is it (`crate::hudless`). Consumed
    // here whether or not this frame is generated: a copy of an earlier
    // frame's composite is never taken for a later one's.
    let hudless = crate::hudless::presented(&shown.texture);
    if crate::xefg::presents() {
        // Intel's swap chain generates (`crate::xefg`): one generator at a time.
        return false;
    }
    let target = wanted();
    say_capped(target);
    if through_streamline() {
        // Streamline's swap chain makes, shows and paces the frames at the
        // caller's own present. The layer's own generation goes off first.
        let mut presenting = held(&PRESENTING);
        if presenting.is_some() {
            let off = (target.0, 0);
            switch(&mut presenting, host, swap_chain, (window, format), off);
        }
        drop(presenting);
        let picture = (shown, over, hudless.as_ref());
        streamlined::present(host, picture, window, format, plain, target.1);
        return false;
    }
    // FSR or MVFG, shown by the layer; DLSS goes off first.
    streamlined::off();
    if target.1 == 0 && generated_each() == 0 {
        // Off, and nothing of ours is left.
        return false;
    }
    let mut presenting = held(&PRESENTING);
    let _zone = tempo_tracy::zone!("frame generation: present");
    let each = switch(&mut presenting, host, swap_chain, (window, format), target);
    if each == 0 {
        return false;
    }
    let generator = target.0;
    let Some(p) = presenting.as_mut() else {
        return false;
    };
    if p.swap_chain != *swap_chain {
        p.swap_chain = swap_chain.clone();
    }
    // What still waits is shown in the window as it was when it was made.
    p.catch_up(host);
    p.window = (window, format);
    TITLE_FRAMES.fetch_add(1, Relaxed);
    FRAMES_RUN.fetch_add(1, Relaxed);
    let now = Instant::now();
    if let Some(last) = p.last.replace(now) {
        p.step = now.duration_since(last);
        // Half the last step and half the one before: one long frame does
        // not double the next frame's steps.
        let step = p
            .step
            .clamp(Duration::from_millis(4), Duration::from_millis(100));
        p.interval = (p.interval + step) / 2;
    }
    let inputs = held(&SUBMITTED).take();
    // Why this frame is presented as it is, if it is.
    let aside = |p: &mut Presenting, counter: &AtomicU64| {
        counter.fetch_add(1, Relaxed);
        p.anew = true;
        false
    };
    if plain {
        return aside(p, &STEPPED_ASIDE);
    }
    let Some(inputs) = inputs else {
        return aside(p, &NO_INPUTS);
    };
    let Some(view) = inputs.view() else {
        return aside(p, &NO_CAMERA);
    };
    {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::debug!(
                camera = ?inputs.camera,
                render = format_args!("{}x{}", inputs.render[0], inputs.render[1]),
                motion_vectors = format_args!("{}x{} scale {} {}", inputs.vectors_size[0], inputs.vectors_size[1], inputs.vectors_scale[0], inputs.vectors_scale[1]),
                jitter = format_args!("{} {}", inputs.jitter[0], inputs.jitter[1]),
                depth_inverted = inputs.depth_inverted,
                picture = format_args!("{}x{} format {}", size[0], size[1], format.0),
                window = format_args!("{}x{}", window[0], window[1]),
                planes_over = over.len(),
                "frame generation: the first frame with inputs"
            );
        }
    }
    let failed = &FAILED[generator.index()];
    let picture = (size[0], size[1], format.0);
    let wanted = Made {
        generator,
        picture,
        render: inputs.render,
        flags: match generator {
            Generator::Dlss | Generator::Mvfg => 0,
            Generator::Fsr => crate::fsrfg::flags(
                inputs.depth_inverted,
                inputs.vectors_jittered,
                inputs.vectors_at_output,
                format,
            ),
        },
    };
    if p.refused == Some(wanted) {
        return aside(p, failed);
    }
    let Some(pictures) = p.pictures_for(size, format, each as usize, over) else {
        give_up(
            generator,
            format_args!("no textures for the generated frames"),
        );
        return aside(p, failed);
    };
    let reset = p.anew || inputs.reset;
    let mut feature = p.feature.clone().filter(|f| f.made_for == wanted);
    let mut made = None;
    // Why the generation failed, if it did.
    let mut failure: Option<String> = None;
    let swap_chain = p.swap_chain.as_raw();
    let frame_ms = p.step.as_secs_f32() * 1000.0;
    // The colour without the interface is only wanted where the interface is no
    // plane of the present ([`crate::hudless`]).
    let hudless = hudless.filter(|_| over.is_empty()).map(|of| of.picture);
    let ran = p.own.run(host, |list| {
        if feature.is_none() {
            made = Some(make_feature(wanted).map(Arc::new));
            feature = made.clone().flatten();
        }
        // SAFETY: an open list of ours; the title's textures, read where
        // the layouts they have hold a copy's read or bracketed to where
        // one does (`crate::barriers::bracket`); our pictures and copies in
        // their states of rest, which they are left in.
        unsafe {
            let (mut read, mut unread) =
                crate::barriers::bracket(shown, crate::barriers::ACCESS_COPY_SOURCE);
            for plane in over {
                let (there, from) =
                    crate::barriers::bracket(plane.0, crate::barriers::ACCESS_COPY_SOURCE);
                read.extend(there);
                unread.extend(from);
            }
            crate::barriers::record_textures(list, &read);
            list.ResourceBarrier(&[transition(
                &pictures.kept,
                PICTURE_REST,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
            list.CopyResource(&pictures.kept, &shown.texture);
            for ((ours, _), plane) in pictures.over.iter().zip(over) {
                list.ResourceBarrier(&[transition(
                    ours,
                    OVER_REST,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                )]);
                list.CopyResource(ours, &plane.0.texture);
                list.ResourceBarrier(&[transition(
                    ours,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    OVER_REST,
                )]);
            }
            crate::barriers::record_textures(list, &unread);
            list.ResourceBarrier(&[transition(
                &pictures.kept,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            )]);
            if let Some(feature) = &feature {
                let to_write: Vec<_> = pictures
                    .generated
                    .iter()
                    .map(|g| transition(g, PICTURE_REST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS))
                    .collect();
                list.ResourceBarrier(&to_write);
                // The colour without the interface, read by the evaluation
                // (ours, a copy's destination at rest).
                if let Some(hudless) = &hudless {
                    list.ResourceBarrier(&[transition(
                        hudless,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                    )]);
                }
                match &feature.of {
                    Of::Fsr(context) => {
                        let [right, up, forward, position] = view.axes();
                        let frame = crate::fsrfg::Frame {
                            swap_chain,
                            depth: &inputs.copies.depth,
                            vectors: &inputs.copies.vectors,
                            picture: &pictures.kept,
                            output: &pictures.generated[0],
                            size,
                            format,
                            render: inputs.render,
                            jitter: inputs.jitter,
                            vectors_scale: inputs.vectors_scale,
                            planes: inputs.planes,
                            fov: inputs.fov,
                            frame_ms,
                            reset,
                            position,
                            up,
                            right,
                            forward,
                            hudless: hudless.as_ref(),
                        };
                        failure = context.generate(list, &frame).err();
                    }
                    Of::Mvfg(context) => {
                        let frame = crate::mvfg::Frame {
                            depth: &inputs.copies.depth,
                            vectors: &inputs.copies.vectors,
                            picture: &pictures.kept,
                            outputs: &pictures.generated,
                            size,
                            format,
                            render: inputs.vectors_size,
                            vectors_scale: inputs.vectors_scale,
                            planes: inputs.planes,
                            depth_inverted: inputs.depth_inverted,
                            reset,
                        };
                        failure = context.generate(list, &frame).err();
                    }
                }
                let to_show: Vec<_> = pictures
                    .generated
                    .iter()
                    .map(|g| transition(g, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, PICTURE_REST))
                    .collect();
                list.ResourceBarrier(&to_show);
                if let Some(hudless) = &hudless {
                    list.ResourceBarrier(&[transition(
                        hudless,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                    )]);
                }
            }
            list.ResourceBarrier(&[transition(
                &pictures.kept,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                PICTURE_REST,
            )]);
        }
    });
    // What the list names, until it has run.
    p.own.retire(Box::new((
        pictures.clone(),
        inputs.copies.clone(),
        feature.clone(),
        hudless.clone(),
    )));
    match made {
        Some(Some(new)) => {
            if let Some(old) = p.feature.replace(new) {
                p.own.retire(Box::new(old));
            }
        }
        Some(None) => p.refused = Some(wanted),
        None => {}
    }
    if !ran {
        // Nothing of ours ran: the caller's copy shows the frame.
        give_up(generator, format_args!("a list of ours did not run"));
        return aside(p, failed);
    }
    if feature.is_none() || failure.is_some() {
        failed.fetch_add(1, Relaxed);
        if let Some(why) = failure {
            static SAID: [AtomicBool; GENERATORS] = [const { AtomicBool::new(false) }; GENERATORS];
            if !SAID[generator.index()].swap(true, Relaxed) {
                tracing::error!(
                    "{} frame generation: {why}; the frame is presented as it is (said once; counted)",
                    generator.name()
                );
            }
            p.failures += 1;
            if p.failures >= FAILURES_TO_GIVE_UP {
                give_up(
                    generator,
                    format_args!(
                        "{FAILURES_TO_GIVE_UP} generations failed in a row, the last: {why}"
                    ),
                );
            }
        }
        // The title's picture is in ours: shown from there, once.
        p.anew = true;
        p.show(host, Shown::Kept);
        return true;
    }
    p.failures = 0;
    p.anew = false;
    RESETS.fetch_add(u64::from(reset), Relaxed);
    GENERATED[generator.index()].fetch_add(u64::from(each), Relaxed);
    // The first generated frame now; the others and the title's own at
    // even steps of its frame time.
    p.show(host, Shown::Generated(0));
    // The steps start when the card has made that picture (`pacer`).
    p.anchor = pace_from_made().then_some((p.own.sent, now));
    let step = p.interval / (each + 1);
    for k in 1..each {
        p.waiting
            .push_back((now + step * k, Shown::Generated(k as usize)));
    }
    p.waiting.push_back((now + step * each, Shown::Kept));
    drop(presenting);
    WAITING.notify_one();
    say_running(generator, each);
    true
}

/// The count asked for is more than the generator gives on this card and
/// driver (4x asked of an RTX 40, of FSR): said once each time that
/// changes, with what is generated instead.
fn say_capped((generator, each): (Generator, u32)) {
    static SAID: AtomicU32 = AtomicU32::new(0);
    let asked = asked();
    let key = capped_key(generator, asked, each);
    if SAID.swap(key, Relaxed) != key && key != 0 {
        tracing::warn!(
            "{} frame generation: {}x asked; this card and driver generate at most {each} to each frame, so {}x",
            generator.name(),
            asked + 1,
            each + 1
        );
    }
}

/// What [`say_capped`] tells apart: 0 where `each` is what was asked (or
/// nothing is generated), else the generator, the count asked and the
/// count given.
fn capped_key(generator: Generator, asked: u32, each: u32) -> u32 {
    if each == 0 || asked <= each {
        0
    } else {
        1 + generator.index() as u32 * 64 + asked * 8 + each
    }
}

/// Every ten seconds while the layer shows generated frames: how many of
/// ours were presented for each of the title's frames since the last line
/// (`presented_each`, as Streamline's line has it: 4.00 at 4x where every
/// frame is generated to and none is dropped).
fn say_running(generator: Generator, each: u32) {
    static SINCE: Mutex<Option<(Instant, u64, u64)>> = Mutex::new(None);
    let (presents, frames) = (PRESENTS_RUN.load(Relaxed), FRAMES_RUN.load(Relaxed));
    let mut since = held(&SINCE);
    match *since {
        Some((at, p0, f0)) if at.elapsed() >= Duration::from_secs(10) => {
            tracing::info!(
                generated_each = each,
                presented_each = format_args!(
                    "{:.2}",
                    (presents - p0) as f64 / (frames - f0).max(1) as f64
                ),
                dropped = DROPPED_RUN.load(Relaxed),
                "{} frame generation: running (tempo shows and paces)",
                generator.name()
            );
            *since = Some((Instant::now(), presents, frames));
        }
        Some(_) => {}
        None => *since = Some((Instant::now(), presents, frames)),
    }
}

/// The swap chain's buffers are about to be made again: nothing of ours
/// waits to be shown, and no list of ours that names a buffer still runs.
pub(crate) fn before_resize() {
    streamlined::before_resize();
    let mut presenting = held(&PRESENTING);
    let Some(p) = presenting.as_mut() else { return };
    dropped(p.waiting.len() as u64);
    p.waiting.clear();
    p.anchor = None;
    p.anew = true;
    p.own.wait();
}

/// The swap chain is about to be made anew: as before a resize, and nothing
/// of ours holds the one there is.
pub(crate) fn before_new_swap_chain() {
    before_resize();
    if held(&PRESENTING).take().is_some() {
        GENERATED_EACH.store(0, Relaxed);
        RUNNING.store(0, Relaxed);
    }
    streamlined::off();
}

/// Whether the steps between shown pictures start when the card has made
/// the first generated one (`TEMPO_FG_PACE_MADE`, on unless `0`) or at the
/// title's present, as before.
fn pace_from_made() -> bool {
    tempo_switch::flag!("TEMPO_FG_PACE_MADE", on)
}

/// The thread that shows the pictures that wait, each at its time.
fn pacer() {
    crate::host::frame_thread();
    let Some(host) = crate::host::host() else {
        return;
    };
    let mut presenting = held(&PRESENTING);
    loop {
        // The first generated picture not yet made: once the card has made
        // it, the pictures that wait move by the time that took, so that
        // each follows the one before by a whole step. Looked at every half
        // millisecond; at most a quarter of the title's frame time is
        // waited for or added, so the title's own picture stays ahead of
        // its next present.
        if let Some(p) = presenting.as_mut()
            && let Some((value, since)) = p.anchor
        {
            // SAFETY: our fence.
            let made = unsafe { p.own.fence.GetCompletedValue() } >= value;
            let took = since.elapsed();
            let most = p.interval / 4;
            if made || took >= most {
                p.anchor = None;
                let shift = took.min(most);
                for (at, _) in p.waiting.iter_mut() {
                    *at += shift;
                }
            } else {
                presenting = WAITING
                    .wait_timeout(presenting, Duration::from_micros(500))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
                continue;
            }
        }
        let due = presenting
            .as_ref()
            .and_then(|p| p.waiting.front().map(|(at, _)| *at));
        presenting = match due {
            None => WAITING.wait(presenting).unwrap_or_else(|e| e.into_inner()),
            Some(at) => {
                let now = Instant::now();
                if at > now {
                    WAITING
                        .wait_timeout(presenting, at - now)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                } else {
                    if let Some(p) = presenting.as_mut()
                        && let Some((shown, skipped)) = take_due(&mut p.waiting, now)
                    {
                        if skipped != 0 {
                            dropped(skipped);
                        }
                        let _zone = tempo_tracy::zone!("frame generation: show a waiting picture");
                        p.show(host, shown);
                    }
                    presenting
                }
            }
        };
    }
}

/// The report's line (diagnostics builds): what was counted since the last;
/// none for a stretch it was off all through.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let seconds = held(&LAST)
        .replace(Instant::now())
        .map_or(0.0, |last| last.elapsed().as_secs_f64());
    if generated_each() == 0 && TITLE_FRAMES.load(Relaxed) == 0 {
        return;
    }
    let take = |v: &AtomicU64| v.swap(0, Relaxed) as f64;
    let per_second = |v: f64| if seconds > 0.0 { v / seconds } else { 0.0 };
    let [dlss, fsr, mvfg] = Generator::ALL.map(|g| g.index());
    tracing::debug!(
        "  frame generation by MVFG: per second {:.1} frames generated; per frame of the title {:.2} failed",
        per_second(take(&GENERATED[mvfg])),
        take(&FAILED[mvfg]) / frames,
    );
    let (presented, title) = (take(&PRESENTED), take(&TITLE_FRAMES));
    tracing::debug!(
        "  frame generation {}: per second {:.1} frames generated by DLSS and {:.1} by FSR, {:.1} presented by \
         it, {:.1} of the title's frames; per frame of the title {:.2} input copies, {:.2} presented as they are \
         for no submitted dispatch, {:.2} for no camera, {:.2} read back at once, {:.2} failed with DLSS and \
         {:.2} with FSR (generation, feature or list), {:.2} resets, {:.2} of its own pictures shown late (the \
         next frame was there), {:.2} generated pictures let go; {} inputs of lists never submitted; since the \
         start {} features made (FSR's and MVFG's), {} input copy pairs",
        match (running(), generated_each()) {
            (Some(generator), n) if n != 0 => format!("{} {}x", generator.name(), n + 1),
            _ => "off".to_owned(),
        },
        per_second(take(&GENERATED[dlss])),
        per_second(take(&GENERATED[fsr])),
        per_second(presented),
        per_second(title),
        take(&COPIED) / frames,
        take(&NO_INPUTS) / frames,
        take(&NO_CAMERA) / frames,
        take(&STEPPED_ASIDE) / frames,
        take(&FAILED[dlss]) / frames,
        take(&FAILED[fsr]) / frames,
        take(&RESETS) / frames,
        take(&LATE) / frames,
        take(&DROPPED) / frames,
        UNSUBMITTED.swap(0, Relaxed),
        FEATURES.load(Relaxed),
        COPIES_MADE.load(Relaxed),
    );
}

// bandaid: host objects counted where they are made (`crate::parwaits::Made`).
#[allow(unused_imports)]
use crate::parwaits::Made as _;
