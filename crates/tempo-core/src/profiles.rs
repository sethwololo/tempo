//! The players a title can see, one at a time: each a profile with its own
//! XUID and gamertag, so its saves are its own (`tempo_hle` `xgamesave` keeps
//! them under the XUID). The first is the default, `Player` until it is
//! renamed, with the XUID every save made before profiles existed is under.
//!
//! One profile is in use: the game opens with it, and the launcher and the
//! game's own picker both change it. With more than one profile the player
//! may be asked who plays each time the game opens instead.
//!
//! The list is `<data>/profiles.txt`, one line to a profile, in the order
//! they were made: its XUID in hex, a tab, its gamertag, and after another
//! tab `in use` or `removed`. A removed profile keeps its line, so no new
//! profile gets its XUID: with its name where it can be brought back (its
//! saves were kept), with none where it cannot. A line `ask` says the player
//! is asked who plays. The default's line is written only once it is renamed
//! or in use.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, bail};

/// One player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub xuid: u64,
    pub gamertag: String,
}

/// The default profile as it is before any change: the one user the layer
/// had before profiles existed.
pub fn default_profile() -> Profile {
    Profile {
        xuid: DEFAULT_XUID,
        gamertag: "Player".to_owned(),
    }
}

const DEFAULT_XUID: u64 = 0x0009_0000_0000_0001;

/// The most characters a gamertag has.
pub const NAME_MOST: usize = 15;

/// Why a name is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("a profile is named {0} already")]
    Taken(String),
    #[error("a profile's name starts with a letter")]
    StartsWithDigit,
    #[error("a profile's name is 1 to 15 letters, digits or spaces")]
    Unfit,
}

/// The file the list lives in, under the data directory.
const FILE: &str = "profiles.txt";

/// The data directory of this run, for the picker (`tempo_hle::picker`).
static FOLDER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Remembers the data directory the list is in. Called once, at the
/// launch.
pub fn set_folder(data: PathBuf) {
    if let Err(data) = FOLDER.set(data) {
        panic!(
            "profiles: a second data directory {} after {:?}",
            data.display(),
            FOLDER.get()
        );
    }
}

/// The data directory [`set_folder`] remembered.
pub fn folder() -> Option<&'static Path> {
    FOLDER.get().map(|p| p.as_path())
}

/// A name for a new profile: `Player 2`, `Player 3`, ... (the first no
/// profile has).
pub fn suggest(data: &Path) -> Result<String> {
    let profiles = list(data)?;
    Ok((2..)
        .map(|n| format!("Player {n}"))
        .find(|name| {
            !profiles
                .iter()
                .any(|p| p.gamertag.eq_ignore_ascii_case(name))
        })
        .expect("an unused number"))
}

/// A new profile named `gamertag`, added to the list; refused ([`Refused`])
/// if a profile has that name (case ignored) or the console would refuse it.
pub fn create(data: &Path, gamertag: &str) -> Result<Profile> {
    let gamertag = gamertag.trim();
    check(gamertag)?;
    if taken(&list(data)?, gamertag, None) {
        return Err(Refused::Taken(gamertag.to_owned()).into());
    }
    open(data, Some(gamertag))
}

/// Every profile, the default first.
pub fn list(data: &Path) -> Result<Vec<Profile>> {
    Ok(read(data)?.live())
}

/// The profiles removed with their saves kept, which can be brought back
/// ([`restore`]), in the order they were made.
pub fn removed(data: &Path) -> Result<Vec<Profile>> {
    Ok(read(data)?
        .entries
        .into_iter()
        .filter(|e| e.removed && !e.profile.gamertag.is_empty())
        .map(|e| e.profile)
        .collect())
}

/// The profile the game opens with: the one in use, else the default.
pub fn in_use(data: &Path) -> Result<Profile> {
    Ok(read(data)?.in_use())
}

/// Makes the profile `xuid` the one in use.
pub fn use_profile(data: &Path, xuid: u64) -> Result<()> {
    let mut book = read(data)?;
    if !book.live().iter().any(|p| p.xuid == xuid) {
        bail!("no profile has the XUID {xuid:016X}");
    }
    for entry in &mut book.entries {
        entry.in_use = entry.profile.xuid == xuid;
    }
    write(data, &book)
}

/// Whether the player is asked who plays each time the game opens: only
/// where there is more than one profile to ask about.
pub fn asks(data: &Path) -> Result<bool> {
    let book = read(data)?;
    Ok(book.asks && book.live().len() > 1)
}

