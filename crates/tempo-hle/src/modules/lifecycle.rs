//! The title's life cycle. A console title is never told it is closing:
//! quitting it or launching a new game first suspends it (its suspend
//! routines run, and it has a second to save) and then ends the process.
//! Closing the title's window does the same here; a new launch then starts
//! `tempo` again, which waits for this process to be gone.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]
#![allow(clippy::too_many_arguments)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows_sys::Win32::UI::WindowsAndMessaging::{self as wm, HMENU};
use windows_sys::core::{PCSTR, PCWSTR, w};

use crate::{HleModule, hle_export};

type Routine = extern "system" fn(quiesced: u8, context: *mut c_void);

/// Registration id, routine and context of each suspend routine.
static ROUTINES: Mutex<Vec<(usize, Routine, usize)>> = Mutex::new(Vec::new());

fn routines() -> MutexGuard<'static, Vec<(usize, Routine, usize)>> {
    ROUTINES.lock().unwrap_or_else(|e| e.into_inner())
}

/// How long the console lets suspend routines run before it ends the title.
const SUSPEND_DEADLINE: Duration = Duration::from_secs(1);

const ERROR_INVALID_PARAMETER: u32 = 87;

pub extern "system" fn RegisterAppStateChangeNotification(
    routine: Option<Routine>,
    context: *mut c_void,
    registration: *mut usize,
) -> u32 {
    let Some(routine) = routine else {
        return ERROR_INVALID_PARAMETER;
    };
    if registration.is_null() {
        return ERROR_INVALID_PARAMETER;
    }
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    routines().push((id, routine, context as usize));
    // SAFETY: checked non-null; the title passes room for its registration.
    unsafe { registration.write(id) };
    0
}

pub extern "system" fn UnregisterAppStateChangeNotification(registration: usize) {
    routines().retain(|&(id, ..)| id != registration);
}

/// Registration id, routine and context of each constrained-change routine.
static CONSTRAINED: Mutex<Vec<(usize, Routine, usize)>> = Mutex::new(Vec::new());

fn constrained_routines() -> MutexGuard<'static, Vec<(usize, Routine, usize)>> {
    CONSTRAINED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The title is told it is constrained (`1`) or not (`0`), as a console tells it when the
/// system's own interface covers it: here while the settings menu is open
/// (`crate::settings::menu`, [`constrain`]). The routine's shape, `(BOOLEAN Constrained, PVOID
/// Context)`, is the public Windows SDK's (`um/appnotify.h`, `PAPPCONSTRAIN_CHANGE_ROUTINE`); the
/// title registers one routine (observed: its import, called once before its first screen).
pub extern "system" fn RegisterAppConstrainedChangeNotification(
    routine: Option<Routine>,
    context: *mut c_void,
    registration: *mut usize,
) -> u32 {
    let Some(routine) = routine else {
        return ERROR_INVALID_PARAMETER;
    };
    if registration.is_null() {
        return ERROR_INVALID_PARAMETER;
    }
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    constrained_routines().push((id, routine, context as usize));
    // SAFETY: checked non-null; the title passes room for its registration.
    unsafe { registration.write(id) };
    0
}

pub extern "system" fn UnregisterAppConstrainedChangeNotification(registration: usize) {
    constrained_routines().retain(|&(id, ..)| id != registration);
}

/// Tells the title's constrained-change routines that it is now `constrained` or not, in the
/// order of the calls, on a thread of their own: the call comes from the title's input poll,
/// and a routine may wait for that thread. A change to what was last said is dropped.
pub(crate) fn constrain(constrained: bool) {
    static TELL: Mutex<Option<std::sync::mpsc::Sender<bool>>> = Mutex::new(None);
    let mut tell = TELL.lock().unwrap_or_else(|e| e.into_inner());
    let sender = tell.get_or_insert_with(|| {
        let (sender, changes) = std::sync::mpsc::channel::<bool>();
        std::thread::spawn(move || {
            tempo_tracy::thread_name("tempo: title constrained routines");
            super::placement::title_thread();
            let mut now = false;
            for constrained in changes {
                if constrained == now {
                    continue;
                }
                now = constrained;
                let routines = constrained_routines().clone();
                tracing::info!(constrained, routines = routines.len(), "title: constrained");
                for (_, routine, context) in routines {
                    routine(u8::from(constrained), context as *mut c_void);
                }
            }
        });
        sender
    });
    let _ = sender.send(constrained);
}

/// The window procedure a title window had before ours.
const TITLE_PROC: PCWSTR = w!("tempo.wndproc");

