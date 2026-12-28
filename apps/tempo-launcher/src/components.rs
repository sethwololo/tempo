//! The vendors' runtimes and libraries the layer loads and does not ship
//! ([`tempo_core::vendor`]): what each is, where it comes from, and its
//! install. Nothing is fetched until the player asks; each file is
//! checked against the SHA-256 pinned here and, where its maker signs it,
//! against its Authenticode signature before it is put beside `tempo.exe`.
//!
//! What a folder holds ([`found`]) and what the component is to the player
//! ([`Setup::need`]: a choice of theirs waits for it, it suits their
//! computer, or neither) say together whether it asks for their hand
//! ([`asks`]), which every page of the launcher goes by.
//!
//! The hashes were measured on the vendors' own downloads (2026-12-08;
//! XeSS and SDL3 2026-12-15); the archives from GitHub releases (Streamline,
//! XeSS, SDL3) match the digests GitHub publishes for them.

use std::collections::VecDeque;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use tempo_core::vendor;
pub use tempo_core::vendor::Folder;
use tempo_theme::text::{key, tr, trf};

use crate::update;

/// A file of a component.
pub struct File {
    /// Its name in the component's folder.
    pub name: &'static str,
    /// Where it is: its URL, or its path in the component's archive.
    pub from: &'static str,
    pub sha256: &'static str,
}

/// How a component is downloaded.
pub enum Source {
    /// One archive (a zip) holding the files.
    Archive {
        url: &'static str,
        sha256: &'static str,
        bytes: u64,
    },
    /// Each file on its own.
    Files { bytes: u64 },
}

pub struct Component {
    pub label: &'static str,
    pub version: &'static str,
    /// What the layer does with it, and without it.
    pub about: &'static str,
    /// Where its licence is.
    pub licence: &'static str,
    pub folder: Folder,
    pub source: Source,
    pub files: &'static [File],
    /// Its maker signs its files (Authenticode), and each is checked for it.
    /// SDL's are not signed: they are trusted by their pinned hashes alone.
    pub signed: bool,
}

impl Component {
    /// The bytes its install downloads.
    pub fn download_bytes(&self) -> u64 {
        match self.source {
            Source::Archive { bytes, .. } | Source::Files { bytes } => bytes,
        }
    }

    /// The host it is downloaded from.
    pub fn host(&self) -> &'static str {
        let url = match self.source {
            Source::Archive { url, .. } => url,
            Source::Files { .. } => self.files[0].from,
        };
        host_of(url)
    }
}

pub const ALL: [Component; 6] = [
    Component {
        label: "DirectX 12 Agility SDK",
        version: "1.620.2",
        about: key("launcher.components.microsofts_direct3d_12_runtime_newer_than"),
        licence: "https://www.nuget.org/packages/Microsoft.Direct3D.D3D12/1.620.2/License",
        folder: vendor::AGILITY,
        source: Source::Archive {
            url: "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/1.620.2/microsoft.direct3d.d3d12.1.620.2.nupkg",
            sha256: "70489669c2bbeaf318b62d72b0ac3e753d521387bfc848c9763791c4e920bfcc",
            bytes: 35_006_223,
        },
        files: &[
            File {
                name: "D3D12Core.dll",
                from: "build/native/bin/x64/D3D12Core.dll",
                sha256: "70a6d47d335b4a15180544c01a35b84474522a369dc582d85fe057313a3aeaa0",
            },
            File {
                name: "d3d12SDKLayers.dll",
                from: "build/native/bin/x64/d3d12SDKLayers.dll",
                sha256: "3140822f550003d322b0a0681e0c40af7364c561296a1d7eeb96b3258c9cd32d",
            },
        ],
        signed: true,
    },
    Component {
        label: "NVIDIA Streamline",
        version: "2.14.16",
        about: key("launcher.components.dlss_and_reflex_through"),
        licence: "https://github.com/NVIDIA-RTX/Streamline/blob/v2.14.16/license.txt",
        folder: vendor::STREAMLINE,
        source: Source::Archive {
            url: "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip",
            sha256: "32041e51db0cab709a271b72a352281b690c2abbd669a827809401a5dd23956b",
            bytes: 276_016_170,
        },
        files: &[
            File {
                name: "sl.interposer.dll",
                from: "bin/x64/sl.interposer.dll",
                sha256: "b1d7395aebd7b9722841d64dcf7433680020b6a8e421f851c16d5ba0c2182edf",
            },
            File {
                name: "sl.common.dll",
                from: "bin/x64/sl.common.dll",
                sha256: "38eea3b4209afc455636ea372b5933d65fcc13becec6c84d101dcfc4d8648f75",
            },
            File {
                name: "sl.dlss.dll",
                from: "bin/x64/sl.dlss.dll",
                sha256: "18871eea87c90345da97d8109faa81ea7d5840e8d99b51b55b0e46cfa177f84e",
            },
            File {
                name: "sl.dlss_d.dll",
                from: "bin/x64/sl.dlss_d.dll",
                sha256: "8dff36fd063094eb1f659e8d4dcd52c7423859a9c4a3df3796084c48412d60ac",
            },
            File {
                name: "sl.dlss_g.dll",
                from: "bin/x64/sl.dlss_g.dll",
                sha256: "3ed9538df724993bea8a050195a6a78b9c8c8a566d5b05ade477aab3c390e90f",
            },
            File {
                name: "sl.reflex.dll",
                from: "bin/x64/sl.reflex.dll",
                sha256: "443577e869352436ff7ec8f4d9c90418d3e95368436ce219261e0f4f07a38122",
            },
            File {
                name: "sl.pcl.dll",
                from: "bin/x64/sl.pcl.dll",
                sha256: "5698c38e722318681f215c9fe68e45b9bedd51378acc699d8eee26e961e57770",
            },
            File {
                name: "nvngx_dlss.dll",
                from: "bin/x64/nvngx_dlss.dll",
                sha256: "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e",
            },
            File {
                name: "nvngx_dlssd.dll",
                from: "bin/x64/nvngx_dlssd.dll",
                sha256: "b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee",
            },
            File {
                name: "nvngx_dlssg.dll",
                from: "bin/x64/nvngx_dlssg.dll",
                sha256: "8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7",
            },
        ],
        signed: true,
    },
    Component {
        label: "AMD FidelityFX",
        version: "2.4.0",
        about: key("launcher.components.fsr_upscaling_and_frame_generation_in"),
        licence: "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/blob/v2.4.0/Kits/FidelityFX/docs/license.md",
        folder: vendor::FSR,
        source: Source::Files { bytes: 87_382_832 },
        files: &[
            File {
                name: "amd_fidelityfx_loader_dx12.dll",
                from: "https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/v2.4.0/Kits/FidelityFX/signedbin/amd_fidelityfx_loader_dx12.dll",
                sha256: "e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb",
            },
            File {
                name: "amd_fidelityfx_upscaler_dx12.dll",
                from: "https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/v2.4.0/Kits/FidelityFX/signedbin/amd_fidelityfx_upscaler_dx12.dll",
                sha256: "aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace",
            },
            File {
                name: "amd_fidelityfx_framegeneration_dx12.dll",
                from: "https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/v2.4.0/Kits/FidelityFX/signedbin/amd_fidelityfx_framegeneration_dx12.dll",
                sha256: "e6843252f58b0341a0d80f6a20bc0d840643ee95bc48c22cac08745344577bb6",
            },
        ],
        signed: true,
    },
    Component {
        label: "Intel XeSS",
        version: "3.0.2",
        about: key("launcher.components.xess_upscaling_and_frame_generation_on"),
        licence: "https://github.com/intel/xess/blob/v3.0.2/LICENSE.txt",
        folder: vendor::XESS,
        source: Source::Archive {
            url: "https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip",
            sha256: "88b8a373f30e33f3558a77a93e634f11b8132fc3047ea1a8edeead32b8471990",
            bytes: 76_839_749,
        },
        files: &[
            File {
                name: "libxess.dll",
                from: "bin/libxess.dll",
                sha256: "251659dd84a3e84de67c886a4186e01f3eca49b00641906fe38bb6b807e5d5b7",
            },
            File {
                name: "libxess_fg.dll",
                from: "bin/libxess_fg.dll",
                sha256: "ec5e0c65e075570c6ede72618bb666d0be0c2e10b2ea9762c0fe8cb8e375ab27",
            },
            File {
                name: "libxell.dll",
                from: "bin/libxell.dll",
                sha256: "d2030dcd694fda8f2ec7e044b13e6db8f0b56d4ba9113a5efad334e3f3ded8c7",
            },
        ],
        signed: true,
    },
    Component {
        label: "Microsoft DirectStorage",
        version: "1.4.0",
        about: key("launcher.components.makes_and_reads_texture_packs"),
        licence: "https://www.nuget.org/packages/Microsoft.Direct3D.DirectStorage/1.4.0/License",
        folder: vendor::DIRECTSTORAGE,
        source: Source::Archive {
            url: "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.directstorage/1.4.0/microsoft.direct3d.directstorage.1.4.0.nupkg",
            sha256: "0838e7f71b14acfbd1ac7ecc5e943f6c95e4f4e679e8a67f8ff6e7c102414321",
            bytes: 4_521_454,
        },
        files: &[
            File {
                name: "dstorage.dll",
                from: "native/bin/x64/dstorage.dll",
                sha256: "7f8d110fff4aaba15ba50135daf0584faa098942dc24f5853abfc66bd617e19d",
            },
            File {
                name: "dstoragecore.dll",
                from: "native/bin/x64/dstoragecore.dll",
                sha256: "7a5d3c9b5dee9ac9ac10af6761f5bb46b498f57c45b87bfa50aaf95210490cd8",
            },
        ],
        signed: true,
    },
    Component {
        label: "SDL3",
        version: "3.4.22",
        about: key("launcher.components.reads_the_controllers_windows_xinput_does"),
        licence: "https://github.com/libsdl-org/SDL/blob/release-3.4.22/LICENSE.txt",
        folder: vendor::SDL,
        source: Source::Archive {
            url: "https://github.com/libsdl-org/SDL/releases/download/release-3.4.22/SDL3-3.4.22-win32-x64.zip",
            sha256: "274a51d063f1e66dc4a529af80e52e5f9de382be3f045b84f0560d76b277f417",
            bytes: 1_168_379,
        },
        files: &[File {
            name: "SDL3.dll",
            from: "SDL3.dll",
            sha256: "6cffcf8abea2d0368ac7685e1e9bdf02a4f8d02bc33f623801f5898de70c9aa1",
        }],
        signed: false,
    },
];

