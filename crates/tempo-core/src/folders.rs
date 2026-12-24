//! The two folders the layer writes in, where the player put them: `%LOCALAPPDATA%\tempo\folders.ini`,
//! `cache = <folder>` and `data = <folder>` lines, a line for each that is not at its default.
//!
//! A file of its own, and not options of the title's settings file: that file is in the data
//! folder, so it cannot say where the folder is. The environment's variable wins over the file.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// A folder the layer writes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    /// What the layer derives and can make again.
    Cache,
    /// What titles write and must keep, and the player's choices.
    Data,
}

/// What said where a folder is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    /// Its variable ([`Folder::variable`]).
    Variable,
    /// The player, in [`FILE`].
    Player,
    /// Nothing: its default.
    Default,
}

/// The file, in [`base`].
pub const FILE: &str = "folders.ini";

impl Folder {
    pub const ALL: [Folder; 2] = [Folder::Cache, Folder::Data];

    /// Its key in the file, and its name under the default's folder.
    pub fn name(self) -> &'static str {
        match self {
            Folder::Cache => "cache",
            Folder::Data => "data",
        }
    }

    pub fn variable(self) -> &'static str {
        match self {
            Folder::Cache => "TEMPO_CACHE_DIR",
            Folder::Data => "TEMPO_DATA_DIR",
        }
    }

    /// Where it is when nothing says otherwise.
    pub fn default(self) -> Result<PathBuf> {
        Ok(base()?.join(self.name()))
    }

    /// What tempo makes at the folder's top: one of them there says the folder is tempo's.
    fn marks(self) -> &'static [&'static str] {
        match self {
            Folder::Cache => &["shaders", "pipelines", "images", "dstorage"],
            Folder::Data => &["launcher.ini", "profiles.txt", "mods", "logs"],
        }
    }

    /// Whether `dir` is one of this kind that tempo has used.
    pub fn used(self, dir: &Path) -> bool {
        self.marks().iter().any(|m| dir.join(m).exists())
    }

    /// Where it goes when the player picks `picked`: there, where that is empty, new or tempo's
    /// already; else in a folder of tempo's own under it, so its files never mix with others.
    pub fn under(self, picked: &Path) -> PathBuf {
        let empty = std::fs::read_dir(picked).map_or(true, |mut d| d.next().is_none());
        // (a drive's root is never the folder itself)
        if picked.parent().is_some() && (empty || self.used(picked)) {
            return picked.to_owned();
        }
        picked.join("tempo").join(self.name())
    }
}

/// `%LOCALAPPDATA%/tempo` (elsewhere the XDG or home cache's).
pub fn base() -> Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_CACHE_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .context("cannot determine a user directory; set TEMPO_CACHE_DIR and TEMPO_DATA_DIR")?;
    Ok(base.join("tempo"))
}

/// Where `folder` is, and what said so.
pub fn find(folder: Folder) -> Result<(PathBuf, Said)> {
    if let Some(dir) = std::env::var_os(folder.variable()).filter(|v| !v.is_empty()) {
        return Ok((PathBuf::from(dir), Said::Variable));
    }
    let base = base()?;
    Ok(match read(&base, folder) {
        Some(dir) => (dir, Said::Player),
        None => (base.join(folder.name()), Said::Default),
    })
}

/// Keeps `folder` at `dir` from the next [`find`] on; at its default where that is `dir`.
pub fn choose(folder: Folder, dir: &Path) -> Result<()> {
    write(&base()?, folder, dir)
}

/// The folder the file in `base` names; one that is not whole (`D:\...`) names none.
fn read(base: &Path, folder: Folder) -> Option<PathBuf> {
    let text = std::fs::read_to_string(base.join(FILE)).ok()?;
    let named = text.lines().filter_map(|l| l.split_once('='));
    let mut named = named.filter(|(key, _)| key.trim() == folder.name());
    let dir = PathBuf::from(named.next_back()?.1.trim());
    dir.is_absolute().then_some(dir)
}

/// Writes the file in `base` with `folder` at `dir`, through a new one put in its place.
fn write(base: &Path, folder: Folder, dir: &Path) -> Result<()> {
    let mut text = String::new();
    for f in Folder::ALL {
        let named = if f == folder {
            (dir != base.join(f.name())).then(|| dir.to_owned())
        } else {
            read(base, f)
        };
        if let Some(named) = named {
            let named = named
                .to_str()
                .with_context(|| format!("{} is no text", named.display()))?;
            text += &format!("{} = {named}\n", f.name());
        }
    }
    let file = base.join(FILE);
    std::fs::create_dir_all(base)
        .and_then(|()| std::fs::write(file.with_extension("ini.new"), text))
        .and_then(|()| std::fs::rename(file.with_extension("ini.new"), &file))
        .with_context(|| format!("writing {}", file.display()))
}

/// Whether `inner` is `outer` or under it, whether or not they exist, in any case of letters.
pub fn within(inner: &Path, outer: &Path) -> bool {
    let whole = |p: &Path| {
        let p = crate::policy::resolve(p).unwrap_or_else(|_| p.to_owned());
        PathBuf::from(p.to_string_lossy().to_lowercase())
    };
    whole(inner).starts_with(whole(outer))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tempo-folders-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_folder_chosen_is_read_back_and_the_default_leaves_no_line() {
        let base = scratch("chosen");
        assert_eq!(read(&base, Folder::Cache), None);
        let (cache, data) = (base.join("far").join("c"), base.join("Ünter = x"));
        write(&base, Folder::Cache, &cache).unwrap();
        write(&base, Folder::Data, &data).unwrap();
        assert_eq!(read(&base, Folder::Cache).as_ref(), Some(&cache));
        assert_eq!(read(&base, Folder::Data).as_ref(), Some(&data));
        write(&base, Folder::Cache, &base.join("cache")).unwrap();
        assert_eq!(read(&base, Folder::Cache), None);
        assert_eq!(read(&base, Folder::Data).as_ref(), Some(&data));
        std::fs::write(base.join(FILE), "cache = beside\ndata =\n").unwrap();
        assert_eq!(read(&base, Folder::Cache), None);
        assert_eq!(read(&base, Folder::Data), None);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_folder_with_others_files_gets_one_of_tempo_s_own_under_it() {
        let base = scratch("under");
        let own = |f: Folder| base.join("tempo").join(f.name());
        assert_eq!(Folder::Cache.under(&base), base);
        assert_eq!(Folder::Cache.under(&base.join("new")), base.join("new"));
        std::fs::write(base.join("photo.png"), "a picture").unwrap();
        assert_eq!(Folder::Cache.under(&base), own(Folder::Cache));
        assert_eq!(Folder::Data.under(&base), own(Folder::Data));
        std::fs::create_dir(base.join("pipelines")).unwrap();
        assert_eq!(Folder::Cache.under(&base), base);
        assert_eq!(Folder::Data.under(&base), own(Folder::Data));
        std::fs::remove_dir_all(&base).unwrap();
        let root = base.ancestors().last().unwrap();
        assert_ne!(Folder::Cache.under(root), root);
    }

    #[test]
    fn a_folder_is_within_another_in_any_case_of_letters() {
        let base = scratch("within");
        let upper = PathBuf::from(base.to_string_lossy().to_uppercase());
        assert!(within(&base, &upper));
        assert!(within(&base.join("not").join("there"), &upper));
        assert!(!within(&base, &base.join("not")));
        assert!(!within(&base.with_extension("more"), &base));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
