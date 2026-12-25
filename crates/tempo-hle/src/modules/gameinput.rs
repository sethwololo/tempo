//! `gameinput.dll`: input devices from the host. The title gets two: one
//! gamepad and the keyboard, both connected from the start to the end.
//!
//! The host's pads (host slots 0-3) come from SDL3 when its DLL is there
//! and starts (`sdl`: XInput's pads and the DualShock 4 and DualSense
//! too), else from XInput (`host`). Every poll they are joined into the one
//! gamepad ([`merged`]), with the keyboard's and mouse's stand-in presses
//! on top (`FALLBACK_BUTTONS`, or `mnk` with a bindings file). The title
//! is one player's: which host slot a pad sits in, what else the host lists
//! as a pad ahead of it (a keyboard's analog-joystick interface, a virtual
//! pad), and a pad that sleeps, goes and comes back in another slot are
//! then nothing the title has to follow: its device never changes.
//!
//! A poll thread turns host state into readings (a new one per change).
//! `TEMPO_INPUT_SCRIPT` plays a script of presses on host slot 0 (`script`).
#![allow(non_snake_case)]
// Title code calls these through the objects, passing pointers the real API
// would trust.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::ops::Deref;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use super::xasync::{E_INVALIDARG, E_NOTIMPL};
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleExport, HleModule};

mod binds;
#[cfg(windows)]
mod haptics;
pub(crate) mod menumouse;
pub(crate) mod mnk;
mod mouse;
mod playstation;
mod ps5_trigger;
#[cfg(any(windows, test))]
mod touchpad;
pub(crate) use mnk::aim_settings;
pub(crate) use mouse::{direct_aim, setting};

/// A pad of the host's is the device in use ([`HOST_PAD_USED`]): the
/// layer's dialogs draw its buttons in their prompts (`crate::look`).
pub(crate) fn pad_in_use() -> bool {
    HOST_PAD_USED.load(Ordering::Relaxed)
}

/// The F10 settings menu has the input.
pub(crate) fn f10_open() -> bool {
    mnk::MENU_OPEN.load(Ordering::Relaxed)
}
mod script;
mod sdl;
mod stats;
pub(crate) mod sticks;

/// Whether a PlayStation pad (DualSense, DualSense Edge, or DualShock 4) is connected over HID.
pub fn playstation_pad_present() -> bool {
    playstation::present()
}

pub use mouse::ControlsMode;

/// What `TEMPO_CONTROLS` asks for: the keyboard and mouse (`mnk`), a pad
/// alone (`pad`), or whichever presses something (`auto`).
pub fn controls_mode() -> ControlsMode {
    mouse::controls_mode()
}

/// The keys the keyboard and mouse bind to each pad control, first choice
/// first, for the key-cap button prompts (`TEMPO_PROMPTS=keys`): from
/// `bindings.ini` when it is in charge (`TEMPO_MNK_BINDINGS`), else from
/// `controls.ini` or its defaults. Empty with `TEMPO_CONTROLS=pad`.
pub fn bound_keys() -> Vec<(tempo_core::pad::PadControl, Vec<u8>)> {
    if controls_mode() == ControlsMode::Pad {
        Vec::new()
    } else if mnk::enabled() {
        mnk::prompt_keys()
    } else {
        mouse::prompt_keys()
    }
}

/// Whether an XInput (Xbox) pad is connected in any of the four slots.
pub fn xinput_pad_present() -> bool {
    use windows_sys::Win32::UI::Input::XboxController::{XINPUT_STATE, XInputGetState};
    (0..4u32).any(|slot| {
        let mut state: XINPUT_STATE = unsafe { std::mem::zeroed() };
        // SAFETY: room for the state.
        unsafe { XInputGetState(slot, &mut state) == 0 }
    })
}

/// Places the DualSense adaptive-trigger, R2 vehicle notch, PS5 rumble curve,
/// dynamic light bar and USB haptics hooks (unless `TEMPO_DS_TRIGGERS=0` or
/// `TEMPO_DUALSENSE=0`; haptics also unless `TEMPO_DS_HAPTICS=0`), in standby
/// until a PlayStation pad is connected, at the start or later; and a console
/// control handler so Ctrl+C or closing the console releases the triggers
/// (larpcity 076ed5d, bb3ce1d).
pub fn install_dualsense_triggers() {
    playstation::install_hook();
    #[cfg(windows)]
    {
        haptics::install();
        install_console_ctrl_handler();
    }
}

/// Overrides `TEMPO_DS_LIGHTBAR` live, with the same values (`None`,
/// `default` or `dynamic`: the title's light bar effects). larpcity sets it
/// from its F10 menu (32fbe23); bandaid's menu has no row for it.
pub fn set_dualsense_lightbar(spec: Option<&str>) {
    playstation::set_live_lightbar(spec);
}

/// USB haptics on (`1`), off (`0`) or `auto` live, while the mixer hook is
/// placed; `false` when it is not (it needs a restart then). larpcity 32fbe23.
pub fn set_dualsense_haptics(mode: &str) -> bool {
    #[cfg(windows)]
    {
        haptics::set_live_mode(mode)
    }
    #[cfg(not(windows))]
    {
        let _ = mode;
        false
    }
}

