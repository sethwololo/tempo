//! Reflex (NVIDIA's low latency mode): the driver holds the title's update
//! thread at the start of a game tick until the card can take the frame that
//! tick makes, so the frame's input is read as late as it can be and no
//! frame waits in the queue behind another.
//!
//! The driver needs two things from an application: a call in which it may
//! sleep, just before a frame's simulation reads its input, and markers that
//! say where a frame's simulation, its submission and its present begin and
//! end, each with the frame's number. The title has neither (a console has
//! no such driver), so the layer gives both from what it knows of the
//! title's frame:
//!
//! - The sleep and the simulation's markers stand around the title's
//!   in-game tick (`tempo_game::hooks::Hooks::ingame_tick`), on its update
//!   thread: the tick runs the job graph that reads the pads, updates the
//!   game, then waits for the render thread and builds the frame's draws.
//! - The submission begins where the title's submit thread begins a frame
//!   (the origin event, [`crate::frame`]) and ends at its present; the
//!   present's markers stand around the layer's present of it. With frame
//!   generation that is where the frame is handed over: the driver puts the
//!   number on the swap chain's next present, whichever picture that shows.
//!
//! A frame's number is given at its tick and has to stand on its present,
//! which another thread makes a tick or two later. It goes there with the
//! frame, by the three places where the title hands a frame on:
//!
//! - The update thread flips the frame heaps once in the tick, when the
//!   render thread has finished the frame before and before it is let into
//!   this one ([`frame_built`]): the tick's number waits there for the
//!   render thread. A number still waiting from an earlier flip is of a
//!   frame the render thread never began.
//! - The render thread begins a frame by posting its token item to the
//!   submit thread ([`frame_posted`], `Hooks::post_frame_token`): the
//!   number joins a queue in the items' order, or with no number waiting
//!   (a frame no tick built: the loading screen) a new one does.
//! - The submit thread runs that item as the origin event and takes the
//!   queue's oldest number; the present that follows carries it.
//!
//! A tick that builds no frame (a change of the game's state) marks a
//! simulation whose number no present takes.
//!
//! The calls are Streamline's ([`crate::streamline`]) where it is there:
//! DLSS frame generation takes only the sleep and the markers made through
//! it, on every frame, and does not run without the mode, which is on while
//! it is chosen whatever is asked for. Without it they are NVAPI's
//! (`nvapi64.dll`), made while the mode is on: the driver's own on Windows,
//! and under Proton dxvk-nvapi's, which hands them to vkd3d-proton's low latency
//! device (`VK_NV_low_latency2`). dxvk-nvapi numbers the frames anew in the
//! order it first sees each; vkd3d-proton takes the number 0 as none,
//! expects the presents' numbers to rise, and gives each submission the
//! lowest number of a simulation start above the last present's end. Numbers
//! from one counter, first marked at their ticks and presented in the ticks'
//! order, meet all of it; where frames of ticks and frames of none mix (into
//! and out of the loading screen) a present can come out of order, and
//! vkd3d-proton then leaves it without a number.
//!
//! While the processor limits the frame rate there is no queue in front of
//! the card to keep short, and the driver's sleep only delays the next
//! frame. [`cpu_bound`] tells such stretches by the card's idle time, and
//! the tick then goes without the sleep, with the driver's low latency mode
//! paused.
//!
//! The mode is asked for ([`set`]: off, on, or on with boost, which also
//! holds the card at its highest clock whatever the load) by the layer's
//! settings, at the start and from its menu while the title runs. What is
//! asked for is given to the driver by the title's thread that next comes
//! to a tick, an origin event or a present, so these calls are first made
//! where the host device is sure to be there. Under Proton NVAPI is not
//! loaded at all while the mode stays off; on Windows the driver profile
//! has loaded it before the device.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

use windows::core::Interface;

mod cpu_bound;

pub(crate) use cpu_bound::{frame_presented, paced, waited_for_card};

/// NVAPI's functions, by their numbers for `nvapi_QueryInterface`.
const INITIALIZE: u32 = 0x0150_E828;
const SET_SLEEP_MODE: u32 = 0xAC1C_A9E0;
const SLEEP: u32 = 0x852C_D1D2;
const SET_LATENCY_MARKER: u32 = 0xD998_4C05;
const GET_LATENCY: u32 = 0x1A58_7F9C;

