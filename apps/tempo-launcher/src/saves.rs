//! Saves of the projects of tempo's own family (larp, what larp was made from and what was made
//! from it), found on this computer and brought into a profile.
//!
//! They all keep a title's saves as tempo does (`tempo_hle` `xgamesave`), in a folder for each
//! player: `<data>/<title id>/saves/<XUID>/<service configuration id>/<container>/...`. So a
//! player's folder is brought whole, as it is; two are never mixed.
//!
//! The source is only read. A profile that has saves keeps a copy of them in
//! `<data>/<title id>/save-backups/<date and time>/<XUID>` before anything of it changes; what is
//! brought is copied beside the profile's folder (`<XUID>.new`), compared with the source byte for
//! byte, and only then put in its place, by two renames. Whatever fails before that leaves the
//! profile as it was, and what a stop between the two leaves is put right at the launcher's next
//! start ([`mend`]).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, OnceLock};

use tempo_core::folders::within;
use tempo_core::profiles::{self, Profile, Saves};
use tempo_theme::text::trf;

use crate::folders::{Goes, at, beside, copy_all, held, in_use, unused};

/// The projects, by the names they give themselves, and where each keeps its data: a folder under
/// the one a variable names. From their own sources; one set up to keep its data beside its
/// program is found by its folder ([`picked`]).
const PROJECTS: [(&str, &str, &str); 12] = [
    ("larp", "LOCALAPPDATA", r"larp\data"),
    ("larp", "APPDATA", r"larp\data"),
    ("Darner", "LOCALAPPDATA", r"darner\data"),
    ("Darner", "USERPROFILE", r"AppData\LocalLow\darner\data"),
    ("VODKA", "APPDATA", r"app.skuza.vodka\data"),
    ("VODKA", "APPDATA", r"vodka\data"),
    ("funk-larp", "APPDATA", r"funk-larp\data"),
    ("Clancy", "LOCALAPPDATA", r"clancy\data"),
    ("VIctory", "LOCALAPPDATA", r"victory\data"),
    ("larp-more-better", "LOCALAPPDATA", r"larp-more-better\data"),
    ("larp-more-better", "LOCALAPPDATA", r"LarpMoreBetter\data"),
    (
        "larp-frontier",
        "LOCALAPPDATA",
        r"larp-epoch3-frontier\data",
    ),
];

/// The folder of the backups, beside a title's folder of saves.
const BACKUPS: &str = "save-backups";
/// After a profile's folder's name: what is being brought, and what stood there until then.
const NEW: &str = "new";
const BEFORE: &str = "before";

/// A player's saves found in another project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The project's name, or the folder's it was found in.
    pub project: String,
    /// The player's XUID there.
    pub xuid: u64,
    /// The title they are of, by its folder's name.
    pub title: String,
    pub folder: PathBuf,
    pub saves: Saves,
}

impl Found {
    /// Which of the project's players it is: they are numbered from 1 in every one of them.
    pub fn player(&self) -> String {
        const FIRST: u64 = 0x0009_0000_0000_0000;
        match self.xuid.checked_sub(FIRST) {
            Some(n @ 1..=0xFFFF) => n.to_string(),
            _ => format!("{:016X}", self.xuid),
        }
    }
}

/// The saves of the title whose folder is named `title` (of any, for `None`) in the projects on
/// this computer, the last played first.
pub fn find(title: Option<&str>) -> Vec<Found> {
    find_under(
        |variable| std::env::var_os(variable).map(PathBuf::from),
        title,
    )
}

fn find_under(base: impl Fn(&str) -> Option<PathBuf>, title: Option<&str>) -> Vec<Found> {
    let mut all: Vec<Found> = PROJECTS
        .iter()
        .filter_map(|(name, variable, data)| Some((name, base(variable)?.join(data))))
        .flat_map(|(name, data)| players(&data, name))
        .filter(|f| title.is_none_or(|t| t == f.title))
        .collect();
    last_played_first(&mut all);
    all
}

fn last_played_first(all: &mut [Found]) {
    all.sort_by_key(|f| std::cmp::Reverse(f.saves.last));
}

/// The saves in a folder the player picked: a project's own, its data, a title's, a player's, or
/// one of tempo's backups.
pub fn picked(folder: &Path, title: Option<&str>) -> Vec<Found> {
    let name = named_by(folder);
    let mut all = match player(folder.to_owned(), &name) {
        Some(own) => vec![own],
        None => players(&folder.join("data"), &name),
    };
    if all.is_empty() {
        all = players(folder, &name);
    }
    all.retain(|f| title.is_none_or(|t| t == f.title));
    last_played_first(&mut all);
    all
}