/// The DLSS models' version: NVIDIA numbers them apart from the Streamline that loads them.
const MODELS: &str = "310.9.16";

impl Component {
    /// The version its maker writes in the file `name`, where the table tells it; AMD's, Intel's
    /// and DirectStorage's files each count their own.
    fn version_of(&self, name: &str) -> Option<&'static str> {
        if name.starts_with("nvngx_") {
            return Some(MODELS);
        }
        let as_the_component = [vendor::AGILITY, vendor::STREAMLINE, vendor::SDL];
        as_the_component
            .contains(&self.folder)
            .then_some(self.version)
    }

    /// Where its install works, under the cache directory: what is downloaded stays there until
    /// the files are in place, so an install that was stopped goes on from it.
    fn work(&self, cache: &Path) -> PathBuf {
        let name = format!("{}-{}", self.folder.name, self.version);
        cache.join(WORK).join(name)
    }

    /// The bytes an earlier install that was stopped has downloaded.
    pub fn kept(&self, cache: &Path) -> u64 {
        let work = self.work(cache);
        let size = |name: &str| std::fs::metadata(work.join(name)).map_or(0, |m| m.len());
        let kept = match self.source {
            Source::Archive { .. } => size(ARCHIVE),
            Source::Files { .. } => self.files.iter().map(|f| size(f.name)).sum(),
        };
        kept.min(self.download_bytes())
    }
}

/// The installs' folder under the cache directory, and an archive's name in a component's.
const WORK: &str = "components";
const ARCHIVE: &str = "archive";

/// What a component's folder holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// None of its files.
    Missing,
    /// All of them, the versions pinned here.
    Installed,
    /// Some or all of them, not all the versions pinned here: these
    /// missing, these others.
    Other {
        missing: Vec<&'static str>,
        changed: Vec<&'static str>,
    },
    /// All of them, these newer than the versions pinned here: the player put them there.
    Newer(Vec<&'static str>),
}

/// What `dir` holds of `c`'s files.
pub fn found(c: &Component, dir: &Path) -> Found {
    let (mut missing, mut changed) = (Vec::new(), Vec::new());
    for f in c.files {
        match hash_file(&dir.join(f.name)) {
            Err(_) => missing.push(f.name),
            Ok(h) if h != f.sha256 => changed.push(f.name),
            Ok(_) => {}
        }
    }
    let newer = |name: &&str| {
        let pinned = c.version_of(name).map(numbers);
        pinned.is_some_and(|pinned| file_version(&dir.join(name)).is_some_and(|v| v > pinned))
    };
    if missing.len() == c.files.len() {
        Found::Missing
    } else if missing.is_empty() && changed.is_empty() {
        Found::Installed
    } else if missing.is_empty() && changed.iter().all(newer) {
        Found::Newer(changed)
    } else {
        Found::Other { missing, changed }
    }
}

/// `2.14.16` as a file's version is written: four numbers, the last ones 0 where it has fewer.
fn numbers(version: &str) -> [u16; 4] {
    let mut parts = version.split('.').map(|p| p.parse().unwrap_or(0));
    std::array::from_fn(|_| parts.next().unwrap_or(0))
}

/// The version in the resources of the program or library `path`.
fn file_version(path: &Path) -> Option<[u16; 4]> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    };
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: a NUL-terminated name; the handle is not used.
    let size = unsafe { GetFileVersionInfoSizeW(name.as_ptr(), std::ptr::null_mut()) };
    if size == 0 {
        return None;
    }
    // (of `u32`s, for the structure read out of it)
    let mut info = vec![0u32; (size as usize).div_ceil(4)];
    let mut fixed: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut length = 0;
    let root = [u16::from(b'\\'), 0];
    // SAFETY: the buffer holds `size` bytes; the second call points into it.
    let read = unsafe {
        GetFileVersionInfoW(name.as_ptr(), 0, size, info.as_mut_ptr().cast()) != 0
            && VerQueryValueW(info.as_ptr().cast(), root.as_ptr(), &mut fixed, &mut length) != 0
    };
    if !read || (length as usize) < size_of::<VS_FIXEDFILEINFO>() {
        return None;
    }
    // SAFETY: Windows points to the structure inside `info`, which is still there.
    let fixed = unsafe { fixed.cast::<VS_FIXEDFILEINFO>().read_unaligned() };
    let halves = |n: u32| [(n >> 16) as u16, n as u16];
    let ([a, b], [c, d]) = (halves(fixed.dwFileVersionMS), halves(fixed.dwFileVersionLS));
    Some([a, b, c, d])
}

