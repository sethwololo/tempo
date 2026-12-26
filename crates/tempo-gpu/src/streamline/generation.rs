//! DLSS frame generation (`sl.dlss_g`), for [`crate::framegen`]. The host
//! presents a frame of the title's as it always does; Streamline's swap chain
//! makes the generated frames of that present and shows them and the title's
//! own at the driver's pace, by the markers Reflex gives
//! ([`super::reflex`]).
//!
//! The plugin takes its place in the swap chain when that is made, and one
//! that generates nothing still costs a queue of its own there: it is loaded
//! ([`load`]) only for a swap chain frames are to be generated on, which is
//! therefore made anew when that changes. Nothing of the plugin is called
//! while it is not loaded.
//!
//! Its options are given on the presenting thread, when they change, for the
//! next present ([`frame`]).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::Interface;

use super::{Core, Feature, Seen, abi, api, calls, failed, function_of, said, there, token};
use crate::planes::Part;

/// Frame generation's viewport.
pub(super) const VIEWPORT: u32 = 0;

/// `sl.dlss_g`'s functions.
pub(super) struct Functions {
    set_options: abi::SlDlssgSetOptions,
    state: abi::SlDlssgGetState,
}

impl Functions {
    /// The plugin is loaded when Streamline starts; what the card can do is
    /// asked of it here, as it may not be loaded again.
    pub(super) fn of(core: &Core) -> Result<Self, String> {
        let id = abi::FEATURE_DLSS_G;
        let functions = Functions {
            set_options: function_of!(core, id, c"slDLSSGSetOptions", abi::SlDlssgSetOptions)?,
            state: function_of!(core, id, c"slDLSSGGetState", abi::SlDlssgGetState)?,
        };
        LOADED.store(true, Release);
        functions.ask(None);
        Ok(functions)
    }

    /// How the generation stands, with the options it is asked for.
    fn ask(&self, options: Option<&abi::DlssgOptions>) -> Option<abi::DlssgState> {
        let mut state = abi::DlssgState::default();
        let options = options.map_or(std::ptr::null(), std::ptr::from_ref);
        // SAFETY: a structure to fill, and options or none.
        let code =
            unsafe { (self.state)(&abi::ViewportHandle::new(VIEWPORT), &mut state, options) };
        said("slDLSSGGetState", code);
        if !abi::done(code) {
            return None;
        }
        if state.num_frames_to_generate_max > 0 {
            MOST.store(state.num_frames_to_generate_max, Relaxed);
        }
        VSYNC.store(state.is_vsync_support_available == abi::TRUE, Relaxed);
        LEAST.store(state.min_width_or_height, Relaxed);
        Some(state)
    }
}

/// The plugin is loaded ([`load`]).
static LOADED: AtomicBool = AtomicBool::new(false);
/// It would not be loaded or unloaded: it stays as it is for the run.
static STUCK: AtomicBool = AtomicBool::new(false);
/// The most frames the card generates to each of the title's, as the plugin
/// last said (0: it has not).
static MOST: AtomicU32 = AtomicU32::new(0);
/// Generated frames can be shown at the screen's refresh.
static VSYNC: AtomicBool = AtomicBool::new(false);
/// The least width or height of a back buffer it takes, as it last said.
static LEAST: AtomicU32 = AtomicU32::new(0);

/// Presents in a row after which nothing generated ([`presented`]) sets it
/// off, and for how long.
const REFUSED_BEFORE_REST: u32 = 30;
const REST: Duration = Duration::from_secs(10);

/// Presents in a row nothing was generated to that it was to be.
static REFUSED: AtomicU32 = AtomicU32::new(0);
/// Until when it is set off, and the back buffers' size it is for.
static RESTS: Mutex<Option<(Instant, [u32; 2])>> = Mutex::new(None);

/// Whether back buffers of `size` are to be given to it now: they are large
/// enough for it, and it has not just been refusing them. (NVIDIA's guide has
/// it set off while its status is not in order.)
fn takes(size: [u32; 2]) -> bool {
    let rests = *RESTS.lock().unwrap_or_else(|e| e.into_inner());
    size[0].min(size[1]) >= LEAST.load(Relaxed)
        && rests.is_none_or(|(until, of)| of != size || Instant::now() >= until)
}

/// What the plugin was last told.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Given {
    /// Frames generated to each of the title's, 0 for off.
    count: u32,
    /// The back buffers' size and number.
    size: [u32; 2],
    buffers: u32,
}

static GIVEN: Mutex<Given> = Mutex::new(Given {
    count: 0,
    size: [0; 2],
    buffers: 0,
});