/// The players with saves in `dir`, where it is a folder of saves, or in the folders of saves one
/// or two folders under it, where it is a title's or a project's data.
fn players(dir: &Path, project: &str) -> Vec<Found> {
    let mut stores = vec![dir.to_owned(), dir.join("saves")];
    for title in folders_in(dir) {
        stores.push(title.join("saves"));
        // (a backup's, by its date)
        stores.push(title);
    }
    let players = stores.iter().flat_map(|store| folders_in(store));
    let mut all: Vec<Found> = Vec::new();
    for found in players.filter_map(|folder| player(folder, project)) {
        if !all.iter().any(|f| f.folder == found.folder) {
            all.push(found);
        }
    }
    all
}

/// The saves of a player in their `folder`; nothing where it is no such folder or has none.
fn player(folder: PathBuf, project: &str) -> Option<Found> {
    let name = folder.file_name()?.to_str()?;
    if name.len() != 16 {
        return None;
    }
    let xuid = u64::from_str_radix(name, 16).ok()?;
    let title = folders_in(&folder).iter().find_map(|f| title_of(f))?;
    let saves = profiles::saves(&folder);
    saves.last?;
    Some(Found {
        project: project.to_owned(),
        xuid,
        title,
        folder,
        saves,
    })
}

/// The title a service configuration's folder is of, as a title's folder is named: its id ends
/// with the title's.
fn title_of(configuration: &Path) -> Option<String> {
    let parts: Vec<&str> = configuration.file_name()?.to_str()?.split('-').collect();
    let whole = parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts
            .iter()
            .all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()));
    whole.then(|| parts[4][4..].to_ascii_uppercase())
}

/// The folders in `dir`, by name; none where it cannot be read. A link is not followed.
pub fn folders_in(dir: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut folders: Vec<PathBuf> = entries
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    folders.sort();
    folders
}

/// What a picked folder is called by: its name, or that of the first folder it is in whose name
/// the layout of the saves does not give.
fn named_by(folder: &Path) -> String {
    let given = |name: &str| {
        let hex = matches!(name.len(), 8 | 16) && name.bytes().all(|b| b.is_ascii_hexdigit());
        hex || ["data", "saves"]
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n))
    };
    let mut names = folder
        .ancestors()
        .filter_map(|f| f.file_name()?.to_str())
        .filter(|name| !given(name));
    names.next().unwrap_or("?").to_owned()
}

/// A name for the profile made for saves of `project`: the project's as a profile can have it,
/// with a number where one of `taken` is named so.
pub fn profile_name(project: &str, taken: &[String]) -> String {
    let words: String = project
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = words.trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ');
    let words = if words.is_empty() { "Player" } else { words };
    let cut = |most: usize| {
        let cut: String = words.chars().take(most).collect();
        cut.trim_end().to_owned()
    };
    let numbered = (2..).map(|n: u32| {
        let number = format!(" {n}");
        cut(profiles::NAME_MOST - number.len()) + &number
    });
    std::iter::once(cut(profiles::NAME_MOST))
        .chain(numbered)
        .find(|name| !taken.iter().any(|t| t.eq_ignore_ascii_case(name)))
        .expect("an unused number")
}

/// Where saves are brought.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum To {
    /// Into a profile, in the place of any saves it has.
    Profile(Profile),
    /// Into one made for them, by this name.
    New(String),
}

/// What came of saves that were brought.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Brought {
    pub to: Profile,
    /// Where the saves the profile had are kept, if it had any.
    pub backup: Option<PathBuf>,
}

/// Saves asked for, and what came of them.
pub type Outcome = (Found, Result<Brought, String>);

/// Brings each of `wanted` on a thread, one after the other, for the title whose folder under
/// tempo's `data` is named `title` (their own, for `None`).
pub fn start(
    data: PathBuf,
    title: Option<String>,
    wanted: Vec<(Found, To)>,
    repaint: impl Fn() + Send + 'static,
) -> Arc<OnceLock<Vec<Outcome>>> {
    let done = Arc::new(OnceLock::new());
    let out = done.clone();
    std::thread::spawn(move || {
        let outcomes = wanted.into_iter().map(|(found, to)| {
            let title = data.join(title.as_ref().unwrap_or(&found.title));
            let came = bring_to(&data, &title, &found.folder, to);
            (found, came)
        });
        let _ = out.set(outcomes.collect());
        repaint();
    });
    done
}

