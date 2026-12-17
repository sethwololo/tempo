//! The mods folder: what is in it, which of its files are on, and in what order they load.
//!
//! A mod here is a native program by someone else, a `.dll` or an `.asi` (a DLL by another
//! ending), that the layer loads into its own process before the title starts. They all live in
//! one folder, `mods` in the data directory, side by side: that is the layout the mods
//! themselves expect (a plugin host loads the `.asi` files beside it, and writes its log and its
//! own folders there). A file is turned off by a second ending, `.off` (`menu.asi.off`), as other
//! layers' launchers do it; `.disabled` is read as off too.
//!
//! A download unpacked into the folder leaves its files a folder or two down, where nothing
//! loads them: [`nested`] finds those, and [`move_in`] brings up the ones laid out as a layer's
//! folder (their own `mods` folder holding the files).
//!
//! The order of loading and the plugin host's part ([`load`], [`HOSTS`]) are ported from larp's
//! `apps/larp/src/mods.rs` (github.com/larpcity/larp: `load_folders`, by gamingwithhomie, and
//! `ASI_HOSTS`, by VicO), made for one folder.

use std::path::{Path, PathBuf};

/// The folder's name under the data directory.
pub const FOLDER: &str = "mods";

/// Plugin hosts that load the `.asi` files beside them themselves.
pub const HOSTS: &[&str] = &["vicehook.dll"];

/// The ending a file turned off is given, and the other one read as off.
pub const OFF: &str = "off";
const OFF_TOO: &str = "disabled";

/// The mods folder of the data directory `data`.
pub fn folder(data: &Path) -> PathBuf {
    data.join(FOLDER)
}

/// One mod file of the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mod {
    /// Its file name as a mod (`menu.asi`), without the ending that turns it off.
    pub name: String,
    /// The file as it is in the folder (`...\menu.asi.off` when off).
    pub path: PathBuf,
    /// Loaded at the next start.
    pub on: bool,
    /// Its size in bytes.
    pub size: u64,
}

fn ends_with(name: &str, ending: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ending))
}

impl Mod {
    /// An `.asi`: a plugin, which a plugin host beside it loads.
    pub fn is_asi(&self) -> bool {
        ends_with(&self.name, "asi")
    }

    /// One of the plugin hosts ([`HOSTS`]).
    pub fn is_host(&self) -> bool {
        is_host(Path::new(&self.name))
    }
}

fn is_host(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| HOSTS.iter().any(|h| n.eq_ignore_ascii_case(h)))
}

/// A file name read as a mod's: its name as a mod and whether it is on. Nothing for a file
/// that is not a `.dll` or an `.asi`, on or off.
fn read(file: &str) -> Option<(&str, bool)> {
    let (name, on) = if ends_with(file, OFF) || ends_with(file, OFF_TOO) {
        (file.rsplit_once('.')?.0, false)
    } else {
        (file, true)
    };
    (ends_with(name, "dll") || ends_with(name, "asi")).then_some((name, on))
}

/// The mods of `folder`, by name; none where there is no such folder. Of two files that are the
/// same mod (one on, one off), the one that is on is listed.
pub fn list(folder: &Path) -> std::io::Result<Vec<Mod>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut mods: Vec<Mod> = Vec::new();
    for entry in entries {
        let entry = entry?;
        let meta = entry.metadata()?;
        let file = entry.file_name();
        let Some((name, on)) = file.to_str().and_then(read) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let found = Mod {
            name: name.to_owned(),
            path: entry.path(),
            on,
            size: meta.len(),
        };
        match mods
            .iter_mut()
            .find(|m| m.name.eq_ignore_ascii_case(&found.name))
        {
            Some(same) if found.on && !same.on => *same = found,
            Some(_) => {}
            None => mods.push(found),
        }
    }
    mods.sort_by_key(|m| m.name.to_lowercase());
    Ok(mods)
}

/// Turns `m` on or off by renaming its file; the file's new path. Refused where a file of the
/// name it would take is already there.
pub fn set_on(m: &Mod, on: bool) -> std::io::Result<PathBuf> {
    if m.on == on {
        return Ok(m.path.clone());
    }
    let named = if on {
        m.name.clone()
    } else {
        format!("{}.{OFF}", m.name)
    };
    let to = m.path.with_file_name(named);
    if to.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("{} is already there", to.display()),
        ));
    }
    std::fs::rename(&m.path, &to)?;
    Ok(to)
}

/// The `.dll` and `.asi` files of `dir` itself, on or off, by name; none where it cannot be read.
fn natives(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| read(name).is_some())
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// A folder inside the mods folder with mod files in it, as a download unpacked there leaves
/// them: the layer loads only the files of the mods folder itself, so these do not load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nested {
    /// The folder's name.
    pub name: String,
    /// Its own `mods` folder where that one holds the mod files: the download is laid out as a
    /// layer's folder (its `mods` beside what goes elsewhere), and that folder's entries are
    /// what belongs in the mods folder ([`move_in`]).
    pub ready: Option<PathBuf>,
    /// The mod files found, as paths from the folder (`mods\menu.asi`).
    pub files: Vec<String>,
}