/// `NV_SET_SLEEP_MODE_PARAMS_V1`.
#[repr(C)]
struct SleepMode {
    version: u32,
    low_latency: u8,
    boost: u8,
    /// The shortest frame the driver's sleep allows, 0 for no limit.
    minimum_interval_us: u32,
    use_markers: u8,
    use_min_queue_time: u8,
    reserved: [u8; 30],
}

impl SleepMode {
    fn new(low_latency: bool, boost: bool) -> Self {
        Self {
            version: version::<Self>(),
            low_latency: u8::from(low_latency),
            boost: u8::from(boost),
            minimum_interval_us: 0,
            use_markers: 1,
            use_min_queue_time: 0,
            reserved: [0; 30],
        }
    }
}

/// `NV_LATENCY_MARKER_PARAMS_V1`.
#[repr(C)]
struct Marker {
    version: u32,
    frame: u64,
    kind: u32,
    reserved0: u64,
    reserved: [u8; 56],
}

const _: () = assert!(size_of::<SleepMode>() == 44 && size_of::<Marker>() == 88);

/// A structure's version word: its size, and version 1 above it.
pub(crate) const fn version<T>() -> u32 {
    size_of::<T>() as u32 | 1 << 16
}

/// `NV_LATENCY_MARKER_TYPE`.
#[derive(Clone, Copy)]
#[repr(u32)]
enum Kind {
    SimulationStart = 0,
    SimulationEnd = 1,
    SubmitStart = 2,
    SubmitEnd = 3,
    PresentStart = 4,
    PresentEnd = 5,
    /// Streamline's alone: the frame that takes the input NVIDIA's overlay
    /// times ([`pinged`]).
    Ping = crate::streamline::abi::PC_LATENCY_PING,
}

struct Api {
    /// The host device (it lives as long as the process), as NVAPI takes it.
    device: usize,
    set_sleep_mode: unsafe extern "C" fn(*mut c_void, *mut SleepMode) -> i32,
    sleep: unsafe extern "C" fn(*mut c_void) -> i32,
    marker: unsafe extern "C" fn(*mut c_void, *mut Marker) -> i32,
    /// Not there with an old driver: Reflex works without it, and the
    /// automatic policy ([`cpu_bound`]) then keeps the sleep.
    latency: Option<unsafe extern "C" fn(*mut c_void, *mut cpu_bound::LatencyResults) -> i32>,
}

impl Api {
    /// Gives the driver its low latency mode: NVAPI's status.
    fn give_mode(&self, low_latency: bool, boost: bool) -> i32 {
        let mut mode = SleepMode::new(low_latency, boost);
        // SAFETY: the host device and a structure of the version it names.
        // The mode is the device's: a swap chain made later takes it.
        unsafe { (self.set_sleep_mode)(self.device as *mut c_void, &mut mode) }
    }
}

/// What the driver's low latency mode is asked to be.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Mode {
    Off = 0,
    On = 1,
    /// On, and the card held at its highest clock.
    Boost = 2,
}

/// NVAPI's calls, or why there are none; looked for when the mode is first
/// asked to be on.
static API: OnceLock<Result<Api, String>> = OnceLock::new();
/// The mode asked for, the one last given to the driver (`NONE` before the
/// first), and whether the driver took it. A pause while the processor limits
/// the frame rate changes none of them: it is in [`cpu_bound::Pace`] alone.
static WANTED: AtomicU8 = AtomicU8::new(Mode::Off as u8);
static GIVEN: AtomicU8 = AtomicU8::new(NONE);
static ACTIVE: AtomicBool = AtomicBool::new(false);
const NONE: u8 = u8::MAX;

/// Asks for `mode`, from any thread at any time.
pub fn set(mode: Mode) {
    WANTED.store(mode as u8, Relaxed);
}

/// For the settings menu: a mode the driver did not take; empty with nothing to say.
pub fn status() -> String {
    let wanted = WANTED.load(Relaxed);
    let refused = matches!(API.get(), Some(Err(_))) || !ACTIVE.load(Relaxed);
    if wanted != Mode::Off as u8 && GIVEN.load(Relaxed) == wanted && refused {
        crate::upscale::not_available("NVIDIA Reflex")
    } else {
        String::new()
    }
}

/// Where the calls go.
#[derive(Clone, Copy)]
enum Driver<'a> {
    Nvapi(&'a Api),
    Streamline,
}

