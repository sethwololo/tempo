//! Native mods: the `.dll` and `.asi` files of every mod that is on in the mods folder (`mods` in the
//! data directory, `tempo_core::mods`: a folder for each mod, and the loose files) are loaded into this
//! process before the title starts, where the settings' `mods` row (`TEMPO_MODS=1`) is on: it is off by
//! default, and safe mode turns it off. The `.asi` files beside a plugin host (ViceHook) are left to that host, which loads
//! them itself once it has loaded.
//!
//! Ported from larp's `apps/larp/src/mods.rs` (github.com/larpcity/larp: `load_mods`; its folders beside the
//! executable, its `winmm.dll` and host-name parts are not part of this port, and its MFG Unlocker part is
//! `mfg.rs`).

use std::path::Path;

use tempo_core::mods::Event;

#[cfg(windows)]
fn load_library(path: &Path) -> Result<(), u32> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: a NUL-terminated UTF-16 path; the module stays loaded for the process. The altered search
    // finds the DLLs a mod brings beside it.
    let handle = unsafe {
        LoadLibraryExW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        )
    };
    if handle.is_null() {
        // SAFETY: plain query of this thread's last error.
        Err(unsafe { GetLastError() })
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn load_library(_path: &Path) -> Result<(), u32> {
    Err(0)
}

/// A mod file as the log names it: its path from the mods folder (`Menu-1.0\mods\menu.asi`).
fn name(folder: &Path, path: &Path) -> String {
    path.strip_prefix(folder)
        .unwrap_or(path)
        .display()
        .to_string()
}

/// Loads the mods that are on, where the settings ask for mods; before the title's image is loaded, which a
/// plugin host waits for. What loaded is kept for the crash log.
pub fn load() {
    if !tempo_switch::flag!("TEMPO_MODS") {
        tracing::info!(
            "mods: off (the settings' mods row turns them on, as TEMPO_MODS=1 does; safe mode off)"
        );
        return;
    }
    let Ok(config) = tempo_core::Config::load() else {
        return;
    };
    let folder = tempo_core::mods::folder(&config.data_dir);
    let folders = match tempo_core::mods::to_load(&folder) {
        Ok(folders) => folders,
        Err(why) => {
            tracing::warn!(folder = %folder.display(), "mods: the folder was not read: {why}");
            return;
        }
    };
    if folders.is_empty() {
        return;
    }
    let name = |path: &Path| name(&folder, path);
    let mut loaded = Vec::new();
    tempo_core::mods::load(folders, load_library, |event| match event {
        Event::Loaded(dll) => {
            tracing::info!(path = %dll.display(), "mod loaded");
            println!("mod            {} loaded", name(&dll));
            loaded.push(name(&dll));
        }
        Event::Failed(dll, code) => {
            tracing::warn!(path = %dll.display(), error = code, "mod did not load");
            println!(
                "mod            {} did not load (Windows error {code}): running without it",
                name(&dll)
            );
        }
        Event::LeftToHost { asi, host } => {
            tracing::info!(path = %asi.display(), host = %host.display(), "mod left to its plugin host");
            println!(
                "mod            {} left to {}, which loads the .asi files beside it",
                name(&asi),
                name(&host)
            );
            loaded.push(format!("{} (by {})", name(&asi), name(&host)));
        }
        Event::Skipped { file, by } => {
            tracing::info!(path = %file.display(), by = %by.display(), "mod not loaded: a later mod's file of its name is");
            println!(
                "mod            {} not loaded: {} is, from later in the order",
                name(&file),
                name(&by)
            );
        }
    });
    tempo_loader::note_mods(&loaded);
}
