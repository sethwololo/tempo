//! The players a title can see, one at a time: each a profile with its own
//! XUID and gamertag, so its saves are its own (`xgamesave` keeps them under
//! the XUID). The list is `<data>/profiles.txt`, one profile per line, its
//! XUID in hex, a tab, its gamertag; the first is the default, `Player`,
//! with the XUID every save made before profiles existed is under.

use std::path::Path;

use anyhow::{Context, Result, bail};

/// One player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub xuid: u64,
    pub gamertag: String,
}

/// The profile used when none is named: the one user the layer had before.
pub fn default_profile() -> Profile {
    Profile {
        xuid: 0x0009_0000_0000_0001,
        gamertag: "Player".to_owned(),
    }
}

/// The file the list lives in, under the data directory.
const FILE: &str = "profiles.txt";

/// Every profile, the default first.
pub fn list(data: &Path) -> Result<Vec<Profile>> {
    let path = data.join(FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let mut profiles = vec![default_profile()];
    for (n, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let parsed = line.split_once('\t').and_then(|(xuid, gamertag)| {
            Some(Profile {
                xuid: u64::from_str_radix(xuid.trim(), 16).ok()?,
                gamertag: gamertag.trim().to_owned(),
            })
        });
        let Some(profile) = parsed else {
            bail!(
                "{} line {}: not `<XUID in hex>\\t<gamertag>`: {line:?}",
                path.display(),
                n + 1
            );
        };
        if !profiles.iter().any(|p| p.xuid == profile.xuid) {
            profiles.push(profile);
        }
    }
    Ok(profiles)
}

/// The profile named `gamertag` (case ignored), made and added to the list
/// with the next free XUID if there is none; the default for `None`.
pub fn open(data: &Path, gamertag: Option<&str>) -> Result<Profile> {
    let Some(gamertag) = gamertag.map(str::trim) else {
        return Ok(default_profile());
    };
    check(gamertag)?;
    let mut profiles = list(data)?;
    if let Some(found) = profiles
        .iter()
        .find(|p| p.gamertag.eq_ignore_ascii_case(gamertag))
    {
        return Ok(found.clone());
    }
    let xuid = profiles.iter().map(|p| p.xuid).max().unwrap_or(0) + 1;
    profiles.push(Profile {
        xuid,
        gamertag: gamertag.to_owned(),
    });
    save(data, &profiles)?;
    Ok(profiles.pop().expect("just pushed"))
}

/// Writes the list (all but the default, which is implied) through a
/// temporary file, so a crash leaves the old list or the new one.
fn save(data: &Path, profiles: &[Profile]) -> Result<()> {
    let text: String = profiles
        .iter()
        .filter(|p| **p != default_profile())
        .map(|p| format!("{:016X}\t{}\n", p.xuid, p.gamertag))
        .collect();
    std::fs::create_dir_all(data).with_context(|| format!("creating {}", data.display()))?;
    let path = data.join(FILE);
    let new = data.join(format!("{FILE}.new"));
    std::fs::write(&new, text).with_context(|| format!("writing {}", new.display()))?;
    std::fs::rename(&new, &path).with_context(|| format!("replacing {}", path.display()))
}

/// A gamertag as the console allows one: 1 to 15 characters, letters,
/// digits and inner spaces, not starting with a digit.
fn check(gamertag: &str) -> Result<()> {
    let count = gamertag.chars().count();
    let fits = (1..=15).contains(&count)
        && gamertag.chars().all(|c| c.is_alphanumeric() || c == ' ')
        && !gamertag.starts_with(|c: char| c.is_ascii_digit());
    if !fits {
        bail!(
            "profile name {gamertag:?}: 1 to 15 letters, digits or spaces, not starting with a digit"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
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
        assert_eq!(ana.xuid, default_profile().xuid + 1);
        assert_eq!(bia.xuid, default_profile().xuid + 2);
        assert_eq!(open(&data, Some("ana")).unwrap(), ana);
        assert_eq!(list(&data).unwrap(), vec![default_profile(), ana, bia]);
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
    }
}
