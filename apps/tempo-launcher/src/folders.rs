//! Moving one of the folders tempo writes in (`tempo_core::folders`) to where the player wants it.
//!
//! On the same drive the folder is renamed. To another it is copied beside its new place first
//! (`<folder>.moving`), put there whole, then named in the player's file, and only then is the old
//! one deleted: until the file names the new folder the old one is whole and in use, so a stop, a
//! full disk or a lost drive on the way changes nothing.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tempo_core::folders::{Folder, choose, within};
use tempo_theme::text::{tr, trf};

/// A move under way, or done with its outcome.
pub struct Move {
    pub folder: Folder,
    pub to: PathBuf,
    /// Bytes copied, and how many there are; none where the folder is renamed.
    pub copied: Arc<AtomicU64>,
    pub of: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    /// Why it was not moved, or what is left to tell of a move that was.
    pub done: Arc<OnceLock<Result<Option<String>, String>>>,
}

impl Move {
    /// Moves `folder` from `from` to `to`, on a thread.
    pub fn start(
        folder: Folder,
        from: PathBuf,
        to: PathBuf,
        repaint: impl Fn() + Send + 'static,
    ) -> Move {
        let this = Move {
            folder,
            to: to.clone(),
            copied: Arc::default(),
            of: Arc::default(),
            stop: Arc::default(),
            done: Arc::default(),
        };
        let (copied, of) = (this.copied.clone(), this.of.clone());
        let (stop, done) = (this.stop.clone(), this.done.clone());
        std::thread::spawn(move || {
            let goes = Goes {
                copied: &copied,
                of: &of,
                stop: &stop,
            };
            let _ = done.set(moved(&from, &to, &goes, || choose(folder, &to)));
            repaint();
        });
        this
    }

    /// Asks it to stop: what was copied is deleted, and the folder stays where it was.
    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Relaxed)
    }
}

/// Why `folder` cannot go to `to`, with the two folders where they are now.
pub fn refused(to: &Path, from: &Path, other: &Path) -> Option<String> {
    if within(to, from) || within(from, to) {
        return Some(trf("launcher.folders.is_the_one_in_use", &[&to.display()]));
    }
    if within(to, other) || within(other, to) {
        return Some(tr("launcher.folders.one_inside_the_other").to_owned());
    }
    tempo_core::ensure_outside_repo(to)
        .err()
        .map(|e| e.to_string())
}

/// How a copy goes, for the page.
pub struct Goes<'a> {
    pub copied: &'a AtomicU64,
    pub of: &'a AtomicU64,
    pub stop: &'a AtomicBool,
}

/// Windows' error of a rename from one drive to another.
const NOT_SAME_DEVICE: i32 = 17;

/// Moves the folder `from` to `to`, which is not there or is empty; `keep` names it in the
/// player's file. What is left to say of a move that was made: the old folder, where it could not
/// be deleted.
fn moved(
    from: &Path,
    to: &Path,
    goes: &Goes,
    keep: impl Fn() -> anyhow::Result<()>,
) -> Result<Option<String>, String> {
    let keep = || keep().map_err(|e| format!("{e:#}"));
    if !from.exists() {
        std::fs::create_dir_all(to).map_err(|e| at(e, to))?;
        keep()?;
        return Ok(None);
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| at(e, parent))?;
    }
    if to.exists() {
        std::fs::remove_dir(to).map_err(|e| at(e, to))?;
    }
    match unused(|| std::fs::rename(from, to)) {
        Ok(()) => {
            return match keep() {
                Ok(()) => Ok(None),
                Err(why) => {
                    std::fs::rename(to, from).map_err(|e| at(e, to))?;
                    Err(why)
                }
            };
        }
        Err(e) if e.raw_os_error() == Some(NOT_SAME_DEVICE) => {}
        Err(e) => return Err(in_use(from, &e)),
    }
    by_copy(from, to, goes, keep)
}

/// Moves `from` to another drive, where `to` is not there.
fn by_copy(
    from: &Path,
    to: &Path,
    goes: &Goes,
    keep: impl Fn() -> Result<(), String>,
) -> Result<Option<String>, String> {
    // A folder with a file open in it cannot be renamed: this one is given another name and its
    // own again, so that nothing writes in it while it is copied.
    let aside = beside(from, "moving");
    unused(|| std::fs::rename(from, &aside)).map_err(|e| in_use(from, &e))?;
    unused(|| std::fs::rename(&aside, from)).map_err(|e| at(e, &aside))?;
    let new = beside(to, "moving");
    let _ = std::fs::remove_dir_all(&new);
    let copied = copy_all(from, &new, goes)
        .and_then(|()| std::fs::rename(&new, to).map_err(|e| at(e, to)))
        .and_then(|()| keep());
    if let Err(why) = copied {
        let _ = std::fs::remove_dir_all(&new);
        let _ = std::fs::remove_dir_all(to);
        return Err(why);
    }
    Ok(std::fs::remove_dir_all(from).err().map(|e| {
        let why = at(e, from);
        trf("launcher.folders.the_old_one_is_left", &[&why])
    }))
}