/// The frame whose present was next when the options were last given: they
/// are given once for a present at most.
static GIVEN_AT: AtomicU64 = AtomicU64::new(0);

fn given() -> MutexGuard<'static, Given> {
    GIVEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Its status as last said ([`presented`]).
static STATUS: AtomicU32 = AtomicU32::new(0);
/// Presents frames were generated to, since the start.
static PRESENTS: AtomicU64 = AtomicU64::new(0);
/// Presents that still go under [`calls`] ([`present_guard`]).
static GUARDED: AtomicU32 = AtomicU32::new(0);

fn functions() -> Option<(&'static super::Api, &'static Functions)> {
    let api = api()?;
    Some((api, api.generation.as_ref()?))
}

/// [`functions`] while the plugin is loaded.
fn active() -> Option<(&'static super::Api, &'static Functions)> {
    functions().filter(|_| LOADED.load(Acquire))
}

/// The most frames it generates to each of the title's, or why it is not
/// there.
pub(crate) fn offered() -> Result<u32, String> {
    there(Feature::FrameGeneration)?;
    Ok(MOST.load(Relaxed).max(1))
}

/// Whether the swap chain made now, or last, is as `wanted`: one frames can
/// be generated on, or one without the plugin. So it is too where another
/// would be no different.
pub(crate) fn fits(wanted: bool) -> bool {
    functions().is_none() || STUCK.load(Relaxed) || LOADED.load(Acquire) == wanted
}

/// Loads or unloads the plugin, for the swap chain about to be made. To be
/// called with no swap chain there, the card done with all it was given, and
/// no other thread in D3D12 or DXGI.
pub(crate) fn load(on: bool) {
    let Some((api, functions)) = functions() else {
        return;
    };
    if LOADED.load(Acquire) == on {
        return;
    }
    // Lock order: what was given, then the calls.
    let mut given = given();
    let _one = calls();
    if !on {
        // (told once: it may have been set off for this very present)
        let generated = std::mem::take(&mut *given).count > 0;
        if generated {
            give(functions, &given);
        }
        if PRESENTS.load(Relaxed) > 0 {
            let viewport = abi::ViewportHandle::new(VIEWPORT);
            // SAFETY: the viewport's work has run (the function's own terms).
            said("slFreeResources", unsafe {
                (api.core.free_resources)(abi::FEATURE_DLSS_G, &viewport)
            });
        }
    }
    // SAFETY: a feature asked for at the start, with the device set.
    let code = unsafe { (api.core.set_feature_loaded)(abi::FEATURE_DLSS_G, on) };
    if abi::done(code) {
        LOADED.store(on, Release);
        tracing::info!(on, "DLSS frame generation: its plugin is switched");
    } else {
        STUCK.store(true, Relaxed);
        tracing::warn!(
            on,
            "DLSS frame generation: {}",
            failed("slSetFeatureLoaded", code)
        );
    }
}

/// A texture for the plugin: `part` of it counts, and it stays as it is, in
/// `state`, until the card is done with the present.
#[derive(Clone, Copy)]
pub(crate) struct Picture<'a> {
    pub texture: &'a ID3D12Resource,
    pub state: u32,
    pub part: Part,
}

/// What frames are generated from, besides the picture presented.
pub(crate) struct Frame<'a> {
    pub seen: Seen<'a>,
    pub depth: Picture<'a>,
    pub vectors: Picture<'a>,
    /// Where the title's picture is in the back buffer: depth and vectors are
    /// of that part alone, and black sides around it are left as they are.
    pub shown: Part,
    /// The picture without the interface, and how much the interface hides of
    /// it, in one channel, both as the back buffer has them: with both, the
    /// two are moved apart and laid over each other again.
    pub hudless: Option<Picture<'a>>,
    pub opacity: Option<Picture<'a>>,
}

/// The tags of a frame.
const TAGS: [u32; 5] = [
    abi::BUFFER_DEPTH,
    abi::BUFFER_MOTION_VECTORS,
    abi::BUFFER_HUDLESS_COLOR,
    abi::BUFFER_UI_ALPHA,
    abi::BUFFER_BACK_BUFFER,
];

