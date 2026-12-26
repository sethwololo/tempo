//! `tempo check`: this computer against what the layer needs, one
//! `<key> <value>` line each, which the launcher reads. Asked in this
//! program, after its choice of the Direct3D 12 runtime (`agility`), so the
//! answers are the ones a run gets.
//!
//! - The card: the default adapter (the one a run's device is made on),
//!   its driver, and whether a device there has what the layer requires
//!   (`tempo_gpu::check`); then, on the device a run makes, the vendors'
//!   runtimes it finds: DLSS, Streamline, FidelityFX and, on an Intel
//!   card, XeSS. On an NVIDIA card, whether this program's driver profile gives the shader heap its
//!   larger size (`tempo_gpu::nvprofile`, `shader-heap`).
//! - Whether Windows has HDR on for a display.
//! - The processor: its fast cores, and the instructions of the console's processor that it
//!   lacks, which a run then does in software, more slowly
//!   (`tempo_loader` `console_insn`).
//! - Windows: its build number.

use anyhow::Result;

pub fn run() -> Result<()> {
    let host = tempo_gpu::check::host();
    if let Some(a) = &host.adapter {
        println!("adapter        {}", a.name);
        println!("vendor         {:04X}", a.vendor);
        println!("memory         {} MB", a.memory >> 20);
        if let Some([a, b, c, d]) = a.driver {
            println!("driver         {a}.{b}.{c}.{d}");
        }
    }
    println!("runtime        {}", crate::agility::chosen_runtime());
    let yes = |b: bool| if b { "yes" } else { "no" };
    match &host.device {
        Ok(()) => println!("device         yes"),
        Err(why) => println!("device         no: {why}"),
    }
    println!("barriers       {}", yes(host.enhanced_barriers));
    println!("mesh           {}", yes(host.mesh_shaders));
    if host.device.is_ok() {
        upscalers(host.adapter.as_ref().is_some_and(|a| a.vendor == 0x8086));
    }
    if host.adapter.as_ref().is_some_and(|a| a.vendor == 0x10DE) {
        shader_heap();
    }
    println!("hdr            {}", yes(tempo_gpu::hdr::windows_hdr()));
    println!("windows        {}", windows_build());
    println!("processor      {}", brand());
    println!(
        "threads        {}",
        std::thread::available_parallelism().map_or(0, |n| n.get())
    );
    println!(
        "cores          {}",
        tempo_gpu::cpus::Topology::detect().fast_cores
    );
    let missing = missing_instructions();
    println!(
        "software       {}",
        if missing.is_empty() {
            "none".to_owned()
        } else {
            missing.join(" ")
        }
    );
    Ok(())
}

/// The vendors' runtimes as a run finds them (`tempo_core::vendor`), on the
/// host device a run makes: DLSS upscaling, Streamline's frame generation
/// (set up with the device), AMD's FidelityFX and, on an `intel` card,
/// Intel's XeSS (asking loads it, which another card has no use for).
fn upscalers(intel: bool) {
    use tempo_gpu::upscale::Upscaler;
    let answer = |found: Result<String, String>| match found {
        Ok(_) => "yes".to_owned(),
        Err(why) => format!("no: {why}"),
    };
    println!("dlss           {}", answer(Upscaler::Dlss.prepare()));
    // Not asked for, Streamline is off, not missing: DLSS frame generation
    // is the layer's own through NGX (`tempo_gpu::dlssfg`).
    let streamline = match tempo_gpu::streamline::status() {
        _ if tempo_gpu::streamline::active() => "yes".to_owned(),
        _ if !tempo_gpu::streamline::asked() => {
            "off: DLSS frame generation is tempo's own, through NGX".to_owned()
        }
        Some(why) => answer(Err(why)),
        None => answer(Err("no host device".to_owned())),
    };
    println!("streamline     {streamline}");
    println!("fsr            {}", answer(Upscaler::Fsr.prepare()));
    if intel {
        println!("xess           {}", answer(Upscaler::Xess.prepare()));
    }
}

/// The size this program's NVIDIA driver profile gives the shader heap:
/// `yes` with it large enough, else `no` and why (the size is the
/// driver's own, or the profile cannot be read).
fn shader_heap() {
    use tempo_gpu::nvprofile::{large_enough, read};
    let line = match read() {
        Ok(v) if large_enough(v) => format!("yes: {} MiB", v >> 20),
        Ok(0) => "no: the driver's own size".to_owned(),
        Ok(v) => format!("no: {} MiB", v >> 20),
        Err(why) => format!("no: {why}"),
    };
    println!("shader-heap    {line}");
}

/// The instructions of the console's processor the title uses that this
/// one lacks (`tempo_loader` `console_insn` does them in software), by
/// their CPUID bits: AMD64 Architecture Programmer's Manual, volume 3,
/// appendix E, and Intel's Software Developer's Manual, volume 2, CPUID.
fn missing_instructions() -> Vec<&'static str> {
    use std::arch::x86_64::__cpuid_count;
    // A leaf past the highest one the processor has is not asked.
    let (highest, highest_ext) = (__cpuid_count(0, 0).eax, __cpuid_count(0x8000_0000, 0).eax);
    let leaf = |leaf: u32| {
        let top = if leaf >= 0x8000_0000 {
            highest_ext
        } else {
            highest
        };
        (leaf <= top).then(|| __cpuid_count(leaf, 0))
    };
    let (ext1, ext8, std7) = (leaf(0x8000_0001), leaf(0x8000_0008), leaf(7));
    let bit = |reg: Option<u32>, n: u32| reg.is_some_and(|r| r & (1 << n) != 0);
    [
        ("sse4a", bit(ext1.map(|r| r.ecx), 6)),
        ("monitorx", bit(ext1.map(|r| r.ecx), 29)),
        ("clzero", bit(ext8.map(|r| r.ebx), 0)),
        ("rdpru", bit(ext8.map(|r| r.ebx), 4)),
        ("clwb", bit(std7.map(|r| r.ebx), 24)),
        ("rdpid", bit(std7.map(|r| r.ecx), 22)),
    ]
    .into_iter()
    .filter(|(_, has)| !has)
    .map(|(name, _)| name)
    .collect()
}

/// The processor's name, from CPUID's brand string (leaves 0x80000002 to
/// 0x80000004).
pub fn brand() -> String {
    use std::arch::x86_64::__cpuid_count;
    // The brand leaves are asked only if the processor has them.
    if __cpuid_count(0x8000_0000, 0).eax < 0x8000_0004 {
        return "unknown".to_owned();
    }
    let bytes: Vec<u8> = (0x8000_0002..=0x8000_0004)
        .flat_map(|leaf| {
            let r = __cpuid_count(leaf, 0);
            [r.eax, r.ebx, r.ecx, r.edx]
                .into_iter()
                .flat_map(u32::to_le_bytes)
        })
        .collect();
    String::from_utf8_lossy(&bytes)
        .trim_matches(['\0', ' '])
        .to_owned()
}

/// Windows' build number (22000 and up is Windows 11).
pub fn windows_build() -> u32 {
    use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    // SAFETY: the structure is given its size, and written by the call.
    unsafe {
        let mut info: OSVERSIONINFOW = std::mem::zeroed();
        info.dwOSVersionInfoSize = size_of::<OSVERSIONINFOW>() as u32;
        RtlGetVersion(&mut info);
        info.dwBuildNumber
    }
}