/// Whether the USB haptics mixer hook is placed (so it can be switched live).
pub fn dualsense_haptics_live() -> bool {
    #[cfg(windows)]
    {
        haptics::is_hooked()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// The USB haptics gain in dB, live (`TEMPO_HAPTICS_GAIN_DB` at the start).
pub fn set_dualsense_haptics_gain_db(db: f32) {
    #[cfg(windows)]
    haptics::set_gain_db(db);
    #[cfg(not(windows))]
    let _ = db;
}

/// The adaptive triggers' strength from now on, as the `ds_trigger_strength` option has it: 0
/// light, 1 medium, the title's own otherwise. After larpcity 018661f.
pub(crate) fn ask_trigger_strength(strength: Option<f64>) {
    use ps5_trigger::Intensity;
    playstation::ask_trigger_intensity(match strength {
        Some(0.0) => Intensity::Light,
        Some(1.0) => Intensity::Medium,
        _ => Intensity::Strong,
    });
}

/// Stops rumble and releases the DualSense adaptive triggers on every open
/// PlayStation pad (#875); `true` when there was one to release.
pub fn stop_playstation_rumble() -> bool {
    #[cfg(windows)]
    {
        playstation::stop_rumble()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Releases the DualSense adaptive triggers (`0x05`), stops the motors of
/// every connected PlayStation and XInput pad and stops USB haptics. For
/// every exit path (`lifecycle::end`, `kernel::exit`, a GPU failure, the
/// console closing); idempotent, and quick with no pad (larpcity bb3ce1d,
/// b563284).
pub fn shutdown() {
    #[cfg(windows)]
    {
        haptics::stop();
        playstation::stop_rumble();
        host::stop_xinput_rumble();
    }
}

#[cfg(windows)]
fn install_console_ctrl_handler() {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }
    unsafe extern "system" fn on_ctrl(ctrl_type: u32) -> i32 {
        // CTRL_C_EVENT (0), CTRL_BREAK_EVENT (1), CTRL_CLOSE_EVENT (2).
        if ctrl_type <= 2 {
            shutdown();
        }
        0 // FALSE: on to the default handler once the pads are released.
    }
    INSTALLED.call_once(|| {
        // SAFETY: a handler that lives as long as the process.
        unsafe {
            SetConsoleCtrlHandler(Some(on_ctrl), 1);
        }
    });
}

/// The documented errors.
pub const DEVICE_DISCONNECTED: HRESULT = 0x838A_0001_u32 as i32;
pub const DEVICE_NOT_FOUND: HRESULT = 0x838A_0002_u32 as i32;
pub const READING_NOT_FOUND: HRESULT = 0x838A_0003_u32 as i32;
pub const REFERENCE_TOO_OLD: HRESULT = 0x838A_0004_u32 as i32;
const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;

/// Input kinds (bits) our devices have.
const KEYBOARD_KIND: u32 = 0x10;
const GAMEPAD_KIND: u32 = 0x4_0000;
/// Device status of a connected device: connected, input enabled.
const STATUS_CONNECTED: u32 = 0x3;
const ASYNC_ENUMERATION: u32 = 1;

/// Gamepad buttons; the title maps each bit to one of its pad buttons.
const MENU: u32 = 0x1;
const VIEW: u32 = 0x2;
const A: u32 = 0x4;
const B: u32 = 0x8;
const X: u32 = 0x10;
const Y: u32 = 0x20;
const UP: u32 = 0x40;
const DOWN: u32 = 0x80;
const LEFT: u32 = 0x100;
const RIGHT: u32 = 0x200;
const LEFT_SHOULDER: u32 = 0x400;
const RIGHT_SHOULDER: u32 = 0x800;
const LEFT_STICK: u32 = 0x1000;
const RIGHT_STICK: u32 = 0x2000;

/// Host pad slots: what the host's source lists, joined into [`PAD`].
const PADS: usize = 4;
/// The title's devices: the gamepad, the keyboard.
const PAD: usize = 0;
const KEYBOARD: usize = 1;
const DEVICES: usize = 2;

/// Readings kept per device for next/previous lookups.
const HISTORY: usize = 32;
const POLL: Duration = Duration::from_millis(8);

/// The keyboard's stand-in gamepad (virtual key, button); README lists it.
/// Sticks: W/A/S/D left, I/J/K/L right; triggers Z and C.
const FALLBACK_BUTTONS: [(u8, u32); 14] = [
    (0x1B, MENU), // Esc
    (0x09, VIEW), // Tab
    (0x0D, A),    // Enter
    (0x08, B),    // Backspace
    (b'X', X),
    (b'Y', Y),
    (0x26, UP), // arrows
    (0x28, DOWN),
    (0x25, LEFT),
    (0x27, RIGHT),
    (b'Q', LEFT_SHOULDER),
    (b'E', RIGHT_SHOULDER),
    (b'F', LEFT_STICK),
    (b'H', RIGHT_STICK),
];

/// A gamepad reading: triggers 0 to 1, sticks -1 to 1 (up positive).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct PadState {
    buttons: u32,
    left_trigger: f32,
    right_trigger: f32,
    left_x: f32,
    left_y: f32,
    right_x: f32,
    right_y: f32,
}

impl PadState {
    /// Whether anything on the pad is pressed or held off its rest.
    fn pressed(&self) -> bool {
        self.buttons != 0
            || [
                self.left_trigger,
                self.right_trigger,
                self.left_x,
                self.left_y,
                self.right_x,
                self.right_y,
            ]
            .iter()
            .any(|v| v.abs() > 0.25)
    }
}

/// A pad of the host's (not the script, not the keyboard) is the device in use: set when one
/// presses something new ([`taken_by_pad`]), cleared when the keyboard or a mouse button is used
/// (`mouse::handle_window_message`). Set once for the whole run before, so a pad's first touch
/// (or a drifting stick, or a virtual pad) left the mouse and keyboard dead.
static HOST_PAD_USED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `down` (XInput's button bits, the triggers at 16 and 17) with bit 18 set while a stick is past
/// half way (a resting stick's drift stays well below that).
fn with_stick(down: u32, pad: &PadState) -> u32 {
    let pushed = [pad.left_x, pad.left_y, pad.right_x, pad.right_y]
        .iter()
        .any(|v| v.abs() > 0.5);
    down | u32::from(pushed) << 18
}

/// A read takes control for the pad: a button or trigger newly down, or a stick newly pushed past
/// half way ([`with_stick`]'s `down` against the one before). A stick held there does not take it
/// again after a key or a mouse button took it back.
fn taken_by_pad(before: u32, down: u32) -> bool {
    down & !before != 0
}
/// Per host slot: the times the host's state for it changed (its packet
/// number), since the last report.
static HOST_PACKETS: [AtomicU64; PADS] = [const { AtomicU64::new(0) }; PADS];
/// Per host slot: by how much its packet number rose, since the last
/// report (above [`HOST_PACKETS`]: the host's state changed more than once
/// between two polls).
static HOST_PACKET_STEPS: [AtomicU64; PADS] = [const { AtomicU64::new(0) }; PADS];

/// What a read of a host slot with a pad feeds besides its state, for
/// either host source: the counts of its packet number ([`HOST_PACKETS`],
/// [`HOST_PACKET_STEPS`]), a debug line per press and release, and
/// [`HOST_PAD_USED`].
#[derive(Default)]
struct Packets {
    /// The packet number last seen per slot.
    packet: [Option<u32>; PADS],
    /// Per slot, what was down when last read: XInput's button bits, and
    /// above them the two triggers past half way.
    down: [u32; PADS],
}

impl Packets {
    /// A read of `slot`: its packet number (a count of the host state's
    /// changes), what is down (in [`Packets::down`]'s layout), its state.
    fn read(&mut self, slot: usize, packet: u32, down: u32, pad: &PadState) {
        let down = with_stick(down, pad);
        let steps = self.packet[slot].map_or(0, |before| packet.wrapping_sub(before));
        if self.packet[slot] != Some(packet) {
            self.packet[slot] = Some(packet);
            HOST_PACKETS[slot].fetch_add(1, Ordering::Relaxed);
            HOST_PACKET_STEPS[slot].fetch_add(u64::from(steps), Ordering::Relaxed);
        }
        // A line per press and release, with the log's own time: beside
        // the kernel's time for the same event (`evtest` on the pad) it
        // gives the delay below this read.
        let before = self.down[slot];
        if down != self.down[slot] {
            tracing::debug!(
                "input edge: host slot {slot} buttons {:#06x} -> {:#06x}, triggers down (left, right) {:?} -> {:?}, \
                 packet number up {steps}",
                self.down[slot] & 0xffff,
                down & 0xffff,
                (self.down[slot] >> 16 & 1, self.down[slot] >> 17 & 1),
                (down >> 16 & 1, down >> 17 & 1),
            );
            self.down[slot] = down;
        }
        if taken_by_pad(before, down) {
            // The prompts a movie loads from now on are a pad's.
            tempo_game::prompts::follow_pad(true);
            // And the map's cursor, if the mouse had it.
            menumouse::on_pad_activity();
        }
        if !HOST_PAD_USED.load(Ordering::Relaxed) && taken_by_pad(before, down) {
            HOST_PAD_USED.store(true, Ordering::Relaxed);
            tracing::debug!(
                slot,
                "input: a host pad is in use, the keyboard no longer presses the pads"
            );
        }
    }

    /// `slot` was found empty: the next pad there starts a count of its own.
    fn gone(&mut self, slot: usize) {
        self.packet[slot] = None;
    }
}

/// One key held down: scan code (0xE0xx when extended), character, key.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct KeyState {
    scan_code: u32,
    code_point: u32,
    virtual_key: u8,
    dead_key: bool,
}

const _: () = assert!(size_of::<KeyState>() == 12 && size_of::<PadState>() == 28);

/// The host's input.
trait Source: Send {
    /// The pad in host slot `slot`, `None` when the slot is empty.
    fn pad(&mut self, slot: usize) -> Option<PadState>;
    /// Keys held down; none while the title's window lacks focus.
    fn keys(&mut self) -> Vec<KeyState>;
    /// What sets a pad's motor speeds on the host (slot; low frequency,
    /// left; high frequency, right). Apart from the source: the host's call
    /// can block, and must not hold up the readings.
    fn rumbler(&self) -> Rumbler;
}

type Rumbler = Box<dyn FnMut(usize, u16, u16) + Send>;

fn fallback(keys: &[KeyState]) -> PadState {
    if mouse::controls_mode() == mouse::ControlsMode::Mnk || mouse::mouse_captured() {
        return mouse::mnk_pad(keys);
    }
    let on = |vk: u8| {
        if keys.iter().any(|k| k.virtual_key == vk) {
            1.0
        } else {
            0.0
        }
    };
    // At the wheel W / S are gas / brake (Z / C still are) with `keyboard_driving` (on by
    // default; larpcity 66269a7); where the player sits is read only while one is held.
    let driving = (on(b'W') != 0.0 || on(b'S') != 0.0)
        && mouse::keyboard_driving()
        && matches!(
            crate::vehicle::seat(),
            crate::vehicle::Seat::Driver | crate::vehicle::Seat::AircraftPilot
        );
    PadState {
        buttons: FALLBACK_BUTTONS
            .iter()
            .filter(|(vk, _)| on(*vk) != 0.0)
            .fold(0, |all, (_, bit)| all | bit),
        left_trigger: if driving {
            f32::max(on(b'Z'), on(b'S'))
        } else {
            on(b'Z')
        },
        right_trigger: if driving {
            f32::max(on(b'C'), on(b'W'))
        } else {
            on(b'C')
        },
        left_x: on(b'D') - on(b'A'),
        left_y: if driving { 0.0 } else { on(b'W') - on(b'S') },
        right_x: on(b'L') - on(b'J'),
        right_y: on(b'I') - on(b'K'),
    }
}

/// The host's pads as one: every button held on any of them, each trigger
/// its furthest press, each stick the one pushed furthest. It is how the
/// title itself joins the devices of one player, so a second pad in the
/// player's hands, or lying on the desk, acts as it would there.
fn merged(pads: &[Option<PadState>; PADS]) -> PadState {
    let reach = |x: f32, y: f32| x * x + y * y;
    let mut all = PadState::default();
    for pad in pads.iter().flatten() {
        all.buttons |= pad.buttons;
        all.left_trigger = all.left_trigger.max(pad.left_trigger);
        all.right_trigger = all.right_trigger.max(pad.right_trigger);
        if reach(pad.left_x, pad.left_y) > reach(all.left_x, all.left_y) {
            (all.left_x, all.left_y) = (pad.left_x, pad.left_y);
        }
        if reach(pad.right_x, pad.right_y) > reach(all.right_x, all.right_y) {
            (all.right_x, all.right_y) = (pad.right_x, pad.right_y);
        }
    }
    all
}

/// A pad with the keyboard's stand-in state on top: its buttons added, and
/// a trigger or stick the keys drive taking the keys' value while held.
fn with_keys(pad: PadState, keys: &PadState) -> PadState {
    let or = |pad: f32, key: f32| if key != 0.0 { key } else { pad };
    PadState {
        buttons: pad.buttons | keys.buttons,
        left_trigger: or(pad.left_trigger, keys.left_trigger),
        right_trigger: or(pad.right_trigger, keys.right_trigger),
        left_x: or(pad.left_x, keys.left_x),
        left_y: or(pad.left_y, keys.left_y),
        right_x: or(pad.right_x, keys.right_x),
        right_y: or(pad.right_y, keys.right_y),
    }
}

/// The performance overlay's key, F9 (`tempo_gpu::overlay::perf`): each
/// press shows its next level, and none after the last. The title is not
/// given the key.
fn perf_key(mut keys: Vec<KeyState>) -> Vec<KeyState> {
    const F9: u8 = 0x78;
    static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let held = keys.iter().any(|k| k.virtual_key == F9);
    if HELD.swap(held, Ordering::Relaxed) != held && held {
        tempo_gpu::overlay::perf::cycle();
    }
    keys.retain(|k| k.virtual_key != F9);
    keys
}

/// Diagnostics: F5 captures the next frame with its targets
/// (`tempo_gpu::capture::key`; F7 is first person's); F8, while the pass recorder is on
/// (`tempo_gpu::passrec`), starts or stops its continuous recording. The
/// title is not given a key taken here.
#[cfg(feature = "diagnostics")]
fn record_keys(mut keys: Vec<KeyState>) -> Vec<KeyState> {
    const KEYS: [u8; 2] = [0x74, 0x77];
    static HELD: [std::sync::atomic::AtomicBool; 2] =
        [const { std::sync::atomic::AtomicBool::new(false) }; 2];
    let taken = [true, tempo_gpu::passrec::on()];
    for (i, key) in KEYS.into_iter().enumerate() {
        if !taken[i] {
            continue;
        }
        let held = keys.iter().any(|k| k.virtual_key == key);
        if HELD[i].swap(held, Ordering::Relaxed) != held && held {
            if i == 0 {
                tempo_gpu::capture::key();
            } else {
                tempo_gpu::passrec::key();
            }
        }
    }
    keys.retain(|k| {
        !KEYS
            .iter()
            .zip(taken)
            .any(|(&key, taken)| taken && k.virtual_key == key)
    });
    keys
}

/// The key that switches first person (`first_person`): F7, or what
/// `TEMPO_FIRST_PERSON_KEY` names (`F1`..`F12`, a letter or digit; `off` for
/// none), e.g. where a mod menu (Kerosene) opens on F7 too.
fn first_person_key() -> Option<u8> {
    static KEY: std::sync::OnceLock<Option<u8>> = std::sync::OnceLock::new();
    *KEY.get_or_init(|| {
        first_person_key_of(std::env::var("TEMPO_FIRST_PERSON_KEY").ok().as_deref())
    })
}

/// [`first_person_key`] for the variable's text (`None`: unset, F7).
fn first_person_key_of(text: Option<&str>) -> Option<u8> {
    let Some(text) = text else { return Some(0x76) };
    let key = parse_key(text);
    if key.is_none()
        && !matches!(
            text.trim().to_ascii_lowercase().as_str(),
            "off" | "none" | "0" | ""
        )
    {
        tracing::warn!(
            "TEMPO_FIRST_PERSON_KEY={text}: not F1..F12, a letter or a digit; first person has no key"
        );
    }
    key
}

/// A virtual key by name: `F1`..`F12`, or one letter or digit.
fn parse_key(text: &str) -> Option<u8> {
    let t = text.trim().to_ascii_uppercase();
    if let Some(n) = t
        .strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .filter(|n| (1..=12).contains(n))
    {
        return Some(0x6F + n);
    }
    match t.as_bytes() {
        [c] if c.is_ascii_alphanumeric() => Some(*c),
        _ => None,
    }
}

/// View and Menu, pressed together on a pad, open and close the settings
/// menu ([`Chord`]).
const CHORD: u32 = VIEW | MENU;
/// How long the first of the two is held from the title, waiting for the
/// other.
const CHORD_WINDOW: Duration = Duration::from_millis(120);
/// How long a button let go within that time is then given to the title,
/// so that a short press still reaches it.
const CHORD_REPLAY: Duration = Duration::from_millis(60);

/// The pad's way to the settings menu: View and Menu together. The title
/// is given neither while the chord may still be made (a press of View
/// alone reaches it [`CHORD_WINDOW`] late; one let go sooner is given to it
/// after, for [`CHORD_REPLAY`]), so that making the chord neither changes
/// the camera nor opens the title's own pause menu.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Chord {
    Idle,
    /// One of the two is down since `since`; `seen` the ones seen down.
    Waiting {
        since: Instant,
        seen: u32,
    },
    /// Let go before the other came: given to the title until `until`.
    Replay {
        bits: u32,
        until: Instant,
    },
    /// Held past the window: the title has it, the chord is not made.
    Passing,
    /// The chord was made: held from the title until both are let go.
    Taken,
}

impl Chord {
    /// One poll of the pad, `buttons` held at `now`: the buttons the title
    /// is given, and whether the chord was made at this poll.
    fn step(&mut self, buttons: u32, now: Instant) -> (u32, bool) {
        let held = buttons & CHORD;
        let others = buttons & !CHORD;
        match *self {
            Chord::Replay { bits, until } if now < until => (buttons | bits, false),
            Chord::Idle | Chord::Replay { .. } => {
                *self = match held {
                    0 => Chord::Idle,
                    CHORD => Chord::Taken,
                    _ => Chord::Waiting {
                        since: now,
                        seen: held,
                    },
                };
                match *self {
                    Chord::Idle => (buttons, false),
                    Chord::Taken => (others, true),
                    _ => (others, false),
                }
            }
            Chord::Waiting { since, seen } => {
                let seen = seen | held;
                if seen == CHORD {
                    *self = if held == 0 { Chord::Idle } else { Chord::Taken };
                    (others, true)
                } else if held == 0 {
                    *self = Chord::Replay {
                        bits: seen,
                        until: now + CHORD_REPLAY,
                    };
                    (buttons | seen, false)
                } else if now.duration_since(since) >= CHORD_WINDOW {
                    *self = Chord::Passing;
                    (buttons, false)
                } else {
                    *self = Chord::Waiting { since, seen };
                    (others, false)
                }
            }
            Chord::Passing => {
                if held == 0 {
                    *self = Chord::Idle;
                }
                (buttons, false)
            }
            Chord::Taken => {
                if held == 0 {
                    *self = Chord::Idle;
                }
                (others, false)
            }
        }
    }
}

static CHORD_STATE: Mutex<Chord> = Mutex::new(Chord::Idle);

/// The settings menu's share of a poll (`crate::settings`): the actions
/// held on the host's pads (joined) and keyboard. While the menu takes the
/// input the title gets a pad at rest and no keys.
fn menu_input(pad: PadState, keys: Vec<KeyState>) -> (PadState, Vec<KeyState>) {
    use crate::settings as menu;
    // A benchmark is watched, not played: nothing but the key that ends it.
    if tempo_gpu::benchmark::on() {
        crate::benchmark::input(keys.iter().map(|k| k.virtual_key));
        return (PadState::default(), Vec::new());
    }
    // Virtual keys: F10, the arrows, Enter, Escape, Q and E, as the series' own menus have
    // them, Tab, Page Up and Page Down for the pages, R to reset the page, and Delete and
    // Backspace to put an option back to its default.
    const KEYS: [(u8, u32); 15] = [
        (0x79, menu::TOGGLE),
        (0x26, menu::UP),
        (0x28, menu::DOWN),
        (0x25, menu::LEFT),
        (0x27, menu::RIGHT),
        (0x0D, menu::CONFIRM),
        (0x1B, menu::BACK),
        (0x09, menu::NEXT_PAGE),
        (0x21, menu::PREV_PAGE),
        (0x22, menu::NEXT_PAGE),
        (0x51, menu::PREV_PAGE),
        (0x45, menu::NEXT_PAGE),
        (0x52, menu::RESET_PAGE),
        (0x2E, menu::RESET_ONE),
        (0x08, menu::RESET_ONE),
    ];
    const BUTTONS: [(u32, u32); 10] = [
        (UP, menu::UP),
        (DOWN, menu::DOWN),
        (LEFT, menu::LEFT),
        (RIGHT, menu::RIGHT),
        (A, menu::CONFIRM),
        (B, menu::BACK),
        (LEFT_SHOULDER, menu::PREV_PAGE),
        (RIGHT_SHOULDER, menu::NEXT_PAGE),
        (Y, menu::RESET_PAGE),
        (X, menu::RESET_ONE),
    ];
    let mut held = KEYS
        .iter()
        .filter(|(vk, _)| keys.iter().any(|k| k.virtual_key == *vk))
        .fold(0, |all, (_, action)| all | action);
    held |= BUTTONS
        .iter()
        .filter(|(bit, _)| pad.buttons & bit != 0)
        .fold(0, |all, (_, action)| all | action);
    let (title_buttons, chord) = CHORD_STATE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .step(pad.buttons, Instant::now());
    if chord {
        held |= menu::TOGGLE;
    }
    if first_person_key().is_some_and(|vk| keys.iter().any(|k| k.virtual_key == vk)) {
        held |= menu::FIRST_PERSON;
    }
    // The left stick as a d-pad.
    for (on, action) in [
        (pad.left_y > 0.5, menu::UP),
        (pad.left_y < -0.5, menu::DOWN),
        (pad.left_x < -0.5, menu::LEFT),
        (pad.left_x > 0.5, menu::RIGHT),
    ] {
        if on {
            held |= action;
        }
    }
    let anything = !keys.is_empty() || pad.pressed();
    // The profile picker, while it is open, before the menu: with the pad's
    // X and Start, and the keys down, to type a name.
    let mut picker_held = held;
    for (bit, action) in [(X, crate::picker::ERASE), (MENU, crate::picker::DONE)] {
        if pad.buttons & bit != 0 {
            picker_held |= action;
        }
    }
    let down: Vec<u8> = keys.iter().map(|k| k.virtual_key).collect();
    // What closed the menu is swallowed until it is let go, at most 2 s; a stick's drift or
    // another key held does not hold the title's input (larpcity 2cf1ff7).
    let taken =
        crate::picker::input(picker_held, &down, anything) || menu::input(held, pad.buttons, &down);
    mnk::MENU_OPEN.store(taken, Ordering::Relaxed);
    if taken {
        (PadState::default(), Vec::new())
    } else {
        (
            PadState {
                buttons: title_buttons,
                ..pad
            },
            keys,
        )
    }
}

/// While the layer makes the title's pipelines the title gets a pad at
/// rest and no keys (`tempo_gpu::pipeline::holding_input`): it stands at
/// its menu, and its world starts with a press made after the last
/// pipeline. The layer's own menu and keys are served before this.
fn held_at_menu((pad, keys): (PadState, Vec<KeyState>)) -> (PadState, Vec<KeyState>) {
    if tempo_gpu::pipeline::holding_input() {
        (PadState::default(), Vec::new())
    } else {
        (pad, keys)
    }
}

#[repr(C)]
struct Table<const N: usize>([*const (); N]);
// SAFETY: function addresses only.
unsafe impl<const N: usize> Sync for Table<N> {}

/// The input object; one per hub.
#[repr(C)]
pub struct Object {
    vtable: &'static Table<22>,
    hub: *const Hub,
}

#[repr(C)]
pub struct Device {
    vtable: &'static Table<21>,
    hub: *const Hub,
    index: usize,
    info: DeviceInfo,
}

/// What a device says about itself. The title reads `id` (+0x20); the rest
/// follows the public layout and is zero where we have nothing to say.
#[repr(C)]
#[derive(Default)]
#[allow(dead_code)] // read by title code
struct DeviceInfo {
    size: u32,
    vendor: u16,
    product: u16,
    revision: u16,
    interface: u8,
    collection: u8,
    usage: [u16; 2],
    versions: [u16; 8],
    id: [u8; 32],
    root_id: [u8; 32],
    family: i32,
    capabilities: u32,
    supported_input: u32,
    rumble_motors: u32,
    /// Counts and optional detail pointers.
    rest: [u64; 26],
}

const _: () = assert!(std::mem::offset_of!(DeviceInfo, id) == 0x20);

fn kind(index: usize) -> u32 {
    if index == KEYBOARD {
        KEYBOARD_KIND
    } else {
        GAMEPAD_KIND
    }
}

impl Device {
    fn new(index: usize) -> Device {
        let mut id = [0; 32];
        id[..5].copy_from_slice(b"tempo");
        id[31] = index as u8 + 1;
        let info = DeviceInfo {
            size: size_of::<DeviceInfo>() as u32,
            id,
            root_id: id,
            supported_input: kind(index),
            // Low and high frequency.
            rumble_motors: if index == PAD {
                if playstation::hooks_enabled() {
                    0xF
                } else {
                    0x3
                }
            } else {
                0
            },
            ..Default::default()
        };
        Device {
            vtable: &DEVICE,
            hub: std::ptr::null(),
            index,
            info,
        }
    }

    fn hub(&self) -> &'static Hub {
        // SAFETY: set by `Hub::new`; hubs are never freed.
        unsafe { &*self.hub }
    }
}