impl Driver<'_> {
    /// Gives the driver its low latency mode: 0 where it took it, else
    /// NVAPI's status or Streamline's result.
    fn give_mode(self, low_latency: bool, boost: bool) -> i32 {
        match self {
            Driver::Nvapi(api) => api.give_mode(low_latency, boost),
            Driver::Streamline => {
                use crate::streamline::{abi, reflex};
                let code = reflex::mode(match (low_latency, boost) {
                    (false, _) => abi::REFLEX_OFF,
                    (true, false) => abi::REFLEX_LOW_LATENCY,
                    (true, true) => abi::REFLEX_LOW_LATENCY_WITH_BOOST,
                });
                if abi::done(code) { 0 } else { code }
            }
        }
    }

    /// The driver's sleep before the simulation of `frame`. Whether the call
    /// was taken.
    fn sleep(self, frame: u64) -> bool {
        match self {
            // SAFETY: the host device.
            Driver::Nvapi(api) => unsafe { (api.sleep)(api.device as *mut c_void) == 0 },
            Driver::Streamline => crate::streamline::reflex::sleep(frame),
        }
    }
}

/// Where this run's calls go: Streamline's where its Reflex is there, else
/// NVAPI's once it is loaded.
fn driver() -> Option<Driver<'static>> {
    if crate::streamline::reflex::there() {
        return Some(Driver::Streamline);
    }
    API.get()?.as_ref().ok().map(Driver::Nvapi)
}

/// Where a frame's sleep and markers go: Streamline's whatever the mode,
/// NVAPI's while it is on.
fn follows() -> Option<Driver<'static>> {
    driver().filter(|driver| matches!(driver, Driver::Streamline) || ACTIVE.load(Relaxed))
}

/// [`follows`], after the driver is given a change of what is asked for.
fn followed() -> Option<Driver<'static>> {
    let wanted = wanted();
    if GIVEN.load(Relaxed) != wanted {
        give(wanted);
    }
    follows()
}

/// The mode for the driver: the one asked for, and on at the least while DLSS
/// frame generation is chosen, which does not run without.
fn wanted() -> u8 {
    let asked = WANTED.load(Relaxed);
    if asked == Mode::Off as u8 && crate::framegen::through_streamline() {
        Mode::On as u8
    } else {
        asked
    }
}

/// The frame the present being made carries (0: none), for its constants
/// (`crate::framegen`, with Streamline).
static PRESENTING: AtomicU64 = AtomicU64::new(0);

pub(crate) fn presenting_frame() -> u64 {
    PRESENTING.load(Relaxed)
}

/// Gives the mode asked for to the driver: one thread at a time. The call
/// is made under the lock of [`cpu_bound::Pace`], as a pause and its end are,
/// and any mode given starts a new generation there. NVAPI is loaded before
/// that lock is taken, and only for a mode that is on.
#[cold]
fn give(wanted: u8) {
    static GIVING: Mutex<()> = Mutex::new(());
    let _one = GIVING.lock().unwrap_or_else(PoisonError::into_inner);
    if GIVEN.load(Relaxed) == wanted {
        return;
    }
    let (on, boost) = (wanted != Mode::Off as u8, wanted == Mode::Boost as u8);
    if on
        && !crate::streamline::reflex::there()
        && let Err(why) = API.get_or_init(load)
    {
        tracing::info!("Reflex: not available: {why}");
    }
    let mut pace = cpu_bound::pace();
    let active = match driver() {
        None => false,
        Some(driver) => {
            let status = driver.give_mode(on, boost);
            if status != 0 {
                tracing::warn!(
                    status,
                    "Reflex: the driver refused the low latency mode (NVAPI's status or Streamline's result)"
                );
            } else if on {
                tracing::info!(
                    boost,
                    asked = WANTED.load(Relaxed) == wanted,
                    streamline = matches!(driver, Driver::Streamline),
                    "Reflex: low latency mode on; the update thread sleeps before each game tick for as long as the driver says"
                );
            } else {
                tracing::info!("Reflex: low latency mode off");
            }
            status == 0 && on
        }
    };
    pace.given(active, LAST.load(Relaxed));
    ACTIVE.store(active, Relaxed);
    GIVEN.store(wanted, Relaxed);
}

/// NVAPI's one export, which takes a function's number and returns the
/// function or null.
pub(crate) type Query = unsafe extern "C" fn(u32) -> *mut c_void;

