//! A shortcut to the launcher on the user's desktop: `tempo.lnk`, a Shell
//! link to this executable, in its folder, with its icon (the first in the
//! executable, `build.rs`).

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize, IPersistFile,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
};
use windows::core::{HSTRING, Interface};

/// The shortcut's file name on the desktop.
const NAME: &str = "tempo.lnk";

/// Where the shortcut is, on this user's desktop.
pub fn path() -> Result<PathBuf, String> {
    // SAFETY: the known folder's path, a string the call allocates and
    // that is freed below after it is copied.
    unsafe {
        let wide = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)
            .map_err(|e| format!("the desktop folder: {e}"))?;
        let folder = wide.to_string();
        CoTaskMemFree(Some(wide.0 as *const _));
        Ok(PathBuf::from(folder.map_err(|e| e.to_string())?).join(NAME))
    }
}

/// Whether the shortcut is on the desktop.
pub fn exists() -> bool {
    path().is_ok_and(|p| p.is_file())
}

/// Makes the shortcut to `exe` (or makes it again, in place of the one
/// there); returns where it is.
pub fn create(exe: &Path) -> Result<PathBuf, String> {
    let at = path()?;
    let folder = exe.parent().unwrap_or(Path::new("."));
    // SAFETY: COM on this thread for the calls below, each with a valid
    // string; the apartment is left as it was found when it was already set
    // (eframe's window has made it single-threaded).
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let made = (|| -> windows::core::Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(exe.as_os_str()))?;
            link.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()))?;
            link.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0)?;
            link.SetDescription(&HSTRING::from(
                "tempo: the game, the player and the options",
            ))?;
            link.cast::<IPersistFile>()?
                .Save(&HSTRING::from(at.as_os_str()), true)
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        made.map_err(|e| format!("{}: {e}", at.display()))?;
    }
    Ok(at)
}