#[derive(PartialEq)]
enum Value {
    Pad(PadState),
    Keys(Vec<KeyState>),
}

#[repr(C)]
pub struct Reading {
    vtable: &'static Table<25>,
    refs: AtomicU32,
    device: *const Device,
    sequence: u64,
    timestamp: u64,
    value: Value,
}

impl Reading {
    fn kind(&self) -> u32 {
        match self.value {
            Value::Pad(_) => GAMEPAD_KIND,
            Value::Keys(_) => KEYBOARD_KIND,
        }
    }
}

/// A counted reference to a reading.
struct Ref(NonNull<Reading>);

impl Ref {
    fn new(reading: Reading) -> Ref {
        Ref(NonNull::from(Box::leak(Box::new(reading))))
    }

    /// Another reference, for the title.
    fn share(&self) -> *const Reading {
        reading_add_ref(self.0.as_ptr());
        self.0.as_ptr()
    }
}

impl Deref for Ref {
    type Target = Reading;
    fn deref(&self) -> &Reading {
        // SAFETY: we hold a reference, so it is alive.
        unsafe { self.0.as_ref() }
    }
}

impl Drop for Ref {
    fn drop(&mut self) {
        reading_release(self.0.as_ptr());
    }
}

type DeviceCallback = extern "system" fn(u64, *mut c_void, *const Device, u64, u32, u32);