/// Asks who plays each time the game opens, or opens with the profile in use.
pub fn set_asks(data: &Path, asks: bool) -> Result<()> {
    let mut book = read(data)?;
    book.asks = asks;
    write(data, &book)
}

/// The profile named `gamertag` (case ignored), made and added to the list
/// with the next free XUID if there is none; the one in use for `None`.
pub fn open(data: &Path, gamertag: Option<&str>) -> Result<Profile> {
    let Some(gamertag) = gamertag.map(str::trim) else {
        return in_use(data);
    };
    check(gamertag)?;
    let mut book = read(data)?;
    if let Some(found) = book
        .live()
        .into_iter()
        .find(|p| p.gamertag.eq_ignore_ascii_case(gamertag))
    {
        return Ok(found);
    }
    // After every XUID the list ever gave, a removed profile's included: a
    // new profile never gets the saves of one that was removed.
    let last = book.entries.iter().map(|e| e.profile.xuid).max();
    let profile = Profile {
        xuid: last.unwrap_or(0).max(DEFAULT_XUID) + 1,
        gamertag: gamertag.to_owned(),
    };
    book.entries.push(Entry::new(profile.clone()));
    write(data, &book)?;
    Ok(profile)
}

/// Gives the profile `xuid` the name `gamertag`, keeping its XUID and so its
/// saves; refused ([`Refused`]) for a name another profile has (case
/// ignored) and for one the console would refuse.
pub fn rename(data: &Path, xuid: u64, gamertag: &str) -> Result<Profile> {
    let gamertag = gamertag.trim();
    check(gamertag)?;
    let mut book = read(data)?;
    if taken(&book.live(), gamertag, Some(xuid)) {
        return Err(Refused::Taken(gamertag.to_owned()).into());
    }
    if xuid == DEFAULT_XUID && !book.entries.iter().any(|e| e.profile.xuid == xuid) {
        book.entries.insert(0, Entry::new(default_profile()));
    }
    let Some(entry) = book
        .entries
        .iter_mut()
        .find(|e| e.profile.xuid == xuid && !e.removed)
    else {
        bail!("no profile has the XUID {xuid:016X}");
    };
    entry.profile.gamertag = gamertag.to_owned();
    let profile = entry.profile.clone();
    write(data, &book)?;
    Ok(profile)
}

/// Takes the profile `xuid` off the list. Its XUID is kept in the file, so
/// no new profile gets it; with `restorable` its name is kept too, and it
/// can be brought back ([`restore`]): its saves were kept. Refused for the
/// default. The one in use is then the default.
pub fn remove(data: &Path, xuid: u64, restorable: bool) -> Result<()> {
    if xuid == DEFAULT_XUID {
        bail!("the default profile cannot be removed");
    }
    let mut book = read(data)?;
    let Some(entry) = book
        .entries
        .iter_mut()
        .find(|e| e.profile.xuid == xuid && !e.removed)
    else {
        bail!("no profile has the XUID {xuid:016X}");
    };
    entry.removed = true;
    entry.in_use = false;
    if !restorable {
        entry.profile.gamertag.clear();
    }
    write(data, &book)
}

/// Brings back the profile `xuid` removed with its saves kept, with its
/// name; refused ([`Refused::Taken`]) if another profile has that name now.
pub fn restore(data: &Path, xuid: u64) -> Result<Profile> {
    let mut book = read(data)?;
    let live = book.live();
    let Some(entry) = book
        .entries
        .iter_mut()
        .find(|e| e.profile.xuid == xuid && e.removed && !e.profile.gamertag.is_empty())
    else {
        bail!("no removed profile has the XUID {xuid:016X}");
    };
    if taken(&live, &entry.profile.gamertag, None) {
        return Err(Refused::Taken(entry.profile.gamertag.clone()).into());
    }
    entry.removed = false;
    let profile = entry.profile.clone();
    write(data, &book)?;
    Ok(profile)
}

/// Whether a profile of `profiles` other than `except` is named `gamertag`
/// (case ignored).
fn taken(profiles: &[Profile], gamertag: &str, except: Option<u64>) -> bool {
    profiles
        .iter()
        .any(|p| Some(p.xuid) != except && p.gamertag.eq_ignore_ascii_case(gamertag))
}

/// A line of the file.
#[derive(Debug, Clone)]
struct Entry {
    profile: Profile,
    in_use: bool,
    /// Off the list; a removed profile with no gamertag cannot come back.
    removed: bool,
}

impl Entry {
    fn new(profile: Profile) -> Entry {
        Entry {
            profile,
            in_use: false,
            removed: false,
        }
    }
}