/// Before the present numbered `number` (its Reflex markers' frame), of
/// `size`, on a swap chain of `buffers`: what `count` frames are generated
/// to it from; without a `frame` (a menu, a loading screen), or with a count
/// of 0, none are. The frames that will be generated.
pub(crate) fn frame(
    number: u64,
    frame: Option<&Frame>,
    size: [u32; 2],
    buffers: u32,
    count: u32,
) -> u32 {
    let Some((api, functions)) = active() else {
        return 0;
    };
    // (set off for a resize in front of this very present: on again at the next)
    let changed = GIVEN_AT.load(Relaxed) == number;
    let frame = frame.filter(|_| count > 0 && number != 0 && !changed && takes(size));
    let told = frame.is_some_and(|frame| tell(&api.core, number as u32, size, frame));
    let mut given = given();
    let wanted = if told {
        let count = count.min(MOST.load(Relaxed).max(1));
        Given {
            count,
            size,
            buffers,
        }
    } else {
        Given { count: 0, ..*given }
    };
    if wanted != *given {
        let _one = calls();
        if !told {
            // What was tagged may no longer hold what it did.
            untag(&api.core, number as u32);
        }
        if give(functions, &wanted) {
            *given = wanted;
            GUARDED.store(4, Relaxed);
        }
    }
    if given.count > 0 {
        let presents = PRESENTS.fetch_add(1, Relaxed) + 1;
        if (presents == 1 || presents == 240)
            && let Some(host) = crate::host::host()
        {
            host.log_video_memory(if presents == 1 {
                "right before the first present DLSS generates frames to"
            } else {
                "240 presents after DLSS first generated frames"
            });
        }
    }
    given.count
}

/// The constants and tags of frame `number`. Whether Streamline took them.
fn tell(core: &Core, number: u32, size: [u32; 2], frame: &Frame) -> bool {
    let viewport = abi::ViewportHandle::new(VIEWPORT);
    let constants = frame.seen.constants();
    let Some(t) = token(core, number) else {
        return false;
    };
    // SAFETY: filled constants for this frame and viewport.
    let code = unsafe { (core.set_constants)(&constants, t, &viewport) };
    said("slSetConstants", code);
    if !abi::done(code) {
        return false;
    }
    // In the order of the tags. Where there is none the tag is emptied: an
    // earlier frame's is not taken for this one's. The back buffer is known,
    // and only its part is told, where that is not all of it.
    let of = |p: Picture| {
        let resource = abi::Resource::texture(p.texture.as_raw(), p.state);
        (Some(resource), Some(p.part))
    };
    let none = (None, None);
    let sides = frame.shown != Part::whole(size);
    let mut given = [
        of(frame.depth),
        of(frame.vectors),
        frame.hudless.map_or(none, of),
        frame.opacity.map_or(none, of),
        (None, sides.then_some(frame.shown)),
    ];
    let mut tags = Vec::with_capacity(given.len());
    for ((resource, part), kind) in given.iter_mut().zip(&TAGS) {
        tags.push(abi::ResourceTag::new(
            resource
                .as_mut()
                .map_or(std::ptr::null_mut(), std::ptr::from_mut),
            *kind,
            abi::VALID_UNTIL_PRESENT,
            part.map_or(abi::Extent::default(), abi::Extent::part),
        ));
    }
    set_tags(core, number, &tags)
}

/// Frame `number` has nothing to generate from.
fn untag(core: &Core, number: u32) {
    let tags = TAGS.map(|kind| {
        abi::ResourceTag::new(
            std::ptr::null_mut(),
            kind,
            abi::VALID_UNTIL_PRESENT,
            abi::Extent::default(),
        )
    });
    set_tags(core, number, &tags);
}

fn set_tags(core: &Core, number: u32, tags: &[abi::ResourceTag]) -> bool {
    let Some(token) = token(core, number) else {
        return false;
    };
    // No list is given: the textures are ours, written by lists that run
    // before the present and not again until the card is done with it.
    // SAFETY: tags of live textures in the states said, or of none.
    let code = unsafe {
        (core.set_tag_for_frame)(
            token,
            &abi::ViewportHandle::new(VIEWPORT),
            tags.as_ptr(),
            tags.len() as u32,
            std::ptr::null_mut(),
        )
    };
    said("slSetTagForFrame", code);
    abi::done(code)
}