/// The folders of `folder` that hold mod files, in themselves or in their own `mods` folder,
/// by name; none where there is no such folder.
pub fn nested(folder: &Path) -> std::io::Result<Vec<Nested>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let inner = entry.path().join(FOLDER);
        let within = natives(&inner);
        let mut files: Vec<String> = within.iter().map(|n| format!("{FOLDER}\\{n}")).collect();
        files.extend(natives(&entry.path()));
        if files.is_empty() {
            continue;
        }
        found.push(Nested {
            name: entry.file_name().to_string_lossy().into_owned(),
            ready: (!within.is_empty()).then_some(inner),
            files,
        });
    }
    found.sort_by_key(|n| n.name.to_lowercase());
    Ok(found)
}

/// Moves every entry of `from` (a [`Nested::ready`] folder) into `folder`, and removes `from`
/// once it is empty; how many were moved. Nothing is moved where `folder` already has an entry
/// of one of the names: the error names them.
pub fn move_in(from: &Path, folder: &Path) -> std::io::Result<usize> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(from)? {
        entries.push(entry?);
    }
    let there: Vec<String> = entries
        .iter()
        .filter(|e| folder.join(e.file_name()).exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    if !there.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("already in {}: {}", folder.display(), there.join(", ")),
        ));
    }
    for entry in &entries {
        std::fs::rename(entry.path(), folder.join(entry.file_name()))?;
    }
    let _ = std::fs::remove_dir(from);
    Ok(entries.len())
}

/// The plugin host that is on among `mods`, if there is one: the `.asi` files that are on are
/// then its to load.
pub fn host(mods: &[Mod]) -> Option<&Mod> {
    mods.iter().find(|m| m.on && m.is_host())
}

/// What happened to one mod file in [`load`].
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// Loaded.
    Loaded(PathBuf),
    /// Loading it failed with this Windows error.
    Failed(PathBuf, u32),
    /// An `.asi` beside a plugin host that loaded: the host loads it. Loaded here as well, it
    /// would run twice, or fail with error 126 when it sorts before the host DLL it imports.
    LeftToHost { asi: PathBuf, host: PathBuf },
}