/// NVAPI (`nvapi64.dll`), loaded and initialised: its export, for this
/// module's calls. `Err`
/// where the library or its driver is not there.
pub(crate) fn interface() -> Result<Query, String> {
    static QUERY: OnceLock<Result<Query, String>> = OnceLock::new();
    QUERY
        .get_or_init(|| {
            use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
            let name: Vec<u16> = "nvapi64.dll\0".encode_utf16().collect();
            // SAFETY: a terminated name.
            let module = unsafe { LoadLibraryW(name.as_ptr()) };
            if module.is_null() {
                return Err("no nvapi64.dll: the card's driver is not NVIDIA's".into());
            }
            // SAFETY: a loaded module and a terminated name.
            let query = unsafe { GetProcAddress(module, c"nvapi_QueryInterface".as_ptr().cast()) }
                .ok_or("nvapi64.dll has no nvapi_QueryInterface")?;
            // SAFETY: the export is of that signature.
            let query: Query = unsafe { std::mem::transmute(query) };
            // SAFETY: as above.
            let initialize = unsafe { query(INITIALIZE) };
            if initialize.is_null() {
                return Err("NVAPI has no NvAPI_Initialize".into());
            }
            // SAFETY: NVAPI's initialisation, which takes nothing.
            let status = unsafe {
                std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> i32>(initialize)()
            };
            if status != 0 {
                return Err(format!("NvAPI_Initialize: status {status}"));
            }
            Ok(query)
        })
        .clone()
}

fn load() -> Result<Api, String> {
    let host = crate::host::host().ok_or("no host device")?;
    crate::vendor::nvidia_only()?;
    let query = interface()?;
    let find = |id: u32, name: &str| {
        // SAFETY: NVAPI's export ([`Query`]).
        let f = unsafe { query(id) };
        if f.is_null() {
            Err(format!("NVAPI has no {name}"))
        } else {
            Ok(f)
        }
    };
    // SAFETY: as below.
    let latency = find(GET_LATENCY, "NvAPI_D3D_GetLatency")
        .ok()
        .map(|f| unsafe {
            std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(*mut c_void, *mut cpu_bound::LatencyResults) -> i32,
            >(f)
        });
    // SAFETY: each is NVAPI's function of that number, with its signature
    // from NVAPI's header.
    let (set_sleep_mode, sleep, marker) = unsafe {
        (
            std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(*mut c_void, *mut SleepMode) -> i32,
            >(find(SET_SLEEP_MODE, "NvAPI_D3D_SetSleepMode")?),
            std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void) -> i32>(find(
                SLEEP,
                "NvAPI_D3D_Sleep",
            )?),
            std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void, *mut Marker) -> i32>(
                find(SET_LATENCY_MARKER, "NvAPI_D3D_SetLatencyMarker")?,
            ),
        )
    };
    Ok(Api {
        device: host.device.as_raw() as usize,
        set_sleep_mode,
        sleep,
        marker,
        latency,
    })
}

/// The counter the frames' numbers come from (the first is 1).
static LAST: AtomicU64 = AtomicU64::new(0);

fn number() -> u64 {
    LAST.fetch_add(1, Relaxed) + 1
}

/// The frame of the tick being run (only the update thread ticks), and the
/// last one whose heaps flipped.
static TICK: AtomicU64 = AtomicU64::new(0);
static FLIPPED: AtomicU64 = AtomicU64::new(0);

/// The frame the update thread has built and the render thread has not
/// begun, 0 for none.
static BUILT: AtomicU64 = AtomicU64::new(0);

/// A frame's number, and whether a tick gave it.
type Frame = (u64, bool);

/// Frames whose token item the render thread has posted and the submit
/// thread has not run, oldest first, and the frame the submit thread is in.
#[derive(Default)]
struct Submitting {
    posted: VecDeque<Frame>,
    current: Option<Frame>,
}

/// The render thread ends a frame only when the submit thread has made the
/// present before last (one present is in flight), so more posted frames
/// than this are of items that did not come to the origin event.
const POSTED: usize = 4;