/// [`bring`] into the profile `to` names, made for it where it is a new one, and unmade where the
/// saves could not be brought.
fn bring_to(data: &Path, title: &Path, from: &Path, to: To) -> Result<Brought, String> {
    let said = |e: anyhow::Error| format!("{e:#}");
    let (profile, new) = match to {
        To::Profile(p) => (p, false),
        To::New(name) => (profiles::create(data, &name).map_err(said)?, true),
    };
    match bring(title, from, profile.xuid) {
        Ok(backup) => Ok(Brought {
            to: profile,
            backup,
        }),
        Err(why) => {
            if new {
                profiles::remove(data, profile.xuid, false).map_err(said)?;
            }
            Err(why)
        }
    }
}

/// Puts a copy of the player's folder `from` in the place of the saves of the profile `xuid`,
/// under the title's folder `title`; where the ones it had are kept, if it had any. A failure
/// leaves the profile's as they were.
fn bring(title: &Path, from: &Path, xuid: u64) -> Result<Option<PathBuf>, String> {
    let saves = title.join("saves");
    let place = profiles::saves_folder(&saves, xuid);
    if within(from, &place) || within(&place, from) {
        return Err(trf(
            "launcher.folders.is_the_one_in_use",
            &[&from.display()],
        ));
    }
    mend(&saves);
    let had = profiles::saves(&place).last.is_some();
    let backup = had.then(|| free_backup(title, xuid));
    if let Some(backup) = &backup {
        copy(&place, backup)?;
    }
    let new = beside(&place, NEW);
    copy(from, &new)?;
    swap(&new, &place)?;
    Ok(backup)
}

/// A folder for a backup of the profile `xuid`'s saves, which is not there yet.
fn free_backup(title: &Path, xuid: u64) -> PathBuf {
    let now = crate::jobs::stamp();
    let named = |n: u32| match n {
        1 => now.clone(),
        n => format!("{now} ({n})"),
    };
    (1..)
        .map(|n| profiles::saves_folder(&title.join(BACKUPS).join(named(n)), xuid))
        .find(|folder| !folder.exists())
        .expect("an unused number")
}

/// Copies the folder `from` to `to`, which is not there, and sees that the two hold the same,
/// byte for byte. A failure leaves nothing at `to`.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let (copied, of) = (AtomicU64::new(0), AtomicU64::new(0));
    let stop = AtomicBool::new(false);
    let goes = Goes {
        copied: &copied,
        of: &of,
        stop: &stop,
    };
    let copied = copy_all(from, to, &goes).and_then(|()| same(from, to));
    if copied.is_err() {
        let _ = std::fs::remove_dir_all(to);
    }
    copied
}

/// Sees that the copy `to` of the folder `from` holds what it does, and has Windows write it to
/// the disk.
fn same(from: &Path, to: &Path) -> Result<(), String> {
    let differs = |path: &Path| trf("launcher.profiles.changed_while_copied", &[&path.display()]);
    let was = held(from)?;
    if was != held(to)? {
        return Err(differs(from));
    }
    for (file, _) in &was.files {
        let (old, new) = (from.join(file), to.join(file));
        let read = |path: &Path| std::fs::read(path).map_err(|e| at(e, path));
        if read(&old)? != read(&new)? {
            return Err(differs(&old));
        }
        // (one that may not be written cannot be flushed either: Windows writes it by itself)
        if let Ok(file) = std::fs::File::options().write(true).open(&new) {
            file.sync_all().map_err(|e| at(e, &new))?;
        }
    }
    Ok(())
}

/// Puts the folder `new` in the place of `place`, which may not be there. A failure leaves `place`
/// as it was, and nothing at `new`.
fn swap(new: &Path, place: &Path) -> Result<(), String> {
    let before = beside(place, BEFORE);
    let had = place.exists();
    if had && let Err(e) = unused(|| std::fs::rename(place, &before)) {
        let _ = std::fs::remove_dir_all(new);
        return Err(in_use(place, &e));
    }
    if let Err(e) = unused(|| std::fs::rename(new, place)) {
        let _ = std::fs::remove_dir_all(new);
        if had {
            // (left as it is, the launcher's next start tries it again)
            unused(|| std::fs::rename(&before, place)).map_err(|e| at(e, &before))?;
        }
        return Err(at(e, place));
    }
    // Its copy is among the backups. What cannot be deleted now is at the next start.
    let _ = std::fs::remove_dir_all(&before);
    Ok(())
}