/// The folder a variable names for the component in place of the one beside `tempo.exe`: the
/// player's own affair, which an install here does not reach.
pub fn named_elsewhere(folder: Folder) -> Option<PathBuf> {
    let named = folder.variable.and_then(std::env::var_os);
    named.filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Whether every file of the component kept in `folder` is there for the `tempo.exe` in `tempo_dir`,
/// whatever its version: without one of them the runtime does without the whole.
pub fn whole(folder: Folder, tempo_dir: &Path) -> bool {
    let dir = named_elsewhere(folder).unwrap_or_else(|| folder.beside(tempo_dir));
    let mut kept = ALL.iter().filter(|c| c.folder == folder);
    kept.all(|c| c.files.iter().all(|f| dir.join(f.name).is_file()))
}

/// What the components go by: this computer, and what the player chose. A player who has chosen
/// nothing yet has the computer's alone.
#[derive(Clone, Copy, Debug, Default)]
pub struct Setup {
    /// The component of the graphics card's maker ([`of_the_card`]), once the card is known.
    pub card: Option<Folder>,
    /// A PlayStation controller is connected.
    pub playstation_pad: bool,
    /// The upscaler and the frame generator in use, by their choices in the settings file; empty
    /// where none is.
    pub upscaler: &'static str,
    pub generator: &'static str,
    pub texture_packs: bool,
}

/// What a component is to a player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Need {
    /// What they chose does not work without it: the choice's name.
    Chosen(&'static str),
    /// It suits this computer.
    Recommended,
    Optional,
}

/// The component of the maker of the card named `card`, whose PCI vendor is `vendor`: the
/// upscaler and the frame generator it runs best. A GeForce with no RTX has no DLSS, and FSR
/// runs on it.
pub fn of_the_card(vendor: u32, card: &str) -> Option<Folder> {
    match vendor {
        0x10DE if card.contains("RTX") => Some(vendor::STREAMLINE),
        0x10DE | 0x1002 => Some(vendor::FSR),
        0x8086 => Some(vendor::XESS),
        _ => None,
    }
}

impl Setup {
    /// The component that `choice`, of an upscaler or a frame generator, runs on, and the name of
    /// what runs: DLSS asked of a card without it is FSR (`tempo_gpu::upscale`, `framegen`).
    pub fn runs_on(&self, choice: &str) -> Option<(Folder, &'static str)> {
        let nvidia = self.card.is_none_or(|own| own == vendor::STREAMLINE);
        match choice {
            // (a card not known yet has not said which it would be)
            "auto" if self.card.is_none() => None,
            "dlss" | "auto" if nvidia => Some((vendor::STREAMLINE, "DLSS")),
            "dlss" | "auto" | "fsr" => Some((vendor::FSR, "FSR")),
            "xess" => Some((vendor::XESS, "XeSS")),
            _ => None,
        }
    }

    /// What upscales in the place of an upscaler chosen whose files are not all there, as a run
    /// picks it (`tempo_gpu::upscale`): DLSS on a card that has it, else FSR, where the files of
    /// each are `whole`; else the title's own, for which there is no name here.
    pub fn in_its_place(&self, whole: impl Fn(Folder) -> bool) -> Option<&'static str> {
        if self.card == Some(vendor::STREAMLINE) && whole(vendor::STREAMLINE) {
            Some("DLSS")
        } else {
            whole(vendor::FSR).then_some("FSR")
        }
    }

    /// What `c` is to the player.
    pub fn need(&self, c: &Component) -> Need {
        let packs = (
            vendor::DIRECTSTORAGE,
            tr(key("settings.texture_packs.label")),
        );
        let chosen = [
            self.runs_on(self.upscaler),
            self.runs_on(self.generator),
            self.texture_packs.then_some(packs),
        ];
        if let Some((_, name)) = chosen.into_iter().flatten().find(|(f, _)| *f == c.folder) {
            return Need::Chosen(name);
        }
        let suits = c.folder == vendor::AGILITY
            || Some(c.folder) == self.card
            || c.folder == vendor::SDL && self.playstation_pad;
        match suits {
            true => Need::Recommended,
            false => Need::Optional,
        }
    }

    /// The components that suit this computer or that a choice needs, by their places in
    /// [`ALL`].
    pub fn recommended(&self) -> Vec<usize> {
        (0..ALL.len())
            .filter(|&i| self.need(&ALL[i]) != Need::Optional)
            .collect()
    }
}

/// Whether a component found so asks for the player's hand: its files are of another version or
/// not all there, or a choice of theirs waits for it. One never installed that no choice needs
/// asks for nothing.
pub fn asks(found: &Found, need: Need) -> bool {
    match found {
        Found::Other { .. } => true,
        Found::Missing => matches!(need, Need::Chosen(_)),
        Found::Installed | Found::Newer(_) => false,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Feeds the rest of `file` to `hasher`; how many bytes that was.
fn hash_rest(file: &mut std::fs::File, hasher: &mut Sha256) -> std::io::Result<u64> {
    let mut buffer = vec![0u8; 1 << 20];
    let mut read = 0;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            return Ok(read);
        }
        hasher.update(&buffer[..n]);
        read += n as u64;
    }
}

fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut hasher = Sha256::new();
    hash_rest(&mut std::fs::File::open(path)?, &mut hasher)?;
    Ok(hex(&hasher.finalize()))
}

/// The outcome of an install the player cancelled.
pub const CANCELLED: &str = key("launcher.components.cancelled");

/// The speed is worked out from what arrived in this long.
const LATELY: Duration = Duration::from_secs(5);

/// An install's progress, shared with the page.
#[derive(Default)]
pub struct Progress {
    /// Bytes downloaded, of how many.
    pub done: u64,
    pub total: u64,
    /// What it is doing, in words; empty before its turn comes.
    pub step: String,
    /// The host it is downloading from, while it is.
    pub from: Option<String>,
    /// When the download began or went on, and what arrived in the last moments.
    since: Option<Instant>,
    arrived: VecDeque<(Instant, u64)>,
}

impl Progress {
    /// Notes `bytes` more that arrived at `now`.
    fn arrive(&mut self, bytes: u64, now: Instant) {
        self.since.get_or_insert(now);
        self.done += bytes;
        while (self.arrived.front()).is_some_and(|(at, _)| now.duration_since(*at) > LATELY) {
            self.arrived.pop_front();
        }
        match self.arrived.back_mut() {
            Some((at, sum)) if now.duration_since(*at) < Duration::from_millis(100) => {
                *sum += bytes
            }
            _ => self.arrived.push_back((now, bytes)),
        }
    }

    /// `bytes` came evenly over the last `long` (tests).
    #[cfg(test)]
    pub fn arrived_over(&mut self, bytes: u64, long: Duration) {
        let now = Instant::now();
        for part in (0..50).rev() {
            self.arrive(bytes / 50, now.checked_sub(long * part / 50).unwrap());
        }
    }