#[derive(Clone, Copy)]
struct Registration {
    token: u64,
    /// One device's address, or 0 for any.
    device: usize,
    kind: u32,
    status: u32,
    context: usize,
    callback: DeviceCallback,
}

impl Registration {
    fn matches(&self, devices: &[Device; DEVICES], index: usize) -> bool {
        kind(index) & self.kind != 0
            && (self.device == 0 || self.device == &devices[index] as *const Device as usize)
    }

    fn event(&self, device: usize, timestamp: u64, current: u32, previous: u32) -> Event {
        Event {
            registration: *self,
            device,
            timestamp,
            current,
            previous,
        }
    }
}

struct Event {
    registration: Registration,
    device: usize,
    timestamp: u64,
    current: u32,
    previous: u32,
}

#[derive(Default)]
struct Slot {
    connected: bool,
    sequence: u64,
    history: VecDeque<Ref>,
}

struct State {
    slots: [Slot; DEVICES],
    callbacks: Vec<Registration>,
    /// Asynchronous enumerations, delivered by the next poll.
    pending: Vec<Event>,
    /// Device callbacks running now: token and thread.
    running: Vec<(u64, ThreadId)>,
}

pub struct Hub {
    object: Object,
    devices: [Device; DEVICES],
    /// Apart from the state: XInput can be slow, and the title reads
    /// readings every frame.
    source: Mutex<Box<dyn Source>>,
    /// Sets motor speeds on the host; taken by the rumble thread alone.
    rumbler: Mutex<Rumbler>,
    /// The motor levels the title asked for last and the rumble thread has
    /// not set yet: [`RUMBLE_SET`], the low motor's level << 16, the high's.
    rumble: AtomicU64,
    state: Mutex<State>,
    /// A device callback returned.
    returned: Condvar,
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// SAFETY: the back pointers are set before the hub is shared and never
// change; what changes sits behind the mutex or is atomic.
unsafe impl Send for Hub {}
// SAFETY: as above.
unsafe impl Sync for Hub {}

static START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Microseconds, the clock of every timestamp we hand out.
fn now() -> u64 {
    START.elapsed().as_micros() as u64
}

impl Hub {
    fn new(source: Box<dyn Source>) -> &'static Hub {
        let hub = Box::into_raw(Box::new(Hub {
            object: Object {
                vtable: &INPUT,
                hub: std::ptr::null(),
            },
            devices: std::array::from_fn(Device::new),
            rumbler: Mutex::new(source.rumbler()),
            rumble: AtomicU64::new(0),
            source: Mutex::new(source),
            state: Mutex::new(State {
                slots: Default::default(),
                callbacks: Vec::new(),
                pending: Vec::new(),
                running: Vec::new(),
            }),
            returned: Condvar::new(),
        }));
        // SAFETY: just allocated and never freed; nothing else sees it yet.
        unsafe {
            (*hub).object.hub = hub;
            for device in &mut (*hub).devices {
                device.hub = hub;
            }
            &*hub
        }
    }

    /// A hub over the host's input, polled from now on.
    fn start(source: Box<dyn Source>) -> &'static Hub {
        let hub = Hub::new(source);
        tempo_gpu::on_every_report(stats::report);
        tempo_gpu::queue::on_present(stats::presented);
        hub.poll();
        std::thread::spawn(move || {
            tempo_tracy::thread_name("gameinput: poll");
            super::placement::title_thread();
            loop {
                std::thread::sleep(POLL);
                hub.poll();
            }
        });
        std::thread::spawn(move || {
            tempo_tracy::thread_name("gameinput: rumble");
            loop {
                std::thread::sleep(POLL);
                hub.rumble();
            }
        });
        hub
    }

    /// Sets on the host the newest motor levels the title asked for since
    /// the last time, on every host pad: they are all the one pad's.
    fn rumble(&self) {
        let wanted = self.rumble.swap(0, Ordering::Relaxed);
        if wanted & RUMBLE_SET != 0 {
            let mut rumbler = lock(&self.rumbler);
            for slot in 0..PADS {
                rumbler(slot, (wanted >> 16) as u16, wanted as u16);
            }
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Reads the host once; device callbacks run on the calling thread.
    fn poll(&self) {
        stats::poll_begins();
        let (pads, keys) = {
            let asked = Instant::now();
            let mut source = lock(&self.source);
            let wait = asked.elapsed();
            let pads: [_; PADS] = std::array::from_fn(|slot| source.pad(slot));
            let typed = Instant::now();
            let keys = source.keys();
            stats::poll_host(wait, typed.elapsed());
            (pads, keys)
        };
        stats::host_pads(&pads, now());
        #[cfg(feature = "diagnostics")]
        let keys = record_keys(keys);
        let (pad, keys) = menu_input(merged(&pads), perf_key(keys));
        let (pad, keys) = held_at_menu((pad, keys));
        let pad = sticks::shaped(pad, crate::mouselook::playing_with_pad);
        let events = self.state().poll(&self.devices, pad, keys);
        stats::polled();
        self.deliver(events);
    }

    /// Runs callbacks, never under our lock: they call back into us. One
    /// unregistered since the event was taken does not run, and
    /// `UnregisterCallback` waits for one that runs.
    fn deliver(&self, events: Vec<Event>) {
        let me = std::thread::current().id();
        for e in events {
            let r = e.registration;
            {
                let mut state = self.state();
                if !state.callbacks.iter().any(|c| c.token == r.token) {
                    continue;
                }
                state.running.push((r.token, me));
            }
            (r.callback)(
                r.token,
                r.context as *mut c_void,
                &self.devices[e.device],
                e.timestamp,
                e.current,
                e.previous,
            );
            let mut state = self.state();
            if let Some(i) = state.running.iter().position(|&x| x == (r.token, me)) {
                state.running.swap_remove(i);
            }
            self.returned.notify_all();
        }
    }

    fn index(&self, device: *const Device) -> Option<usize> {
        self.devices.iter().position(|d| std::ptr::eq(d, device))
    }
}

impl State {
    /// A poll's state for the two devices: `pad` the host's pads joined,
    /// `keys` the keyboard's.
    fn poll(
        &mut self,
        devices: &[Device; DEVICES],
        pad: PadState,
        keys: Vec<KeyState>,
    ) -> Vec<Event> {
        let now = now();
        let mut events = std::mem::take(&mut self.pending);
        // The keyboard's and mouse's presses on the pad: from bindings.ini
        // when it is on (`mnk`), with a host pad or without; else the fixed
        // table's keys until a host pad has pressed something (with a pad
        // in the user's hands the keyboard is a keyboard).
        let typed = match mnk::sample(&keys) {
            Some(pad) => pad,
            None if HOST_PAD_USED.load(Ordering::Relaxed) => PadState::default(),
            None => fallback(&keys),
        };
        self.update(
            devices,
            PAD,
            Some(Value::Pad(with_keys(pad, &typed))),
            now,
            &mut events,
        );
        // A key newly down takes the map's cursor back from the mouse.
        let previous = match self.slots[KEYBOARD].history.back().map(|r| &r.value) {
            Some(Value::Keys(keys)) => keys.as_slice(),
            _ => &[],
        };
        menumouse::on_keys(&keys, previous, crate::mouselook::ui_mode);
        self.update(devices, KEYBOARD, Some(Value::Keys(keys)), now, &mut events);
        events
    }

    /// Records a device's state: a reading when it changed, callbacks when
    /// the device came or went.
    fn update(
        &mut self,
        devices: &[Device; DEVICES],
        index: usize,
        value: Option<Value>,
        now: u64,
        events: &mut Vec<Event>,
    ) {
        let slot = &mut self.slots[index];
        let was = slot.connected;
        slot.connected = value.is_some();
        if let Some(value) = value
            && (!was || slot.history.back().is_none_or(|r| r.value != value))
        {
            slot.sequence += 1;
            if matches!(value, Value::Pad(_)) {
                stats::changed(index, slot.sequence, now);
            }
            if slot.history.len() == HISTORY {
                slot.history.pop_front();
            }
            slot.history.push_back(Ref::new(Reading {
                vtable: &READING,
                refs: AtomicU32::new(1),
                device: &devices[index],
                sequence: slot.sequence,
                timestamp: now,
                value,
            }));
        }
        if was != slot.connected {
            tracing::debug!(
                device = index,
                connected = !was,
                "input device: connection changed"
            );
            let (current, previous) = if was {
                (0, STATUS_CONNECTED)
            } else {
                (STATUS_CONNECTED, 0)
            };
            events.extend(
                self.callbacks
                    .iter()
                    .filter(|r| r.matches(devices, index) && r.status & STATUS_CONNECTED != 0)
                    .map(|r| r.event(index, now, current, previous)),
            );
        }
    }
}

/// The host's input: pads from SDL when it starts, else from XInput; the
/// keyboard either way.
fn host() -> Box<dyn Source> {
    match sdl::start() {
        Ok(sdl) => sdl,
        Err(why) => {
            tracing::warn!("host pads: from XInput, which sees no DualShock 4 or DualSense: {why}");
            Box::new(host::Host::default())
        }
    }
}

static HUB: LazyLock<&'static Hub> = LazyLock::new(|| Hub::start(script::wrap(host())));

type This = *const Object;
type Out = *mut *const c_void;

/// The DLL's only export (ordinal 1): the input object, static and shared.
pub extern "system" fn GameInputCreate(out: *mut This) -> HRESULT {
    tracing::debug!("GameInputCreate: called");
    tempo_gpu::on_window_input(mnk::window_message);
    if out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the title passes room for a pointer.
    unsafe { out.write(&HUB.object) };
    S_OK
}

fn hub(this: This) -> &'static Hub {
    // SAFETY: `this` is a hub's object; hubs are never freed.
    unsafe { &*(*this).hub }
}