pub extern "system" fn CreateWindowExW(
    ex_style: u32,
    class: PCWSTR,
    name: PCWSTR,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: HWND,
    menu: HMENU,
    instance: HINSTANCE,
    param: *const c_void,
) -> HWND {
    let (x, y, width, height) = fit(parent, (style, ex_style), x, y, width, height);
    // SAFETY: the title's own arguments, forwarded (the size fitted).
    let hwnd = unsafe {
        wm::CreateWindowExW(
            ex_style, class, name, style, x, y, width, height, parent, menu, instance, param,
        )
    };
    hook(hwnd);
    hwnd
}

/// See [`CreateWindowExW`].
pub extern "system" fn CreateWindowExA(
    ex_style: u32,
    class: PCSTR,
    name: PCSTR,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: HWND,
    menu: HMENU,
    instance: HINSTANCE,
    param: *const c_void,
) -> HWND {
    let (x, y, width, height) = fit(parent, (style, ex_style), x, y, width, height);
    // SAFETY: the title's own arguments, forwarded (the size fitted).
    let hwnd = unsafe {
        wm::CreateWindowExA(
            ex_style, class, name, style, x, y, width, height, parent, menu, instance, param,
        )
    };
    hook(hwnd);
    hwnd
}

/// Where a window the title makes goes, and its size with its frame.
///
/// A console title sizes its window to its render target (3840x2160 on a
/// Series X), and its windows have no frame there: here the size is the
/// client area's, or the picture would be drawn a title bar smaller, with
/// black sides. A top-level window larger than the work area is shrunk to
/// fit, its picture's proportions kept, and centred; what it shows is
/// scaled to it (the swap chain stretches).
fn fit(
    parent: HWND,
    (style, ex_style): (u32, u32),
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> (i32, i32, i32, i32) {
    // (`CW_USEDEFAULT` is negative)
    if !parent.is_null() || width <= 0 || height <= 0 {
        return (x, y, width, height);
    }
    let mut area = RECT::default();
    // SAFETY: `area` receives the primary monitor's work area.
    let known =
        unsafe { wm::SystemParametersInfoW(wm::SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0) };
    let mut whole = RECT::default();
    // SAFETY: `whole` holds an empty client area and receives the frame around it.
    let framed = unsafe { wm::AdjustWindowRectEx(&mut whole, style, 0, ex_style) } != 0;
    let frame = if framed {
        (whole.right - whole.left, whole.bottom - whole.top)
    } else {
        (0, 0)
    };
    let work = (area.right - area.left, area.bottom - area.top);
    let fitted = if known == 0 {
        (width, height)
    } else {
        fit_into(work, frame, (width, height))
    };
    let (w, h) = (fitted.0 + frame.0, fitted.1 + frame.1);
    if fitted == (width, height) {
        return (x, y, w, h);
    }
    tracing::debug!(width, height, to = ?fitted, "title window: fitted to the screen");
    let left = area.left + (work.0 - w) / 2;
    let top = area.top + (work.1 - h) / 2;
    (left, top, w, h)
}

/// The size of a client area for a picture of `client` inside a work area of
/// `work`, with a frame that adds `frame`: as it is where it fits, else scaled
/// down.
fn fit_into(work: (i32, i32), frame: (i32, i32), client: (i32, i32)) -> (i32, i32) {
    let room = (work.0 - frame.0, work.1 - frame.1);
    if room.0 <= 0 || room.1 <= 0 || (client.0 <= room.0 && client.1 <= room.1) {
        return client;
    }
    let (width, height) = (f64::from(client.0), f64::from(client.1));
    let scale = f64::min(f64::from(room.0) / width, f64::from(room.1) / height);
    ((width * scale) as i32, (height * scale) as i32)
}

/// Puts our procedure in front of the title's.
fn hook(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    // SAFETY: a window this thread just created. The title's procedure is
    // stored before ours can run.
    unsafe {
        let title = wm::GetWindowLongPtrW(hwnd, wm::GWLP_WNDPROC);
        wm::SetPropW(hwnd, TITLE_PROC, title as *mut c_void);
        wm::SetWindowLongPtrW(hwnd, wm::GWLP_WNDPROC, window_proc as *const () as isize);
    }
    // tempo's title bar and icon on the title's window.
    if hwnd_is_top_level(hwnd) {
        tempo_gpu::dress_window(hwnd as usize);
        // Made visible already (`WS_VISIBLE`): its WM_SHOWWINDOW came before our procedure.
        // SAFETY: a window this thread just created.
        if unsafe { wm::IsWindowVisible(hwnd) } != 0 {
            focus_once(hwnd);
        }
    }
}

/// Brings the title's window to the front the first time it shows, so Play in the launcher
/// leads straight to the game (the launcher allows it, `AllowSetForegroundWindow`).
fn focus_once(hwnd: HWND) {
    static SHOWN: AtomicBool = AtomicBool::new(false);
    if SHOWN.swap(true, Ordering::Relaxed) {
        return;
    }
    // SAFETY: the title's window, on the thread that owns it.
    unsafe {
        wm::SetForegroundWindow(hwnd);
        wm::BringWindowToTop(hwnd);
    }
}

/// Whether `hwnd` has no parent: the window the title shows its picture in.
fn hwnd_is_top_level(hwnd: HWND) -> bool {
    // SAFETY: a window this thread just created.
    unsafe { wm::GetParent(hwnd).is_null() }
}

extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // NVIDIA's tools ask when a message was seen, to measure the time from it
    // to the screen (`tempo_gpu::reflex::pinged`).
    if tempo_gpu::reflex::pinged(message) {
        return 0;
    }
    // A user close (close button, Alt+F4, window or taskbar menu), or another
    // program's (`taskkill`, a WM_CLOSE posted); a console title never sees
    // one. Left to the title's procedure, a WM_CLOSE destroys the window and
    // the title runs on without it, its sound still playing.
    if message == wm::WM_SYSCOMMAND && wparam & 0xFFF0 == wm::SC_CLOSE as usize
        || message == wm::WM_CLOSE && hwnd_is_top_level(hwnd)
    {
        end_title("window closed", 0, Box::new(|| {}));
        return 0;
    }
    // Alt or F10 puts a window into menu mode: the system runs a modal menu
    // loop on the thread that owns the window, which is the title's. The
    // title then stops (no frames, no input) until a key ends the loop, and
    // nothing shows it, since the window has no menu bar;
    // the title aborts itself about half a minute later. A console has no window
    // menu. The mouse still opens it from the title bar.
    if message == wm::WM_SYSCOMMAND && wparam & 0xFFF0 == wm::SC_KEYMENU as usize {
        return 0;
    }
    // The title's window takes the focus the first time it shows.
    if message == wm::WM_SHOWWINDOW && wparam != 0 && hwnd_is_top_level(hwnd) {
        focus_once(hwnd);
    }
    // The system's colours changed: the title bar follows them.
    if message == wm::WM_SETTINGCHANGE {
        tempo_gpu::dress_window(hwnd as usize);
    }
    // Alt+Enter is the layer's (a console title has no such key): the
    // window the picture is shown in becomes a borderless one over its
    // monitor, or goes back.
    if tempo_gpu::alt_enter(hwnd, message, wparam, lparam) {
        return 0;
    }
    // Mouse and keyboard (`gameinput::mnk`): buttons, the wheel, the cursor.
    if let Some(handled) = tempo_gpu::window_input(hwnd, message, wparam, lparam) {
        return handled;
    }
    // SAFETY: the procedure `hook` stored, called the way the system would.
    unsafe {
        let title = wm::GetPropW(hwnd, TITLE_PROC);
        if message == wm::WM_NCDESTROY {
            wm::RemovePropW(hwnd, TITLE_PROC);
        }
        let title = std::mem::transmute::<*mut c_void, wm::WNDPROC>(title);
        wm::CallWindowProcW(title, hwnd, message, wparam, lparam)
    }
}

