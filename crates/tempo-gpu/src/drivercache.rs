//! The graphics driver's shader cache files, mapped into the process, kept
//! out of its working set.
//!
//! NVIDIA's driver maps its disk cache of compiled shaders
//! (`%LOCALAPPDATA%\NVIDIA\DXCache\*.nvph`) whole into the process, and the
//! pages it has read stay in the process's working set: in one run at 1440p,
//! views of 8 and 2 GB with 6.9 GB of them in memory, of a working set of
//! 17.5 GB, while the PC had under 1 GB available and paged the layer's own
//! memory out (hundreds of reads from disk a second). They are pages of a
//! file, shared, so a task manager's private column never shows them.
//!
//! The driver reads its whole cache file in at the start (5 of the 8 GB in
//! the first two minutes, stale entries of earlier shader builds included)
//! and afterwards only the entries of the pipelines it makes. So each view
//! is taken out of the working set once, at the first look that finds it,
//! and never again: what the start-up read and nothing used since leaves,
//! and every page the driver reads after that stays where it is. A thread of
//! its own looks [`LOOKS`] times, [`every`] seconds apart (the driver maps
//! one of its files only once loading is under way), then ends.
//! `VirtualUnlock` on memory that is not locked takes the pages out. They are
//! clean pages of a file, never in the page file: they go to the standby
//! list, still in memory and counted as available, and one read again is a
//! soft fault (or a read of the cache file, if the system has reused it).
//! Pieces of [`PIECE`] bytes with a pause between keep page faults of other
//! threads from waiting on the working set's lock for long.
//!
//! `TEMPO_DRIVER_CACHE_TRIM`: seconds between looks; `1` for larp-dilih's
//! [`DEFAULT_EVERY`]; unset or 0 for none (bandaid: off by default).
//! bandaid: from larp-dilih 1.1 (`crates/larp-gpu/src/drivercache.rs`, its own work, GPL-3.0-or-later).
//!
//! The driver maps the large view at the first pipeline it compiles, not at
//! the first it makes: a start whose pipelines all come back from their
//! stored blobs leaves it unmapped, and the first pipeline of the world with
//! no blob then waits while the driver maps it
//! (docs/notes/host-driver-cache.md). So before its looks the thread has the
//! driver compile one pipeline of ours that no cache holds ([`compile_probe`]),
//! once the start's pipelines are made ([`startup_made`]): the map is paid on
//! this thread while the title loads, and the first look finds the view.
//! A cache the driver has just made anew is a file of 64 KB, and the probe
//! then takes milliseconds.
//! `TEMPO_DRIVER_CACHE_PROBE=0` leaves the probe out.
//! The probe: vodka v0.7.6 (`crates/larp-gpu/src/drivercache.rs`,
//! `compile_probe`, `needs_probe` and `warm_at_startup`, GPL-3.0-or-later),
//! run here on the trimming thread instead of holding the title.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const DEFAULT_EVERY: u64 = 60;
/// Looks for views not yet taken out, then the thread ends.
const LOOKS: u32 = 5;
const PIECE: usize = 64 << 20;

/// Seconds between looks, 0 for none.
fn every() -> u64 {
    match std::env::var("TEMPO_DRIVER_CACHE_TRIM")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
    {
        Some(1) => DEFAULT_EVERY,
        Some(n) => n,
        None => 0,
    }
}

/// Whether the probe runs (`TEMPO_DRIVER_CACHE_PROBE=0` leaves it out).
fn probes() -> bool {
    std::env::var("TEMPO_DRIVER_CACHE_PROBE").map_or(true, |v| v.trim() != "0")
}

/// Whether the start's pipelines are made ([`startup_made`]).
static STARTUP_MADE: AtomicBool = AtomicBool::new(false);

/// How long the probe waits for [`startup_made`]: a start that compiles for
/// longer has had the driver map its cache already.
const STARTUP_WAIT: Duration = Duration::from_secs(120);