fn submitting() -> std::sync::MutexGuard<'static, Submitting> {
    static SUBMITTING: OnceLock<Mutex<Submitting>> = OnceLock::new();
    SUBMITTING
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Since the last line: sleeps, their microseconds and the longest; presents
/// that carried a tick's number and those that carried their own; built
/// frames the render thread did not begin and posted ones the submit thread
/// did not; calls NVAPI refused.
static SLEEPS: AtomicU64 = AtomicU64::new(0);
static SLEPT_US: AtomicU64 = AtomicU64::new(0);
static LONGEST_US: AtomicU64 = AtomicU64::new(0);
static OF_A_TICK: AtomicU64 = AtomicU64::new(0);
static OF_THEIR_OWN: AtomicU64 = AtomicU64::new(0);
static NOT_BEGUN: AtomicU64 = AtomicU64::new(0);
static NOT_RUN: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);
/// Ticks since the last line that went without the sleep
/// ([`cpu_bound::sleeps_now`]).
static UNSLEPT: AtomicU64 = AtomicU64::new(0);
/// Microseconds in the driver's sleep before a game tick, since the start.
static SLEPT_EVER_US: AtomicU64 = AtomicU64::new(0);

/// The time the driver's sleep before the game ticks has taken so far, in microseconds: with the
/// frame clock's (`crate::frame::paced_us`), what the frames had to spare (`crate::paired`).
pub(crate) fn slept_us() -> u64 {
    SLEPT_EVER_US.load(Relaxed)
}

fn mark(driver: Driver, frame: u64, kind: Kind) {
    let given = match driver {
        Driver::Streamline => crate::streamline::reflex::marker(kind as u32, frame),
        Driver::Nvapi(api) => {
            let mut marker = Marker {
                version: version::<Marker>(),
                frame,
                kind: kind as u32,
                reserved0: 0,
                reserved: [0; 56],
            };
            // SAFETY: the host device and a structure of the version it names.
            unsafe { (api.marker)(api.device as *mut c_void, &mut marker) == 0 }
        }
    };
    if !given {
        REFUSED.fetch_add(1, Relaxed);
    }
}

/// The title's update thread is about to run a game tick: the driver's
/// sleep, then the simulation of a new frame begins.
pub fn tick_begin() {
    let Some(driver) = followed() else { return };
    // Numbered first: Streamline's sleep is for the frame about to begin.
    let frame = number();
    let sleeps = cpu_bound::sleeps_now(driver);
    if !sleeps {
        UNSLEPT.fetch_add(1, Relaxed);
    }
    if sleeps || matches!(driver, Driver::Streamline) {
        let _zone = tempo_tracy::zone!("Reflex: the driver's sleep before the game tick");
        let before = Instant::now();
        if !driver.sleep(frame) {
            REFUSED.fetch_add(1, Relaxed);
        }
        let slept = before.elapsed().as_micros() as u64;
        SLEEPS.fetch_add(1, Relaxed);
        SLEPT_US.fetch_add(slept, Relaxed);
        SLEPT_EVER_US.fetch_add(slept, Relaxed);
        LONGEST_US.fetch_max(slept, Relaxed);
    }
    TICK.store(frame, Relaxed);
    mark(driver, frame, Kind::SimulationStart);
}

/// NVIDIA's overlay times an input by a message to the picture's window
/// (`message`): the next game tick reads the input it stands for, so that
/// tick's frame is marked. False for any other message.
pub fn pinged(message: u32) -> bool {
    let ping = crate::streamline::reflex::is_ping(message);
    if ping {
        mark(Driver::Streamline, LAST.load(Relaxed) + 1, Kind::Ping);
    }
    ping
}

/// The game tick [`tick_begin`] opened has returned.
pub fn tick_end() {
    let frame = TICK.swap(0, Relaxed);
    if frame != 0
        && let Some(driver) = followed()
    {
        mark(driver, frame, Kind::SimulationEnd);
    }
}

/// The update thread flips the frame heaps: the tick it is in has a frame
/// for the render thread. Outside a tick (the title's start and end) and at
/// a tick's second flip, nothing.
pub fn frame_built() {
    let frame = TICK.load(Relaxed);
    if frame != 0 && FLIPPED.swap(frame, Relaxed) != frame && BUILT.swap(frame, Relaxed) != 0 {
        NOT_BEGUN.fetch_add(1, Relaxed);
    }
}