    /// Bytes a second as of `now`; `None` in the first moments and where nothing arrives.
    pub fn speed(&self, now: Instant) -> Option<f64> {
        let so_far = now.saturating_duration_since(self.since?);
        if so_far < Duration::from_millis(500) {
            return None;
        }
        let lately = self.arrived.iter();
        let lately = lately.filter(|(at, _)| now.saturating_duration_since(*at) < LATELY);
        let bytes: u64 = lately.map(|(_, bytes)| bytes).sum();
        (bytes > 0).then(|| bytes as f64 / so_far.min(LATELY).as_secs_f64())
    }
}

/// An install under way, or done with its outcome.
pub struct Install {
    pub progress: Mutex<Progress>,
    pub cancel: AtomicBool,
    pub outcome: OnceLock<Result<(), String>>,
}

impl Install {
    /// One that downloads `total` bytes, not started.
    pub fn new(total: u64) -> Install {
        Install {
            progress: Mutex::new(Progress {
                total,
                ..Default::default()
            }),
            cancel: AtomicBool::new(false),
            outcome: OnceLock::new(),
        }
    }

    /// Under way, or waiting for its turn.
    pub fn running(&self) -> bool {
        self.outcome.get().is_none()
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// Installs each of `which` for the `tempo.exe` in `tempo_dir`, one after the other on a thread:
/// its files are downloaded into `cache` (going on from what an install that was stopped left
/// there), each checked against its hash and its signature, and only then put in the place of
/// those the component's folder has. Until that, and where anything goes wrong, the folder is as
/// it was. The installs, in `which`'s order: one that fails does not stop the others.
pub fn install(
    which: &[&'static Component],
    tempo_dir: &Path,
    cache: &Path,
    repaint: impl Fn() + Send + 'static,
) -> Vec<Arc<Install>> {
    install_through(agent(), which, tempo_dir, cache, repaint)
}

fn install_through(
    agent: ureq::Agent,
    which: &[&'static Component],
    tempo_dir: &Path,
    cache: &Path,
    repaint: impl Fn() + Send + 'static,
) -> Vec<Arc<Install>> {
    let turns: Vec<_> = which
        .iter()
        .map(|&c| (c, Arc::new(Install::new(c.download_bytes()))))
        .collect();
    let jobs = turns.iter().map(|(_, job)| job.clone()).collect();
    let (tempo_dir, cache) = (tempo_dir.to_owned(), cache.to_owned());
    std::thread::spawn(move || {
        for (c, job) in turns {
            let (dir, work) = (c.folder.beside(&tempo_dir), c.work(&cache));
            let result = run(&agent, c, &dir, &work, &job, &repaint);
            // A folder the install made and left empty goes too.
            let _ = std::fs::remove_dir(&dir);
            job.progress.lock().unwrap().from = None;
            let _ = job.outcome.set(result);
            repaint();
        }
    });
    jobs
}

fn run(
    agent: &ureq::Agent,
    c: &Component,
    dir: &Path,
    work: &Path,
    job: &Install,
    repaint: &dyn Fn(),
) -> Result<(), String> {
    if job.cancelled() {
        return Err(CANCELLED.to_owned());
    }
    std::fs::create_dir_all(work).map_err(|e| format!("{}: {e}", work.display()))?;
    match c.source {
        Source::Archive { url, sha256, .. } => {
            download(agent, url, &work.join(ARCHIVE), sha256, job, repaint)?;
        }
        Source::Files { .. } => {
            for f in c.files {
                download(agent, f.from, &work.join(f.name), f.sha256, job, repaint)?;
            }
        }
    }
    let ready = || {
        if let Source::Archive { .. } = c.source {
            step(job, tr("common.unpacking"), repaint);
            unpack(&work.join(ARCHIVE), c.files, work)?;
        }
        if c.signed {
            step(
                job,
                tr("launcher.components.checking_the_signatures"),
                repaint,
            );
            for f in c.files {
                tempo_core::signature::verify(&work.join(f.name))?;
            }
        }
        Ok(())
    };
    if let Err(why) = ready() {
        // Downloaded whole and still not what it should be: none of it is of use.
        let _ = std::fs::remove_dir_all(work);
        return Err(why);
    }
    if job.cancelled() {
        return Err(CANCELLED.to_owned());
    }
    step(job, tr("launcher.components.putting_in_place"), repaint);
    update::swap(work, &names(c), dir, None)
        .map_err(|e| trf("launcher.components.not_put_in_place", &[&e]))?;
    let _ = std::fs::remove_dir_all(work);
    Ok(())
}

/// `c`'s files as paths in its folder.
fn names(c: &Component) -> Vec<PathBuf> {
    c.files.iter().map(|f| f.name.into()).collect()
}

/// Puts away what installs that were stopped left behind: in the components' folders beside the
/// `tempo.exe` in `tempo_dir`, the files of one stopped as it changed them and the downloads an
/// earlier launcher kept there; in `cache`, the downloads of versions no longer asked for. Not
/// while an install runs.
pub fn clear_left(tempo_dir: &Path, cache: &Path) {
    for c in &ALL {
        let dir = c.folder.beside(tempo_dir);
        let _ = std::fs::remove_dir_all(dir.join(".download"));
        update::settle(&names(c), &dir);
        let _ = std::fs::remove_dir(&dir);
    }
    for entry in std::fs::read_dir(cache.join(WORK))
        .into_iter()
        .flatten()
        .flatten()
    {
        if ALL.iter().all(|c| c.work(cache) != entry.path()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

pub fn step(job: &Install, what: &str, repaint: &dyn Fn()) {
    let mut progress = job.progress.lock().unwrap();
    progress.step = what.to_owned();
    progress.from = None;
    drop(progress);
    repaint();
}

/// A host that sends nothing for this long is given up on.
const SILENCE: Duration = Duration::from_secs(15);

/// Windows' own TLS and certificate store, over HTTPS only: a redirect to
/// plain HTTP is refused.
pub fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .user_agent("tempo-launcher")
        .timeout_resolve(Some(SILENCE))
        .timeout_connect(Some(SILENCE))
        .timeout_per_read(Some(SILENCE))
        .build()
        .into()
}

/// The host of `url`.
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split('/').next().unwrap_or(rest)
}

/// Why a try at a download ended before its end.
enum Stop {
    /// The player cancelled it.
    Cancelled,
    /// The host was not reached or the connection was lost: another try may go on.
    Lost(String),
    /// Another try would end alike: the host refused it, or the disk did.
    Failed(String),
}

/// A download's file, as far as it is: its bytes and their hash go together.
struct Part {
    file: std::fs::File,
    path: PathBuf,
    hasher: Sha256,
    bytes: u64,
}

impl Part {
    /// The file `path` with what an earlier download left in it; no other launcher writes it
    /// meanwhile.
    fn open(path: &Path) -> std::io::Result<Part> {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let mut file = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(FILE_SHARE_READ)
            .open(path)?;
        let mut hasher = Sha256::new();
        let bytes = hash_rest(&mut file, &mut hasher)?;
        Ok(Part {
            file,
            path: path.to_owned(),
            hasher,
            bytes,
        })
    }

    fn push(&mut self, bytes: &[u8]) -> Result<(), Stop> {
        self.file.write_all(bytes).map_err(|e| self.failed(e))?;
        self.hasher.update(bytes);
        self.bytes += bytes.len() as u64;
        Ok(())
    }

    /// Throws away what there is of it.
    fn empty(&mut self) -> Result<(), Stop> {
        let emptied = self.file.set_len(0).and_then(|()| self.file.rewind());
        emptied.map_err(|e| self.failed(e))?;
        self.hasher = Sha256::new();
        self.bytes = 0;
        Ok(())
    }

    fn failed(&self, e: std::io::Error) -> Stop {
        Stop::Failed(format!("{}: {e}", self.path.display()))
    }

    fn sha256(&self) -> String {
        hex(&self.hasher.clone().finalize())
    }
}

/// Downloads `url` to `to`, refusing it unless its SHA-256 is `sha256`. What `to` already holds
/// is the start of it: the download goes on from there. So it does by itself when the connection
/// is lost, for as long as each try brings something more; on a failure `to` keeps what came.
pub fn download(
    agent: &ureq::Agent,
    url: &str,
    to: &Path,
    sha256: &str,
    job: &Install,
    repaint: &dyn Fn(),
) -> Result<(), String> {
    /// Tries one after the other that bring nothing.
    const TRIES: u32 = 3;
    let host = host_of(url);
    let name = url.rsplit('/').next().unwrap_or(url);
    step(
        job,
        &trf("launcher.components.downloading", &[&name]),
        repaint,
    );
    let mut part = Part::open(to).map_err(|e| format!("{}: {e}", to.display()))?;
    // What the files before this one came to.
    let before = {
        let mut progress = job.progress.lock().unwrap();
        progress.from = Some(host.to_owned());
        let before = progress.done;
        progress.done += part.bytes;
        before
    };
    if part.sha256() == sha256 {
        return Ok(());
    }
    let (mut tries, mut from_the_start) = (0, part.bytes == 0);
    loop {
        let had = part.bytes;
        match fetch(agent, url, &mut part, before, job, repaint) {
            Ok(()) if part.sha256() == sha256 => return Ok(()),
            Ok(()) => {
                let got = part.sha256();
                let _ = part.empty();
                job.progress.lock().unwrap().done = before;
                // (what an earlier download left may have been the wrong part)
                if from_the_start {
                    return Err(trf(
                        "launcher.components.not_the_file_expected",
                        &[&host, &&got[..16]],
                    ));
                }
                from_the_start = true;
            }
            Err(Stop::Cancelled) => return Err(CANCELLED.to_owned()),
            Err(Stop::Failed(why)) => return Err(why),
            Err(Stop::Lost(why)) => {
                tries = if part.bytes > had { 0 } else { tries + 1 };
                if tries == TRIES {
                    return Err(trf("launcher.components.not_reached", &[&host, &why]));
                }
                for _ in 0..10 {
                    if job.cancelled() {
                        return Err(CANCELLED.to_owned());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }
}

/// One try at the rest of `part`, whose download's first byte was the job's `before`th: ends well
/// where the host has sent all it has.
fn fetch(
    agent: &ureq::Agent,
    url: &str,
    part: &mut Part,
    before: u64,
    job: &Install,
    repaint: &dyn Fn(),
) -> Result<(), Stop> {
    let mut request = agent.get(url);
    if part.bytes > 0 {
        request = request.header("Range", format!("bytes={}-", part.bytes));
    }
    let response = match request.call() {
        Ok(response) => response,
        // Nothing past what is here: whether that is the file, its hash tells.
        Err(ureq::Error::StatusCode(416)) if part.bytes > 0 => return Ok(()),
        Err(ureq::Error::StatusCode(code @ 400..500)) => {
            let host = host_of(url);
            let refused = trf("launcher.components.refused", &[&host, &code]);
            return Err(Stop::Failed(refused));
        }
        Err(e) => return Err(Stop::Lost(e.to_string())),
    };
    if part.bytes > 0 {
        let from_here = format!("bytes {}-", part.bytes);
        let range = response.headers().get("Content-Range");
        let range = range.and_then(|range| range.to_str().ok());
        if !range.is_some_and(|range| range.starts_with(&from_here)) {
            // The host starts it over, and so does the file here.
            part.empty()?;
            job.progress.lock().unwrap().done = before;
            if response.status() == 206 {
                return Err(Stop::Lost("another part than the one asked for".into()));
            }
        }
    }
    {
        let mut progress = job.progress.lock().unwrap();
        progress.since = None;
        progress.arrived.clear();
    }
    let mut body = response.into_body().into_reader();
    let mut buffer = vec![0u8; 1 << 20];
    let mut last = Instant::now();
    loop {
        if job.cancelled() {
            return Err(Stop::Cancelled);
        }
        let n = body
            .read(&mut buffer)
            .map_err(|e| Stop::Lost(e.to_string()))?;
        if n == 0 {
            return Ok(());
        }
        part.push(&buffer[..n])?;
        let now = Instant::now();
        job.progress.lock().unwrap().arrive(n as u64, now);
        if now.duration_since(last) >= Duration::from_millis(100) {
            last = now;
            repaint();
        }
    }
}

/// Takes `files` out of the zip `archive` into `to`, each checked against
/// its pinned hash.
fn unpack(archive: &Path, files: &[File], to: &Path) -> Result<(), String> {
    let open = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(open).map_err(|e| format!("the archive: {e}"))?;
    for f in files {
        let mut entry = zip
            .by_name(f.from)
            .map_err(|e| format!("the archive has no {}: {e}", f.from))?;
        let path = to.join(f.name);
        let mut out =
            std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        std::io::copy(&mut entry, &mut out).map_err(|e| format!("{}: {e}", f.from))?;
        drop(out);
        let got = hash_file(&path).map_err(|e| e.to_string())?;
        if got != f.sha256 {
            return Err(format!("{} is not the file pinned (SHA-256 {got})", f.name));
        }
    }
    Ok(())
}

/// Removes `c`'s files from `dir`, and the folder if that leaves it empty.
pub fn remove(c: &Component, dir: &Path) -> Result<(), String> {
    for f in c.files {
        match std::fs::remove_file(dir.join(f.name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("{}: {e}", f.name));
            }
            _ => {}
        }
    }
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pin_is_a_sha256() {
        let pins = ALL.iter().flat_map(|c| {
            let archive = match c.source {
                Source::Archive { sha256, .. } => Some(sha256),
                Source::Files { .. } => None,
            };
            c.files.iter().map(|f| f.sha256).chain(archive)
        });
        for pin in pins {
            assert_eq!(pin.len(), 64, "{pin}");
            assert!(
                pin.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "{pin}"
            );
        }
    }

    #[test]
    fn every_download_is_an_https_url() {
        for c in &ALL {
            match c.source {
                Source::Archive { url, .. } => assert!(url.starts_with("https://"), "{url}"),
                Source::Files { .. } => assert!(
                    c.files.iter().all(|f| f.from.starts_with("https://")),
                    "{}",
                    c.label
                ),
            }
        }
        assert_eq!(ALL[2].host(), "raw.githubusercontent.com");
        assert_eq!(ALL[0].host(), "api.nuget.org");
    }

    #[test]
    fn a_folder_is_read_as_missing_installed_or_other() {
        const FILES: &[File] = &[
            File {
                name: "a.dll",
                from: "a",
                // SHA-256 of "a".
                sha256: "ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb",
            },
            File {
                name: "b.dll",
                from: "b",
                // SHA-256 of "b".
                sha256: "3e23e8160039594a33894f6564e1b1348bbd7a0088d42c4acb73eeaed59c009d",
            },
        ];
        let c = Component {
            label: "test",
            version: "1",
            about: "",
            licence: "",
            folder: Folder {
                name: "test",
                variable: None,
            },
            source: Source::Files { bytes: 2 },
            files: FILES,
            signed: false,
        };
        let dir =
            std::env::temp_dir().join(format!("tempo-launcher-components-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(found(&c, &dir), Found::Missing);
        std::fs::write(dir.join("a.dll"), b"a").unwrap();
        assert_eq!(
            found(&c, &dir),
            Found::Other {
                missing: vec!["b.dll"],
                changed: vec![]
            }
        );
        std::fs::write(dir.join("b.dll"), b"b").unwrap();
        assert_eq!(found(&c, &dir), Found::Installed);
        std::fs::write(dir.join("b.dll"), b"c").unwrap();
        assert_eq!(
            found(&c, &dir),
            Found::Other {
                missing: vec![],
                changed: vec!["b.dll"]
            }
        );
        remove(&c, &dir).unwrap();
        assert!(!dir.exists());
    }

    /// An empty folder of the test `name`.
    fn scratch(name: &str) -> PathBuf {
        let name = format!("tempo-launcher-components-{name}-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The names in `dir`, sorted.
    fn names_in(dir: &Path) -> Vec<String> {
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        let mut names: Vec<String> = entries
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn sha256(bytes: &[u8]) -> &'static str {
        String::leak(hex(&Sha256::digest(bytes)))
    }

    /// What a host answers a request with.
    struct Answer {
        status: u16,
        /// The byte the body starts at, said in a `Content-Range`.
        from: Option<usize>,
        body: Vec<u8>,
        /// The length it declares, past which the connection is closed.
        length: usize,
        /// Before it closes a connection whose body is short, it sends nothing for this long.
        silence: Duration,
    }

    /// The whole of `content`, or its rest from `from` as a host that knows ranges sends it.
    fn rest(content: &[u8], from: Option<usize>) -> Answer {
        let body = content[from.unwrap_or(0)..].to_vec();
        Answer {
            status: if from.is_some() { 206 } else { 200 },
            from,
            length: body.len(),
            body,
            silence: Duration::ZERO,
        }
    }

    /// A host on this computer: `answer` is given how many requests came before and the first
    /// byte asked for. Its address, and the first bytes asked for so far.
    fn host(
        answer: impl Fn(usize, Option<usize>) -> Answer + Send + 'static,
    ) -> (String, Arc<Mutex<Vec<Option<usize>>>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/file.zip", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        std::thread::spawn(move || {
            for connection in listener.incoming() {
                let mut connection = connection.unwrap();
                let mut request = Vec::new();
                let mut byte = [0u8];
                while !request.ends_with(b"\r\n\r\n") {
                    connection.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                let request = String::from_utf8(request).unwrap().to_lowercase();
                let from = request
                    .lines()
                    .find_map(|l| l.strip_prefix("range: bytes=")?.strip_suffix('-'))
                    .map(|from| from.parse().unwrap());
                let before = seen.lock().unwrap().len();
                seen.lock().unwrap().push(from);
                let a = answer(before, from);
                let mut head = format!(
                    "HTTP/1.1 {} said\r\nConnection: close\r\nContent-Length: {}\r\n",
                    a.status, a.length
                );
                if let Some(from) = a.from {
                    let to = from + a.length;
                    head += &format!("Content-Range: bytes {from}-{}/{to}\r\n", to - 1);
                }
                let _ = connection.write_all(format!("{head}\r\n").as_bytes());
                let _ = connection.write_all(&a.body);
                std::thread::sleep(a.silence);
            }
        });
        (address, asked)
    }

    /// As [`agent`], but for a host on this computer, which it gives up on sooner.
    fn local_agent() -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_per_read(Some(Duration::from_millis(400)))
            .build()
            .into()
    }

    /// A component of the files `one.dll` and `two.dll` in an archive at `url`, and the archive.
    fn archived(url: &str, one: &[u8], two: &[u8]) -> (&'static Component, Vec<u8>) {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, content) in [("bin/one.dll", one), ("bin/two.dll", two)] {
            zip.start_file(name, stored).unwrap();
            zip.write_all(content).unwrap();
        }
        let archive = zip.finish().unwrap().into_inner();
        let file = |name, from, content| File {
            name,
            from,
            sha256: sha256(content),
        };
        let files = vec![
            file("one.dll", "bin/one.dll", one),
            file("two.dll", "bin/two.dll", two),
        ];
        let c = Component {
            label: "test",
            version: "2",
            about: "",
            licence: "",
            folder: Folder {
                name: "test",
                variable: None,
            },
            source: Source::Archive {
                url: String::leak(url.to_owned()),
                sha256: sha256(&archive),
                bytes: archive.len() as u64,
            },
            files: Vec::leak(files),
            signed: false,
        };
        (Box::leak(Box::new(c)), archive)
    }

    /// Bytes no two parts of which are alike.
    fn content(seed: u8) -> Vec<u8> {
        let next = |i: u32| (i.wrapping_mul(2_654_435_761) >> 13) as u8 ^ seed;
        (0..300_000).map(next).collect()
    }

    /// The component's archive needs its host's address, and the host the archive: the address
    /// is known first, the archive told after.
    fn component_of(
        answer: impl Fn(&[u8], usize, Option<usize>) -> Answer + Send + 'static,
    ) -> (&'static Component, Arc<Mutex<Vec<Option<usize>>>>) {
        let archive = Arc::new(OnceLock::<Vec<u8>>::new());
        let kept = archive.clone();
        let (url, asked) = host(move |n, from| answer(kept.get().unwrap(), n, from));
        let (c, made) = archived(&url, &content(1), &content(2));
        archive.set(made).unwrap();
        (c, asked)
    }

    /// Installs `c` alone and waits for its end.
    fn installed(c: &'static Component, tempo: &Path, cache: &Path) -> Result<(), String> {
        let jobs = install_through(local_agent(), &[c], tempo, cache, || {});
        while jobs[0].running() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let progress = jobs[0].progress.lock().unwrap();
        assert!(progress.done <= progress.total);
        jobs[0].outcome.get().unwrap().clone()
    }

    /// `tempo` with an earlier version of the component's files.
    fn with_old_files(tempo: &Path) -> PathBuf {
        let dir = tempo.join("test");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("one.dll"), "old one").unwrap();
        std::fs::write(dir.join("two.dll"), "old two").unwrap();
        dir
    }

    fn holds_the_old_ones(dir: &Path) -> bool {
        let read = |name| std::fs::read(dir.join(name)).unwrap();
        names_in(dir) == ["one.dll", "two.dll"]
            && read("one.dll") == b"old one"
            && read("two.dll") == b"old two"
    }

    #[test]
    fn an_install_takes_the_place_of_the_old_files_once_all_is_there() {
        let (c, asked) = component_of(|archive, _, from| rest(archive, from));
        let (tempo, cache) = (scratch("whole"), scratch("whole-cache"));
        let dir = with_old_files(&tempo);
        assert_eq!(installed(c, &tempo, &cache), Ok(()));
        assert_eq!(found(c, &dir), Found::Installed);
        assert_eq!(names_in(&dir), ["one.dll", "two.dll"]);
        assert_eq!(names_in(&cache.join(WORK)), [""; 0]);
        assert_eq!(*asked.lock().unwrap(), [None]);
    }

    /// The connection is lost again and again: the download goes on by itself from where it was.
    #[test]
    fn a_lost_connection_is_taken_up_where_it_broke() {
        let (c, asked) = component_of(|archive, n, from| {
            let mut a = rest(archive, from);
            if n < 2 {
                a.body.truncate(200_000);
                // The second time the host only falls silent.
                a.silence = Duration::from_millis(1500 * n as u64);
            }
            a
        });
        let (tempo, cache) = (scratch("lost"), scratch("lost-cache"));
        assert_eq!(installed(c, &tempo, &cache), Ok(()));
        assert_eq!(found(c, &tempo.join("test")), Found::Installed);
        assert_eq!(*asked.lock().unwrap(), [None, Some(200_000), Some(400_000)]);
    }

    /// What was asked when the user's launcher closed with a part of an archive downloaded.
    #[test]
    fn an_install_stopped_midway_leaves_the_old_files_and_goes_on_the_next_time() {
        let (c, asked) = component_of(|archive, n, from| match n {
            0 => Answer {
                body: archive[..250_000].to_vec(),
                ..rest(archive, None)
            },
            // The host is gone for the rest of that install.
            1..=3 => Answer {
                status: 503,
                from: None,
                body: Vec::new(),
                length: 0,
                silence: Duration::ZERO,
            },
            _ => rest(archive, from),
        });
        let (tempo, cache) = (scratch("stopped"), scratch("stopped-cache"));
        let dir = with_old_files(&tempo);
        let why = installed(c, &tempo, &cache).unwrap_err();
        assert!(why.contains("127.0.0.1"), "{why}");
        assert!(holds_the_old_ones(&dir));
        assert_eq!(c.kept(&cache), 250_000);
        assert_eq!(installed(c, &tempo, &cache), Ok(()));
        assert_eq!(found(c, &dir), Found::Installed);
        assert_eq!(asked.lock().unwrap().last(), Some(&Some(250_000)));
        assert_eq!(c.kept(&cache), 0);
    }

    /// A host that knows no ranges, and an earlier part that is not the file's start: both end
    /// in the whole file downloaded anew.
    #[test]
    fn a_part_that_is_of_no_use_is_downloaded_anew() {
        for ranges in [false, true] {
            let answer = move |archive: &[u8], _, from: Option<usize>| {
                rest(archive, from.filter(|_| ranges))
            };
            let (c, asked) = component_of(answer);
            let (tempo, cache) = (scratch("anew"), scratch("anew-cache"));
            let work = c.work(&cache);
            std::fs::create_dir_all(&work).unwrap();
            std::fs::write(work.join(ARCHIVE), vec![7u8; 1000]).unwrap();
            assert_eq!(installed(c, &tempo, &cache), Ok(()), "ranges: {ranges}");
            let asked = asked.lock().unwrap().clone();
            let expected: &[_] = match ranges {
                false => &[Some(1000)],
                true => &[Some(1000), None],
            };
            assert_eq!(asked, expected);
        }
    }

    #[test]
    fn what_is_not_the_file_expected_changes_nothing() {
        let (c, _) = component_of(|archive, _, _| rest(&vec![9u8; archive.len()], None));
        let (tempo, cache) = (scratch("wrong"), scratch("wrong-cache"));
        let dir = with_old_files(&tempo);
        assert!(installed(c, &tempo, &cache).is_err());
        assert!(holds_the_old_ones(&dir));
        assert_eq!(c.kept(&cache), 0);
        // One the host does not have is refused at once.
        let (c, asked) = component_of(|_, _, _| Answer {
            status: 404,
            ..rest(b"", None)
        });
        let why = installed(c, &tempo, &cache).unwrap_err();
        assert!(why.contains("404"), "{why}");
        assert_eq!(asked.lock().unwrap().len(), 1);
        assert!(holds_the_old_ones(&dir));
    }

    /// The second file is held by a program: the first, put in already, gives way to the old one.
    #[test]
    fn files_that_cannot_all_be_put_in_leave_the_old_ones() {
        use std::os::windows::fs::OpenOptionsExt;
        let (c, _) = component_of(|archive, _, from| rest(archive, from));
        let (tempo, cache) = (scratch("held"), scratch("held-cache"));
        let dir = with_old_files(&tempo);
        let held = std::fs::File::options()
            .read(true)
            .share_mode(1)
            .open(dir.join("two.dll"))
            .unwrap();
        assert!(installed(c, &tempo, &cache).is_err());
        assert!(holds_the_old_ones(&dir));
        drop(held);
        // What was downloaded is not asked for again.
        assert!(c.kept(&cache) > 0);
        assert_eq!(installed(c, &tempo, &cache), Ok(()));
        assert_eq!(found(c, &dir), Found::Installed);
    }

    #[test]
    fn a_cancelled_install_ends_and_the_one_after_it_too() {
        let (c, _) = component_of(|archive, _, _| Answer {
            body: archive[..100_000].to_vec(),
            silence: Duration::from_secs(3),
            ..rest(archive, None)
        });
        let (tempo, cache) = (scratch("cancelled"), scratch("cancelled-cache"));
        let jobs = install_through(local_agent(), &[c, c], &tempo, &cache, || {});
        while jobs[0].progress.lock().unwrap().done < 100_000 {
            std::thread::sleep(Duration::from_millis(5));
        }
        jobs.iter()
            .for_each(|job| job.cancel.store(true, Ordering::Relaxed));
        let asked = Instant::now();
        while jobs.iter().any(|job| job.running()) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(asked.elapsed() < Duration::from_secs(2));
        for job in jobs {
            assert_eq!(job.outcome.get(), Some(&Err(CANCELLED.to_owned())));
        }
        assert!(!tempo.join("test").exists());
        assert_eq!(c.kept(&cache), 100_000);
    }

    #[test]
    fn the_speed_is_that_of_the_last_moments() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut p = Progress::default();
        assert_eq!(p.speed(start), None);
        for tenth in 0..100 {
            p.arrive(1_000_000, at(tenth * 100));
        }
        assert_eq!(p.done, 100_000_000);
        let speed = p.speed(at(9_900)).unwrap();
        assert!((speed - 10e6).abs() < 0.3e6, "{speed}");
        // Nothing arrives any more: it falls, and then there is none.
        assert!(p.speed(at(12_500)).unwrap() < 6e6);
        assert_eq!(p.speed(at(15_000)), None);
        let mut p = Progress::default();
        p.arrive(1_000_000, start);
        assert_eq!(p.speed(at(400)), None);
        assert_eq!(p.speed(at(1_000)), Some(1e6));
    }

    /// An earlier launcher's download, an install stopped as it changed the files and the
    /// download of a version no longer asked for.
    #[test]
    fn what_stopped_installs_left_is_put_away() {
        let (tempo, cache) = (scratch("left"), scratch("left-cache"));
        let agility = vendor::AGILITY.beside(&tempo);
        std::fs::create_dir_all(agility.join(".download")).unwrap();
        std::fs::write(agility.join(".download/archive"), "a part").unwrap();
        let sdl = vendor::SDL.beside(&tempo);
        std::fs::create_dir_all(&sdl).unwrap();
        std::fs::write(sdl.join("SDL3.dll.old"), "old").unwrap();
        std::fs::write(sdl.join("SDL3.dll.new"), "new").unwrap();
        let xess = vendor::XESS.beside(&tempo);
        std::fs::create_dir_all(&xess).unwrap();
        std::fs::write(xess.join("libxess.dll"), "here").unwrap();
        std::fs::write(xess.join("libxess.dll.old"), "old").unwrap();
        let kept = ALL[1].work(&cache);
        for work in [&kept, &cache.join(WORK).join("streamline-1.0")] {
            std::fs::create_dir_all(work).unwrap();
            std::fs::write(work.join(ARCHIVE), "a part").unwrap();
        }
        clear_left(&tempo, &cache);
        assert!(!agility.exists());
        assert_eq!(names_in(&sdl), ["SDL3.dll"]);
        assert_eq!(std::fs::read(sdl.join("SDL3.dll")).unwrap(), b"old");
        assert_eq!(names_in(&xess), ["libxess.dll"]);
        assert_eq!(std::fs::read_dir(cache.join(WORK)).unwrap().count(), 1);
        assert_eq!(ALL[1].kept(&cache), 6);
    }

    /// Windows' own library stands for one newer than the version pinned, and older than another.
    #[test]
    fn files_newer_than_the_ones_pinned_are_the_player_s_own() {
        let windows = std::env::var_os("SystemRoot").unwrap();
        let library = Path::new(&windows).join(r"System32\kernel32.dll");
        assert!(file_version(&library).unwrap() > numbers("6.1"));
        assert_eq!(numbers("310.9.16"), [310, 9, 16, 0]);
        let dir = scratch("newer");
        std::fs::copy(&library, dir.join("SDL3.dll")).unwrap();
        let sdl = |version| Component {
            version,
            files: ALL[5].files,
            ..Component {
                label: "",
                version: "",
                about: "",
                licence: "",
                folder: vendor::SDL,
                source: Source::Files { bytes: 0 },
                files: &[],
                signed: false,
            }
        };
        assert_eq!(found(&sdl("3.4.22"), &dir), Found::Newer(vec!["SDL3.dll"]));
        let older = Found::Other {
            missing: vec![],
            changed: vec!["SDL3.dll"],
        };
        assert_eq!(found(&sdl("60000.0.0"), &dir), older);
        // Every version the table tells is read as one.
        for c in &ALL {
            for version in c.files.iter().filter_map(|f| c.version_of(f.name)) {
                assert!(version.split('.').count() == 3 && numbers(version)[0] > 0);
            }
        }
    }

    #[test]
    fn a_component_is_needed_by_a_choice_or_suits_the_computer_or_neither() {
        let by = |setup: Setup| ALL.each_ref().map(|c| setup.need(c));
        let (yes, no) = (Need::Recommended, Need::Optional);
        let rtx = Setup {
            card: of_the_card(0x10DE, "NVIDIA GeForce RTX 4070"),
            ..Default::default()
        };
        // The Agility SDK, Streamline, FidelityFX, XeSS, DirectStorage and SDL.
        assert_eq!(by(rtx), [yes, yes, no, no, no, no]);
        assert_eq!(rtx.recommended(), [0, 1]);
        let amd = Setup {
            card: of_the_card(0x1002, "AMD Radeon RX 9070"),
            playstation_pad: true,
            ..Default::default()
        };
        assert_eq!(by(amd), [yes, no, yes, no, no, yes]);
        let (dlss, fsr) = (Need::Chosen("DLSS"), Need::Chosen("FSR"));
        let chosen = |setup| Setup {
            upscaler: "dlss",
            generator: "auto",
            ..setup
        };
        assert_eq!(by(chosen(rtx)), [yes, dlss, no, no, no, no]);
        // A card without DLSS runs FSR for it.
        assert_eq!(by(chosen(amd)), [yes, no, fsr, no, no, yes]);
        // One not known yet: DLSS is what was chosen, and what auto would be is not known.
        assert_eq!(by(chosen(Setup::default())), [yes, dlss, no, no, no, no]);
        let both = Setup {
            upscaler: "xess",
            generator: "fsr",
            texture_packs: true,
            ..rtx
        };
        let xess = Need::Chosen("XeSS");
        assert_eq!(by(both)[..4], [yes, yes, fsr, xess]);
        assert!(matches!(by(both)[4], Need::Chosen(_)));
        assert_eq!(of_the_card(0x10DE, "NVIDIA GeForce GTX 1660"), amd.card);
        assert_eq!(of_the_card(0x1414, "Microsoft Basic Render Driver"), None);
        // A choice that waits comes before what suits, and that before the rest.
        assert!(dlss < yes && yes < no);
    }

    #[test]
    fn a_component_asks_for_a_hand_where_it_is_old_or_a_choice_waits() {
        let old = Found::Other {
            missing: vec![],
            changed: vec!["a.dll"],
        };
        let (chosen, own) = (Need::Chosen("DLSS"), Found::Newer(vec!["a.dll"]));
        for need in [chosen, Need::Recommended, Need::Optional] {
            assert!(asks(&old, need));
            assert!(!asks(&Found::Installed, need) && !asks(&own, need));
        }
        assert!(asks(&Found::Missing, chosen));
        assert!(!asks(&Found::Missing, Need::Recommended));
        assert!(!asks(&Found::Missing, Need::Optional));
    }

    #[test]
    fn what_runs_in_the_place_of_a_choice_is_what_the_run_would_pick() {
        let rtx = Setup {
            card: Some(vendor::STREAMLINE),
            ..Default::default()
        };
        let amd = Setup {
            card: Some(vendor::FSR),
            ..Default::default()
        };
        let of = |setup: Setup, there: &[Folder]| setup.in_its_place(|f| there.contains(&f));
        let both = [vendor::STREAMLINE, vendor::FSR];
        assert_eq!(of(rtx, &both), Some("DLSS"));
        assert_eq!(of(rtx, &[vendor::FSR]), Some("FSR"));
        assert_eq!(of(amd, &both), Some("FSR"));
        assert_eq!(of(amd, &[vendor::STREAMLINE]), None);
        assert_eq!(of(rtx, &[]), None);
    }

    /// The smallest archive of the table, from its own host: what a download is begun with is
    /// taken up over the network too. `cargo test -p tempo-launcher over_the_network -- --ignored`.
    #[test]
    #[ignore = "downloads 1 MB from GitHub"]
    fn a_part_is_taken_up_over_the_network() {
        let (tempo, cache) = (scratch("network"), scratch("network-cache"));
        let sdl = &ALL[5];
        for stop in [true, false] {
            let jobs = install(&[sdl], &tempo, &cache, || {});
            while jobs[0].running() {
                let done = jobs[0].progress.lock().unwrap().done;
                if stop && done > 0 {
                    jobs[0].cancel.store(true, Ordering::Relaxed);
                }
            }
            let kept = sdl.kept(&cache);
            println!("{:?}, {kept} bytes kept", jobs[0].outcome.get());
            assert_eq!(kept > 0, stop);
        }
        assert_eq!(found(sdl, &vendor::SDL.beside(&tempo)), Found::Installed);
    }

    /// The folder an older version's files are in, which has none of what a new one needs beside.
    #[test]
    fn a_component_is_whole_with_every_file_there_alone() {
        let dir = std::env::temp_dir().join(format!("tempo-launcher-whole-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let streamline = vendor::STREAMLINE.beside(&dir);
        std::fs::create_dir_all(&streamline).unwrap();
        let c = ALL.iter().find(|c| c.folder == vendor::STREAMLINE).unwrap();
        for f in c.files {
            assert!(!whole(vendor::STREAMLINE, &dir), "without {}", f.name);
            std::fs::write(streamline.join(f.name), b"").unwrap();
        }
        assert!(whole(vendor::STREAMLINE, &dir));
        assert!(!whole(vendor::XESS, &dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