/// The start's pipelines are made (`pipeline::make`: the title gets its
/// input, or its render phases are built): the probe may run beside nothing.
pub(crate) fn startup_made() {
    STARTUP_MADE.store(true, Ordering::Relaxed);
}

/// Whether the driver has yet to map its cache: none of its views is a
/// gigabyte or more (the small ones are mapped from the first pipeline on).
fn needs_probe(views: &[(usize, usize)]) -> bool {
    !views.iter().any(|v| v.1 >= 1 << 30)
}

/// Has the driver compile a compute pipeline of ours that is never
/// dispatched. The number it stores changes with every start, so no cache
/// holds it, and it survives the compiler since the program writes it out.
fn compile_probe() -> windows::core::Result<()> {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_COMPUTE_PIPELINE_STATE_DESC, D3D12_ROOT_PARAMETER_TYPE_UAV, D3D12_SHADER_BYTECODE,
        ID3D12PipelineState,
    };
    use windows::core::s;
    let device = &crate::host::host()
        .ok_or_else(windows::core::Error::empty)?
        .device;
    let number = std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_millis() as u32;
    let source = format!(
        "RWByteAddressBuffer u : register(u0); [numthreads(1, 1, 1)] void main() {{ u.Store(0, {number}u); }}"
    );
    let code = crate::host::compile(&source, s!("main"), s!("cs_5_1"))?;
    let params = [crate::host::root_param_descriptor(
        D3D12_ROOT_PARAMETER_TYPE_UAV,
        0,
    )];
    let root = crate::host::root_signature_from_params(device, &params)?;
    // SAFETY: the description points at the live code and root signature through the call.
    let made: ID3D12PipelineState = unsafe {
        device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: code.as_ptr().cast(),
                BytecodeLength: code.len(),
            },
            ..Default::default()
        })
    }?;
    drop(made);
    Ok(())
}

/// Has the driver map its cache on this thread, if it has not yet: waits
/// for the start's pipelines, then compiles the probe and says what it found.
fn warm() {
    let waited = Instant::now();
    while !STARTUP_MADE.load(Ordering::Relaxed) && waited.elapsed() < STARTUP_WAIT {
        std::thread::sleep(Duration::from_millis(250));
    }
    let sizes = |views: &[(usize, usize, String)]| -> Vec<(usize, usize)> {
        views.iter().map(|v| (v.0, v.1)).collect()
    };
    let before = find_named();
    if !needs_probe(&sizes(&before)) {
        tracing::info!(
            "driver shader cache: mapped already ({}), no probe",
            listing(&before)
        );
        return;
    }
    let started = Instant::now();
    let made = compile_probe();
    let ms = started.elapsed().as_millis();
    let after = find_named();
    tracing::info!(
        "driver shader cache: a probe pipeline compiled in {ms} ms ({}); views before: {}; after: {}{} (TEMPO_DRIVER_CACHE_PROBE)",
        match &made {
            Ok(()) => "made".to_string(),
            Err(e) => format!("not made: {e}"),
        },
        listing(&before),
        listing(&after),
        if needs_probe(&sizes(&after)) {
            "; none of a gigabyte (the cache's files are small, or the driver has not mapped them)"
        } else {
            ""
        },
    );
}

/// Whether a mapped file is the driver's shader cache, by its path as the
/// system gives it (`\Device\HarddiskVolume3\Users\...\NVIDIA\DXCache\x.nvph`).
fn is_driver_cache(path: &str) -> bool {
    path.to_ascii_lowercase().contains("\\nvidia\\dxcache\\")
}

/// Starts the thread once (the frame line's second calls this).
pub(crate) fn second() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let every = every();
        if every == 0 {
            return;
        }
        tracing::info!("driver shader cache: its views taken out of the working set, looks {every} s apart (TEMPO_DRIVER_CACHE_TRIM)");
        let _ = std::thread::Builder::new()
            .name("tempo driver cache trim".into())
            .spawn(move || run(every));
    });
}