/// `act`, again for up to a second where it is refused: an antivirus or the indexer has a folder
/// open for a moment.
pub fn unused(act: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    for _ in 0..10 {
        match act() {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(Duration::from_millis(100));
            }
            done => return done,
        }
    }
    act()
}

pub fn in_use(folder: &Path, e: &std::io::Error) -> String {
    let folder = folder.display();
    trf("launcher.folders.something_in_it_is_open", &[&folder, e])
}

pub fn at(e: std::io::Error, path: &Path) -> String {
    format!("{}: {e}", path.display())
}

/// `path` with `suffix` after its whole name.
pub fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".");
    name.push(suffix);
    path.with_file_name(name)
}

/// What is under a folder: its folders, each after the one it is in, and its files with their
/// sizes, by their paths under it, in their order.
#[derive(Default, PartialEq)]
pub struct Held {
    pub folders: Vec<PathBuf>,
    pub files: Vec<(PathBuf, u64)>,
}

/// Everything under `dir`. A link in it is an error: copied, it would be another thing, and what
/// it leads to may be anywhere.
pub fn held(dir: &Path) -> Result<Held, String> {
    fn walk(top: &Path, under: &Path, out: &mut Held) -> Result<(), String> {
        let dir = top.join(under);
        for entry in std::fs::read_dir(&dir).map_err(|e| at(e, &dir))? {
            let entry = entry.map_err(|e| at(e, &dir))?;
            let data = entry.metadata().map_err(|e| at(e, &entry.path()))?;
            let path = under.join(entry.file_name());
            if data.is_symlink() {
                return Err(is_a_link(&entry.path()));
            } else if data.is_dir() {
                out.folders.push(path.clone());
                walk(top, &path, out)?;
            } else {
                out.files.push((path, data.len()));
            }
        }
        Ok(())
    }
    if std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_symlink()) {
        return Err(is_a_link(dir));
    }
    let mut out = Held::default();
    walk(dir, Path::new(""), &mut out)?;
    out.folders.sort();
    out.files.sort();
    Ok(out)
}

fn is_a_link(path: &Path) -> String {
    trf("launcher.folders.has_a_link", &[&path.display()])
}

/// Copies all of `from` into the new folder `to`, after seeing that its drive has the room.
pub fn copy_all(from: &Path, to: &Path, goes: &Goes) -> Result<(), String> {
    let held = held(from)?;
    let bytes: u64 = held.files.iter().map(|(_, size)| size).sum();
    std::fs::create_dir_all(to).map_err(|e| at(e, to))?;
    // (each file may take a cluster of 4 KiB more than its bytes)
    let needs = bytes + 4096 * held.files.len() as u64;
    if let Some(free) = free(to)
        && free < needs
    {
        let gb = |n: u64| format!("{:.1}", n as f64 / 1e9);
        return Err(trf(
            "launcher.folders.no_room",
            &[&gb(needs), &gb(free), &to.display()],
        ));
    }
    goes.of.store(bytes, Relaxed);
    for folder in &held.folders {
        let folder = to.join(folder);
        std::fs::create_dir(&folder).map_err(|e| at(e, &folder))?;
    }
    for (file, size) in &held.files {
        if goes.stop.load(Relaxed) {
            return Err(tr("launcher.folders.stopped").to_owned());
        }
        let (old, new) = (from.join(file), to.join(file));
        let copied = std::fs::copy(&old, &new).map_err(|e| at(e, &new))?;
        if copied != *size {
            return Err(trf(
                "launcher.folders.something_in_it_is_open",
                &[&old.display(), &format!("{copied} / {size}")],
            ));
        }
        goes.copied.fetch_add(*size, Relaxed);
    }
    Ok(())
}

