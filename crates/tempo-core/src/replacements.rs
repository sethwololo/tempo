//! The folder of our compiled replacement shaders, which `tempo_gpu::shader_replace` reads at the
//! start of a run, and the file in it that turns them on. The runtime finds the folder here; the
//! launcher's System page shows it, where it holds any, and turns the replacements on and off.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The variable that names the folder in place of the ones looked for.
pub const VARIABLE: &str = "TEMPO_SHADER_REPLACE";

/// The file whose presence in the folder turns the replacements on. Without it every program runs
/// its translation, as with an empty folder or none: that is the default.
pub const ENABLE: &str = ".enable";

/// What [`ENABLE`] says to whoever opens the folder.
const ENABLE_TEXT: &str = "While this file is here, tempo uses the replacement shaders in this folder in place of its own \
translation of those programs. Without it tempo translates every program itself. The launcher's System page \
(Developer) writes and removes it; deleting it turns the replacements off.\r\n";

/// The folders looked for, in order, for a program in `dir`: `shader-replace` in it (a
/// distribution's layout), and one and two folders up (the build's `target\shader-replace`, for a
/// program in `target\<profile>` or `target\<target>\<profile>`).
pub fn looked_for(dir: &Path) -> Vec<PathBuf> {
    [Some(dir), dir.parent(), dir.parent().and_then(Path::parent)]
        .into_iter()
        .flatten()
        .map(|d| d.join("shader-replace"))
        .collect()
}

/// The folder for a program in `dir`: [`VARIABLE`]'s when it is set, else the first of
/// [`looked_for`] that exists. Without one, the folders looked for.
pub fn folder(dir: &Path) -> Result<PathBuf, Vec<PathBuf>> {
    find(std::env::var_os(VARIABLE), dir)
}

fn find(named: Option<OsString>, dir: &Path) -> Result<PathBuf, Vec<PathBuf>> {
    if let Some(named) = named.filter(|v| !v.is_empty()) {
        return Ok(named.into());
    }
    let looked = looked_for(dir);
    looked.iter().find(|d| d.is_dir()).cloned().ok_or(looked)
}

/// Whether the replacements in `folder` are turned on ([`ENABLE`] is there).
pub fn enabled(folder: &Path) -> bool {
    folder.join(ENABLE).exists()
}

/// Turns the replacements in `folder` on (writes [`ENABLE`]) or off (removes it).
pub fn set_enabled(folder: &Path, on: bool) -> std::io::Result<()> {
    let file = folder.join(ENABLE);
    if on {
        return std::fs::write(file, ENABLE_TEXT);
    }
    match std::fs::remove_file(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tempo-replacements-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_folder_is_the_variables_else_the_first_that_exists() {
        let root = scratch("find");
        let exe = root.join("target").join("release");
        std::fs::create_dir_all(&exe).unwrap();
        let looked = looked_for(&exe);
        assert_eq!(
            looked,
            [
                exe.join("shader-replace"),
                root.join("target").join("shader-replace"),
                root.join("shader-replace"),
            ]
        );
        assert_eq!(find(None, &exe), Err(looked));
        std::fs::create_dir(root.join("target").join("shader-replace")).unwrap();
        assert_eq!(
            find(Some(OsString::new()), &exe),
            Ok(root.join("target").join("shader-replace"))
        );
        std::fs::create_dir(exe.join("shader-replace")).unwrap();
        assert_eq!(find(None, &exe), Ok(exe.join("shader-replace")));
        assert_eq!(
            find(Some("D:\\elsewhere".into()), &exe),
            Ok(PathBuf::from("D:\\elsewhere"))
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn they_are_off_until_the_file_turns_them_on() {
        let dir = scratch("toggle");
        // No folder at all: off.
        assert!(!enabled(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!enabled(&dir));
        // An earlier version's file that turned them off says nothing now.
        std::fs::write(dir.join(".disable"), "").unwrap();
        assert!(!enabled(&dir));
        set_enabled(&dir, true).unwrap();
        assert!(enabled(&dir));
        set_enabled(&dir, true).unwrap();
        assert!(enabled(&dir));
        set_enabled(&dir, false).unwrap();
        assert!(!enabled(&dir));
        set_enabled(&dir, false).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
