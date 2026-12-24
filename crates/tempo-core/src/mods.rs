//! The mods folder: what is in it, which of its mods are on, and in what order they load.
//!
//! A mod here is a native program by someone else, a `.dll` or an `.asi` (a DLL by another
//! ending), that the layer loads into its own process before the title starts. The folder is
//! `mods` in the data directory. A mod is a folder of its own there, as its download unpacks
//! (a [`Package`]): the layer loads the mod files of that folder and of the `mods` folder inside
//! it, which is where a download laid out as a layer's folder keeps them. Loose files in the
//! mods folder itself load too, the layout other layers have and installers write to. A plugin
//! host loads the `.asi` files beside it, and writes its log and its own folders there, so a
//! host and its plugins in one folder stay as they came.
//!
//! The mods in folders load in the order of [`ORDER`], a file of their names in the mods folder
//! that the launcher writes ([`move_package`]); one it does not name loads after those it does,
//! by name. Of a file two mods both bring, the later one's copy is the one loaded, as mod
//! managers have it; the loose files come before every mod.
//!
//! A file or a mod's folder is turned off by a second ending, `.off` (`menu.asi.off`), as other
//! layers' launchers do it; `.disabled` is read as off too.
//!
//! The order of loading and the plugin host's part ([`load`], [`HOSTS`]) are ported from larp's
//! `apps/larp/src/mods.rs` (github.com/larpcity/larp: `load_folders`, by gamingwithhomie, and
//! `ASI_HOSTS`, by VicO).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The folder's name under the data directory.
pub const FOLDER: &str = "mods";

/// Plugin hosts that load the `.asi` files beside them themselves.
pub const HOSTS: &[&str] = &["vicehook.dll"];

/// The file of the mods folder that keeps the order its mods load in: a name a line, the
/// folder's name without the ending that turns it off.
pub const ORDER: &str = "tempo-order.txt";

/// The ending a file turned off is given, and the other one read as off.
pub const OFF: &str = "off";
const OFF_TOO: &str = "disabled";

/// The mods folder of the data directory `data`.
pub fn folder(data: &Path) -> PathBuf {
    data.join(FOLDER)
}

/// One mod file of a folder.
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

/// A name without the ending that turns it off, and whether it is on.
fn switched(file: &str) -> (&str, bool) {
    match file.rsplit_once('.') {
        Some((name, _)) if ends_with(file, OFF) || ends_with(file, OFF_TOO) => (name, false),
        _ => (file, true),
    }
}

/// A file name read as a mod's: its name as a mod and whether it is on. Nothing for a file
/// that is not a `.dll` or an `.asi`, on or off.
fn read(file: &str) -> Option<(&str, bool)> {
    let (name, on) = switched(file);
    (ends_with(name, "dll") || ends_with(name, "asi")).then_some((name, on))
}

/// The mod files of `folder` itself, by name; none where there is no such folder. Of two files
/// that are the same mod (one on, one off), the one that is on is listed.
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

/// Renames `path`, whose name as a mod is `name`, to the name that is on or off; the new path.
/// Refused where something of the name it would take is already there.
fn rename(path: &Path, name: &str, on: bool) -> std::io::Result<PathBuf> {
    let named = if on {
        name.to_owned()
    } else {
        format!("{name}.{OFF}")
    };
    let to = path.with_file_name(named);
    if to.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("{} is already there", to.display()),
        ));
    }
    std::fs::rename(path, &to)?;
    Ok(to)
}

/// Turns `m` on or off by renaming its file; the file's new path.
pub fn set_on(m: &Mod, on: bool) -> std::io::Result<PathBuf> {
    if m.on == on {
        return Ok(m.path.clone());
    }
    rename(&m.path, &m.name, on)
}

/// A mod in a folder of its own inside the mods folder, as its download unpacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    /// The folder's name as a mod, without the ending that turns it off.
    pub name: String,
    /// The folder as it is (`...\Menu-1.0.off` when off).
    pub path: PathBuf,
    /// Loaded at the next start.
    pub on: bool,
    /// Its mod files by the folder they are in: its own, then its `mods` folder's (a download
    /// laid out as a layer's folder keeps them there). Each loads as a folder of loose files
    /// does, a plugin host with the `.asi` files beside it.
    pub folders: Vec<Vec<Mod>>,
}

impl Package {
    /// Its mod files, in the order of [`Self::folders`].
    pub fn files(&self) -> impl Iterator<Item = &Mod> {
        self.folders.iter().flatten()
    }
}

