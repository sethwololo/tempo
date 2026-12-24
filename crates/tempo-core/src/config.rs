//! Where the user's files live: each from its environment variable, else
//! where the player put it ([`crate::folders`]), else the default.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::folders::{self, Folder, Said};
use crate::policy::ensure_outside_repo;

#[derive(Debug, Default, Clone)]
pub struct Config {
    /// The user's dump of the title (`TEMPO_GAME_DIR`).
    pub game_dir: Option<PathBuf>,
    /// Root for all derived data (`TEMPO_CACHE_DIR`). Always outside the
    /// repository.
    pub cache_dir: PathBuf,
    /// What titles write and must keep, persistent local storage
    /// (`TEMPO_DATA_DIR`). Never inside the cache, which may be deleted at
    /// any time.
    pub data_dir: PathBuf,
}

impl Config {
    /// Loads configuration from the environment and the player's choice of folders.
    pub fn load() -> Result<Self> {
        Ok(Config {
            game_dir: std::env::var_os("TEMPO_GAME_DIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            cache_dir: there(Folder::Cache)?,
            data_dir: there(Folder::Data)?,
        })
    }

    /// Returns `<cache>/<sub>`, creating it, after checking that it is outside the source tree.
    pub fn cache_subdir(&self, sub: &str) -> Result<PathBuf> {
        subdir(&self.cache_dir, sub)
    }

    /// Returns `<data>/<sub>`, creating it, after checking that it is outside the source tree.
    pub fn data_subdir(&self, sub: &str) -> Result<PathBuf> {
        subdir(&self.data_dir, sub)
    }
}

fn subdir(root: &Path, sub: &str) -> Result<PathBuf> {
    let dir = root.join(sub);
    ensure_outside_repo(&dir)?;
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    Ok(dir)
}

/// Where `folder` is. One the player chose that cannot be had (its drive is not there) is an
/// error: with the default in its place, the player's saves would seem gone.
fn there(folder: Folder) -> Result<PathBuf> {
    let (dir, said) = folders::find(folder)?;
    if said == Said::Player {
        std::fs::create_dir_all(&dir).with_context(|| {
            format!(
                "the {} folder chosen in the launcher, {}, is not there",
                folder.name(),
                dir.display()
            )
        })?;
    }
    Ok(dir)
}
