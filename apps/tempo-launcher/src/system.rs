//! This computer against what the layer needs, as `tempo check` answers
//! (run once, when the launcher opens): the card and its driver, the
//! Direct3D 12 runtime, the vendors' runtimes a run finds, the processor
//! and Windows. Asked again once a component is installed or removed.
//!
//! On an NVIDIA card, also the size the driver's profile for `tempo.exe`
//! gives its heap for shaders, which only a program run as administrator
//! can raise: [`set_shader_heap`] runs `tempo nv-profile` so, Windows
//! asking the user first.

use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use tempo_core::vendor::{self, Folder, Lack};
use tempo_game::settings::Here;
use tempo_game::settings::advice::Machine;
use tempo_theme::text::{tr, trf};

/// `tempo check`'s lines, by their keys.
pub struct System(BTreeMap<String, String>);

/// How a finding weighs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    /// A run cannot work.
    Blocks,
    /// A run works with less, or untested.
    Warns,
    /// Worth knowing.
    Notes,
}

impl System {
    pub fn parse(text: &str) -> System {
        System(
            text.lines()
                .filter_map(|l| l.split_once(' '))
                .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
                .collect(),
        )
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    /// The card's driver version, as Windows numbers it.
    pub fn driver(&self) -> Option<&str> {
        self.get("driver")
    }

    /// The card's own memory, in MiB.
    fn memory(&self) -> Option<u64> {
        self.get("memory")?.trim_end_matches(" MB").parse().ok()
    }

    /// The computer, for the options it speaks for (`tempo_game::settings::advice`), its picture
    /// `output` large.
    pub fn machine(&self, output: (u32, u32)) -> Machine {
        let vendor = self
            .get("vendor")
            .and_then(|v| u32::from_str_radix(v, 16).ok());
        let mut upscalers = vec!["dlss", "fsr", "xess"];
        upscalers.retain(|u| self.get(u) == Some("yes"));
        Machine {
            card: self.get("adapter").unwrap_or_default().to_owned(),
            vendor: vendor.unwrap_or(0),
            memory: self.memory().unwrap_or(0) << 20,
            fast_cores: self.get("cores").and_then(|n| n.parse().ok()).unwrap_or(0),
            windows_hdr: self.get("hdr") == Some("yes"),
            output,
            upscalers,
        }
    }

    fn nvidia(&self) -> bool {
        self.get("vendor") == Some("10DE")
    }

    /// Whether a run finds what the line `key` answers for; `None` where the check said nothing
    /// of it.
    fn has(&self, key: &str) -> Option<bool> {
        self.get(key).map(|answer| answer == "yes")
    }

    /// The card in one line: its name, memory and driver.
    pub fn card(&self) -> String {
        let mut line = self
            .get("adapter")
            .unwrap_or_else(|| tr("launcher.system.no_card_found"))
            .to_owned();
        if let Some(mb) = self.memory() {
            line.push_str(&format!(", {:.0} GB", mb as f64 / 1024.0));
        }
        if let Some(driver) = self.get("driver") {
            line.push_str(", ");
            line.push_str(&trf("launcher.system.driver", &[&driver]));
            if self.nvidia()
                && let Some(release) = nvidia_release(driver)
            {
                line.push_str(&format!(" ({release})"));
            }
        }
        line
    }

    /// The card is NVIDIA's and the driver's profile for `tempo.exe` leaves
    /// its heap for shaders too small (`tempo check`'s `shader-heap`).
    pub fn shader_heap_small(&self) -> bool {
        self.nvidia() && self.get("shader-heap").is_some_and(|v| v.starts_with("no"))
    }

    /// The processor in one line.
    pub fn processor(&self) -> String {
        trf(
            "launcher.system.threads",
            &[
                &self.get("processor").unwrap_or("?"),
                &self.get("threads").unwrap_or("?"),
            ],
        )
    }

    /// What stands in a run's way or changes it, worst first.
    pub fn findings(&self) -> Vec<(Weight, String)> {
        let mut out = Vec::new();
        match self.get("device") {
            Some("yes") => {
                if self.get("barriers") != Some("yes") {
                    out.push((
                        Weight::Blocks,
                        tr("launcher.system.the_cards_driver_has_no_direct3d").to_owned(),
                    ));
                }
                if self.get("mesh") != Some("yes") {
                    out.push((
                        Weight::Warns,
                        tr("launcher.system.no_mesh_shaders_at_shader_model").to_owned(),
                    ));
                }
            }
            Some(no) => out.push((
                Weight::Blocks,
                trf(
                    "launcher.system.no_direct3d_12_device_on_this",
                    &[&no.trim_start_matches("no: ")],
                ),
            )),
            None => {}
        }
        if self.get("vendor").is_some() && !self.nvidia() {
            out.push((
                Weight::Warns,
                tr("launcher.system.tempo_is_made_for_nvidia_cards").to_owned(),
            ));
        }
        if self.shader_heap_small() {
            let why = self
                .get("shader-heap")
                .and_then(|v| v.strip_prefix("no: "))
                .unwrap_or("too small");
            out.push((
                Weight::Warns,
                trf(
                    "launcher.system.nvidias_driver_gives_tempos_heap_for",
                    &[&why],
                ),
            ));
        }
        if let Some(build) = self.get("windows").and_then(|b| b.parse::<u32>().ok())
            && build < 22_000
        {
            out.push((
                Weight::Warns,
                trf("launcher.system.tempo_is_made_for_windows_11", &[&build]),
            ));
        }
        if let Some(missing) = self.get("software").filter(|s| *s != "none") {
            out.push((
                Weight::Notes,
                trf(
                    "launcher.system.this_processor_lacks_some_of_the",
                    &[&missing],
                ),
            ));
        }
        if let Some(runtime) = self.get("runtime")
            && !runtime.starts_with("Agility")
        {
            out.push((
                Weight::Notes,
                tr("launcher.system.windows_own_direct3d_12_runtime_is").to_owned(),
            ));
        }
        let lacks = |what| self.get(what).and_then(|v| v.strip_prefix("no: "));
        // Without DLSS there is no frame generation of its either, for the same reason.
        if let Some(why) = lacks("dlss") {
            out.push((
                Weight::Notes,
                trf("launcher.system.no_dlss_upscaling", &[&why]),
            ));
        } else if let Some(why) = lacks("dlss-fg") {
            out.push((
                Weight::Notes,
                trf("launcher.system.no_dlss_frame_generation", &[&why]),
            ));
        }
        out
    }
}

/// The folders of what [`here`] tells of.
pub const UPSCALERS: [Folder; 3] = [vendor::STREAMLINE, vendor::FSR, vendor::XESS];

/// What can run here of the upscalers and what goes with them, by the check's answers and by which
/// of [`UPSCALERS`] has all its files (`whole`). Before there is an answer, or where the check has
/// none, by the files alone.
pub fn here(system: Option<&System>, whole: [bool; 3]) -> Here {
    let [streamline, fsr, xess] = whole;
    let has = |key| system.and_then(|s| s.has(key));
    // (a run that finds it settles it, whatever is missing beside)
    let lack = |found: Option<bool>, whole| match (found, whole) {
        (Some(true), _) | (None, true) => None,
        (Some(false), true) => Some(Lack::Card),
        (_, false) => Some(Lack::Files),
    };
    let nvidia = system.is_some_and(System::nvidia);
    let another_makers = !nvidia && system.is_some_and(|s| s.get("vendor").is_some());
    let dlss = |key| match has(key) {
        // (no file would bring it to another maker's card)
        found if another_makers && found != Some(true) => Some(Lack::Card),
        found => lack(found, streamline),
    };
    Here {
        dlss: dlss("dlss"),
        ray_reconstruction: dlss("dlss-rr"),
        dlss_frames: dlss("dlss-fg"),
        fsr: lack(has("fsr"), fsr),
        fsr_frames: lack(has("fsr"), fsr),
        xess: lack(has("xess"), xess),
        // (made with the game's window: nothing answers for it before)
        xess_frames: lack(None, xess),
        nvidia,
    }
}

/// NVIDIA's release number of a driver Windows numbers `32.0.16.2147`:
/// the last digit of the third part and the fourth, as `621.47`.
fn nvidia_release(driver: &str) -> Option<String> {
    let parts: Vec<u32> = driver
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let [_, _, c, d] = parts[..] else { return None };
    let n = (c % 10) * 10_000 + d;
    Some(format!("{}.{:02}", n / 100, n % 100))
}

/// Runs `tempo check` on a thread; its answer, or why there is none.
pub fn check(tempo: &Path, ctx: &eframe::egui::Context) -> Arc<OnceLock<Result<System, String>>> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = Arc::new(OnceLock::new());
    let (tempo, answer, ctx) = (tempo.to_owned(), out.clone(), ctx.clone());
    std::thread::spawn(move || {
        let ran = std::process::Command::new(&tempo)
            .arg("check")
            .env("NO_COLOR", "1")
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let found = match ran {
            Ok(o) if o.status.success() => Ok(System::parse(&String::from_utf8_lossy(&o.stdout))),
            Ok(o) => Err(format!("tempo check ended with {}", o.status)),
            Err(e) => Err(format!("{}: {e}", tempo.display())),
        };
        let _ = answer.set(found);
        ctx.request_repaint();
    });
    out
}