/// The render thread posts a frame's token item, with the token the frame's
/// record has: 0 for a new frame, whose item the submit thread runs as the
/// origin event. A record that has its token is shown again with no origin
/// event; its present takes a number of its own.
pub fn frame_posted(token: u64) {
    let built = BUILT.swap(0, Relaxed);
    if token != 0 {
        NOT_BEGUN.fetch_add(u64::from(built != 0), Relaxed);
        return;
    }
    if follows().is_none() {
        return;
    }
    let frame = if built != 0 {
        (built, true)
    } else {
        (number(), false)
    };
    let mut submitting = submitting();
    submitting.posted.push_back(frame);
    while submitting.posted.len() > POSTED {
        submitting.posted.pop_front();
        NOT_RUN.fetch_add(1, Relaxed);
    }
}

/// The title's submit thread begins a frame at the origin event: the oldest
/// posted one, or with none posted one of its own.
///
/// Where the title's queue calls go through a line (`crate::behind`), the
/// driver sees a frame's submissions when the line's thread makes them,
/// which below the frame cap is after this thread has begun the next frame.
/// The driver gives a submission to the frame whose submission began last,
/// so a marker made here left the frame before without any work on the card
/// in the driver's reports (one frame in four to eight of a run at 48 fps:
/// its present's start, and no time of the driver's or the card's), and its
/// work counted in this one. The marker is therefore made by
/// the line's thread, in the line's order ([`submit_begun`]). See
/// `docs/notes/host-reflex-reports.md`.
pub(crate) fn submit_begin() {
    let Some(driver) = followed() else { return };
    let frame = {
        let mut submitting = submitting();
        let frame = submitting
            .posted
            .pop_front()
            .unwrap_or_else(|| (number(), false));
        submitting.current = Some(frame);
        frame.0
    };
    if crate::behind::on() {
        crate::behind::begin(frame);
    } else {
        mark(driver, frame, Kind::SubmitStart);
    }
}

/// The line's thread comes to the submissions of `frame`
/// ([`submit_begin`]).
pub(crate) fn submit_begun(frame: u64) {
    if let Some(driver) = followed() {
        mark(driver, frame, Kind::SubmitStart);
    }
}

/// The title presents: the frame its submission ends and its present
/// begins with, for [`present_end`]; 0 where none is marked ([`follows`]).
pub(crate) fn present_begin() -> u64 {
    present_begin_of(present_called())
}

/// The title calls its present on a thread that hands it to another
/// (`crate::behind`): the frame its submission ends with, for
/// [`present_begin_of`] there. The title's submit thread may have begun the
/// next frame by the time the present is made.
pub(crate) fn present_called() -> Option<(u64, bool)> {
    followed()?;
    submitting().current.take()
}

/// [`present_begin`] for the frame [`present_called`] found.
pub(crate) fn present_begin_of(called: Option<(u64, bool)>) -> u64 {
    let Some(driver) = followed() else {
        return 0;
    };
    let (frame, ticked) = called.unwrap_or_else(|| (number(), false));
    if ticked { &OF_A_TICK } else { &OF_THEIR_OWN }.fetch_add(1, Relaxed);
    mark(driver, frame, Kind::SubmitEnd);
    mark(driver, frame, Kind::PresentStart);
    cpu_bound::pace().presented(frame);
    PRESENTING.store(frame, Relaxed);
    frame
}

/// The present [`present_begin`] opened has been made.
pub(crate) fn present_end(frame: u64) {
    PRESENTING.store(0, Relaxed);
    if frame != 0
        && let Some(driver) = followed()
    {
        mark(driver, frame, Kind::PresentEnd);
    }
}

/// The log's line of what was counted since the last, while the mode is on.
pub(crate) fn line() {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    let sleeps = SLEEPS.swap(0, Relaxed);
    let slept = SLEPT_US.swap(0, Relaxed);
    let unslept = UNSLEPT.swap(0, Relaxed);
    tracing::debug!(
        "Reflex since the last line: {} sleeps before a game tick, {:.1} ms on average, the longest {:.1} ms; presents with a tick's frame number {} and with one of their own {}; built frames the render thread did not begin {} and posted ones the submit thread did not {}; calls refused {}; ticks without a sleep {unslept}",
        sleeps,
        slept as f64 / 1e3 / sleeps.max(1) as f64,
        LONGEST_US.swap(0, Relaxed) as f64 / 1e3,
        OF_A_TICK.swap(0, Relaxed),
        OF_THEIR_OWN.swap(0, Relaxed),
        NOT_BEGUN.swap(0, Relaxed),
        NOT_RUN.swap(0, Relaxed),
        REFUSED.swap(0, Relaxed),
    );
    cpu_bound::line(unslept);
}
