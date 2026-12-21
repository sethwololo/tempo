//! The mouse on the title's menus and map, ported from Darner's
//! `gameinput.rs` (v2026.12.04.01): the system cursor shows and points.
//!
//! On a menu the item under the cursor is selected (`mouselook`'s screen
//! hook), left click is A, right click B, the wheel the d-pad's up and
//! down, the side buttons the shoulders. On the map the cursor is the map's
//! own: dragging with the left (or middle) button pans it 1:1, the wheel
//! zooms about the cursor, a left click (no drag) is A (a waypoint), right
//! click B, a middle click X.
//!
//! The window's thread feeds it (`window_message`), the poll takes the pad
//! it makes (`pad`), the title's map and menu threads take the cursor, drag
//! and zoom (`mouselook`).

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

use super::{A, B, DOWN, KeyState, LEFT_SHOULDER, PadState, RIGHT_SHOULDER, UP, X};

/// What the mouse is for now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiMode {
    /// The world (or F10, or no hooks): not the menus'.
    #[default]
    None,
    Menu,
    Map,
}

/// Drag past this (squared pixels) before the map pans.
const DRAG_THRESHOLD_SQ: i32 = 16;
/// The mouse moves this far (squared pixels) from where it last counted
/// before it takes the map's cursor: one at rest does not ([`Ui::moved_far`]).
const MAP_TAKE_SQ: i32 = 4;
/// How long a click's button is pressed.
const PULSE: Duration = Duration::from_millis(80);
/// A wheel notch on a menu: pressed this long, then let go this long.
const WHEEL_PULSE: Duration = Duration::from_millis(70);
const WHEEL_GAP: Duration = Duration::from_millis(40);

/// One drag step since the map last took one: where the cursor was and is
/// (normalized to the client area), and by how many pixels it moved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DragStep {
    pub prev_norm: [f32; 2],
    pub cur_norm: [f32; 2],
    pub dx_px: i32,
    pub dy_px: i32,
}

/// The mouse on the menus and the map: where the cursor is, what the map
/// takes from it, and what its buttons and wheel are doing. The process has
/// one ([`MOUSE`]), which the window's thread, the poll and the title's map
/// and menu threads share.
struct Mouse {
    /// The cursor, normalized to the client area, as bits of `f32`.
    cursor: [AtomicU32; 2],
    /// Counts the cursor's moves, and the count when a menu last took it.
    hover_seq: AtomicU64,
    hover_taken: AtomicU64,
    map_cursor_active: AtomicBool,
    zoom_wheel: AtomicI32,
    drag: Mutex<Option<DragStep>>,
    ui: Mutex<Ui>,
}

static MOUSE: Mouse = Mouse::new();

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The cursor, normalized to the client area (0..1 each way).
pub fn cursor_norm() -> [f32; 2] {
    MOUSE.cursor_norm()
}

/// The cursor, if it moved since a menu last took it.
pub fn take_hover_if_moved() -> Option<[f32; 2]> {
    MOUSE.take_hover_if_moved()
}

/// The map's cursor follows the mouse (it moved, clicked or scrolled on the map).
pub fn map_cursor_active() -> bool {
    MOUSE.map_cursor_active()
}

pub fn set_map_cursor_active(on: bool) {
    MOUSE.set_map_cursor_active(on);
}

/// The wheel's delta on the map since it was last taken (positive: in).
pub fn take_zoom_wheel() -> i32 {
    MOUSE.take_zoom_wheel()
}

/// The drag since it was last taken.
pub fn take_drag() -> Option<DragStep> {
    MOUSE.take_drag()
}

/// A pad pressed something new ([`Mouse::on_pad_activity`]).
pub(super) fn on_pad_activity() {
    MOUSE.on_pad_activity();
}

/// The keyboard's reading against the one before it ([`Mouse::on_keys`]).
pub(super) fn on_keys(keys: &[KeyState], previous: &[KeyState], mode: impl FnOnce() -> UiMode) {
    MOUSE.on_keys(keys, previous, mode);
}