/// The file as it was read.
#[derive(Debug, Clone, Default)]
struct Book {
    entries: Vec<Entry>,
    asks: bool,
}

impl Book {
    /// The profiles on the list, the default first under its own name.
    fn live(&self) -> Vec<Profile> {
        let mut first = default_profile();
        if let Some(own) = self.entries.iter().find(|e| e.profile.xuid == DEFAULT_XUID) {
            first.gamertag = own.profile.gamertag.clone();
        }
        let rest = self
            .entries
            .iter()
            .filter(|e| e.profile.xuid != DEFAULT_XUID && !e.removed)
            .map(|e| e.profile.clone());
        let mut profiles = vec![first];
        for p in rest {
            if !profiles.iter().any(|q| q.xuid == p.xuid) {
                profiles.push(p);
            }
        }
        profiles
    }

    fn in_use(&self) -> Profile {
        let live = self.live();
        let marked = self
            .entries
            .iter()
            .find(|e| e.in_use && !e.removed)
            .and_then(|e| live.iter().find(|p| p.xuid == e.profile.xuid));
        marked.unwrap_or(&live[0]).clone()
    }
}

/// The file's lines as profiles, in its order.
fn read(data: &Path) -> Result<Book> {
    let path = data.join(FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let mut book = Book::default();
    for (n, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        if line.trim() == "ask" {
            book.asks = true;
            continue;
        }
        let mut fields = line.split('\t');
        let xuid = fields
            .next()
            .and_then(|x| u64::from_str_radix(x.trim(), 16).ok());
        let gamertag = fields.next().map(str::trim);
        let state = fields.next().map(str::trim).unwrap_or("");
        let (Some(xuid), Some(gamertag), None) = (xuid, gamertag, fields.next()) else {
            bail!(
                "{} line {}: not `<XUID in hex>\\t<gamertag>[\\t<in use|removed>]`: {line:?}",
                path.display(),
                n + 1
            );
        };
        let (in_use, removed) = match state {
            "" => (false, gamertag.is_empty()),
            "in use" => (true, false),
            "removed" => (false, true),
            other => bail!(
                "{} line {}: {other:?} is neither `in use` nor `removed`",
                path.display(),
                n + 1
            ),
        };
        book.entries.push(Entry {
            profile: Profile {
                xuid,
                gamertag: gamertag.to_owned(),
            },
            in_use: in_use && !gamertag.is_empty(),
            removed,
        });
    }
    Ok(book)
}

/// Writes the file's lines (the default only where it is renamed or in
/// use) through a temporary file, so a crash leaves the old list or the new
/// one.
fn write(data: &Path, book: &Book) -> Result<()> {
    let mut text = String::new();
    if book.asks {
        text.push_str("ask\n");
    }
    for e in &book.entries {
        if e.profile.xuid == DEFAULT_XUID && e.profile == default_profile() && !e.in_use {
            continue;
        }
        let state = match (e.in_use, e.removed) {
            (_, true) if e.profile.gamertag.is_empty() => "",
            (_, true) => "\tremoved",
            (true, false) => "\tin use",
            (false, false) => "",
        };
        text.push_str(&format!(
            "{:016X}\t{}{state}\n",
            e.profile.xuid, e.profile.gamertag
        ));
    }
    std::fs::create_dir_all(data).with_context(|| format!("creating {}", data.display()))?;
    let path = data.join(FILE);
    let new = data.join(format!("{FILE}.new"));
    std::fs::write(&new, text).with_context(|| format!("writing {}", new.display()))?;
    std::fs::rename(&new, &path).with_context(|| format!("replacing {}", path.display()))
}

/// A gamertag as the console allows one: 1 to 15 characters, letters,
/// digits and inner spaces, not starting with a digit.
pub fn check(gamertag: &str) -> Result<(), Refused> {
    let count = gamertag.chars().count();
    let fits = (1..=NAME_MOST).contains(&count)
        && gamertag.chars().all(|c| c.is_alphanumeric() || c == ' ')
        && gamertag.trim() == gamertag;
    if !fits {
        return Err(Refused::Unfit);
    }
    if gamertag.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(Refused::StartsWithDigit);
    }
    Ok(())
}

