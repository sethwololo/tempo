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

/// Why something that stands on a vendor's files cannot run here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lack {
    /// Files of the vendor's folder are missing: installing them may be all it takes.
    Files,
    /// The files are there, and this graphics card or its driver cannot do it.
    Card,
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

    /// Every file the launcher installs there. A runtime may do with fewer.
    pub fn files(self) -> &'static [&'static str] {
        match self {
            AGILITY => &["D3D12Core.dll", "d3d12SDKLayers.dll"],
            STREAMLINE => &[
                "sl.interposer.dll",
                "sl.common.dll",
                "sl.dlss.dll",
                "sl.dlss_d.dll",
                "sl.dlss_g.dll",
                "sl.reflex.dll",
                "sl.pcl.dll",
                "nvngx_dlss.dll",
                "nvngx_dlssd.dll",
                "nvngx_dlssg.dll",
            ],
            FSR => &[
                "amd_fidelityfx_loader_dx12.dll",
                "amd_fidelityfx_upscaler_dx12.dll",
                "amd_fidelityfx_framegeneration_dx12.dll",
            ],
            XESS => &["libxess.dll", "libxess_fg.dll", "libxell.dll"],
            DIRECTSTORAGE => &["dstorage.dll", "dstoragecore.dll"],
            SDL => &["SDL3.dll"],
            _ => &[],
        }
    }

    /// Why what stands on the folder's files cannot run, asked by a run that found it so.
    pub fn lack(self) -> Lack {
        match self.of_this_run() {
            Some(dir) if self.files().iter().all(|f| dir.join(f).is_file()) => Lack::Card,
            _ => Lack::Files,
        }
    }
}