/// Bytes free for this user on the drive of `dir`, which is there.
fn free(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: a NUL-terminated path that outlives the call, and a place for the one answer asked.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tempo-move-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A folder with files in folders, an empty one among them.
    fn filled(dir: &Path) {
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        std::fs::write(dir.join("top.txt"), "top").unwrap();
        std::fs::write(dir.join("a/b/deep.bin"), vec![7u8; 70_000]).unwrap();
    }

    fn is_filled(dir: &Path) -> bool {
        std::fs::read(dir.join("a/b/deep.bin")).is_ok_and(|b| b == vec![7u8; 70_000])
            && std::fs::read_to_string(dir.join("top.txt")).is_ok_and(|t| t == "top")
            && dir.join("empty").is_dir()
    }

    struct Counts(AtomicU64, AtomicU64, AtomicBool);

    impl Counts {
        fn new() -> Counts {
            Counts(AtomicU64::new(0), AtomicU64::new(0), AtomicBool::new(false))
        }

        fn goes(&self) -> Goes<'_> {
            Goes {
                copied: &self.0,
                of: &self.1,
                stop: &self.2,
            }
        }
    }

    #[test]
    fn a_folder_is_moved_whole_into_a_new_or_an_empty_one() {
        let dir = scratch("whole");
        let (from, to) = (dir.join("from"), dir.join("far/away"));
        let counts = Counts::new();
        filled(&from);
        assert_eq!(moved(&from, &to, &counts.goes(), || Ok(())), Ok(None));
        assert!(is_filled(&to) && !from.exists());
        std::fs::create_dir(&from).unwrap();
        assert_eq!(moved(&to, &from, &counts.goes(), || Ok(())), Ok(None));
        assert!(is_filled(&from) && !to.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_move_that_is_not_kept_leaves_the_folder_where_it_was() {
        let dir = scratch("kept");
        let (from, to) = (dir.join("from"), dir.join("to"));
        let counts = Counts::new();
        filled(&from);
        let refuses = || Err(anyhow::anyhow!("no"));
        assert_eq!(moved(&from, &to, &counts.goes(), refuses), Err("no".into()));
        assert!(is_filled(&from) && !to.exists());
        // Nor does one that would mix with files that are there.
        std::fs::create_dir(&to).unwrap();
        std::fs::write(to.join("other"), "other").unwrap();
        assert!(moved(&from, &to, &counts.goes(), || Ok(())).is_err());
        assert!(is_filled(&from) && to.join("other").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_goes_to_another_drive_whole_or_stays() {
        let dir = scratch("drive");
        let (from, to) = (dir.join("from"), dir.join("to"));
        filled(&from);
        let left = dir.join("to.moving");
        let refuses = || Err("no".to_owned());
        let stays = by_copy(&from, &to, &Counts::new().goes(), refuses);
        assert_eq!(stays, Err("no".into()));
        assert!(is_filled(&from) && !to.exists() && !left.exists());
        let counts = Counts::new();
        counts.2.store(true, Relaxed);
        assert!(by_copy(&from, &to, &counts.goes(), || Ok(())).is_err());
        assert!(is_filled(&from) && !to.exists() && !left.exists());
        // What an earlier copy that was cut short left does not get in.
        std::fs::create_dir(&left).unwrap();
        std::fs::write(left.join("half"), "half").unwrap();
        let goes = by_copy(&from, &to, &Counts::new().goes(), || Ok(()));
        assert_eq!(goes, Ok(None));
        assert!(is_filled(&to) && !to.join("half").exists() && !from.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_with_an_open_file_is_not_moved() {
        let dir = scratch("open");
        let (from, to) = (dir.join("from"), dir.join("to"));
        filled(&from);
        let open = std::fs::File::open(from.join("top.txt")).unwrap();
        assert!(moved(&from, &to, &Counts::new().goes(), || Ok(())).is_err());
        assert!(by_copy(&from, &to, &Counts::new().goes(), || Ok(())).is_err());
        assert!(is_filled(&from) && !to.exists());
        drop(open);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_copy_is_whole_counts_its_bytes_and_stops_when_asked() {
        let dir = scratch("copy");
        let (from, to) = (dir.join("from"), dir.join("to"));
        filled(&from);
        let counts = Counts::new();
        copy_all(&from, &to, &counts.goes()).unwrap();
        assert!(is_filled(&to) && is_filled(&from));
        let of = counts.1.load(Relaxed);
        assert_eq!((counts.0.load(Relaxed), of), (70_003, 70_003));
        counts.2.store(true, Relaxed);
        assert!(copy_all(&from, &dir.join("again"), &counts.goes()).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_goes_neither_into_itself_nor_into_the_other() {
        let dir = scratch("refused");
        let (cache, data) = (dir.join("cache"), dir.join("data"));
        for to in [&cache, &cache.join("in"), &dir, &data, &data.join("in")] {
            assert!(refused(to, &cache, &data).is_some(), "{}", to.display());
        }
        assert_eq!(refused(&dir.join("new"), &cache, &data), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