/// Puts right what an import that was stopped half way left in a title's folder of saves: a
/// profile whose saves had been put aside, and nothing yet in their place, has them back.
pub fn mend(saves: &Path) {
    for folder in folders_in(saves) {
        let ends = |with: &str| folder.extension().is_some_and(|e| e == with);
        let place = folder.with_extension("");
        if ends(BEFORE) && !place.exists() {
            let _ = std::fs::rename(&folder, &place);
        } else if ends(NEW) || ends(BEFORE) {
            let _ = std::fs::remove_dir_all(&folder);
        }
    }
}

/// [`mend`] for every title under tempo's `data`.
pub fn mend_all(data: &Path) {
    for title in folders_in(data) {
        mend(&title.join("saves"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    const TITLE: &str = "0000ABCD";
    const FIRST: u64 = 0x0009_0000_0000_0001;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tempo-saves-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A container of `player`'s folder as the family writes it, with `text` in its one blob.
    fn container(player: &Path, name: &str, version: u32, text: &str) {
        let configuration = player.join("00000000-0000-0000-0000-00000000abcd");
        let version = configuration
            .join(format!("{name}~0123456789abcdef"))
            .join(format!("v{version}"));
        std::fs::create_dir_all(&version).unwrap();
        std::fs::write(version.join("0"), text).unwrap();
        std::fs::write(version.join("manifest"), format!("{name}\n{}", text.len())).unwrap();
    }

    /// The folder of the player `xuid` in the project whose data is `data`, with one container.
    fn saved(data: &Path, xuid: u64, text: &str) -> PathBuf {
        let player = profiles::saves_folder(&data.join(TITLE).join("saves"), xuid);
        container(&player, "slot", 3, text);
        player
    }

    /// Everything under `dir`, with each file's bytes and when it was written.
    fn all_of(dir: &Path) -> Vec<(PathBuf, Vec<u8>, SystemTime)> {
        let held = held(dir).expect("a folder with no link in it");
        let folders = held
            .folders
            .into_iter()
            .map(|f| (f, Vec::new(), SystemTime::UNIX_EPOCH));
        let files = held.files.into_iter().map(|(f, _)| {
            let path = dir.join(&f);
            let written = path.metadata().unwrap().modified().unwrap();
            (f, std::fs::read(&path).unwrap(), written)
        });
        folders.chain(files).collect()
    }

    /// Whether a title's folder of saves holds profiles' folders alone.
    fn is_clean(title: &Path) -> bool {
        let mut names = folders_in(&title.join("saves")).into_iter();
        names.all(|f| f.extension().is_none())
    }

    #[test]
    fn a_profile_with_no_saves_gets_the_source_s_as_they_are() {
        let dir = scratch("plain");
        let (theirs, data) = (dir.join("larp"), dir.join("data"));
        let from = saved(&theirs, FIRST, "a long evening");
        container(&from, "settings", 1, "loud");
        let before = all_of(&from);
        let title = data.join(TITLE);
        assert_eq!(bring(&title, &from, FIRST + 1), Ok(None));
        let to = profiles::saves_folder(&title.join("saves"), FIRST + 1);
        // The dates too: the profile says when it was last played, not when it was brought.
        assert_eq!(all_of(&to), before);
        assert_eq!(all_of(&from), before);
        assert!(is_clean(&title) && !title.join(BACKUPS).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_profile_with_saves_has_them_in_a_dated_backup_and_none_mixed_in() {
        let dir = scratch("backup");
        let (theirs, data) = (dir.join("larp"), dir.join("data"));
        let from = saved(&theirs, FIRST, "theirs");
        let own = saved(&data, FIRST, "mine");
        container(&own, "photo", 9, "only mine");
        let (had, brought) = (all_of(&own), all_of(&from));
        let title = data.join(TITLE);
        let backup = bring(&title, &from, FIRST).unwrap().expect("a backup");
        assert_eq!(all_of(&backup), had);
        assert_eq!(all_of(&own), brought);
        assert_eq!(all_of(&from), brought);
        let stamp = backup.parent().unwrap();
        assert_eq!(stamp.parent().unwrap(), title.join(BACKUPS));
        let year = stamp.file_name().unwrap().to_str().unwrap();
        assert!(year.starts_with("20") && year.len() >= 19, "{year}");
        // Another in the same second has a backup of its own.
        let again = bring(&title, &from, FIRST).unwrap().expect("another");
        assert_ne!(again, backup);
        assert_eq!(all_of(&backup), had);
        assert_eq!(all_of(&again), brought);
        // And a backup is brought back like any other.
        bring(&title, &backup, FIRST).unwrap();
        assert_eq!(all_of(&own), had);
        assert!(is_clean(&title));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_copy_that_fails_half_way_leaves_the_profile_as_it_was() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = scratch("half");
        let (theirs, data) = (dir.join("larp"), dir.join("data"));
        let from = saved(&theirs, FIRST, "theirs");
        container(&from, "zlast", 1, "held");
        let own = saved(&data, FIRST, "mine");
        let had = all_of(&own);
        let title = data.join(TITLE);
        // The last of the source's files cannot be read, once the others have been copied.
        let last = held(&from).unwrap().files.pop().unwrap().0;
        let open = std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(from.join(last))
            .unwrap();
        assert!(bring(&title, &from, FIRST).is_err());
        assert_eq!(all_of(&own), had);
        assert!(is_clean(&title));
        // So is one that had none.
        assert!(bring(&title, &from, FIRST + 1).is_err());
        assert!(!profiles::saves_folder(&title.join("saves"), FIRST + 1).exists());
        assert!(is_clean(&title));
        drop(open);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saves_in_use_are_not_taken_from_their_place() {
        let dir = scratch("open");
        let (theirs, data) = (dir.join("larp"), dir.join("data"));
        let from = saved(&theirs, FIRST, "theirs");
        let own = saved(&data, FIRST, "mine");
        let had = all_of(&own);
        let file = own.join(held(&own).unwrap().files.pop().unwrap().0);
        let open = std::fs::File::open(file).unwrap();
        assert!(bring(&data.join(TITLE), &from, FIRST).is_err());
        drop(open);
        assert_eq!(all_of(&own), had);
        assert!(is_clean(&data.join(TITLE)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_swap_that_cannot_end_puts_the_old_folder_back() {
        let dir = scratch("swap");
        let saves = dir.join("saves");
        let place = profiles::saves_folder(&saves, FIRST);
        container(&place, "slot", 1, "mine");
        let had = all_of(&place);
        // Nothing stands at the new one's name, so the second rename fails.
        assert!(swap(&beside(&place, NEW), &place).is_err());
        assert_eq!(all_of(&place), had);
        assert!(!beside(&place, BEFORE).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_a_stop_half_way_left_is_put_right() {
        let dir = scratch("mend");
        let saves = dir.join(TITLE).join("saves");
        let place = |n: u64| profiles::saves_folder(&saves, FIRST + n);
        // Stopped as it copied; between the renames; and before the old one was deleted.
        container(&place(0), "slot", 1, "mine");
        container(&beside(&place(0), NEW), "slot", 1, "half");
        container(&beside(&place(1), BEFORE), "slot", 1, "put aside");
        container(&beside(&place(1), NEW), "slot", 1, "whole");
        container(&place(2), "slot", 1, "brought");
        container(&beside(&place(2), BEFORE), "slot", 1, "in a backup");
        let was = [
            all_of(&place(0)),
            all_of(&beside(&place(1), BEFORE)),
            all_of(&place(2)),
        ];
        mend_all(&dir);
        assert_eq!([0, 1, 2].map(|n| all_of(&place(n))), was);
        assert_eq!(folders_in(&saves).len(), 3);
        // Nothing to mend, nothing changed.
        mend_all(&dir);
        assert_eq!([0, 1, 2].map(|n| all_of(&place(n))), was);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saves_are_not_brought_over_themselves() {
        let dir = scratch("itself");
        let own = saved(&dir, FIRST, "mine");
        let had = all_of(&own);
        let title = dir.join(TITLE);
        assert!(bring(&title, &own, FIRST).is_err());
        assert!(bring(&title, &title.join("saves"), FIRST).is_err());
        assert_eq!(all_of(&own), had);
        assert!(!title.join(BACKUPS).exists());
        // To another profile they are.
        assert_eq!(bring(&title, &own, FIRST + 1), Ok(None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_profile_made_for_saves_that_did_not_come_is_unmade() {
        let dir = scratch("made");
        let (theirs, data) = (dir.join("larp"), dir.join("data"));
        let from = saved(&theirs, FIRST, "theirs");
        let title = data.join(TITLE);
        let new = || To::New("larp".to_owned());
        assert!(bring_to(&data, &title, &dir.join("gone"), new()).is_err());
        assert_eq!(profiles::list(&data).unwrap().len(), 1);
        let brought = bring_to(&data, &title, &from, new()).unwrap();
        assert_eq!(brought.to.gamertag, "larp");
        assert!(brought.backup.is_none());
        assert_eq!(profiles::list(&data).unwrap()[1], brought.to);
        let there = profiles::saves_folder(&title.join("saves"), brought.to.xuid);
        assert_eq!(all_of(&there), all_of(&from));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn each_project_is_looked_for_where_it_keeps_its_data() {
        let dir = scratch("find");
        let base = |variable: &str| Some(dir.join(variable));
        assert_eq!(find_under(base, None), Vec::new());
        let hour = Duration::from_secs(3600);
        for (n, (_, variable, data)) in PROJECTS.iter().enumerate() {
            let player = saved(&dir.join(variable).join(data), FIRST, "a save");
            for (file, _) in held(&player).unwrap().files {
                let file = std::fs::File::options()
                    .write(true)
                    .open(player.join(file))
                    .unwrap();
                file.set_modified(SystemTime::UNIX_EPOCH + hour * (n as u32 + 1))
                    .unwrap();
            }
        }
        // The last played first, each under its project's name.
        let all = find_under(base, Some(TITLE));
        let names: Vec<&str> = all.iter().map(|f| f.project.as_str()).collect();
        let expected: Vec<&str> = PROJECTS.iter().rev().map(|(name, _, _)| *name).collect();
        assert_eq!(names, expected);
        assert_eq!(all[0].player(), "1");
        assert_eq!(all[0].title, TITLE);
        assert!(all[0].saves.bytes > 0);
        assert_eq!(find_under(base, Some("0000ABCE")), Vec::new());
        assert_eq!(find_under(base, None).len(), PROJECTS.len());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_with_no_save_in_it_is_not_a_player_s() {
        let dir = scratch("none");
        let saves = dir.join(TITLE).join("saves");
        // An empty one, one of another kind, and what an import left.
        std::fs::create_dir_all(saves.join("0009000000000001")).unwrap();
        std::fs::create_dir_all(saves.join("0009000000000002/photos")).unwrap();
        std::fs::write(saves.join("0009000000000002/photos/one"), "a photo").unwrap();
        container(&saves.join("0009000000000003.new"), "slot", 1, "half");
        container(&saves.join("notes"), "slot", 1, "no player");
        assert_eq!(players(&dir, "larp"), Vec::new());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_picked_folder_is_understood_wherever_in_the_layout_it_is() {
        let dir = scratch("picked");
        let install = dir.join("My larp");
        let data = install.join("data");
        let first = saved(&data, FIRST, "one");
        let second = saved(&data, FIRST + 1, "two");
        for folder in [
            install.clone(),
            data.clone(),
            data.join(TITLE),
            data.join(TITLE).join("saves"),
        ] {
            let mut found: Vec<PathBuf> = picked(&folder, Some(TITLE))
                .into_iter()
                .inspect(|f| assert_eq!(f.project, "My larp"))
                .map(|f| f.folder)
                .collect();
            found.sort();
            assert_eq!(found, [first.clone(), second.clone()], "{folder:?}");
        }
        let one = picked(&second, None);
        assert_eq!((one.len(), one[0].player().as_str()), (1, "2"));
        assert_eq!(picked(&install, Some("0000ABCE")), Vec::new());
        assert_eq!(picked(&dir, None), Vec::new());
        // A backup, by the folder of them all or by its date.
        bring(&data.join(TITLE), &first, FIRST + 1).unwrap();
        let backups = data.join(TITLE).join(BACKUPS);
        assert_eq!(picked(&backups, None).len(), 1);
        assert_eq!(picked(&folders_in(&backups)[0], None).len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_profile_is_named_after_the_project() {
        let named = |project: &str, taken: &[&str]| {
            let taken: Vec<String> = taken.iter().map(|t| (*t).to_owned()).collect();
            let name = profile_name(project, &taken);
            assert_eq!(profiles::check(&name), Ok(()), "{name}");
            name
        };
        assert_eq!(named("larp", &["Player"]), "larp");
        assert_eq!(named("larp", &["Larp", "larp 2"]), "larp 3");
        assert_eq!(named("larp-more-better", &[]), "larp more bette");
        assert_eq!(
            named("larp-more-better", &["larp more bette"]),
            "larp more bet 2"
        );
        assert_eq!(named("2026 (old)", &[]), "old");
        assert_eq!(named("---", &["Player"]), "Player 2");
        for (name, _, _) in PROJECTS {
            named(name, &[]);
        }
    }
}