fn run(every: u64) {
    let mut done = Vec::new();
    if probes() {
        warm();
    }
    for _ in 0..LOOKS {
        std::thread::sleep(Duration::from_secs(every));
        let named = find_named();
        let views = fresh(named.iter().map(|v| (v.0, v.1)).collect(), &done);
        if views.is_empty() {
            continue;
        }
        let before = working_set();
        for &(base, len) in &views {
            take_out(base, len, Duration::from_millis(2));
        }
        let after = working_set();
        done.extend(views.iter().map(|v| v.0));
        let mb = |b: u64| b >> 20;
        tracing::info!(
            "driver shader cache: {} views of {} MB taken out of the working set once; the working set {} -> {} MB; mapped now: {}",
            views.len(),
            mb(views.iter().map(|v| v.1 as u64).sum()),
            mb(before),
            mb(after),
            listing(&named),
        );
    }
}

/// The views of `found` whose base is not among those taken out already.
fn fresh(found: Vec<(usize, usize)>, done: &[usize]) -> Vec<(usize, usize)> {
    found.into_iter().filter(|v| !done.contains(&v.0)).collect()
}

/// The views as a log line names them: each one's file and megabytes.
fn listing(views: &[(usize, usize, String)]) -> String {
    let each: Vec<String> = views
        .iter()
        .map(|v| format!("{} of {} MB", v.2, v.1 >> 20))
        .collect();
    if each.is_empty() {
        "none".to_string()
    } else {
        each.join(", ")
    }
}

/// The views of the driver's shader cache in the process: base, length and
/// file name (the path's last part).
fn find_named() -> Vec<(usize, usize, String)> {
    use windows_sys::Win32::System::Memory::{MEM_MAPPED, MEMORY_BASIC_INFORMATION, VirtualQuery};
    use windows_sys::Win32::System::ProcessStatus::K32GetMappedFileNameW;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut views = Vec::new();
    let mut at = 0usize;
    let mut name = [0u16; 1024];
    loop {
        // SAFETY: plain data filled in by the query.
        let mut m: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out pointer of the right size.
        if unsafe { VirtualQuery(at as *const _, &mut m, size_of_val(&m)) } == 0 {
            break;
        }
        let base = m.BaseAddress as usize;
        // One entry per view: its first region (a view's regions share its allocation base).
        if m.Type == MEM_MAPPED && m.AllocationBase as usize == base {
            // SAFETY: our own process; `name` holds that many characters.
            let n = unsafe {
                K32GetMappedFileNameW(
                    GetCurrentProcess(),
                    base as *const _,
                    name.as_mut_ptr(),
                    name.len() as u32,
                )
            };
            let path = String::from_utf16_lossy(&name[..n as usize]);
            if n > 0 && is_driver_cache(&path) {
                let file = path.rsplit('\\').next().unwrap_or_default().to_string();
                views.push((base, view_len(base), file));
            }
        }
        match base.checked_add(m.RegionSize) {
            Some(next) if next > at => at = next,
            _ => break,
        }
    }
    views
}

/// The length of the view at `base`: its regions while they share it as
/// their allocation base.
fn view_len(base: usize) -> usize {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    let mut at = base;
    loop {
        // SAFETY: plain data filled in by the query.
        let mut m: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a valid out pointer of the right size.
        if unsafe { VirtualQuery(at as *const _, &mut m, size_of_val(&m)) } == 0
            || m.AllocationBase as usize != base
        {
            return at - base;
        }
        at = m.BaseAddress as usize + m.RegionSize;
    }
}

/// Takes `[base, base + len)` out of the working set, [`PIECE`] bytes at a
/// time with `pause` between.
fn take_out(base: usize, len: usize, pause: Duration) {
    use windows_sys::Win32::System::Memory::VirtualUnlock;
    let mut at = base;
    while at < base + len {
        let n = PIECE.min(base + len - at);
        // SAFETY: a view of the process's own; on memory that is not locked the call
        // fails with ERROR_NOT_LOCKED and has taken the pages out of the working set.
        unsafe { VirtualUnlock(at as *const _, n) };
        at += n;
        std::thread::sleep(pause);
    }
}

