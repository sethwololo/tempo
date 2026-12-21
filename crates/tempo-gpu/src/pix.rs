//! PIX on Windows (`TEMPO_PIX=1`): Microsoft's capture libraries loaded
//! before the host device is made.
//!
//! PIX takes a GPU capture (a frame's D3D12 calls, each timed when it is
//! replayed) or a timing capture of a program it launched, or of one that
//! loaded `WinPixGpuCapturer.dll` and `WinPixTimingCapturer.dll` itself
//! before its first D3D12 call: PIX then attaches to the running process.
//! They are loaded from the newest version folder of PIX's installation
//! (`%ProgramFiles%\Microsoft PIX\<version>`), as Microsoft's
//! `PIXLoadLatestWinPixGpuCapturerLibrary` does. Nothing is loaded without
//! the switch: the capturer hooks the device's calls.
//!
//! A frame is also captured with no PIX attached ([`present`]): the
//! library writes it to a file, which PIX opens and `pixtool` replays with
//! no window (docs/notes/frame-replay.md).

use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Whether the GPU capture library is in this process. The host then takes
/// only compiled pipelines that were made with it there, and without it
/// only those made without (`crate::pipeline`, the blobs' folder).
static CAPTURING: AtomicBool = AtomicBool::new(false);

/// Whether PIX's GPU capture library was loaded ([`load`]).
pub(crate) fn capturing() -> bool {
    CAPTURING.load(Ordering::Relaxed)
}

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

/// The capture library's `CaptureNextFrame` (a file's name, a count of
/// frames; an HRESULT), 0 if it has none: what Microsoft's
/// `PIXGpuCaptureNextFrames` calls (`pix3_win.h` of microsoft/PixEvents,
/// MIT), found by name in the library as that header finds it.
static CAPTURE_NEXT: AtomicUsize = AtomicUsize::new(0);

/// At a present, before the host's: with the capture library in the
/// process and a capture folder (`TEMPO_CAPTURE`), a file named `pix` in
/// the folder asks for the frame that begins after this present (the
/// host's calls from this present to the next, with what they read), which
/// the library writes as `frame-<n>.wpix` there; the file `pix` is removed.
/// `frame` is the frame this present shows.
pub(crate) fn present(frame: u64) {
    if !capturing() {
        return;
    }
    let Some(folder) = crate::capture::folder() else {
        return;
    };
    if std::fs::remove_file(folder.join("pix")).is_err() {
        return;
    }
    let next = CAPTURE_NEXT.load(Ordering::Relaxed);
    if next == 0 {
        tracing::warn!(
            "PIX: a frame was asked for, and the capture library has no CaptureNextFrame; none is written"
        );
        return;
    }
    let path = folder.join(format!("frame-{}.wpix", frame + 1));
    // (the library does not write over a file)
    let _ = std::fs::remove_file(&path);
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: the library's export, with the signature its public header
    // calls it by; a null-terminated path.
    let result = unsafe {
        let capture: unsafe extern "system" fn(*const u16, u32) -> i32 = std::mem::transmute(next);
        capture(wide.as_ptr(), 1)
    };
    if result < 0 {
        tracing::warn!(
            path = %path.display(),
            "PIX: the capture library refused the frame asked for ({result:#010x}); none is written"
        );
    } else {
        tracing::info!(path = %path.display(), "PIX: the frame after this present is being written whole");
    }
}

/// The newest version folder of PIX's installation.
fn installed() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("ProgramFiles")?).join("Microsoft PIX");
    std::fs::read_dir(root)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.join("WinPixGpuCapturer.dll").is_file())
        .max()
}

/// Loads the capture libraries if the switch is set; says which, or why not.
pub(crate) fn load() {
    if std::env::var_os("TEMPO_PIX").is_none() {
        return;
    }
    let Some(folder) = installed() else {
        tracing::warn!(
            "PIX (TEMPO_PIX): no WinPixGpuCapturer.dll under %ProgramFiles%\\Microsoft PIX; not loaded"
        );
        return;
    };
    for name in ["WinPixGpuCapturer.dll", "WinPixTimingCapturer.dll"] {
        let path = folder.join(name);
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: a null-terminated path.
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            let error = std::io::Error::last_os_error();
            tracing::warn!(path = %path.display(), %error, "PIX (TEMPO_PIX): a capture library did not load");
        } else {
            if name == "WinPixGpuCapturer.dll" {
                CAPTURING.store(true, Ordering::Relaxed);
                // SAFETY: a module just loaded and a null-terminated name.
                let next = unsafe { GetProcAddress(module, c"CaptureNextFrame".as_ptr().cast()) };
                CAPTURE_NEXT.store(next.map_or(0, |f| f as usize), Ordering::Relaxed);
            }
            tracing::debug!(path = %path.display(), "PIX (TEMPO_PIX): capture library loaded; PIX can attach to the process");
        }
    }
}