/// Clears a COM out pointer and returns `hr`.
fn fail(out: Out, hr: HRESULT) -> HRESULT {
    if !out.is_null() {
        // SAFETY: checked non-null; the title passes room for a pointer.
        unsafe { out.write(std::ptr::null()) };
    }
    hr
}

/// Gives the title a reference to `reading`, or fails as with none.
fn hand(out: Out, reading: Option<&Ref>) -> HRESULT {
    match reading {
        _ if out.is_null() => E_INVALIDARG,
        Some(reading) => {
            // SAFETY: checked non-null; the title passes room for a pointer.
            unsafe { out.write(reading.share().cast()) };
            S_OK
        }
        None => fail(out, READING_NOT_FOUND),
    }
}

extern "system" fn no_interface(_: *const c_void, _iid: *const c_void, out: Out) -> HRESULT {
    tracing::warn!("input: QueryInterface not implemented");
    fail(out, E_NOINTERFACE)
}
/// The input object and devices live as long as the process.
extern "system" fn add_ref(_: *const c_void) -> u32 {
    1
}

extern "system" fn timestamp(_: This) -> u64 {
    stats::timestamp();
    now()
}

extern "system" fn current_reading(
    this: This,
    kind: u32,
    device: *const Device,
    out: Out,
) -> HRESULT {
    let hub = hub(this);
    stats::call(stats::Call::Current, hub.index(device));
    let state = hub.state();
    let newest = |i: usize| {
        state.slots[i]
            .history
            .back()
            .filter(|r| r.kind() & kind != 0)
    };
    let found = if device.is_null() {
        (0..DEVICES)
            .filter(|&i| state.slots[i].connected)
            .filter_map(newest)
            .max_by_key(|r| r.timestamp)
    } else {
        match hub.index(device) {
            None => return fail(out, E_INVALIDARG),
            Some(i) if !state.slots[i].connected => return fail(out, DEVICE_DISCONNECTED),
            Some(i) => newest(i),
        }
    };
    tracing::trace!(
        kind = format_args!("{kind:#x}"),
        device = ?hub.index(device),
        sequence = found.map(|r| r.sequence),
        "input: current reading"
    );
    counted(&state, hub.index(device), found, true);
    hand(out, found)
}

/// Counts what a reading call on `device` answers (`stats`).
fn counted(state: &State, device: Option<usize>, found: Option<&Ref>, current: bool) {
    match found {
        Some(r) if matches!(r.value, Value::Pad(_)) => {
            // SAFETY: our readings name one of the hub's devices.
            let index = unsafe { (*r.device).index };
            let newest = state.slots[index].sequence;
            stats::pad_reading(index, r.sequence, r.timestamp, newest, current);
        }
        Some(_) => {}
        None => stats::failed(device, false),
    }
}

/// The reading after (`forward`) or before `reference` on its device.
fn relative(
    this: This,
    reference: *const Reading,
    kind: u32,
    device: *const Device,
    out: Out,
    forward: bool,
) -> HRESULT {
    if reference.is_null() {
        return fail(out, E_INVALIDARG);
    }
    let hub = hub(this);
    // SAFETY: a reading we handed out and the title still holds.
    let reference = unsafe { &*reference };
    let call = if forward {
        stats::Call::Next
    } else {
        stats::Call::Previous
    };
    stats::call(call, hub.index(reference.device));
    // shortcut: with no device given only the reference's device is walked,
    // not every device's readings in time order; the title walks
    // only keyboard readings (one device) and the current pad's previous one.
    let Some(index) = hub.index(reference.device) else {
        return fail(out, E_INVALIDARG);
    };
    if !device.is_null() && !std::ptr::eq(device, reference.device) {
        return fail(out, E_INVALIDARG);
    }
    let state = hub.state();
    let history = &state.slots[index].history;
    if history
        .front()
        .is_none_or(|oldest| reference.sequence < oldest.sequence)
    {
        stats::failed(Some(index), true);
        return fail(out, REFERENCE_TOO_OLD);
    }
    let wanted = |r: &&Ref| r.kind() & kind != 0;
    let found = if forward {
        history
            .iter()
            .filter(|r| r.sequence > reference.sequence)
            .find(wanted)
    } else {
        history
            .iter()
            .rev()
            .filter(|r| r.sequence < reference.sequence)
            .find(wanted)
    };
    counted(&state, Some(index), found, false);
    hand(out, found)
}
extern "system" fn next_reading(
    this: This,
    reference: *const Reading,
    kind: u32,
    device: *const Device,
    out: Out,
) -> HRESULT {
    relative(this, reference, kind, device, out, true)
}
extern "system" fn previous_reading(
    this: This,
    reference: *const Reading,
    kind: u32,
    device: *const Device,
    out: Out,
) -> HRESULT {
    relative(this, reference, kind, device, out, false)
}
/// The device's reading at `time`, among those still kept.
extern "system" fn temporal_reading(
    this: This,
    time: u64,
    device: *const Device,
    out: Out,
) -> HRESULT {
    let hub = hub(this);
    stats::call(stats::Call::Temporal, hub.index(device));
    let Some(index) = hub.index(device) else {
        return fail(out, E_INVALIDARG);
    };
    let state = hub.state();
    let history = &state.slots[index].history;
    let found = history.iter().rev().find(|r| r.timestamp <= time);
    counted(&state, Some(index), found, false);
    hand(out, found)
}

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

fn token(out: *mut u64) -> HRESULT {
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)) };
    }
    S_OK
}

// shortcut: reading callbacks never run; the title registers none
// (it polls).
extern "system" fn register_reading(
    _: This,
    _device: *const c_void,
    _kind: u32,
    _threshold: f32,
    _context: *mut c_void,
    _callback: *const c_void,
    out: *mut u64,
) -> HRESULT {
    tracing::warn!("input: reading callbacks are never called");
    token(out)
}