/// The process's working set in bytes.
fn working_set() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: our own process and a sized structure.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    c.WorkingSetSize as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_is_taken_out_once() {
        let found = vec![(0x1000_0000, 8 << 30), (0x9000_0000, 2 << 30)];
        assert_eq!(fresh(found.clone(), &[]), found);
        assert_eq!(
            fresh(found.clone(), &[0x1000_0000]),
            vec![(0x9000_0000, 2 << 30)]
        );
        assert!(fresh(found, &[0x1000_0000, 0x9000_0000]).is_empty());
    }

    #[test]
    fn a_probe_is_needed_until_a_view_of_a_gigabyte_is_mapped() {
        assert!(needs_probe(&[]));
        assert!(needs_probe(&[(0x1000, 16 << 20)]));
        assert!(needs_probe(&[
            (0x1000, 16 << 20),
            (0x9000_0000, (1 << 30) - 4096)
        ]));
        assert!(!needs_probe(&[(0x1000, 16 << 20), (0x9000_0000, 1 << 30)]));
        assert!(!needs_probe(&[(0x9000_0000, 16 << 30)]));
    }

    #[test]
    fn names_the_driver_cache() {
        assert!(is_driver_cache(
            r"\Device\HarddiskVolume3\Users\x\AppData\Local\NVIDIA\DXCache\408da91c99a368bd.nvph"
        ));
        assert!(is_driver_cache(
            r"\Device\HarddiskVolume3\Users\x\AppData\Local\NVIDIA\DxCache\0002a91c.nvph"
        ));
        assert!(!is_driver_cache(
            r"\Device\HarddiskVolume3\Users\x\AppData\Local\D3DSCache\31ef\a.dxcache-shm"
        ));
        assert!(!is_driver_cache(
            r"\Device\HarddiskVolume3\Windows\System32\locale.nls"
        ));
    }

    /// A touched view of a section is in the working set, and out of it
    /// after `take_out`; its bytes stay readable.
    #[test]
    fn takes_a_view_out_of_the_working_set() {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Memory::{
            CreateFileMappingW, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
            PAGE_READWRITE, UnmapViewOfFile,
        };
        use windows_sys::Win32::System::ProcessStatus::K32QueryWorkingSetEx;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        const LEN: usize = 8 << 20;
        let resident = |base: usize| {
            let mut q: Vec<[usize; 2]> = (0..LEN / 4096).map(|i| [base + i * 4096, 0]).collect();
            // SAFETY: our own process; `q` holds that many entries of two words.
            assert!(
                unsafe {
                    K32QueryWorkingSetEx(
                        GetCurrentProcess(),
                        q.as_mut_ptr().cast(),
                        (q.len() * 16) as u32,
                    )
                } != 0
            );
            q.iter().filter(|e| e[1] & 1 != 0).count()
        };
        // SAFETY: a section of ours, mapped, written, read and unmapped here.
        unsafe {
            let section = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                LEN as u32,
                std::ptr::null(),
            );
            assert!(!section.is_null());
            let view = MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, LEN).Value as *mut u8;
            assert!(!view.is_null());
            for i in (0..LEN).step_by(4096) {
                view.add(i).write(i as u8 | 1);
            }
            let base = view as usize;
            assert_eq!(resident(base), LEN / 4096);
            assert_eq!(view_len(base), LEN);
            take_out(base, LEN, Duration::ZERO);
            assert!(
                resident(base) < LEN / 4096 / 8,
                "{} pages still in the working set",
                resident(base)
            );
            assert!(
                (0..LEN)
                    .step_by(4096)
                    .all(|i| view.add(i).read() == i as u8 | 1)
            );
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.cast() });
            CloseHandle(section);
        }
    }
}
