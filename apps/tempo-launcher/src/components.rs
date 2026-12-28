//! The vendors' runtimes and libraries the layer loads and does not ship
//! ([`tempo_core::vendor`]): what each is, where it comes from, and its
//! install. Nothing is fetched until the player asks; each file is
//! checked against the SHA-256 pinned here and, where its maker signs it,
//! against its Authenticode signature before it is put beside `tempo.exe`.
//!
//! The hashes were measured on the vendors' own downloads (2026-12-08;
//! XeSS and SDL3 2026-12-15); the archives from GitHub releases (Streamline,
//! XeSS, SDL3) match the digests GitHub publishes for them.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use sha2::{Digest, Sha256};
use tempo_core::vendor::{self, Folder};
use tempo_theme::text::{key, tr, trf};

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
        let rest = url.split_once("://").map_or(url, |(_, r)| r);
        rest.split('/').next().unwrap_or(rest)
    }
}

pub const ALL: [Component; 6] = [
    Component {
        label: "DirectX 12 Agility SDK",
        version: "1.621.0",
        about: key("launcher.components.microsofts_direct3d_12_runtime_newer_than"),
        licence: "https://www.nuget.org/packages/Microsoft.Direct3D.D3D12/1.621.0/License",
        folder: vendor::AGILITY,
        source: Source::Archive {
            url: "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/1.621.0/microsoft.direct3d.d3d12.1.621.0.nupkg",
            sha256: "560fb6b1904812529fb505a71840674ec1f34bbe48fba47729170370cdaf0141",
            bytes: 35_577_910,
        },
        files: &[
            File {
                name: "D3D12Core.dll",
                from: "build/native/bin/x64/D3D12Core.dll",
                sha256: "156098a8827828f378fc62d1a148b44cd062429e7dec14f109540f7b5b2048df",
            },
            File {
                name: "d3d12SDKLayers.dll",
                from: "build/native/bin/x64/d3d12SDKLayers.dll",
                sha256: "c88965578df1e99c12beb178c77aee0c0359c85f0f50e506cb08afe12ec10cdd",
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
    if missing.len() == c.files.len() {
        Found::Missing
    } else if missing.is_empty() && changed.is_empty() {
        Found::Installed
    } else {
        Found::Other { missing, changed }
    }
}

/// Whether every file of the component kept in `folder` is there for the `tempo.exe` in `tempo_dir`,
/// whatever its version: without one of them the runtime does without the whole.
pub fn whole(folder: vendor::Folder, tempo_dir: &Path) -> bool {
    let named = folder.variable.and_then(std::env::var_os);
    let dir = match named.filter(|v| !v.is_empty()) {
        Some(named) => named.into(),
        None => folder.beside(tempo_dir),
    };
    let mut kept = ALL.iter().filter(|c| c.folder == folder);
    kept.all(|c| c.files.iter().all(|f| dir.join(f.name).is_file()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            return Ok(hex(&hasher.finalize()));
        }
        hasher.update(&buffer[..n]);
    }
}

/// The outcome of an install the player cancelled.
pub const CANCELLED: &str = key("launcher.components.cancelled");

/// An install's progress, shared with the page.
#[derive(Default)]
pub struct Progress {
    /// Bytes downloaded, of how many.
    pub done: u64,
    pub total: u64,
    /// What it is doing, in words.
    pub step: String,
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
}

/// Installs `c` into `dir` on a thread: downloads, checks each file's hash
/// and signature in a folder of its own, then moves them in.
pub fn install(
    c: &'static Component,
    dir: PathBuf,
    repaint: impl Fn() + Send + 'static,
) -> Arc<Install> {
    let job = Arc::new(Install::new(c.download_bytes()));
    let out = job.clone();
    std::thread::spawn(move || {
        let staging = dir.join(".download");
        let result = run(c, &dir, &staging, &out, &repaint);
        let _ = std::fs::remove_dir_all(&staging);
        // A folder the install made and left empty goes too.
        let _ = std::fs::remove_dir(&dir);
        let _ = out.outcome.set(result);
        repaint();
    });
    job
}

fn run(
    c: &Component,
    dir: &Path,
    staging: &Path,
    job: &Install,
    repaint: &dyn Fn(),
) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(staging);
    std::fs::create_dir_all(staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    let agent = agent();
    match c.source {
        Source::Archive { url, sha256, .. } => {
            let archive = staging.join("archive");
            download(&agent, url, &archive, sha256, job, repaint)?;
            step(job, tr("common.unpacking"), repaint);
            unpack(&archive, c.files, staging)?;
        }
        Source::Files { .. } => {
            for f in c.files {
                download(
                    &agent,
                    f.from,
                    &staging.join(f.name),
                    f.sha256,
                    job,
                    repaint,
                )?;
            }
        }
    }
    if c.signed {
        step(
            job,
            tr("launcher.components.checking_the_signatures"),
            repaint,
        );
        for f in c.files {
            tempo_core::signature::verify(&staging.join(f.name))?;
        }
    }
    for f in c.files {
        let to = dir.join(f.name);
        std::fs::rename(staging.join(f.name), &to).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    Ok(())
}

pub fn step(job: &Install, what: &str, repaint: &dyn Fn()) {
    job.progress.lock().unwrap().step = what.to_owned();
    repaint();
}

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
        .build()
        .into()
}

/// Downloads `url` to `to`, refusing it unless its SHA-256 is `sha256`.
pub fn download(
    agent: &ureq::Agent,
    url: &str,
    to: &Path,
    sha256: &str,
    job: &Install,
    repaint: &dyn Fn(),
) -> Result<(), String> {
    let name = url.rsplit('/').next().unwrap_or(url);
    step(
        job,
        &trf("launcher.components.downloading", &[&name]),
        repaint,
    );
    let response = agent.get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let mut body = response.into_body().into_reader();
    let mut file = std::fs::File::create(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut last = std::time::Instant::now();
    loop {
        if job.cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.to_owned());
        }
        let n = body.read(&mut buffer).map_err(|e| format!("{url}: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        file.write_all(&buffer[..n])
            .map_err(|e| format!("{}: {e}", to.display()))?;
        job.progress.lock().unwrap().done += n as u64;
        if last.elapsed().as_millis() >= 100 {
            last = std::time::Instant::now();
            repaint();
        }
    }
    let got = hex(&hasher.finalize());
    if got != sha256 {
        return Err(format!(
            "{name} is not the file expected (SHA-256 {got}, not {sha256})"
        ));
    }
    Ok(())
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