/// A window message while the mouse is the menus' (`mode` not `None`):
/// the cursor's position, clicks, drags and the wheel. Returns whether it
/// was taken (the bindings do not see it).
pub(super) fn window_message(
    mode: UiMode,
    hwnd: *mut std::ffi::c_void,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> bool {
    MOUSE.window_message(mode, client(hwnd), message, wparam, lparam)
}

/// The pad the mouse makes on the menus now; `buttons` the mouse buttons
/// held now (bits by virtual key, as `GetAsyncKeyState` has them), so a
/// release the window missed lets go.
pub(super) fn pad(mode: UiMode, buttons_held: u32) -> PadState {
    MOUSE.pad(mode, buttons_held)
}

impl Mouse {
    const fn new() -> Mouse {
        Mouse {
            cursor: [AtomicU32::new(0x3f00_0000), AtomicU32::new(0x3f00_0000)],
            hover_seq: AtomicU64::new(0),
            hover_taken: AtomicU64::new(0),
            map_cursor_active: AtomicBool::new(false),
            zoom_wheel: AtomicI32::new(0),
            drag: Mutex::new(None),
            ui: Mutex::new(Ui::new()),
        }
    }

    fn cursor_norm(&self) -> [f32; 2] {
        [
            f32::from_bits(self.cursor[0].load(Ordering::Relaxed)),
            f32::from_bits(self.cursor[1].load(Ordering::Relaxed)),
        ]
    }

    fn take_hover_if_moved(&self) -> Option<[f32; 2]> {
        let seq = self.hover_seq.load(Ordering::Acquire);
        (self.hover_taken.swap(seq, Ordering::AcqRel) != seq).then(|| self.cursor_norm())
    }

    fn map_cursor_active(&self) -> bool {
        self.map_cursor_active.load(Ordering::Relaxed)
    }

    fn set_map_cursor_active(&self, on: bool) {
        self.map_cursor_active.store(on, Ordering::Relaxed);
    }

    fn take_zoom_wheel(&self) -> i32 {
        self.zoom_wheel.swap(0, Ordering::AcqRel)
    }

    fn take_drag(&self) -> Option<DragStep> {
        lock(&self.drag).take()
    }

    fn clear_map_inputs(&self) {
        self.zoom_wheel.store(0, Ordering::Relaxed);
        *lock(&self.drag) = None;
    }

    /// The mode the mouse is in now is `mode`: a new one starts clean, with
    /// nothing left for the map, whose cursor the mouse keeps only on the map.
    fn sync(&self, ui: &mut Ui, mode: UiMode) {
        if ui.sync(mode) {
            self.clear_map_inputs();
            if mode != UiMode::Map {
                self.set_map_cursor_active(false);
            }
        }
    }

    /// A pad or the keyboard pressed something new: the map's cursor is the
    /// title's own again, moved by the pad, until the mouse moves, clicks or
    /// scrolls on the map once more. Before, the cursor followed the mouse from
    /// its first move until the map closed, so the arrows and the stick did
    /// nothing there with a mouse lying on the desk.
    ///
    /// From funk-larp v1.8.0 (its f6b054d, `crates/larp-hle/src/modules/
    /// gameinput.rs`), which has it from VODKA v0.8.0
    /// (`crates/larp-hle/src/modules/gameinput/menumouse.rs`, `on_pad_activity`
    /// and `on_keys`, after vodka-rdna's pull request #323).
    fn on_pad_activity(&self) {
        let followed = self.map_cursor_active.swap(false, Ordering::Relaxed);
        let zoomed = self.zoom_wheel.swap(0, Ordering::Relaxed) != 0;
        if !followed && !zoomed {
            return;
        }
        // What the mouse had begun (a drag, a held button's click) is let go.
        let mut ui = lock(&self.ui);
        let mode = ui.mode;
        *ui = Ui {
            mode,
            ..Default::default()
        };
        *lock(&self.drag) = None;
    }

    /// The keyboard's reading against the one before it: a key newly down that
    /// is not a mouse button (virtual keys 1 to 6) takes the map and the menus
    /// back from the mouse ([`on_pad_activity`]). A key held does not, and
    /// `mode` is asked only when one is newly down.
    fn on_keys(&self, keys: &[KeyState], previous: &[KeyState], mode: impl FnOnce() -> UiMode) {
        if newly_down(keys, previous) && mode() != UiMode::None {
            self.on_pad_activity();
        }
    }
}

fn newly_down(keys: &[KeyState], previous: &[KeyState]) -> bool {
    keys.iter().any(|key| {
        !matches!(key.virtual_key, 1..=6)
            && !previous
                .iter()
                .any(|old| old.virtual_key == key.virtual_key)
    })
}

#[derive(Clone, Copy, Debug, Default)]
struct Held {
    down: bool,
    origin: (i32, i32),
    last: (i32, i32),
    origin_norm: [f32; 2],
    last_norm: [f32; 2],
    dragged: bool,
}

impl Held {
    fn press(&mut self, at: (i32, i32), norm: [f32; 2]) {
        *self = Held {
            down: true,
            origin: at,
            last: at,
            origin_norm: norm,
            last_norm: norm,
            dragged: false,
        };
    }

    /// The pixels moved and the step's start, `None` short of a drag.
    fn moved(&mut self, at: (i32, i32), norm: [f32; 2]) -> Option<((i32, i32), [f32; 2])> {
        if !self.down {
            return None;
        }
        let from = if self.dragged {
            (self.last, self.last_norm)
        } else {
            let (dx, dy) = (at.0 - self.origin.0, at.1 - self.origin.1);
            if dx * dx + dy * dy < DRAG_THRESHOLD_SQ {
                return None;
            }
            self.dragged = true;
            (self.origin, self.origin_norm)
        };
        self.last = at;
        self.last_norm = norm;
        Some(((at.0 - from.0.0, at.1 - from.0.1), from.1))
    }
}

#[derive(Debug, Default)]
struct Ui {
    mode: UiMode,
    lmb: Held,
    mmb: Held,
    rmb: bool,
    xb1: bool,
    xb2: bool,
    pulses: Vec<(u32, Instant)>,
    wheel_steps: i32,
    wheel_rest: i32,
    /// The wheel's press: up or down, and since when; then a gap until.
    wheel_now: Option<(bool, Instant)>,
    wheel_free_at: Option<Instant>,
    /// On the map: where the mouse was when its move last counted.
    last_at: Option<(i32, i32)>,
}

impl Ui {
    const fn new() -> Ui {
        const UP: Held = Held {
            down: false,
            origin: (0, 0),
            last: (0, 0),
            origin_norm: [0.5; 2],
            last_norm: [0.5; 2],
            dragged: false,
        };
        Ui {
            mode: UiMode::None,
            lmb: UP,
            mmb: UP,
            rmb: false,
            xb1: false,
            xb2: false,
            pulses: Vec::new(),
            wheel_steps: 0,
            wheel_rest: 0,
            wheel_now: None,
            wheel_free_at: None,
            last_at: None,
        }
    }
}

impl Ui {
    /// Whether the mouse, now at `at`, is [`MAP_TAKE_SQ`] or more from
    /// where its move last counted (the first position only sets that).
    /// Windows sends moves for a mouse at rest too: when a window under it
    /// changes, or by a pixel of sensor noise.
    fn moved_far(&mut self, at: (i32, i32)) -> bool {
        let Some(last) = self.last_at else {
            self.last_at = Some(at);
            return false;
        };
        let (dx, dy) = (at.0 - last.0, at.1 - last.1);
        let far = dx * dx + dy * dy >= MAP_TAKE_SQ;
        if far {
            self.last_at = Some(at);
        }
        far
    }

    fn pulse(&mut self, button: u32) {
        self.pulses.retain(|(b, _)| *b != button);
        self.pulses.push((button, Instant::now()));
    }

    /// Follows the mode: a new mode starts clean (a button held across
    /// the change is never a click in it). Whether it changed.
    fn sync(&mut self, mode: UiMode) -> bool {
        let changed = self.mode != mode;
        if changed {
            *self = Ui {
                mode,
                ..Default::default()
            };
        }
        changed
    }
}

fn client(hwnd: *mut std::ffi::c_void) -> Option<(i32, i32)> {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: a plain query on a window of this process.
    (unsafe { wm::GetClientRect(hwnd, &mut rect) } != 0 && rect.right > 0 && rect.bottom > 0)
        .then_some((rect.right, rect.bottom))
}

fn norm_at(x: i32, y: i32, size: (i32, i32)) -> [f32; 2] {
    [
        (x as f32 / size.0 as f32).clamp(0.0, 1.0),
        (y as f32 / size.1 as f32).clamp(0.0, 1.0),
    ]
}

impl Mouse {
    /// [`window_message`], `size` the window's client area if it has one.
    fn window_message(
        &self,
        mode: UiMode,
        size: Option<(i32, i32)>,
        message: u32,
        wparam: usize,
        lparam: isize,
    ) -> bool {
        let mut ui = lock(&self.ui);
        self.sync(&mut ui, mode);
        if mode == UiMode::None {
            return false;
        }
        let at = (
            (lparam & 0xffff) as u16 as i16 as i32,
            ((lparam >> 16) & 0xffff) as u16 as i16 as i32,
        );
        let norm = size.map_or_else(|| self.cursor_norm(), |s| norm_at(at.0, at.1, s));
        let place = |norm: [f32; 2]| {
            let moved = self.cursor_norm() != norm;
            self.cursor[0].store(norm[0].to_bits(), Ordering::Relaxed);
            self.cursor[1].store(norm[1].to_bits(), Ordering::Relaxed);
            if moved {
                self.hover_seq.fetch_add(1, Ordering::AcqRel);
            }
        };
        let map = mode == UiMode::Map;
        match message {
            wm::WM_MOUSEMOVE => {
                // A mouse at rest does not take the map's cursor from the pad or
                // the keys ([`on_pad_activity`]); one that has it, or drags, goes on.
                if map
                    && !ui.moved_far(at)
                    && !self.map_cursor_active()
                    && !ui.lmb.down
                    && !ui.mmb.down
                {
                    return false;
                }
                if size.is_some() {
                    place(norm);
                }
                if map {
                    self.set_map_cursor_active(true);
                    let step = ui.lmb.moved(at, norm).or_else(|| ui.mmb.moved(at, norm));
                    if let Some(((dx, dy), prev)) = step {
                        let mut drag = lock(&self.drag);
                        match drag.as_mut() {
                            Some(s) => {
                                s.cur_norm = norm;
                                s.dx_px = s.dx_px.saturating_add(dx);
                                s.dy_px = s.dy_px.saturating_add(dy);
                            }
                            None => {
                                *drag = Some(DragStep {
                                    prev_norm: prev,
                                    cur_norm: norm,
                                    dx_px: dx,
                                    dy_px: dy,
                                })
                            }
                        }
                    }
                }
            }
            wm::WM_LBUTTONDOWN => {
                place(norm);
                ui.lmb.press(at, norm);
                if map {
                    self.set_map_cursor_active(true);
                } else {
                    ui.pulse(A);
                }
            }
            wm::WM_LBUTTONUP => {
                let was = std::mem::take(&mut ui.lmb);
                if map && was.down && !was.dragged {
                    ui.pulse(A);
                }
            }
            wm::WM_MBUTTONDOWN if map => {
                place(norm);
                self.set_map_cursor_active(true);
                ui.mmb.press(at, norm);
            }
            wm::WM_MBUTTONUP if map => {
                let was = std::mem::take(&mut ui.mmb);
                if was.down && !was.dragged {
                    ui.pulse(X);
                }
            }
            wm::WM_MBUTTONDOWN | wm::WM_MBUTTONUP => {}
            wm::WM_RBUTTONDOWN => {
                if map {
                    self.set_map_cursor_active(true);
                }
                ui.rmb = true;
                ui.pulse(B);
            }
            wm::WM_RBUTTONUP => ui.rmb = false,
            wm::WM_XBUTTONDOWN | wm::WM_XBUTTONUP => {
                let down = message == wm::WM_XBUTTONDOWN;
                let (held, button) = if (wparam >> 16) & 0xffff == 2 {
                    (&mut ui.xb2, RIGHT_SHOULDER)
                } else {
                    (&mut ui.xb1, LEFT_SHOULDER)
                };
                *held = down;
                if down {
                    ui.pulse(button);
                }
            }
            wm::WM_MOUSEWHEEL => {
                let delta = i32::from((wparam >> 16) as u16 as i16);
                if map && crate::mouselook::map_zoom_hooked() {
                    self.set_map_cursor_active(true);
                    self.zoom_wheel.fetch_add(delta, Ordering::Relaxed);
                } else {
                    ui.wheel_rest += delta;
                    let notches = ui.wheel_rest / 120;
                    ui.wheel_rest %= 120;
                    ui.wheel_steps = (ui.wheel_steps + notches).clamp(-16, 16);
                }
            }
            _ => return false,
        }
        true
    }

    /// [`pad`] of this mouse.
    fn pad(&self, mode: UiMode, buttons_held: u32) -> PadState {
        let mut ui = lock(&self.ui);
        self.sync(&mut ui, mode);
        if mode == UiMode::None {
            return PadState::default();
        }
        let held = |vk: u32| buttons_held & (1 << vk) != 0;
        if !held(1) {
            ui.lmb = Held::default();
        }
        if !held(2) {
            ui.rmb = false;
        }
        if !held(4) {
            ui.mmb = Held::default();
        }
        if !held(5) {
            ui.xb1 = false;
        }
        if !held(6) {
            ui.xb2 = false;
        }
        let now = Instant::now();
        ui.pulses.retain(|(_, at)| now.duration_since(*at) < PULSE);
        let mut buttons = ui.pulses.iter().fold(0, |v, (b, _)| v | b);
        if mode == UiMode::Menu && ui.lmb.down {
            buttons |= A;
        }
        if ui.rmb {
            buttons |= B;
        }
        if ui.xb1 {
            buttons |= LEFT_SHOULDER;
        }
        if ui.xb2 {
            buttons |= RIGHT_SHOULDER;
        }
        // The wheel: one press per notch, a gap between.
        if let Some((_, since)) = ui.wheel_now
            && now.duration_since(since) >= WHEEL_PULSE
        {
            ui.wheel_now = None;
            ui.wheel_free_at = Some(now + WHEEL_GAP);
        }
        if ui.wheel_now.is_none()
            && ui.wheel_steps != 0
            && ui.wheel_free_at.is_none_or(|t| now >= t)
        {
            let up = ui.wheel_steps > 0;
            ui.wheel_steps -= if up { 1 } else { -1 };
            ui.wheel_now = Some((up, now));
        }
        let mut pad = PadState {
            buttons,
            ..Default::default()
        };
        if let Some((up, _)) = ui.wheel_now {
            match mode {
                UiMode::Menu => pad.buttons |= if up { UP } else { DOWN },
                // The map without the zoom hook: the triggers zoom.
                _ => {
                    if up {
                        pad.right_trigger = 1.0;
                    } else {
                        pad.left_trigger = 1.0;
                    }
                }
            }
        }
        pad
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(virtual_key: u8) -> KeyState {
        KeyState {
            virtual_key,
            ..Default::default()
        }
    }

    /// A message's position word.
    fn at(x: i32, y: i32) -> isize {
        (y << 16 | x) as isize
    }

    const SIZE: Option<(i32, i32)> = Some((1000, 500));
    /// The left button held, as the poll has it.
    const LEFT: u32 = 1 << 1;

    #[test]
    fn only_a_key_newly_down_that_is_no_mouse_button_counts() {
        let down = key(0x28);
        assert!(newly_down(&[down], &[]));
        assert!(!newly_down(&[down], &[down]));
        assert!(!newly_down(&[1, 2, 4, 5, 6].map(key), &[]));
        assert!(newly_down(&[down, key(b'W')], &[down]));
        assert!(!newly_down(&[], &[down]));
    }

    #[test]
    fn a_new_key_gives_the_maps_cursor_back_and_drops_what_the_mouse_began() {
        let mouse = Mouse::new();
        mouse.set_map_cursor_active(true);
        mouse.zoom_wheel.store(120, Ordering::Relaxed);
        *lock(&mouse.drag) = Some(DragStep::default());
        // A key held, or the world: the mouse keeps the cursor.
        mouse.on_keys(&[key(0x28)], &[key(0x28)], || unreachable!());
        mouse.on_keys(&[key(0x28)], &[], || UiMode::None);
        assert!(mouse.map_cursor_active());
        mouse.on_keys(&[key(0x28)], &[], || UiMode::Map);
        assert!(!mouse.map_cursor_active());
        assert_eq!(mouse.take_zoom_wheel(), 0);
        assert!(mouse.take_drag().is_none());
    }

    /// On a menu the cursor goes where the mouse is, once for the menu's hover, and the
    /// left button is A while it is held; a change of mode lets it go.
    #[test]
    fn on_a_menu_the_left_button_is_a_and_the_cursor_is_taken_once() {
        let mouse = Mouse::new();
        assert!(mouse.take_hover_if_moved().is_none());
        assert!(mouse.window_message(UiMode::Menu, SIZE, wm::WM_MOUSEMOVE, 0, at(250, 125)));
        assert_eq!(mouse.take_hover_if_moved(), Some([0.25, 0.25]));
        assert!(mouse.take_hover_if_moved().is_none(), "taken once");
        assert!(!mouse.map_cursor_active(), "not the map");
        assert!(mouse.window_message(UiMode::Menu, SIZE, wm::WM_LBUTTONDOWN, 0, at(250, 125)));
        assert_eq!(mouse.pad(UiMode::Menu, LEFT).buttons & A, A);
        // The window missed the release: the poll sees the button up, and the click's pulse
        // is still A for its length.
        assert_eq!(mouse.pad(UiMode::Menu, 0).buttons & A, A, "the pulse");
        assert!(!lock(&mouse.ui).lmb.down);
        // On the map now: nothing of the menu's is left.
        assert_eq!(mouse.pad(UiMode::Map, LEFT), PadState::default());
        assert!(!mouse.window_message(UiMode::None, SIZE, wm::WM_LBUTTONDOWN, 0, at(1, 1)));
    }

    /// On the map a drag past the threshold pans by the pixels moved and is no click; a
    /// press and release in place is A.
    #[test]
    fn on_the_map_a_drag_pans_and_a_click_in_place_is_a() {
        let mouse = Mouse::new();
        let send = |message, x, y| mouse.window_message(UiMode::Map, SIZE, message, 0, at(x, y));
        assert!(send(wm::WM_LBUTTONDOWN, 100, 100));
        assert!(mouse.map_cursor_active());
        assert_eq!(
            mouse.pad(UiMode::Map, LEFT).buttons,
            0,
            "held is no A on the map"
        );
        // Short of the threshold, then past it: the step is from where the button went down.
        assert!(send(wm::WM_MOUSEMOVE, 103, 100));
        assert!(mouse.take_drag().is_none());
        assert!(send(wm::WM_MOUSEMOVE, 110, 105));
        assert!(send(wm::WM_MOUSEMOVE, 120, 105));
        assert_eq!(
            mouse.take_drag(),
            Some(DragStep {
                prev_norm: [0.1, 0.2],
                cur_norm: [0.12, 0.21],
                dx_px: 20,
                dy_px: 5,
            })
        );
        assert!(mouse.take_drag().is_none(), "taken once");
        assert!(send(wm::WM_LBUTTONUP, 120, 105));
        assert_eq!(mouse.pad(UiMode::Map, 0).buttons, 0, "a drag is no click");
        assert!(send(wm::WM_LBUTTONDOWN, 120, 105));
        assert!(send(wm::WM_LBUTTONUP, 120, 105));
        assert_eq!(mouse.pad(UiMode::Map, 0).buttons, A);
    }

    /// A mouse at rest on the map does not take its cursor back from the pad.
    #[test]
    fn a_mouse_at_rest_leaves_the_maps_cursor_to_the_pad() {
        let mouse = Mouse::new();
        let moved = |x, y| mouse.window_message(UiMode::Map, SIZE, wm::WM_MOUSEMOVE, 0, at(x, y));
        assert!(!moved(500, 300), "the first position only sets where it is");
        assert!(!moved(501, 300));
        assert!(!mouse.map_cursor_active());
        assert!(moved(504, 300));
        assert!(mouse.map_cursor_active());
        mouse.on_pad_activity();
        assert!(!mouse.map_cursor_active());
        assert!(!moved(505, 300));
        assert!(!mouse.map_cursor_active());
    }

    #[test]
    fn a_mouse_at_rest_does_not_count_as_moved() {
        let mut ui = Ui::default();
        assert!(!ui.moved_far((500, 300)));
        assert!(!ui.moved_far((500, 300)));
        assert!(!ui.moved_far((501, 300)));
        assert!(ui.moved_far((503, 300)));
        // From where it last counted, not from the first position.
        assert!(!ui.moved_far((504, 301)));
        assert!(ui.moved_far((503, 302)));
    }
}