/// Device callbacks run on our poll thread when a device comes or goes.
/// Enumeration reports the devices already there: blocking on the caller's
/// thread before we return (the title registers holding a lock its callback
/// takes again), asynchronous on the next poll.
extern "system" fn register_device(
    this: This,
    device: *const Device,
    kind: u32,
    status: u32,
    enumeration: u32,
    context: *mut c_void,
    callback: Option<DeviceCallback>,
    out: *mut u64,
) -> HRESULT {
    let Some(callback) = callback else {
        return E_INVALIDARG;
    };
    let hub = hub(this);
    let registration = Registration {
        token: NEXT_TOKEN.fetch_add(1, Ordering::Relaxed),
        device: device as usize,
        kind,
        status,
        context: context as usize,
        callback,
    };
    let mut found = Vec::new();
    {
        let mut state = hub.state();
        if enumeration != 0 && status & STATUS_CONNECTED != 0 {
            let now = now();
            found = (0..DEVICES)
                .filter(|&i| state.slots[i].connected && registration.matches(&hub.devices, i))
                .map(|i| registration.event(i, now, STATUS_CONNECTED, 0))
                .collect();
        }
        tracing::debug!(
            kind = format_args!("{kind:#x}"),
            enumeration,
            devices = found.len(),
            "input: device callback registered"
        );
        state.callbacks.push(registration);
        if enumeration == ASYNC_ENUMERATION {
            state.pending.append(&mut found);
        }
    }
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(registration.token) };
    }
    hub.deliver(found);
    S_OK
}
/// Guide button and keyboard layout callbacks: neither ever changes here.
extern "system" fn register_other(
    _: This,
    _device: *const c_void,
    _context: *mut c_void,
    _callback: *const c_void,
    out: *mut u64,
) -> HRESULT {
    token(out)
}

fn forget(this: This, token: u64) {
    let mut state = hub(this).state();
    state.callbacks.retain(|r| r.token != token);
    state.pending.retain(|e| e.registration.token != token);
}
extern "system" fn stop_callback(this: This, token: u64) {
    forget(this, token);
}
/// Stops the callback, then waits up to `timeout` µs for a call of it that
/// is running; false on time-out, or from inside that callback (it cannot
/// wait for itself), as documented. Either way it is never called again.
extern "system" fn unregister_callback(this: This, token: u64, timeout: u64) -> bool {
    forget(this, token);
    let hub = hub(this);
    let me = std::thread::current().id();
    let deadline = Instant::now().checked_add(Duration::from_micros(timeout));
    let mut state = hub.state();
    loop {
        let running = state.running.iter().filter(|r| r.0 == token);
        if running.clone().any(|r| r.1 == me) {
            return false;
        }
        if running.count() == 0 {
            return true;
        }
        state = match deadline {
            None => hub
                .returned
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner),
            Some(deadline) => {
                let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                    return false;
                };
                let waited = hub.returned.wait_timeout(state, left);
                waited.unwrap_or_else(PoisonError::into_inner).0
            }
        };
    }
}

/// Dispatcher and aggregate device: no title of ours asks for them.
extern "system" fn create_dispatcher(_: This, out: Out) -> HRESULT {
    tracing::warn!("input: dispatcher not implemented");
    fail(out, E_NOTIMPL)
}
extern "system" fn create_aggregate(_: This, _kind: u32, out: Out) -> HRESULT {
    tracing::warn!("input: aggregate device not implemented");
    fail(out, E_NOTIMPL)
}
extern "system" fn find_by_id(this: This, id: *const [u8; 32], out: Out) -> HRESULT {
    if id.is_null() || out.is_null() {
        return fail(out, E_INVALIDARG);
    }
    // SAFETY: checked non-null; the title passes a device id.
    let id = unsafe { &*id };
    match hub(this).devices.iter().find(|d| d.info.id == *id) {
        Some(device) => {
            // SAFETY: checked non-null.
            unsafe { out.write((device as *const Device).cast()) };
            S_OK
        }
        None => fail(out, DEVICE_NOT_FOUND),
    }
}
/// Lookup by object, platform handle or platform string: our devices have
/// none of these.
extern "system" fn find_device(_: This, _value: *const c_void, out: Out) -> HRESULT {
    fail(out, DEVICE_NOT_FOUND)
}
extern "system" fn enable_oem_device(
    _: This,
    _vendor: u16,
    _product: u16,
    _interface: u8,
    _collection: u8,
) -> HRESULT {
    S_OK
}
extern "system" fn set_focus_policy(_: This, _policy: u32) {}

static INPUT: Table<22> = Table([
    no_interface as *const (),        // 0x00
    add_ref as *const (),             // 0x08 AddRef
    add_ref as *const (),             // 0x10 Release
    timestamp as *const (),           // 0x18
    current_reading as *const (),     // 0x20
    next_reading as *const (),        // 0x28
    previous_reading as *const (),    // 0x30
    temporal_reading as *const (),    // 0x38
    register_reading as *const (),    // 0x40
    register_device as *const (),     // 0x48
    register_other as *const (),      // 0x50 guide button
    register_other as *const (),      // 0x58 keyboard layout
    stop_callback as *const (),       // 0x60
    unregister_callback as *const (), // 0x68
    create_dispatcher as *const (),   // 0x70
    create_aggregate as *const (),    // 0x78
    find_by_id as *const (),          // 0x80
    find_device as *const (),         // 0x88 by object
    find_device as *const (),         // 0x90 by platform handle
    find_device as *const (),         // 0x98 by platform string
    enable_oem_device as *const (),   // 0xa0
    set_focus_policy as *const (),    // 0xa8
]);

extern "system" fn device_info(this: *const Device) -> *const DeviceInfo {
    // SAFETY: one of our devices.
    unsafe { &(*this).info }
}
extern "system" fn device_status(this: *const Device) -> u32 {
    // SAFETY: one of our devices.
    let device = unsafe { &*this };
    if device.hub().state().slots[device.index].connected {
        STATUS_CONNECTED
    } else {
        0
    }
}
// shortcut: trigger motors are dropped. XInput has none; SDL drives them
// (`SDL_RumbleGamepadTriggers`) on pads that have them, and is not asked to.
// The title sends trigger levels in slot 0x50.
extern "system" fn set_rumble(this: *const Device, params: *const [f32; 4]) {
    // SAFETY: one of our devices.
    let device = unsafe { &*this };
    if device.index != PAD {
        return;
    }
    let [low, high, left_trigger, right_trigger] = if params.is_null() {
        [0.0; 4]
    } else {
        // SAFETY: checked non-null; four motor levels.
        unsafe { *params }
    };
    if playstation::enabled() {
        playstation::set_levels(left_trigger, right_trigger);
    }
    let speed = |level: f32| (level.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16;
    // The call returns at once, as the API's does: the levels are left for
    // the rumble thread, which sets the newest on the host. The title calls
    // this from its input update; the host's call can block, and under the
    // source's lock it held up the readings as well.
    let asked = Instant::now();
    let wanted = RUMBLE_SET | u64::from(speed(low)) << 16 | u64::from(speed(high));
    device.hub().rumble.store(wanted, Ordering::Relaxed);
    stats::rumble(asked.elapsed());
}

const RUMBLE_SET: u64 = 1 << 32;
extern "system" fn unsupported<const SLOT: usize>(_: *const c_void) -> HRESULT {
    tracing::warn!(
        slot = format_args!("{SLOT:#x}"),
        "input device: method not implemented"
    );
    E_NOTIMPL
}

static DEVICE: Table<21> = Table([
    no_interface as *const (),        // 0x00
    add_ref as *const (),             // 0x08 AddRef
    add_ref as *const (),             // 0x10 Release
    device_info as *const (),         // 0x18
    device_status as *const (),       // 0x20
    unsupported::<0x28> as *const (), // battery
    unsupported::<0x30> as *const (), // force feedback
    unsupported::<0x38> as *const (), //
    unsupported::<0x40> as *const (), //
    unsupported::<0x48> as *const (), // haptics
    set_rumble as *const (),          // 0x50
    unsupported::<0x58> as *const (), // input synchronization
    unsupported::<0x60> as *const (), //
    unsupported::<0x68> as *const (), // power off
    unsupported::<0x70> as *const (), // raw device access
    unsupported::<0x78> as *const (), //
    unsupported::<0x80> as *const (), //
    unsupported::<0x88> as *const (), //
    unsupported::<0x90> as *const (), //
    unsupported::<0x98> as *const (), //
    unsupported::<0xa0> as *const (), //
]);

fn reading<'a>(this: *const Reading) -> &'a Reading {
    // SAFETY: a reading we handed out and the title still holds.
    unsafe { &*this }
}
extern "system" fn reading_add_ref(this: *const Reading) -> u32 {
    reading(this).refs.fetch_add(1, Ordering::Relaxed) + 1
}
extern "system" fn reading_release(this: *const Reading) -> u32 {
    let left = reading(this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: the last reference is gone; `Ref::new` boxed it.
        drop(unsafe { Box::from_raw(this.cast_mut()) });
    }
    left
}
extern "system" fn input_kind(this: *const Reading) -> u32 {
    reading(this).kind()
}
extern "system" fn sequence_number(this: *const Reading, kind: u32) -> u64 {
    let reading = reading(this);
    if reading.kind() & kind != 0 {
        reading.sequence
    } else {
        0
    }
}
extern "system" fn reading_timestamp(this: *const Reading) -> u64 {
    reading(this).timestamp
}
extern "system" fn reading_device(this: *const Reading, out: *mut *const Device) {
    if !out.is_null() {
        // SAFETY: checked non-null; devices need no reference.
        unsafe { out.write(reading(this).device) };
    }
}
extern "system" fn key_count(this: *const Reading) -> u32 {
    match &reading(this).value {
        Value::Keys(keys) => keys.len() as u32,
        Value::Pad(_) => 0,
    }
}
extern "system" fn key_state(this: *const Reading, count: u32, out: *mut KeyState) -> u32 {
    let Value::Keys(keys) = &reading(this).value else {
        return 0;
    };
    if out.is_null() {
        return 0;
    }
    let n = keys.len().min(count as usize);
    // SAFETY: the title passes room for `count` keys.
    unsafe { std::ptr::copy_nonoverlapping(keys.as_ptr(), out, n) };
    n as u32
}
extern "system" fn gamepad_state(this: *const Reading, out: *mut PadState) -> bool {
    match &reading(this).value {
        Value::Pad(state) if !out.is_null() => {
            // SAFETY: checked non-null.
            unsafe { out.write(*state) };
            true
        }
        _ => false,
    }
}
/// Kinds our devices do not have: no count, no state.
extern "system" fn nothing(_: *const c_void) -> usize {
    0
}

static READING: Table<25> = Table([
    no_interface as *const (),      // 0x00
    reading_add_ref as *const (),   // 0x08
    reading_release as *const (),   // 0x10
    input_kind as *const (),        // 0x18
    sequence_number as *const (),   // 0x20
    reading_timestamp as *const (), // 0x28
    reading_device as *const (),    // 0x30
    nothing as *const (),           // 0x38 raw report
    nothing as *const (),           // 0x40 controller axes, buttons, switches
    nothing as *const (),           // 0x48
    nothing as *const (),           // 0x50
    nothing as *const (),           // 0x58
    nothing as *const (),           // 0x60
    nothing as *const (),           // 0x68
    key_count as *const (),         // 0x70
    key_state as *const (),         // 0x78
    nothing as *const (),           // 0x80 mouse
    nothing as *const (),           // 0x88 touch
    nothing as *const (),           // 0x90
    nothing as *const (),           // 0x98 motion
    nothing as *const (),           // 0xa0 arcade stick
    nothing as *const (),           // 0xa8 flight stick
    gamepad_state as *const (),     // 0xb0
    nothing as *const (),           // 0xb8 racing wheel
    nothing as *const (),           // 0xc0 UI navigation
]);

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "gameinput",
        dlls: &["gameinput.dll"],
        // Titles import it by ordinal only.
        exports: vec![HleExport {
            name: "#1",
            address: GameInputCreate as *const () as usize,
        }],
    }
}