/// The names [`ORDER`] of `folder` lists, in its order; none where there is no such file.
fn order(folder: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(folder.join(ORDER)).unwrap_or_default();
    let names = text.lines().map(str::trim).filter(|l| !l.is_empty());
    names.map(str::to_lowercase).collect()
}

/// The folders of `folder` that hold mod files, in themselves or in their own `mods` folder, in
/// the order they load ([`ORDER`], then by name); none where there is no such folder. A folder
/// without a mod file is not a mod: a plugin host's own folder of scripts or data, say.
pub fn packages(folder: &Path) -> std::io::Result<Vec<Package>> {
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
        let path = entry.path();
        let folders: Vec<Vec<Mod>> = [list(&path)?, list(&path.join(FOLDER))?]
            .into_iter()
            .filter(|files| !files.is_empty())
            .collect();
        if folders.is_empty() {
            continue;
        }
        let file = entry.file_name().to_string_lossy().into_owned();
        let (name, on) = switched(&file);
        found.push(Package {
            name: name.to_owned(),
            path,
            on,
            folders,
        });
    }
    let order = order(folder);
    found.sort_by_key(|p| {
        let name = p.name.to_lowercase();
        let place = order.iter().position(|listed| *listed == name);
        (place.unwrap_or(usize::MAX), name)
    });
    Ok(found)
}

/// Moves the mod named `name` one place earlier (`up`) or later in the order the mods of
/// `folder` load in, and writes the order of them all to [`ORDER`]. Nothing is written where
/// it is not among them or is already at that end.
pub fn move_package(folder: &Path, name: &str, up: bool) -> std::io::Result<()> {
    let mut names: Vec<String> = packages(folder)?.into_iter().map(|p| p.name).collect();
    let Some(at) = names.iter().position(|n| n.eq_ignore_ascii_case(name)) else {
        return Ok(());
    };
    let to = if up { at.checked_sub(1) } else { Some(at + 1) };
    let Some(to) = to.filter(|&to| to < names.len()) else {
        return Ok(());
    };
    names.swap(at, to);
    std::fs::write(folder.join(ORDER), names.join("\n") + "\n")
}

/// Turns the mod `p` on or off by renaming its folder; the folder's new path.
pub fn set_package_on(p: &Package, on: bool) -> std::io::Result<PathBuf> {
    if p.on == on {
        return Ok(p.path.clone());
    }
    rename(&p.path, &p.name, on)
}

/// The files to load from the mods folder `folder`, a list for each folder they are in, in the
/// order [`load`] takes them: the loose files that are on, then each mod that is on, in the
/// mods' order ([`packages`]), its own folder's files and then its `mods` folder's.
pub fn to_load(folder: &Path) -> std::io::Result<Vec<Vec<PathBuf>>> {
    let on = |files: &[Mod]| -> Vec<PathBuf> {
        let files = files.iter().filter(|m| m.on);
        files.map(|m| m.path.clone()).collect()
    };
    let mut folders = vec![on(&list(folder)?)];
    for package in packages(folder)?.iter().filter(|p| p.on) {
        folders.extend(package.folders.iter().map(|files| on(files)));
    }
    folders.retain(|files| !files.is_empty());
    Ok(folders)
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
    /// Not loaded: a later folder's file of its name is, `by`.
    Skipped { file: PathBuf, by: PathBuf },
}

