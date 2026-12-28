//! The vendors' runtimes and libraries the layer loads, none of which it ships: each from
//! a folder of its own beside `tempo.exe`, which a variable may name
//! elsewhere. The runtime looks there; the launcher installs there.

use std::path::{Path, PathBuf};

/// A vendor's folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Folder {
    /// Its name beside `tempo.exe`.
    pub name: &'static str,
    /// The variable that names another folder, where one may.
    pub variable: Option<&'static str>,
}

/// Microsoft's Agility SDK runtime: where `D3D12SDKPath` points, so never
/// elsewhere.
pub const AGILITY: Folder = Folder {
    name: "D3D12",
    variable: None,
};
/// NVIDIA Streamline: DLSS, its frame generation and Reflex, with the models.
pub const STREAMLINE: Folder = Folder {
    name: "streamline",
    variable: Some("TEMPO_STREAMLINE_DIR"),
};
/// AMD's FidelityFX runtime, its loader and effects.
pub const FSR: Folder = Folder {
    name: "fsr",
    variable: Some("TEMPO_FSR_PATH"),
};
/// Intel's XeSS runtime: `libxess.dll` (upscaling), `libxess_fg.dll` and
/// `libxell.dll` (frame generation and its latency reduction).
pub const XESS: Folder = Folder {
    name: "xess",
    variable: Some("TEMPO_XESS_PATH"),
};
/// Microsoft's DirectStorage (`dstorage.dll`, `dstoragecore.dll`): packs of textures, made and read.
pub const DIRECTSTORAGE: Folder = Folder {
    name: "directstorage",
    variable: Some("TEMPO_DIRECTSTORAGE_DIR"),
};
/// SDL3's `SDL3.dll`, which reads the host's pads (PlayStation's among them).
pub const SDL: Folder = Folder {
    name: "sdl",
    variable: Some("TEMPO_SDL_PATH"),
};

impl Folder {
    /// The folder beside the program in `dir`.
    pub fn beside(self, dir: &Path) -> PathBuf {
        dir.join(self.name)
    }

    /// The folder this run uses: the variable's, else the one beside the
    /// running program.
    pub fn of_this_run(self) -> Option<PathBuf> {
        if let Some(named) = self
            .variable
            .and_then(std::env::var_os)
            .filter(|v| !v.is_empty())
        {
            return Some(named.into());
        }
        Some(self.beside(std::env::current_exe().ok()?.parent()?))
    }
}