/// The menu's own end of the game: closed as by its window's button, and with `again` started
/// again, by the launcher where it runs the game, else by this process.
pub(crate) fn leave(again: bool) {
    use tempo_core::restart;
    if !again {
        return end_title("closed from the menu", 0, Box::new(|| {}));
    }
    let by_launcher = restart::by_launcher();
    end_title(
        "restarted from the menu",
        if by_launcher { restart::CODE } else { 0 },
        Box::new(move || {
            // The game is in front and its process is about to be gone: the next one's window may
            // take its place ([`focus_once`]).
            // SAFETY: a plain call.
            unsafe { wm::AllowSetForegroundWindow(wm::ASFW_ANY) };
            if !by_launcher {
                relaunch(std::env::args_os().skip(1).collect());
            }
        }),
    );
}

/// Suspends the title as the console does when it ends it, runs `then`
/// (once), then ends the process with `code`. Returns at once; later calls do nothing.
pub(crate) fn end_title(why: &'static str, code: u32, then: Box<dyn FnOnce() + Send>) {
    static ENDING: AtomicBool = AtomicBool::new(false);
    if ENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    let suspend = routines().clone();
    tracing::info!(routines = suspend.len(), "title: suspending ({why})");
    // Whoever comes first (the routines or the deadline) runs `then`; the
    // other waits for it, so the process never ends halfway through.
    let then = std::sync::Arc::new(Mutex::new(Some(then)));
    let finish = move |how: &str| {
        let mut then = then.lock().unwrap_or_else(|e| e.into_inner());
        tracing::info!("title: ending ({how})");
        if let Some(then) = then.take() {
            then();
        }
        end(code);
    };
    let late = finish.clone();
    // Not on the calling thread: titles hand the suspend to their window
    // thread and wait for it inside the routine.
    std::thread::spawn(move || {
        tempo_tracy::thread_name("tempo: title suspend routines");
        super::placement::title_thread();
        for (_, routine, context) in suspend {
            routine(1, context as *mut c_void);
        }
        finish("suspended");
    });
    std::thread::spawn(move || {
        std::thread::sleep(SUSPEND_DEADLINE);
        late("did not finish suspending in time");
    });
}