/// Gives the plugin `wanted` as its options, for the next present. Under
/// [`calls`].
fn give(functions: &Functions, wanted: &Given) -> bool {
    let mut options = abi::DlssgOptions::new(if wanted.count > 0 {
        abi::DLSSG_ON
    } else {
        abi::DLSSG_OFF
    });
    // Off for a menu and on again a moment later: nothing is made anew.
    options.flags = abi::DLSSG_RETAIN_RESOURCES_WHEN_OFF;
    options.num_frames_to_generate = wanted.count.max(1);
    options.num_back_buffers = wanted.buffers;
    options.color_width = wanted.size[0];
    options.color_height = wanted.size[1];
    options.on_error_callback = Some(present_error);
    // The feature is made for it, so it does not follow what a frame has.
    options.enable_user_interface_recomposition = abi::TRUE;
    let viewport = abi::ViewportHandle::new(VIEWPORT);
    // SAFETY: filled options.
    let code = unsafe { (functions.set_options)(&viewport, &options) };
    GIVEN_AT.store(crate::reflex::presenting_frame(), Relaxed);
    if abi::done(code) {
        tracing::info!(
            generated_each = wanted.count,
            "DLSS frame generation: options given"
        );
    } else {
        tracing::warn!(
            "DLSS frame generation: {}",
            failed("slDLSSGSetOptions", code)
        );
    }
    abi::done(code)
}

/// A present of the plugin's own thread failed. It must return at once.
unsafe extern "C" fn present_error(error: *const i32) {
    // SAFETY: the error for the call.
    let code = unsafe { error.as_ref() }.copied().unwrap_or(0);
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::warn!(
            hresult = format_args!("{:#x}", code as u32),
            "DLSS frame generation: a present failed (said once)"
        );
    }
}

/// To be held over the swap chain's present: for the first presents after
/// its options change, in which the plugin makes its models, the lock of
/// Streamline's calls ([`calls`]); else nothing.
pub(crate) fn present_guard() -> Option<MutexGuard<'static, ()>> {
    GUARDED
        .fetch_update(Relaxed, Relaxed, |left| left.checked_sub(1))
        .is_ok()
        .then(calls)
}

/// After a present frames were generated to: the frames the driver showed of
/// it, for the shown rate, and a change of the status, for the log.
pub(crate) fn presented() {
    if given().count == 0 {
        return;
    }
    let Some((_, functions)) = active() else {
        return;
    };
    let state = {
        let _one = calls();
        functions.ask(None)
    };
    let Some(state) = state else { return };
    crate::overlay::perf::presented_more(u64::from(
        state.num_frames_actually_presented.saturating_sub(1),
    ));
    SHOWN.fetch_add(u64::from(state.num_frames_actually_presented), Relaxed);
    if state.status == 0 {
        REFUSED.store(0, Relaxed);
    } else if REFUSED.fetch_add(1, Relaxed) + 1 >= REFUSED_BEFORE_REST {
        REFUSED.store(0, Relaxed);
        let size = given().size;
        *RESTS.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now() + REST, size));
    }
    if STATUS.swap(state.status, Relaxed) != state.status {
        tracing::warn!(
            status = state.status,
            "DLSS frame generation: {}",
            status_says(state.status)
        );
    }
}

/// Frames shown of the presents frames were generated to, since the start.
static SHOWN: AtomicU64 = AtomicU64::new(0);

/// Of the presents frames were generated to since the start: their number,
/// and the frames shown of them (each one's own and the generated).
pub(crate) fn shown() -> (u64, u64) {
    (PRESENTS.load(Relaxed), SHOWN.load(Relaxed))
}

/// `sl::DLSSGStatus`: why nothing is generated.
fn status_says(status: u32) -> String {
    if status == 0 {
        return "it generates".to_owned();
    }
    let whys = [
        "the picture is too small",
        "Reflex was not seen",
        "the back buffer's HDR format is not one it takes",
        "constants missing or not valid",
        "GetCurrentBackBufferIndex was not called",
    ];
    let named: Vec<&str> = whys
        .iter()
        .enumerate()
        .filter(|(i, _)| status & 1 << i != 0)
        .map(|(_, why)| *why)
        .collect();
    if named.is_empty() {
        format!("it generates nothing (status {status:#x})")
    } else {
        format!("it generates nothing: {}", named.join(", "))
    }
}

/// The swap chain's buffers are about to be made again: nothing is generated
/// until the next frame given.
pub(crate) fn resizing() {
    let Some((_, functions)) = active() else {
        return;
    };
    let mut given = given();
    if given.count > 0 {
        let off = Given { count: 0, ..*given };
        let _one = calls();
        if give(functions, &off) {
            *given = off;
        }
    }
}

/// Frames generated to each of the title's now (0: off).
pub(crate) fn generating() -> u32 {
    given().count
}

/// Generated frames can be shown at the screen's refresh (vertical sync).
pub(crate) fn takes_vsync() -> bool {
    VSYNC.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_is_said_in_words() {
        assert_eq!(status_says(0), "it generates");
        assert!(status_says(2).contains("Reflex"));
        let two = status_says(1 | 8);
        assert!(two.contains("too small") && two.contains("constants"));
        assert!(status_says(1 << 9).contains("0x200"));
    }
}