/// Runs `tempo nv-profile` as administrator on a thread (Windows asks the
/// user first): `Ok` once it has set the shader heap, else why not.
pub fn set_shader_heap(
    tempo: &Path,
    ctx: &eframe::egui::Context,
) -> Arc<OnceLock<Result<(), String>>> {
    let out = Arc::new(OnceLock::new());
    let (tempo, answer, ctx) = (tempo.to_owned(), out.clone(), ctx.clone());
    std::thread::spawn(move || {
        let _ = answer.set(run_as_administrator(&tempo, "nv-profile"));
        ctx.request_repaint();
    });
    out
}

/// Runs `program` with `arguments` as administrator, hidden, and waits for
/// it: `ShellExecuteExW` with the verb `runas`, which has Windows ask the
/// user (User Account Control).
fn run_as_administrator(program: &Path, arguments: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, INFINITE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
    let (file, parameters, verb) = (
        wide(program.as_os_str()),
        wide(arguments.as_ref()),
        wide("runas".as_ref()),
    );
    // SAFETY: a plain structure, zero where unused.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = parameters.as_ptr();
    info.nShow = SW_HIDE;
    // SAFETY: the structure, its strings alive until the call returns.
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        // SAFETY: no arguments.
        return Err(match unsafe { GetLastError() } {
            ERROR_CANCELLED => {
                tr("launcher.system.windows_administrator_prompt_was_declined").to_owned()
            }
            e => trf(
                "launcher.system.could_not_be_started_as_administrator",
                &[&program.display(), &e],
            ),
        });
    }
    let mut code = 0u32;
    // SAFETY: the process handle the call returned, closed once here.
    unsafe {
        WaitForSingleObject(info.hProcess, INFINITE);
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
    }
    match code {
        0 => Ok(()),
        c => Err(trf(
            "launcher.system.tempo_ended_with_run_it_from",
            &[&arguments, &c],
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "adapter        NVIDIA GeForce RTX 4090
vendor         10DE
memory         24138 MB
driver         32.0.16.2147
runtime        Agility SDK 620 (D3D12\\D3D12Core.dll)
device         yes
barriers       yes
mesh           yes
dlss           yes
dlss-rr        yes
dlss-fg        yes
fsr            no: no FidelityFX loader at x
shader-heap    yes: 1024 MiB
windows        26300
processor      AMD Ryzen 7 9800X3D 8-Core Processor
threads        16
cores          8
hdr            no
software       none
";

    #[test]
    fn the_computer_is_read_for_what_it_speaks_for() {
        let machine = System::parse(GOOD).machine((2560, 1440));
        let expected = Machine {
            card: "NVIDIA GeForce RTX 4090".to_owned(),
            vendor: 0x10DE,
            memory: 24138 << 20,
            fast_cores: 8,
            windows_hdr: false,
            output: (2560, 1440),
            upscalers: vec!["dlss"],
        };
        assert_eq!(machine, expected);
        // (an older `tempo check` says less: what it leaves out is not known)
        assert_eq!(System::parse("").machine((0, 0)), Machine::default());
    }

    #[test]
    fn a_computer_with_all_the_layer_needs_has_no_findings() {
        let s = System::parse(GOOD);
        assert!(s.findings().is_empty());
        assert_eq!(
            s.card(),
            "NVIDIA GeForce RTX 4090, 24 GB, driver 32.0.16.2147 (621.47)"
        );
        assert_eq!(
            s.processor(),
            "AMD Ryzen 7 9800X3D 8-Core Processor, 16 threads"
        );
    }

    #[test]
    fn what_is_missing_is_found_worst_first() {
        let text = GOOD
            .replace("barriers       yes", "barriers       no")
            .replace("software       none", "software       clzero rdpru")
            .replace("vendor         10DE", "vendor         1002");
        let weights: Vec<Weight> = System::parse(&text)
            .findings()
            .iter()
            .map(|f| f.0)
            .collect();
        assert_eq!(weights, [Weight::Blocks, Weight::Warns, Weight::Notes]);
    }

    #[test]
    fn a_shader_heap_at_the_driver_s_size_is_found_on_nvidia_only() {
        let small = GOOD.replace(
            "shader-heap    yes: 1024 MiB",
            "shader-heap    no: the driver's own size",
        );
        let s = System::parse(&small);
        assert!(s.shader_heap_small());
        let findings = s.findings();
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].0, Weight::Warns);
        assert!(findings[0].1.contains("the driver's own size"));
        let other = small.replace("vendor         10DE", "vendor         1002");
        assert!(!System::parse(&other).shader_heap_small());
    }

    #[test]
    fn what_cannot_run_here_lacks_its_files_or_its_card() {
        const WHOLE: [bool; 3] = [true; 3];
        let (files, card) = (Some(Lack::Files), Some(Lack::Card));
        // Before the check has answered, the files alone say.
        assert_eq!(here(None, WHOLE), Here::default());
        let bare = here(None, [false, true, false]);
        assert_eq!((bare.dlss, bare.ray_reconstruction), (files, files));
        assert_eq!(
            (bare.fsr, bare.xess, bare.xess_frames),
            (None, files, files)
        );
        // The folder an older version filled: what a run finds in it stays.
        let old = GOOD.replace("dlss           yes", "dlss           no: no sl.dlss.dll");
        let old = here(Some(&System::parse(&old)), [false, true, true]);
        assert_eq!((old.dlss, old.dlss_frames, old.nvidia), (files, None, true));
        // (that check found no FidelityFX with the files there)
        assert_eq!((old.fsr, old.fsr_frames), (card, card));
        // Its files are all there and a driver has no Ray Reconstruction.
        let driver = GOOD.replace("dlss-rr        yes", "dlss-rr        no: not on it");
        let driver = here(Some(&System::parse(&driver)), WHOLE);
        assert_eq!((driver.dlss, driver.ray_reconstruction), (None, card));
        // No file brings DLSS to another maker's card.
        let radeon = "vendor 1002\ndlss no: the host card is AMD's\nfsr yes\n";
        let radeon = here(Some(&System::parse(radeon)), [false, true, false]);
        assert_eq!((radeon.dlss, radeon.dlss_frames), (card, card));
        assert_eq!(
            (radeon.fsr, radeon.xess, radeon.nvidia),
            (None, files, false)
        );
    }

    #[test]
    fn nvidia_s_release_is_read_from_windows_numbering() {
        assert_eq!(nvidia_release("32.0.15.6094").as_deref(), Some("560.94"));
        assert_eq!(nvidia_release("31.0.15.3623").as_deref(), Some("536.23"));
        assert_eq!(nvidia_release("bad"), None);
    }
}