/// Set in the environment of a relaunched `tempo`: an inherited handle
/// of the process it replaces.
const RELAUNCHED_FROM: &str = "TEMPO_RELAUNCHED_FROM";

/// Starts `tempo` again with `args` (after the title has suspended), in the environment this
/// one was given; the new process waits until this one has ended.
pub(crate) fn relaunch(args: Vec<std::ffi::OsString>) {
    use windows_sys::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE};
    let mut me: HANDLE = std::ptr::null_mut();
    // SAFETY: an inheritable duplicate of our own process handle.
    let duplicated = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            GetCurrentProcess(),
            GetCurrentProcess(),
            &mut me,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        )
    } != 0;
    let spawned = std::env::current_exe().and_then(|exe| {
        let mut command = std::process::Command::new(exe);
        command
            .args(&args)
            .env_clear()
            .envs(tempo_core::restart::environment())
            .env_remove(RELAUNCHED_FROM);
        if duplicated {
            command.env(RELAUNCHED_FROM, (me as usize).to_string());
        }
        command.spawn()
    });
    match spawned {
        Ok(child) => tracing::info!(pid = child.id(), ?args, "relaunch: started"),
        Err(e) => tracing::warn!(%e, "relaunch: failed, the title just ends"),
    }
}

/// In a relaunched `tempo`: waits (30 s at most) for the process it
/// replaces to be gone, so the two never share the title's files.
pub fn wait_for_previous() {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    let Some(handle) = std::env::var(RELAUNCHED_FROM)
        .ok()
        .and_then(|h| h.parse::<usize>().ok())
    else {
        return;
    };
    // SAFETY: removing our own variable before any other thread reads it.
    unsafe { std::env::remove_var(RELAUNCHED_FROM) };
    let handle = handle as HANDLE;
    // SAFETY: the inherited process handle the previous process gave us.
    unsafe {
        WaitForSingleObject(handle, 30_000);
        CloseHandle(handle);
    }
}

fn end(code: u32) {
    // Updates the title submitted are written on a thread of ours
    // (`TEMPO_ASYNC_SAVES`): written before the process ends (Clancy bc43970).
    super::xgamesave::wait_for_writes_at_end();
    // Release any stiff DualSense triggers and stop pad rumble before
    // terminating (larpcity bb3ce1d).
    super::gameinput::shutdown();
    // Compiled host pipelines kept for the next run.
    tempo_gpu::pipeline::save_pipeline_cache();
    // SAFETY: ends this process, as the console ends a suspended title.
    unsafe { TerminateProcess(GetCurrentProcess(), code) };
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "lifecycle",
        dlls: &[
            "api-ms-win-core-psm-appnotify-*",
            "ext-ms-win-rtcore-ntuser-window-*",
        ],
        exports: vec![
            hle_export!(RegisterAppStateChangeNotification),
            hle_export!(UnregisterAppStateChangeNotification),
            hle_export!(RegisterAppConstrainedChangeNotification),
            hle_export!(UnregisterAppConstrainedChangeNotification),
            hle_export!(CreateWindowExW),
            hle_export!(CreateWindowExA),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::fit_into;

    #[test]
    fn a_window_keeps_the_shape_of_the_picture_it_was_asked_for() {
        let (work, frame) = ((2560, 1440), (16, 39));
        assert_eq!(fit_into(work, frame, (1920, 1080)), (1920, 1080));
        assert_eq!(fit_into(work, frame, (3840, 2160)), (2490, 1401));
        assert_eq!(fit_into(work, (0, 0), (3840, 2160)), (2560, 1440));
        assert_eq!(fit_into(work, frame, (3440, 1440)), (2544, 1064));
    }
}