/// What a profile's picture shows while it has none: the first letter of
/// its name's first word and of its second, or the second's number where it
/// is one (`P2` for `Player 2`), in capitals.
pub fn initials(gamertag: &str) -> String {
    let mut words = gamertag.split_whitespace();
    let first = words.next().and_then(|w| w.chars().next());
    let second: String = match words.next() {
        Some(w) if w.starts_with(|c: char| c.is_ascii_digit()) => {
            w.chars().take_while(char::is_ascii_digit).take(2).collect()
        }
        Some(w) => w.chars().take(1).collect(),
        None => String::new(),
    };
    first
        .into_iter()
        .chain(second.chars())
        .flat_map(char::to_uppercase)
        .collect()
}

/// A profile's saves on the disk: how many bytes, and when they were last
/// written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Saves {
    pub bytes: u64,
    pub last: Option<SystemTime>,
}

/// The folder of the profile `xuid`'s saves under a title's folder of saves
/// (`crate::title::Title::saves`).
pub fn saves_folder(saves: &Path, xuid: u64) -> PathBuf {
    saves.join(format!("{xuid:016X}"))
}

/// The saves under `folder` ([`saves_folder`]): nothing where there is no
/// folder.
pub fn saves(folder: &Path) -> Saves {
    let mut found = Saves::default();
    let Ok(entries) = std::fs::read_dir(folder) else {
        return found;
    };
    for entry in entries.flatten() {
        match entry.file_type() {
            Ok(t) if t.is_dir() => {
                let inner = saves(&entry.path());
                found.bytes += inner.bytes;
                found.last = found.last.max(inner.last);
            }
            _ => {
                if let Ok(meta) = entry.metadata() {
                    found.bytes += meta.len();
                    found.last = found.last.max(meta.modified().ok());
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tempo-profiles-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn no_name_is_the_default_and_writes_nothing() {
        let data = dir("default");
        assert_eq!(open(&data, None).unwrap(), default_profile());
        assert!(!data.join(FILE).exists());
        assert_eq!(list(&data).unwrap(), vec![default_profile()]);
    }

    #[test]
    fn a_new_name_gets_the_next_xuid_and_keeps_it() {
        let data = dir("new");
        let ana = open(&data, Some("Ana")).unwrap();
        let bia = open(&data, Some("Bia")).unwrap();
        assert_eq!(ana.xuid, DEFAULT_XUID + 1);
        assert_eq!(bia.xuid, DEFAULT_XUID + 2);
        assert_eq!(open(&data, Some("ana")).unwrap(), ana);
        assert_eq!(list(&data).unwrap(), vec![default_profile(), ana, bia]);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn the_suggested_name_is_the_first_free_number() {
        let data = dir("suggest");
        assert_eq!(suggest(&data).unwrap(), "Player 2");
        open(&data, Some("Player 2")).unwrap();
        open(&data, Some("Player 4")).unwrap();
        assert_eq!(suggest(&data).unwrap(), "Player 3");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_name_taken_is_not_made_again() {
        let data = dir("create");
        let bia = create(&data, "Bia").unwrap();
        let refused = |e: anyhow::Error| e.downcast::<Refused>().unwrap();
        assert_eq!(
            refused(create(&data, "bia").unwrap_err()),
            Refused::Taken("bia".to_owned())
        );
        assert!(create(&data, "Player").is_err());
        assert_eq!(list(&data).unwrap(), vec![default_profile(), bia]);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_renamed_profile_keeps_its_xuid_and_the_default_can_be_renamed() {
        let data = dir("rename");
        let ana = create(&data, "Ana").unwrap();
        create(&data, "Bia").unwrap();
        let renamed = rename(&data, ana.xuid, "Carla").unwrap();
        assert_eq!(renamed.xuid, ana.xuid);
        assert_eq!(open(&data, Some("carla")).unwrap(), renamed);
        assert!(rename(&data, ana.xuid, "bia").is_err());
        // The first keeps its place and its XUID under its new name.
        let dora = rename(&data, DEFAULT_XUID, "Dora").unwrap();
        assert_eq!(dora.xuid, DEFAULT_XUID);
        let names: Vec<String> = list(&data)
            .unwrap()
            .into_iter()
            .map(|p| p.gamertag)
            .collect();
        assert_eq!(names, ["Dora", "Carla", "Bia"]);
        assert_eq!(in_use(&data).unwrap(), dora);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_removed_profile_s_xuid_is_never_given_again() {
        let data = dir("remove");
        let ana = create(&data, "Ana").unwrap();
        let bia = create(&data, "Bia").unwrap();
        remove(&data, bia.xuid, false).unwrap();
        assert_eq!(list(&data).unwrap(), vec![default_profile(), ana]);
        assert!(removed(&data).unwrap().is_empty());
        let carla = create(&data, "Carla").unwrap();
        assert_eq!(carla.xuid, bia.xuid + 1);
        // The name is free again, under a new XUID.
        assert_eq!(create(&data, "Bia").unwrap().xuid, carla.xuid + 1);
        assert!(remove(&data, bia.xuid, false).is_err());
        assert!(remove(&data, DEFAULT_XUID, true).is_err());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_profile_removed_with_its_saves_kept_comes_back() {
        let data = dir("restore");
        let ana = create(&data, "Ana").unwrap();
        use_profile(&data, ana.xuid).unwrap();
        remove(&data, ana.xuid, true).unwrap();
        assert_eq!(removed(&data).unwrap(), vec![ana.clone()]);
        // The default is in use once the one in use is gone.
        assert_eq!(in_use(&data).unwrap(), default_profile());
        assert_eq!(restore(&data, ana.xuid).unwrap(), ana);
        assert_eq!(list(&data).unwrap(), vec![default_profile(), ana.clone()]);
        assert!(removed(&data).unwrap().is_empty());
        // Not while another has its name.
        remove(&data, ana.xuid, true).unwrap();
        let other = create(&data, "ANA").unwrap();
        let e = restore(&data, ana.xuid).unwrap_err();
        assert_eq!(
            e.downcast::<Refused>().unwrap(),
            Refused::Taken("Ana".to_owned())
        );
        assert_ne!(other.xuid, ana.xuid);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn the_profile_in_use_and_the_question_are_kept() {
        let data = dir("in-use");
        let ana = create(&data, "Ana").unwrap();
        assert_eq!(in_use(&data).unwrap(), default_profile());
        use_profile(&data, ana.xuid).unwrap();
        assert_eq!(in_use(&data).unwrap(), ana);
        assert_eq!(open(&data, None).unwrap(), ana);
        assert!(use_profile(&data, 0x1234).is_err());
        assert!(!asks(&data).unwrap());
        set_asks(&data, true).unwrap();
        assert!(asks(&data).unwrap());
        use_profile(&data, DEFAULT_XUID).unwrap();
        assert_eq!(in_use(&data).unwrap(), default_profile());
        // With one profile left there is no one to ask about.
        remove(&data, ana.xuid, false).unwrap();
        assert!(!asks(&data).unwrap());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_list_written_before_reads_as_it_did() {
        let data = dir("earlier");
        std::fs::create_dir_all(&data).unwrap();
        // Two profiles, the second removed: the old file's two kinds of line.
        let old = "0009000000000002\tAna\n0009000000000003\t\n";
        std::fs::write(data.join(FILE), old).unwrap();
        let ana = Profile {
            xuid: DEFAULT_XUID + 1,
            gamertag: "Ana".to_owned(),
        };
        assert_eq!(list(&data).unwrap(), vec![default_profile(), ana]);
        assert!(removed(&data).unwrap().is_empty());
        assert_eq!(create(&data, "Bia").unwrap().xuid, DEFAULT_XUID + 3);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn the_default_by_name_is_the_default() {
        let data = dir("byname");
        assert_eq!(open(&data, Some("player")).unwrap(), default_profile());
        assert!(!data.join(FILE).exists());
    }

    #[test]
    fn names_the_console_would_refuse_are_refused() {
        let data = dir("refused");
        for bad in ["", "1abc", "a/b", "sixteen chars xx"] {
            assert!(open(&data, Some(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(check("1abc"), Err(Refused::StartsWithDigit));
        assert_eq!(check("a/b"), Err(Refused::Unfit));
        assert_eq!(check("Ana Bia"), Ok(()));
    }

    #[test]
    fn the_initials_take_a_number_whole() {
        assert_eq!(initials("Player"), "P");
        assert_eq!(initials("Player 2"), "P2");
        assert_eq!(initials("Player 12"), "P12");
        assert_eq!(initials("dona lu"), "DL");
        assert_eq!(initials("Téo"), "T");
        assert_eq!(initials("  "), "");
    }

    #[test]
    fn the_saves_count_their_subfolders_and_their_last_write() {
        let data = dir("saves");
        let folder = saves_folder(&data, 2);
        assert_eq!(saves(&folder), Saves::default());
        std::fs::create_dir_all(folder.join("a/b")).unwrap();
        std::fs::write(folder.join("one"), [0u8; 10]).unwrap();
        std::fs::write(folder.join("a/b/two"), [0u8; 32]).unwrap();
        let found = saves(&folder);
        assert_eq!(found.bytes, 42);
        assert!(found.last.is_some());
        let _ = std::fs::remove_dir_all(&data);
    }
}