/// Loads the mods of `folders` (each one's `.dll` and `.asi` files that are on, the folders in
/// the order of [`to_load`]) with `load`, by file name within a folder, and tells `event` what
/// happened to each.
///
/// Of a file name that several folders hold, the last folder's copy is the one loaded: a mod wins
/// over those before it, and over the loose files. A `.dll` that wins is loaded before what is
/// left of the first folder that held one of its name, whose files may need it: two mods that each
/// bring the plugin host load the later one's, and the earlier one's plugins find it loaded.
///
/// In a folder whose plugin host is the one loaded, the `.asi` files wait for its result: left to
/// the host once it has loaded, else loaded after it, as without a host.
pub fn load(
    mut folders: Vec<Vec<PathBuf>>,
    mut load: impl FnMut(&Path) -> Result<(), u32>,
    mut event: impl FnMut(Event),
) {
    let lower = |p: &Path| {
        let name = p.file_name().unwrap_or_default();
        name.to_string_lossy().to_lowercase()
    };
    let is_asi = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("asi"));
    for files in &mut folders {
        files.sort();
    }
    let named = folders.iter().flatten().map(|p| (lower(p), p.clone()));
    let wins: HashMap<String, PathBuf> = named.collect();
    // Each file loaded so far, and whether it did.
    let mut done: HashMap<PathBuf, bool> = HashMap::new();
    let mut load_one = |path: &Path, event: &mut dyn FnMut(Event)| -> bool {
        *done.entry(path.to_owned()).or_insert_with(|| {
            let result = load(path);
            event(match result {
                Ok(()) => Event::Loaded(path.to_owned()),
                Err(code) => Event::Failed(path.to_owned(), code),
            });
            result.is_ok()
        })
    };
    for files in folders {
        let (own, lost): (Vec<_>, Vec<_>) = files.into_iter().partition(|p| wins[&lower(p)] == *p);
        for path in lost {
            let by = &wins[&lower(&path)];
            if !is_asi(by) {
                load_one(by, &mut event);
            }
            event(Event::Skipped {
                file: path,
                by: by.clone(),
            });
        }
        let host = own.iter().find(|p| is_host(p));
        let host_loaded = host.is_some_and(|host| {
            // (what comes before it by name still does)
            for path in own.iter().take_while(|p| *p != host).filter(|p| !is_asi(p)) {
                load_one(path, &mut event);
            }
            load_one(host, &mut event)
        });
        for path in own.iter().filter(|p| host.is_none() || !is_asi(p)) {
            load_one(path, &mut event);
        }
        for asi in own.iter().filter(|p| host.is_some() && is_asi(p)) {
            match host {
                Some(host) if host_loaded => event(Event::LeftToHost {
                    asi: asi.clone(),
                    host: host.clone(),
                }),
                _ => {
                    load_one(asi, &mut event);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(files: &[&str], fail: &[&str]) -> Vec<Event> {
        run_folders(&[files], fail)
    }

    fn run_folders(folders: &[&[&str]], fail: &[&str]) -> Vec<Event> {
        let mut events = Vec::new();
        load(
            folders
                .iter()
                .map(|files| files.iter().map(PathBuf::from).collect())
                .collect(),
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
    fn a_name_loads_once_from_the_last_folder_and_an_earlier_one_s_plugins_find_it_loaded() {
        let skipped = |file: &str, by: &str| Event::Skipped {
            file: file.into(),
            by: by.into(),
        };
        // Two mods that each bring the host: the first one's is skipped, and its plugin is
        // loaded here, after the other's host, since no host of its folder loads it.
        assert_eq!(
            run_folders(
                &[
                    &["a/mods/ViceHook.dll", "a/mods/menu.asi"],
                    &["b/ViceHook.dll", "b/other.asi", "b/tool.dll"],
                ],
                &[]
            ),
            [
                Event::Loaded("b/ViceHook.dll".into()),
                skipped("a/mods/ViceHook.dll", "b/ViceHook.dll"),
                Event::Loaded("a/mods/menu.asi".into()),
                Event::Loaded("b/tool.dll".into()),
                Event::LeftToHost {
                    asi: "b/other.asi".into(),
                    host: "b/ViceHook.dll".into()
                },
            ]
        );
        // The loose files lose to any mod's, in any case of letters; a plugin that wins loads in
        // its own mod's turn, and a file that wins and fails has no other tried in its place.
        assert_eq!(
            run_folders(
                &[
                    &["lib.dll", "menu.asi", "z.asi"],
                    &["a/first.dll"],
                    &["b/LIB.dll", "b/Menu.asi"],
                ],
                &["LIB.dll"]
            ),
            [
                Event::Failed("b/LIB.dll".into(), 126),
                skipped("lib.dll", "b/LIB.dll"),
                skipped("menu.asi", "b/Menu.asi"),
                Event::Loaded("z.asi".into()),
                Event::Loaded("a/first.dll".into()),
                Event::Loaded("b/Menu.asi".into()),
            ]
        );
        // A plugin in a folder of its own, after the host's folder.
        assert_eq!(
            run_folders(&[&["host/ViceHook.dll"], &["menu/menu.asi"]], &[]),
            [
                Event::Loaded("host/ViceHook.dll".into()),
                Event::Loaded("menu/menu.asi".into()),
            ]
        );
    }

    #[test]
    fn a_mod_is_a_folder_with_mod_files_in_it_or_in_its_mods_folder() {
        let dir = std::env::temp_dir().join(format!("tempo-mods-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let at = |name: &str| dir.join(name);
        assert_eq!(packages(&at("none")).unwrap(), []);
        // One laid out as a layer's folder, one with its files at its top, one turned off, and
        // a folder that is no mod.
        std::fs::create_dir_all(at("Menu-1.0/mods/Menu")).unwrap();
        std::fs::create_dir_all(at("Menu-1.0/bin")).unwrap();
        std::fs::write(at("Menu-1.0/mods/Menu.asi"), "m").unwrap();
        std::fs::write(at("Menu-1.0/mods/ViceHook.dll"), "h").unwrap();
        std::fs::write(at("Menu-1.0/mods/Menu/items.txt"), "").unwrap();
        std::fs::write(at("Menu-1.0/bin/loader.dll"), "").unwrap();
        std::fs::create_dir_all(at("Other/plugins")).unwrap();
        std::fs::write(at("Other/core.dll"), "").unwrap();
        std::fs::write(at("Other/side.dll.off"), "").unwrap();
        std::fs::write(at("Other/plugins/more.asi"), "").unwrap();
        std::fs::create_dir_all(at("Third.off")).unwrap();
        std::fs::write(at("Third.off/third.asi"), "").unwrap();
        std::fs::create_dir_all(at("scripts/one")).unwrap();
        std::fs::write(at("scripts/one/main.lua"), "").unwrap();
        std::fs::write(at("loose.dll"), "").unwrap();

        let found = packages(&dir).unwrap();
        let said: Vec<(&str, bool, Vec<&str>)> = found
            .iter()
            .map(|p| (&*p.name, p.on, p.files().map(|m| &*m.name).collect()))
            .collect();
        assert_eq!(
            said,
            [
                ("Menu-1.0", true, vec!["Menu.asi", "ViceHook.dll"]),
                ("Other", true, vec!["core.dll", "side.dll"]),
                ("Third", false, vec!["third.asi"]),
            ]
        );
        // What loads: the loose files, then each mod that is on, without its files that are off.
        let names = |folders: Vec<Vec<PathBuf>>| -> Vec<Vec<String>> {
            let name = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
            folders
                .iter()
                .map(|f| f.iter().map(name).collect())
                .collect()
        };
        assert_eq!(
            names(to_load(&dir).unwrap()),
            [
                vec!["loose.dll"],
                vec!["Menu.asi", "ViceHook.dll"],
                vec!["core.dll"]
            ]
        );

        // Off and on again: the folder takes the ending, and gives it back.
        let off = set_package_on(&found[0], false).unwrap();
        assert_eq!(off, at("Menu-1.0.off"));
        let found = packages(&dir).unwrap();
        assert!(!found[0].on && found[0].name == "Menu-1.0");
        assert_eq!(
            names(to_load(&dir).unwrap()),
            [vec!["loose.dll"], vec!["core.dll"]]
        );
        assert_eq!(set_package_on(&found[0], true).unwrap(), at("Menu-1.0"));
        assert_eq!(set_package_on(&found[2], true).unwrap(), at("Third"));
        assert_eq!(to_load(&dir).unwrap().len(), 4);

        // The order: by name until one is moved, then as the file lists them, a mod it does
        // not name after the rest, and a mod turned off keeping its place.
        let order = || -> Vec<String> {
            let found = packages(&dir).unwrap();
            found.into_iter().map(|p| p.name).collect()
        };
        assert_eq!(order(), ["Menu-1.0", "Other", "Third"]);
        move_package(&dir, "Menu-1.0", true).unwrap();
        move_package(&dir, "nobody", true).unwrap();
        assert!(!at(ORDER).exists(), "nothing moved, nothing written");
        move_package(&dir, "third", true).unwrap();
        assert_eq!(order(), ["Menu-1.0", "Third", "Other"]);
        move_package(&dir, "Menu-1.0", false).unwrap();
        assert_eq!(order(), ["Third", "Menu-1.0", "Other"]);
        assert_eq!(
            names(to_load(&dir).unwrap())[1..],
            [
                vec!["third.asi"],
                vec!["Menu.asi", "ViceHook.dll"],
                vec!["core.dll"]
            ]
        );
        let found = packages(&dir).unwrap();
        set_package_on(&found[0], false).unwrap();
        std::fs::create_dir_all(at("Added")).unwrap();
        std::fs::write(at("Added/added.dll"), "").unwrap();
        assert_eq!(order(), ["Third", "Menu-1.0", "Other", "Added"]);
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