/// Host input: XInput pads, the keyboard while our process has focus.
mod host {
    use std::time::{Duration, Instant};

    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetFocus, MAPVK_VK_TO_VSC_EX, MapVirtualKeyW,
    };
    use windows_sys::Win32::UI::Input::XboxController::{
        XINPUT_GAMEPAD, XINPUT_GAMEPAD_A, XINPUT_GAMEPAD_B, XINPUT_GAMEPAD_BACK,
        XINPUT_GAMEPAD_DPAD_DOWN, XINPUT_GAMEPAD_DPAD_LEFT, XINPUT_GAMEPAD_DPAD_RIGHT,
        XINPUT_GAMEPAD_DPAD_UP, XINPUT_GAMEPAD_LEFT_SHOULDER, XINPUT_GAMEPAD_LEFT_THUMB,
        XINPUT_GAMEPAD_RIGHT_SHOULDER, XINPUT_GAMEPAD_RIGHT_THUMB, XINPUT_GAMEPAD_START,
        XINPUT_GAMEPAD_X, XINPUT_GAMEPAD_Y, XINPUT_STATE, XINPUT_VIBRATION, XInputGetState,
        XInputSetState,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    use super::*;

    /// Asking XInput about an empty slot is slow (up to 67 ms),
    /// so a thread of its own does it, this often
    /// ([`empty_slots`]); the poll thread asks only about slots with a pad.
    const EMPTY_SLOT_RECHECK: Duration = Duration::from_secs(1);
    /// Per host slot: a pad was there when it was last asked about.
    static CONNECTED: [std::sync::atomic::AtomicBool; PADS] =
        [const { std::sync::atomic::AtomicBool::new(false) }; PADS];
    /// A trigger pressed past this counts as down in the edge lines.
    const TRIGGER_DOWN: u8 = 128;

    /// Asks XInput about every slot that had no pad when last asked.
    fn empty_slots() {
        for (slot, connected) in CONNECTED.iter().enumerate() {
            if connected.load(Ordering::Relaxed) {
                continue;
            }
            let mut state = XINPUT_STATE::default();
            let asked = Instant::now();
            // SAFETY: room for the state.
            let found = unsafe { XInputGetState(slot as u32, &mut state) } == 0;
            stats::get_state(asked.elapsed(), false);
            connected.store(found, Ordering::Relaxed);
        }
    }

    const BUTTONS: [(u16, u32); 14] = [
        (XINPUT_GAMEPAD_START, MENU),
        (XINPUT_GAMEPAD_BACK, VIEW),
        (XINPUT_GAMEPAD_A, A),
        (XINPUT_GAMEPAD_B, B),
        (XINPUT_GAMEPAD_X, X),
        (XINPUT_GAMEPAD_Y, Y),
        (XINPUT_GAMEPAD_DPAD_UP, UP),
        (XINPUT_GAMEPAD_DPAD_DOWN, DOWN),
        (XINPUT_GAMEPAD_DPAD_LEFT, LEFT),
        (XINPUT_GAMEPAD_DPAD_RIGHT, RIGHT),
        (XINPUT_GAMEPAD_LEFT_SHOULDER, LEFT_SHOULDER),
        (XINPUT_GAMEPAD_RIGHT_SHOULDER, RIGHT_SHOULDER),
        (XINPUT_GAMEPAD_LEFT_THUMB, LEFT_STICK),
        (XINPUT_GAMEPAD_RIGHT_THUMB, RIGHT_STICK),
    ];

    /// Raw values, no dead zone: titles apply their own.
    pub(super) fn convert(pad: &XINPUT_GAMEPAD) -> PadState {
        let stick = |v: i16| (f32::from(v) / 32767.0).max(-1.0);
        PadState {
            buttons: BUTTONS
                .iter()
                .filter(|(host, _)| pad.wButtons & host != 0)
                .fold(0, |all, (_, bit)| all | bit),
            left_trigger: f32::from(pad.bLeftTrigger) / 255.0,
            right_trigger: f32::from(pad.bRightTrigger) / 255.0,
            left_x: stick(pad.sThumbLX),
            left_y: stick(pad.sThumbLY),
            right_x: stick(pad.sThumbRX),
            right_y: stick(pad.sThumbRY),
        }
    }

    /// Our button bits as XInput's.
    pub(super) fn xinput_buttons(buttons: u32) -> u16 {
        BUTTONS
            .iter()
            .filter(|(_, bit)| buttons & bit != 0)
            .fold(0, |all, (host, _)| all | host)
    }

    /// Native PlayStation HID pad IDs currently assigned to each slot.
    static PS_SLOT_IDS: [AtomicU64; PADS] = [const { AtomicU64::new(u64::MAX) }; PADS];

    #[derive(Default)]
    pub(super) struct Host {
        packets: Packets,
        ps_cache: Vec<(u64, PadState)>,
    }

    impl Source for Host {
        fn pad(&mut self, slot: usize) -> Option<PadState> {
            // The slots are asked about once here, so that the first poll
            // sees the pads there are, then by a thread of their own.
            static EMPTY: std::sync::Once = std::sync::Once::new();
            EMPTY.call_once(|| {
                empty_slots();
                std::thread::spawn(|| {
                    tempo_tracy::thread_name("gameinput: empty slots");
                    loop {
                        std::thread::sleep(EMPTY_SLOT_RECHECK);
                        empty_slots();
                    }
                });
            });
            if slot == 0 {
                // The same buffer every poll (larpcity ba76d6f).
                if super::playstation::mode() == super::playstation::Mode::Off {
                    self.ps_cache.clear();
                } else {
                    super::playstation::pads_into(&mut self.ps_cache);
                }
            }
            if CONNECTED[slot].load(Ordering::Relaxed) {
                let mut state = XINPUT_STATE::default();
                let asked = Instant::now();
                // SAFETY: room for the state.
                let failed = unsafe { XInputGetState(slot as u32, &mut state) } != 0;
                stats::get_state(asked.elapsed(), !failed);
                if !failed {
                    PS_SLOT_IDS[slot].store(u64::MAX, Ordering::Relaxed);
                    let down = u32::from(state.Gamepad.wButtons)
                        | (u32::from(state.Gamepad.bLeftTrigger >= TRIGGER_DOWN) << 16)
                        | (u32::from(state.Gamepad.bRightTrigger >= TRIGGER_DOWN) << 17);
                    let pad = convert(&state.Gamepad);
                    self.packets.read(slot, state.dwPacketNumber, down, &pad);
                    return Some(pad);
                }
                CONNECTED[slot].store(false, Ordering::Relaxed);
                self.packets.gone(slot);
            }
            // Fall back to native PlayStation HID pads (DualSense / DualShock 4) in empty slots.
            let empty_before = (0..slot)
                .filter(|&i| !CONNECTED[i].load(Ordering::Relaxed))
                .count();
            if let Some(&(ps_id, ps_pad)) = self.ps_cache.get(empty_before) {
                PS_SLOT_IDS[slot].store(ps_id, Ordering::Relaxed);
                return Some(ps_pad);
            }
            PS_SLOT_IDS[slot].store(u64::MAX, Ordering::Relaxed);
            None
        }

        fn keys(&mut self) -> Vec<KeyState> {
            keys()
        }

        fn rumbler(&self) -> Rumbler {
            Box::new(|slot, low, high| {
                let ps_id = PS_SLOT_IDS[slot].load(Ordering::Relaxed);
                if ps_id != u64::MAX {
                    super::playstation::rumble(ps_id, low, high);
                    return;
                }
                // Every slot is asked to rumble; XInput is slow on an empty one.
                if !CONNECTED[slot].load(Ordering::Relaxed) {
                    return;
                }
                let speeds = XINPUT_VIBRATION {
                    wLeftMotorSpeed: low,
                    wRightMotorSpeed: high,
                };
                let asked = Instant::now();
                // SAFETY: a valid vibration; an empty slot just fails.
                unsafe { XInputSetState(slot as u32, &speeds) };
                stats::set_state(asked.elapsed());
            })
        }
    }

    /// Stops the motors of every XInput pad connected when last asked, on
    /// exit (larpcity bb3ce1d); idempotent, nothing to do with none.
    pub(super) fn stop_xinput_rumble() {
        let zero = XINPUT_VIBRATION {
            wLeftMotorSpeed: 0,
            wRightMotorSpeed: 0,
        };
        for (slot, connected) in CONNECTED.iter().enumerate() {
            if connected.load(Ordering::Acquire) {
                // SAFETY: a valid vibration; an empty slot just fails.
                unsafe { XInputSetState(slot as u32, &zero) };
            }
        }
    }

    /// Keys held, a bit per virtual key, as the windows' key messages tell them
    /// ([`note_key_message`]); the poll reads these instead of asking Windows
    /// about all 244 keys every 8 ms.
    static HELD: [std::sync::atomic::AtomicU64; 4] =
        [const { std::sync::atomic::AtomicU64::new(0) }; 4];
    /// The key messages reach the window procedure: [`HELD`] is in use. Known from the first one,
    /// or before any from the window having the keyboard ([`learn_keyboard`]).
    static KEY_MESSAGES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    fn set_held(vk: u8, down: bool) {
        let (word, bit) = (usize::from(vk >> 6), 1u64 << (vk & 63));
        if down {
            HELD[word].fetch_or(bit, std::sync::atomic::Ordering::Relaxed);
        } else {
            HELD[word].fetch_and(!bit, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn clear_held() {
        for word in &HELD {
            word.store(0, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// From the window procedure of `hwnd`, on its thread: once this window has the keyboard, every
    /// key message comes to this procedure, so the poll need not ask Windows about each key. A
    /// player with a pad only sends none, and was asked for every key at every poll
    /// (docs/notes/time-in-the-kernel.md). The keys already down are asked once.
    pub(crate) fn learn_keyboard(hwnd: *mut std::ffi::c_void) {
        use std::sync::atomic::Ordering::Relaxed;
        // SAFETY: a plain query of this thread's focus.
        if KEY_MESSAGES.load(Relaxed) || hwnd.is_null() || unsafe { GetFocus() } != hwnd {
            return;
        }
        for vk in asked_keys() {
            set_held(vk, true);
        }
        KEY_MESSAGES.store(true, Relaxed);
    }

    /// The keys that Windows says are down, each asked: left and right modifiers only, as devices
    /// report them, and no mouse buttons (below 0x08).
    fn asked_keys() -> impl Iterator<Item = u8> {
        (0x08..=0xFE_u8)
            .filter(|vk| !(0x10..=0x12).contains(vk))
            // SAFETY: plain queries.
            .filter(|&vk| unsafe { GetAsyncKeyState(i32::from(vk)) } < 0)
    }

    /// From the window procedure (`mnk::window_message`, any window of ours or
    /// the title's): a key going down or up; all let go with the focus. Shift,
    /// Ctrl and Alt are kept as their left and right keys, as devices report them.
    pub(crate) fn note_key_message(message: u32, wparam: usize, _lparam: isize) {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;
        let down = match message {
            wm::WM_KEYDOWN | wm::WM_SYSKEYDOWN => true,
            wm::WM_KEYUP | wm::WM_SYSKEYUP => false,
            wm::WM_KILLFOCUS => return clear_held(),
            wm::WM_ACTIVATE if wparam & 0xFFFF == 0 => return clear_held(),
            _ => return,
        };
        KEY_MESSAGES.store(true, std::sync::atomic::Ordering::Relaxed);
        let vk = wparam as u8;
        match vk {
            // Which side: asked of the two keys themselves, on their messages
            // only (both Shifts held send one key-up when either is let go).
            0x10..=0x12 => {
                let [left, right] = match vk {
                    0x10 => [0xA0, 0xA1],
                    0x11 => [0xA2, 0xA3],
                    _ => [0xA4, 0xA5],
                };
                for side in [left, right] {
                    // SAFETY: plain query.
                    set_held(side, unsafe { GetAsyncKeyState(i32::from(side)) } < 0);
                }
            }
            0x00..=0x07 => {}
            _ => set_held(vk, down),
        }
    }

    #[cfg(test)]
    #[test]
    fn key_messages_hold_and_let_go_and_focus_clears() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;
        let held = |vk: u8| {
            HELD[usize::from(vk >> 6)].load(std::sync::atomic::Ordering::Relaxed) & (1 << (vk & 63))
                != 0
        };
        note_key_message(wm::WM_KEYDOWN, usize::from(b'W'), 0);
        note_key_message(wm::WM_SYSKEYDOWN, 0x79, 0);
        assert!(held(b'W') && held(0x79));
        note_key_message(wm::WM_KEYUP, usize::from(b'W'), 0);
        assert!(!held(b'W') && held(0x79));
        note_key_message(wm::WM_KILLFOCUS, 0, 0);
        assert!(!held(0x79));
        note_key_message(wm::WM_KEYDOWN, 0x02, 0);
        assert!(!held(0x02), "mouse buttons are not keys");
    }

    /// Keys held down while our process has focus, none without it; with
    /// `TEMPO_KEYS_POSTED=1` the keys the window's own messages tell are
    /// held without it too (a script posts them while another window is in
    /// front; Windows is never asked about the keys then).
    pub(super) fn keys() -> Vec<KeyState> {
        let posted = !focused()
            && KEY_MESSAGES.load(std::sync::atomic::Ordering::Relaxed)
            && tempo_switch::flag!("TEMPO_KEYS_POSTED");
        if !focused() && !posted {
            return Vec::new();
        }
        let down: Vec<u8> = if KEY_MESSAGES.load(std::sync::atomic::Ordering::Relaxed) {
            let words: [u64; 4] =
                std::array::from_fn(|i| HELD[i].load(std::sync::atomic::Ordering::Relaxed));
            (0x08..=0xFE_u8)
                .filter(|vk| !(0x10..=0x12).contains(vk))
                .filter(|&vk| words[usize::from(vk >> 6)] & (1 << (vk & 63)) != 0)
                .collect()
        } else {
            // No window procedure of ours is known to see the keys yet.
            asked_keys().collect()
        };
        down.into_iter()
            .map(|vk| KeyState {
                // SAFETY: plain query.
                scan_code: unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC_EX) },
                virtual_key: vk,
                // shortcut: no characters (code point 0);
                // the title reads scan codes and virtual keys only.
                ..Default::default()
            })
            .collect()
    }

    /// The foreground window is one of ours (the title's or our fallback).
    fn focused() -> bool {
        let mut process = 0;
        // SAFETY: plain queries; a null window gives process 0.
        unsafe {
            GetWindowThreadProcessId(GetForegroundWindow(), &mut process);
            process == GetCurrentProcessId()
        }
    }
}

#[cfg(test)]
mod chord_tests {
    use super::{A, CHORD_REPLAY, CHORD_WINDOW, Chord, MENU, VIEW};
    use std::time::{Duration, Instant};

    #[test]
    fn view_and_menu_together_make_the_chord_and_reach_the_title_neither() {
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        let mut c = Chord::Idle;
        assert_eq!(c.step(VIEW | A, ms(0)), (A, false));
        assert_eq!(c.step(VIEW | MENU, ms(30)), (0, true));
        // Held after: still kept from the title, and made once.
        assert_eq!(c.step(VIEW | MENU, ms(40)), (0, false));
        assert_eq!(c.step(0, ms(50)), (0, false));
        assert_eq!(c, Chord::Idle);
        // Both at one poll.
        assert_eq!(c.step(VIEW | MENU, ms(60)), (0, true));
    }

    #[test]
    fn one_alone_reaches_the_title_late_or_after_it_is_let_go() {
        let t = Instant::now();
        let mut c = Chord::Idle;
        // Held past the window: the title has it from then on.
        assert_eq!(c.step(MENU, t), (0, false));
        assert_eq!(c.step(MENU, t + CHORD_WINDOW), (MENU, false));
        assert_eq!(
            c.step(MENU | VIEW, t + CHORD_WINDOW * 2),
            (MENU | VIEW, false)
        );
        assert_eq!(c.step(0, t + CHORD_WINDOW * 3), (0, false));
        // A short press: given after it is let go, for a while.
        let t = t + CHORD_WINDOW * 4;
        assert_eq!(c.step(VIEW, t), (0, false));
        let up = t + Duration::from_millis(20);
        assert_eq!(c.step(0, up), (VIEW, false));
        assert_eq!(c.step(0, up + CHORD_REPLAY / 2), (VIEW, false));
        assert_eq!(c.step(0, up + CHORD_REPLAY), (0, false));
    }
}

#[cfg(test)]
mod taken_tests {
    use super::{PadState, first_person_key_of, taken_by_pad, with_stick};

    #[test]
    fn a_pad_takes_control_on_a_new_press_or_a_full_push_only() {
        let rest = with_stick(0, &PadState::default());
        assert!(!taken_by_pad(rest, rest));
        assert!(taken_by_pad(rest, with_stick(0x1000, &PadState::default())));
        assert!(!taken_by_pad(0x1000, 0x1000));
        let drift = with_stick(
            0,
            &PadState {
                right_x: 0.3,
                ..PadState::default()
            },
        );
        assert!(!taken_by_pad(rest, drift));
        let push = with_stick(
            0,
            &PadState {
                left_y: -0.8,
                ..PadState::default()
            },
        );
        assert!(taken_by_pad(rest, push));
        assert!(!taken_by_pad(push, push));
        assert!(taken_by_pad(drift, push));
    }

    #[test]
    fn f7_unless_the_variable_names_another_key_or_none() {
        assert_eq!(first_person_key_of(None), Some(0x76));
        assert_eq!(first_person_key_of(Some("F8")), Some(0x77));
        assert_eq!(first_person_key_of(Some(" f12 ")), Some(0x7B));
        assert_eq!(first_person_key_of(Some("v")), Some(b'V'));
        assert_eq!(first_person_key_of(Some("off")), None);
        assert_eq!(first_person_key_of(Some("F13")), None);
    }
}