/// Loads `files` (the folder's `.dll` and `.asi` files that are on) with `load`, by file name,
/// and tells `event` what happened to each. With a plugin host among them, the `.asi` files
/// wait for the host's result: left to the host once it has loaded, else loaded after it, as
/// without a host.
pub fn load(
    mut files: Vec<PathBuf>,
    mut load: impl FnMut(&Path) -> Result<(), u32>,
    mut event: impl FnMut(Event),
) {
    files.sort();
    let mut load_one = |path: PathBuf, event: &mut dyn FnMut(Event)| -> bool {
        match load(&path) {
            Ok(()) => {
                event(Event::Loaded(path));
                true
            }
            Err(code) => {
                event(Event::Failed(path, code));
                false
            }
        }
    };
    let host = files.iter().find(|p| is_host(p)).cloned();
    let mut waiting: Vec<PathBuf> = Vec::new();
    let mut host_loaded = false;
    for path in files {
        let asi = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("asi"));
        if host.is_some() && asi {
            waiting.push(path);
        } else if host.as_ref() == Some(&path) {
            host_loaded = load_one(path, &mut event);
        } else {
            load_one(path, &mut event);
        }
    }
    for asi in waiting {
        match &host {
            Some(host) if host_loaded => event(Event::LeftToHost {
                asi,
                host: host.clone(),
            }),
            _ => {
                load_one(asi, &mut event);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(files: &[&str], fail: &[&str]) -> Vec<Event> {
        let mut events = Vec::new();
        load(
            files.iter().map(PathBuf::from).collect(),
            |p| {
                if fail.iter().any(|f| p.ends_with(f)) {
                    Err(126)
                } else {
                    Ok(())
                }
            },
            |e| events.push(e),
        );
        events
    }

    #[test]
    fn dlls_and_asis_load_by_name() {
        assert_eq!(
            run(&["m/trainer.asi", "m/menu.dll"], &[]),
            [
                Event::Loaded("m/menu.dll".into()),
                Event::Loaded("m/trainer.asi".into()),
            ]
        );
    }

    #[test]
    fn the_asis_beside_a_plugin_host_are_left_to_it_unless_it_fails() {
        assert_eq!(
            run(&["m/x.asi", "m/ViceHook.dll", "m/other.dll"], &[]),
            [
                Event::Loaded("m/ViceHook.dll".into()),
                Event::Loaded("m/other.dll".into()),
                Event::LeftToHost {
                    asi: "m/x.asi".into(),
                    host: "m/ViceHook.dll".into()
                },
            ]
        );
        assert_eq!(
            run(&["m/x.asi", "m/ViceHook.dll"], &["ViceHook.dll"]),
            [
                Event::Failed("m/ViceHook.dll".into(), 126),
                Event::Loaded("m/x.asi".into()),
            ]
        );
    }

    #[test]
    fn a_download_unpacked_in_the_folder_is_found_and_its_mods_folder_moved_in() {
        let dir = std::env::temp_dir().join(format!("tempo-mods-nested-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let at = |name: &str| dir.join(name);
        assert_eq!(nested(&at("none")).unwrap(), []);
        // One laid out as a layer's folder, one with its files at its top, one with none.
        std::fs::create_dir_all(at("Menu-1.0/mods/Menu")).unwrap();
        std::fs::create_dir_all(at("Menu-1.0/bin")).unwrap();
        std::fs::write(at("Menu-1.0/mods/Menu.asi"), "m").unwrap();
        std::fs::write(at("Menu-1.0/mods/ViceHook.dll"), "h").unwrap();
        std::fs::write(at("Menu-1.0/mods/Menu/items.txt"), "").unwrap();
        std::fs::write(at("Menu-1.0/bin/loader.dll"), "").unwrap();
        std::fs::create_dir_all(at("Other/plugins")).unwrap();
        std::fs::write(at("Other/core.dll"), "").unwrap();
        std::fs::write(at("Other/plugins/more.asi"), "").unwrap();
        std::fs::create_dir_all(at("scripts/one")).unwrap();
        std::fs::write(at("scripts/one/main.lua"), "").unwrap();
        let found = nested(&dir).unwrap();
        assert_eq!(
            found,
            [
                Nested {
                    name: "Menu-1.0".to_owned(),
                    ready: Some(at("Menu-1.0").join("mods")),
                    files: vec!["mods\\Menu.asi".to_owned(), "mods\\ViceHook.dll".to_owned()],
                },
                Nested {
                    name: "Other".to_owned(),
                    ready: None,
                    files: vec!["core.dll".to_owned()],
                },
            ]
        );
        assert_eq!(list(&dir).unwrap(), []);

        // A name already in the folder: nothing moves.
        std::fs::write(at("Menu.asi"), "old").unwrap();
        let from = found[0].ready.clone().unwrap();
        let refused = move_in(&from, &dir).unwrap_err();
        assert!(refused.to_string().ends_with(": Menu.asi"), "{refused}");
        assert!(from.join("ViceHook.dll").exists());

        std::fs::remove_file(at("Menu.asi")).unwrap();
        assert_eq!(move_in(&from, &dir).unwrap(), 3);
        let names: Vec<String> = list(&dir).unwrap().into_iter().map(|m| m.name).collect();
        assert_eq!(names, ["Menu.asi", "ViceHook.dll"]);
        assert!(at("Menu/items.txt").exists() && !from.exists());
        // What is left of the download holds no mod file where one is looked for.
        let left: Vec<String> = nested(&dir).unwrap().into_iter().map(|n| n.name).collect();
        assert_eq!(left, ["Other"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_name_is_a_mod_s_by_its_ending() {
        assert_eq!(read("Menu.ASI"), Some(("Menu.ASI", true)));
        assert_eq!(read("hook.dll"), Some(("hook.dll", true)));
        assert_eq!(read("menu.asi.off"), Some(("menu.asi", false)));
        assert_eq!(read("hook.dll.DISABLED"), Some(("hook.dll", false)));
        assert_eq!(read("hook.log"), None);
        assert_eq!(read("notes.off"), None);
        assert_eq!(read("menu.ini"), None);
    }

    #[test]
    fn the_folder_s_mods_are_listed_and_turned_off_and_on_by_their_ending() {
        let dir = std::env::temp_dir().join(format!("tempo-mods-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let at = |name: &str| dir.join(name);
        assert_eq!(list(&at("none")).unwrap(), []);
        std::fs::write(at("b.asi"), "bb").unwrap();
        std::fs::write(at("ViceHook.dll"), "h").unwrap();
        std::fs::write(at("a.dll.off"), "a").unwrap();
        std::fs::write(at("ViceHook.log"), "").unwrap();
        std::fs::create_dir(at("scripts.dll")).unwrap();
        let mods = list(&dir).unwrap();
        let said: Vec<(&str, bool, u64)> = mods.iter().map(|m| (&*m.name, m.on, m.size)).collect();
        assert_eq!(
            said,
            [
                ("a.dll", false, 1),
                ("b.asi", true, 2),
                ("ViceHook.dll", true, 1)
            ]
        );
        assert_eq!(host(&mods).map(|m| &*m.name), Some("ViceHook.dll"));
        assert!(mods[1].is_asi() && !mods[1].is_host());

        // Off: the file takes the ending, and the host is no longer one that loads.
        let off = set_on(&mods[2], false).unwrap();
        assert_eq!(off, at("ViceHook.dll.off"));
        let mods = list(&dir).unwrap();
        assert!(!mods[2].on && host(&mods).is_none());
        // On again: its own name back.
        assert_eq!(set_on(&mods[0], true).unwrap(), at("a.dll"));
        assert!(list(&dir).unwrap()[0].on);
        // A name already taken is not written over; of the two, the one that is on is listed.
        std::fs::write(at("b.asi.off"), "old").unwrap();
        let mods = list(&dir).unwrap();
        assert_eq!(mods.len(), 3);
        assert!(mods[1].on && mods[1].size == 2);
        assert!(set_on(&mods[1], false).is_err());
        assert!(at("b.asi").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
