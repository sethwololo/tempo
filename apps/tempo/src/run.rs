use std::path::Path;

use anyhow::{Context, Result};

use crate::{Console, Unimplemented};

/// What a launch sets about the console and the player (`tempo run`'s
/// options of the same names).
pub struct Launch<'a> {
    pub console: Console,
    /// In MB.
    pub stream_budget: Option<u64>,
    /// In MB.
    pub card_budget: Option<u64>,
    pub profile: Option<&'a str>,
    /// The run is a benchmark's, of these scenes.
    pub benchmark: Option<crate::benchmark::Asked>,
}

pub fn run(
    exe: &Path,
    unimplemented: Unimplemented,
    strict: bool,
    execute: bool,
    launch: Launch,
    title_args: &[String],
) -> Result<()> {
    let Launch {
        console,
        stream_budget,
        card_budget,
        profile,
        benchmark,
    } = launch;
    use std::sync::Arc;
    use tempo_hle::{HleResolver, HostPolicy};
    use tempo_loader::{BindReport, UnimplementedPolicy, WithTitleDlls};

    #[cfg(feature = "pgo-flush")]
    pgo_flusher();
    // A title that relaunched itself: the old process must be gone first.
    tempo_hle::modules::lifecycle::wait_for_previous();
    let cfg = tempo_core::Config::load()?;
    let profile = tempo_core::profiles::open(&cfg.data_dir, profile)?;
    tempo_core::profiles::set_folder(cfg.data_dir.clone());
    println!(
        "profile        {} ({:016X})",
        profile.gamertag, profile.xuid
    );
    tempo_hle::modules::xuser::set_profile(profile);
    let original = std::fs::read(exe).with_context(|| format!("reading {}", exe.display()))?;
    let prepared = tempo_loader::prepare(&original)?;
    let hash = prepared.original_hash.to_hex();
    let build = tempo_game::identify(&hash);
    match build {
        Some(build) => println!("build          {} ({hash})", build.label),
        None => println!("build          unknown ({hash})"),
    }

    let images = cfg.cache_subdir("images")?;
    tempo_hle::modules::d3d12x::use_shader_cache(cfg.cache_subdir("shaders")?);
    // Our replacement shaders, before the title starts.
    tempo_hle::modules::d3d12x::shader_replace::open().map_err(anyhow::Error::msg)?;
    // DirectStorage's decoded results, beside the translations.
    tempo_hle::modules::dstorage::use_cache(cfg.cache_subdir("dstorage")?);
    let image = tempo_loader::load(&prepared, &images)?;
    // The title's watchdog is fed while a draw or dispatch waits for its
    // pipeline (`tempo_gpu::pipeline`, "wait for every pipeline").
    if let Some(heartbeat) = tempo_loader::watchdog_heartbeat(image.base(), &prepared.original_hash)
    {
        tempo_hle::modules::d3d12x::feed_watchdog_at(heartbeat);
    }
    // The program is mapped from the copy `load` wrote: the file's bytes
    // and their patched copy are not read again, and were held for the
    // whole run (two blocks of 114.7 MB each for the title, in
    // physical memory: one run's memory map).
    drop(prepared);
    drop(original);
    tempo_hle::runtime::set_main_image(image.base());
    tempo_hle::runtime::set_image_path(image.base(), exe);
    tempo_hle::modules::kernel::set_title_args(exe, title_args);
    println!(
        "mapped at      {:#x} (preferred {:#x})",
        image.base(),
        image.info().image_base
    );
    let resolver = HleResolver::new(if strict {
        HostPolicy::none()
    } else {
        HostPolicy::default()
    });
    let wanted = |dll: &str| title_dll(&resolver.host, dll);
    let title_dir = exe.parent().unwrap_or(Path::new("."));
    let title = tempo_core::title::Title::beside(title_dir);
    // The layer's settings file for the title is the player's in a benchmark too; the title's own
    // storage and saves are not.
    let folder = cfg.data_subdir(&title.folder_name())?;
    let settings = folder.join("settings.ini");
    let storage = match &benchmark {
        Some(_) => crate::benchmark::fresh_storage(&folder)?,
        None => cfg.data_subdir(&format!("{}/storage", title.folder_name()))?,
    };
    println!(
        "title          {:08X}, storage {} ({} MB)",
        title.id,
        storage.display(),
        title.storage_bytes >> 20
    );
    // The console's fixed drives: the package as `G:`, temporary files `T:`.
    tempo_hle::modules::files::mount_at('G', title_dir);
    let temp = cfg.data_subdir(&format!("{}/temp", title.folder_name()))?;
    tempo_hle::modules::files::mount_at('T', &temp);
    tempo_hle::runtime::set_title(tempo_core::title::Title { storage, ..title });
    tempo_hle::console::set(match console {
        Console::SeriesX => tempo_hle::console::Console::SeriesX,
        Console::SeriesS => tempo_hle::console::Console::SeriesS,
        Console::Pc => tempo_hle::console::Console::Pc,
        Console::Devkit => tempo_hle::console::Console::Devkit,
    });
    println!("console        {}", tempo_hle::console::current().name());
    tempo_hle::cardmem::ask(card_budget.map(|mb| mb << 20));
    let dlls = tempo_loader::load_title_dlls(image.info(), title_dir, &images, &wanted)?;
    for (name, dll) in &dlls {
        println!("title dll      {name} at {:#x}", dll.base());
        tempo_hle::runtime::set_image_path(dll.base(), &title_dir.join(name));
    }

    let policy = match unimplemented {
        Unimplemented::Trap => UnimplementedPolicy::Trap,
        Unimplemented::Zero => UnimplementedPolicy::ReturnZero,
    };
    let with_dlls = WithTitleDlls {
        inner: &resolver,
        dlls: &dlls,
    };
    // The title's Bink exports go through the movie skipper when
    // TEMPO_SKIP_BINK / TEMPO_SKIP_INTRO ask for it (bound as before otherwise).
    let with_dlls = tempo_hle::modules::bink::SkipMovies { inner: &with_dlls };
    let show = |name: &str, report: BindReport| {
        println!(
            "bound          {name}: {} hle, {} host, {} title, {} missing",
            report.hle,
            report.host,
            report.title,
            report.missing.len()
        );
        for m in &report.missing {
            println!("  missing      {}!{}", m.dll, m.symbol);
        }
    };
    for (name, dll) in &dlls {
        show(name, dll.bind_imports(&with_dlls, policy)?);
    }
    let exe_name = exe.file_name().unwrap_or_default().to_string_lossy();
    show(&exe_name, image.bind_imports(&with_dlls, policy)?);
    if !execute {
        println!("not executing (pass --execute to start the title)");
        return Ok(());
    }
    // The title's button prompts as keyboard key caps or PlayStation symbols
    // (`tempo_game::prompts`, from larpcity/larp):
    //   TEMPO_PROMPTS=auto (default): the device in use's, as a movie loads
    //     them: key caps while the keyboard and mouse are in use (not with
    //     TEMPO_CONTROLS=pad), and while a pad is, PlayStation symbols with a
    //     DualSense / DualShock 4 connected at the start, else the title's
    //     own; at the start, a pad's if one is connected
    //   TEMPO_PROMPTS=keys|keycaps|keyboard|kb: key caps
    //   TEMPO_PROMPTS=playstation|ps|dualsense: PlayStation symbols
    //   TEMPO_PROMPTS=xbox: the title's own prompts
    // Key caps name the keys controls.ini (or bindings.ini) binds, read once.
    {
        use tempo_game::prompts::{Style, Styles};
        let styles = match prompts_asked(std::env::var("TEMPO_PROMPTS").ok().as_deref()) {
            PromptsAsked::Auto => auto_prompt_styles(),
            PromptsAsked::Xbox => Styles {
                pad: None,
                keys: None,
            },
            PromptsAsked::Forced(style) => Styles {
                pad: Some(style),
                keys: Some(style),
            },
        };
        if styles.pad.is_some() || styles.keys.is_some() {
            let name = |style: Option<Style>| match style {
                Some(Style::PlayStation) => "PlayStation symbols",
                Some(Style::KeyCaps) => "key caps",
                None => "the title's own",
            };
            let label = format!(
                "{} with a pad, {} with the keys",
                name(styles.pad),
                name(styles.keys)
            );
            if styles.pad == Some(Style::KeyCaps) || styles.keys == Some(Style::KeyCaps) {
                let keys = tempo_hle::modules::gameinput::bound_keys();
                if !keys.is_empty() {
                    tempo_game::prompts::use_bound_keys(keys);
                }
            }
            match build {
                // SAFETY: no title thread runs yet.
                Some(b) => match unsafe {
                    tempo_game::prompts::hook::install(&image, b.key_prompts, styles)
                } {
                    Ok(()) => println!("prompts        {label}: hook placed"),
                    Err(refused) => println!("prompts        {label}: {refused}"),
                },
                None => println!(
                    "prompts        {label}: not for an unknown build, the title's own prompts"
                ),
            }
        }
    }
    // TEMPO_LOW4G_CUSHION=1: address space below 4 GiB kept for the title's 32-bit heap before the host
    // device is made (AMD's driver can take it all first).
    tempo_hle::modules::xmem::reserve_low4g_cushion();
    tempo_hle::modules::gameinput::install_dualsense_triggers();
    // DualSense triggers released and pad rumble stopped if `run` returns or
    // unwinds after this (larpcity bb3ce1d); game saves the title submitted
    // are on disk first (`xgamesave`'s writer).
    struct PadReleaseGuard;
    impl Drop for PadReleaseGuard {
        fn drop(&mut self) {
            tempo_hle::modules::xgamesave::wait_for_writes_at_end();
            tempo_hle::modules::gameinput::shutdown();
        }
    }
    let _pad_release = PadReleaseGuard;
    // Which processors title threads run on, before anything starts one.
    tempo_hle::modules::placement::start();
    // The settings file before the hooks that read it.
    tempo_hle::settings::load(settings.clone());
    // An output wider than 16:9 (`TEMPO_RESOLUTION=3440x1440`, 2560x1080,
    // 5120x1440, a monitor's own size) is made the title's own display mode,
    // with the back-buffer block sized for it; 16:9 sizes go as before.
    if let Some(res) = tempo_hle::settings::output_size()
        && tempo_hle::settings::wider_than_16_9(res)
    {
        // SAFETY: the mapped image is live and no title thread has started.
        unsafe { crate::hooks::ultrawide_output(&hash, image.base(), res)? };
        crate::hooks::backbuffer_budget(&hash, image.base(), res.0, res.1);
        let _ = tempo_core::NATIVE_OUTPUT.set(res);
        println!("resolution     native display mode {}x{}", res.0, res.1);
        tempo_hle::settings::ultrawide_hud();
    }
    tempo_loader::report_crashes();
    tempo_loader::log_crashes_to(temp.with_file_name("crashes.log"));
    tempo_hle::modules::kernel::report_host_aborts();
    tempo_hle::runtime::use_console_timers();
    // Every thread's stack when the title stops for good (the stall observer).
    tempo_hle::modules::d3d12x::stacks_at_stall(tempo_loader::dump_stacks);
    #[cfg(feature = "diagnostics")]
    diagnostics();
    // Before any hook: it aims the title's instructions at moved arrays, and a detour's copy of some would not follow.
    crate::subrender::recording_threads(&hash, image.base());
    bvh_builder(&image, &hash)?;
    crate::hooks::constant_uploads(&hash, image.base());
    crate::hooks::audio_mix_unlock(&hash, image.base());
    crate::hooks::spatial_audio_init(&hash, image.base());
    crate::hooks::first_person(&hash, image.base());
    crate::hooks::rt_tiers(&hash, image.base());
    crate::hooks::turn_limit(&hash, image.base());
    crate::hooks::aim_vignette(&hash, image.base());
    crate::population::install(&hash, image.base());
    crate::hooks::output_budget_check(&hash, image.base());
    crate::hooks::capacities(&hash, image.base());
    crate::pieces::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    crate::hooks::stream_pager(&hash, image.base(), stream_budget.map(|mb| mb << 20))
        .map_err(anyhow::Error::msg)?;
    crate::mips::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    crate::hooks::streamed_final(&hash, image.base());
    tempo_hle::mouselook::install_for(&hash, image.base());
    crate::hooks::render_phases(&hash, image.base());
    crate::hooks::render_phases_create(&hash, image.base());
    crate::jobs::install(&hash, image.base());
    crate::occlusion::install(&hash, image.base());
    crate::hooks::reflex(&hash, image.base());
    crate::hooks::global_tables(&hash, image.base());
    crate::hooks::descriptor_tables(&hash, image.base());
    crate::native::install(&hash, image.base());
    crate::hooks::wcheap_final(&hash, image.base());
    dlss(&hash, &image)?;
    crate::hooks::view_pool_free(&hash, image.base());
    crate::hooks::stream_band_choice(&hash, image.base());
    crate::hooks::settings(&hash, image.base());
    // The title's 16-bit range allocator: its slot ensure under the allocator's lock (upstream PR #466, issue #395).
    crate::hooks::range_allocator(&hash, image.base());
    crate::hooks::rain_height_range(&hash, image.base());
    crate::weather::install(&hash, image.base());
    crate::copyback::install(&hash, image.base()).map_err(anyhow::Error::msg)?;
    #[cfg(feature = "diagnostics")]
    crate::hooks::mip_counts(&hash, image.base());
    #[cfg(feature = "diagnostics")]
    crate::hooks::speech(&hash, image.base());
    crate::hooks::video_planes(&hash, image.base());
    crate::heap_events::heap_events(&hash, image.base());
    if let Some(asked) = benchmark {
        crate::benchmark::install(&hash, image.base(), asked, cfg.data_dir.clone(), &settings)?;
    }
    let late = LateDlls {
        host: resolver.host.clone(),
        title_dir: title_dir.to_owned(),
        cache_dir: images,
        policy,
        mapped: std::sync::Mutex::new(dlls.clone()),
        lock: LoaderLock::default(),
    };
    tempo_hle::runtime::set_title_dll_loader(Box::new(move |file| {
        late.load(file, show).map_err(|e| format!("{e:#}"))
    }));
    // SAFETY: imports are bound; from here on we run title code.
    let main =
        unsafe { Arc::new(image).spawn_main(dlls, tempo_hle::modules::placement::title_thread)? };
    let code = main
        .join()
        .map_err(|_| anyhow::anyhow!("title main thread panicked"))??;
    println!("title exited with {code}");
    Ok(())
}

/// The title's calls into the console's ray-tracing structure builder
/// (`XboxBvhBuilder.dll`) go to `tempo_gpu::bvh`, which answers the prebuild with the host's
/// sizes and the build, rehydrate and copy calls with host structures alone (the prebuild with
/// the DLL's own when the host has no ray tracing), and the title's structure memory is the
/// layer's buffers (`crate::hooks::bvh_memory`). Only if all four imports are there and both
/// memory functions are detoured; else no import is touched (a detour placed runs the function
/// as it was), and nothing builds the title's structures.
fn bvh_builder(image: &tempo_loader::LoadedImage, hash: &str) -> Result<()> {
    use tempo_hle::bvh;
    const DLL: &str = "xboxbvhbuilder";
    const PREBUILD: &str = "?GetRaytracingAccelerationStructurePrebuildInfo@XboxBvhBuilder@@";
    let imports = [
        (PREBUILD, bvh::prebuild as *const () as usize),
        (
            "?BuildRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@",
            bvh::build as *const () as usize,
        ),
        (
            "?RehydrateRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@",
            bvh::rehydrate as *const () as usize,
        ),
        (
            "?CopyRaytracingAccelerationStructure@XboxBvhBuilder@@",
            bvh::copy as *const () as usize,
        ),
    ];
    // All four first: one missing, or bound to nothing (the prebuild's is called without host
    // ray tracing), leaves every slot as it was.
    let bound = |symbol: &str| {
        image
            .bound_import(DLL, symbol)
            .is_some_and(|(_, at)| at != 0)
    };
    if let Some((missing, _)) = imports.iter().find(|(symbol, _)| !bound(symbol)) {
        tracing::warn!(
            "hook: none for the ray-tracing structure builder: no bound import {missing}"
        );
        return Ok(());
    }
    if !crate::hooks::bvh_memory(hash, image.base()) {
        tracing::warn!(
            "hook: none for the ray-tracing structure builder: its structure memory's functions are not detoured"
        );
        return Ok(());
    }
    let mut console_prebuild = 0;
    for (symbol, entry) in imports {
        let original = image.hook_import(DLL, symbol, entry)?;
        if symbol == PREBUILD {
            console_prebuild = original.unwrap_or(0);
        }
        tracing::debug!("hook: {symbol} (host ray tracing)");
    }
    bvh::now_hooked(console_prebuild);
    Ok(())
}

/// Unless `TEMPO_UPSCALER=off`: the title's FidelityFX upscaler is answered
/// by DLSS or FSR (`tempo_gpu::dlss`, `tempo_gpu::fsr`): the four
/// FidelityFX imports go to the layer and the title's upscaler pick is
/// detoured to the FidelityFX path. Everything is checked first (the build's
/// hooks, the imports, NGX and AMD's runtime on the host device); each of
/// the two missing is said, and with neither the title is left as it is.
fn dlss(hash: &str, image: &tempo_loader::LoadedImage) -> Result<()> {
    use tempo_hle::dlss;
    if !dlss::wanted() {
        // The title's own temporal upscaler, never its FidelityFX (`hooks::upscaler_own`).
        if let Some(mode) = tempo_game::hooks::hooks(hash).and_then(|h| h.upscaler_mode) {
            crate::hooks::upscaler_own(image.base(), &mode);
        }
        return Ok(());
    }
    let not_used = |why: &str| {
        println!("dlss           not used: {why}");
        dlss::not_used(why);
    };
    const DLL: &str = "amd_fidelityfx_loader_xbox";
    let Some(mode) = tempo_game::hooks::hooks(hash).and_then(|h| h.upscaler_mode) else {
        not_used("no hooks for this build (the upscaler's pick)");
        return Ok(());
    };
    let imports = [
        (
            "ffxCreateContext",
            dlss::create_context as *const () as usize,
        ),
        (
            "ffxDestroyContext",
            dlss::destroy_context as *const () as usize,
        ),
        ("ffxDispatch", dlss::dispatch as *const () as usize),
        ("ffxQuery", dlss::query as *const () as usize),
    ];
    if let Some((missing, _)) = imports
        .iter()
        .find(|(symbol, _)| image.bound_import(DLL, symbol).is_none())
    {
        not_used(&format!("no import {missing}"));
        return Ok(());
    }
    // Each upscaler readied by itself: one missing leaves the other.
    let mut ready = false;
    for (upscaler, name, prepared) in [
        (dlss::DLSS, "DLSS", dlss::prepare()),
        (dlss::FSR, "FSR", tempo_hle::fsr::prepare()),
        (dlss::XESS, "XeSS", tempo_hle::xess::prepare()),
    ] {
        match prepared {
            Ok(line) => {
                println!("dlss           {name}: {line}");
                ready = true;
            }
            Err(why) => {
                println!("dlss           {name} not there: {why}");
                dlss::missing(upscaler, &why);
            }
        }
    }
    if !ready {
        not_used("none of DLSS, FSR and XeSS is there");
        // DLSS and FSR are optional: the title's own temporal upscaler then (`hooks::upscaler_own`).
        crate::hooks::upscaler_own(image.base(), &mode);
        return Ok(());
    }
    // The imports first: only the FidelityFX path calls them, and it is not
    // taken until the pick is detoured. The console's FidelityFX code is
    // never called.
    for (symbol, entry) in imports {
        image.hook_import(DLL, symbol, entry)?;
        tracing::debug!("hook: {symbol} (TEMPO_UPSCALER)");
    }
    if crate::hooks::upscaler_mode(image.base(), &mode) {
        // Frame generation goes by the upscaler dispatch's inputs.
        crate::hooks::camera_source(hash, image.base());
        // Each generator's answer: DLSS's where Streamline is set up,
        // AMD's where its runtime loads (`tempo_hle::ffx::prepare`).
        for line in tempo_hle::dlssfg::prepare() {
            println!("dlss           {line}");
        }
    }
    Ok(())
}

/// In the build that counts a played session (`scripts/dist.ps1 -Train`: `-Cprofile-generate`
/// with the `pgo-flush` feature; docs/notes/release-pgo.md): writes the counters to the profile's
/// file every 15 seconds, since the title's process does not end through the exit that writes
/// them.
///
/// The file is one that merges (the compiler's default name): a write adds the file's counts to
/// the ones in memory and writes the sum. The counters are therefore zeroed after each write, so
/// that the next one adds only what ran since; left as they were, every write would add the whole
/// file again, the counts would double every 15 seconds (the first seconds of the process
/// outweighing all that follows) and a session of some 16 minutes would overflow them.
// After funk-larp 4e61913 (`apps/larp/src/run.rs`, `start_pgo_flusher`; GPL-3.0-or-later), which
// writes without zeroing.
#[cfg(feature = "pgo-flush")]
fn pgo_flusher() {
    unsafe extern "C" {
        fn __llvm_profile_write_file() -> i32;
        fn __llvm_profile_reset_counters();
    }
    let _ = std::thread::Builder::new()
        .name("pgo-flush".into())
        .spawn(|| {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(15));
                // SAFETY: the profile runtime is linked into a build with `-Cprofile-generate`.
                let failed = unsafe { __llvm_profile_write_file() };
                if failed != 0 {
                    tracing::warn!(failed, "pgo: the profile's counters were not written");
                    continue;
                }
                // SAFETY: as above. (What other threads count between the two calls is lost.)
                unsafe { __llvm_profile_reset_counters() };
            }
        });
}

/// The debugging aids (README): scheduled stack dumps.
#[cfg(feature = "diagnostics")]
fn diagnostics() {
    tempo_loader::dump_stacks_on_schedule();
    tempo_hle::modules::audio::timing_probe();
}

/// DLLs the host or our runtime provide are never taken from the title.
fn title_dll(host: &tempo_hle::HostPolicy, dll: &str) -> bool {
    !host.allows(dll) && !tempo_hle::registry().iter().any(|m| m.serves(dll))
}

/// Title DLLs the title loads itself (`LoadLibrary`) that nothing imports,
/// e.g. The title's upscaler behind its FidelityFX loader.
struct LateDlls {
    host: tempo_hle::HostPolicy,
    title_dir: std::path::PathBuf,
    cache_dir: std::path::PathBuf,
    policy: tempo_loader::UnimplementedPolicy,
    /// Every title DLL mapped so far, to bind new ones against.
    mapped: std::sync::Mutex<Vec<(String, tempo_loader::LoadedImage)>>,
    lock: LoaderLock,
}

impl LateDlls {
    /// Every `LoadLibrary` of the title comes here first. Returns a title
    /// image called `file`, mapping it and the title DLLs it needs first,
    /// binding them and running their `DllMain` on the calling thread, as
    /// the Windows loader would; `None` if `file` is no title image.
    fn load(
        &self,
        file: &str,
        show: impl Fn(&str, tempo_loader::BindReport),
    ) -> Result<Option<usize>> {
        use tempo_hle::runtime::{forget_image, image_named, set_image_path};
        // Waits while another thread initialises a DLL; a `DllMain` that
        // loads another DLL re-enters.
        self.lock.hold(|| {
            if let Some(base) = image_named(file) {
                return Ok(Some(base));
            }
            let new = {
                let mut mapped = self.mapped.lock().unwrap_or_else(|e| e.into_inner());
                let wanted = |dll: &str| title_dll(&self.host, dll) && image_named(dll).is_none();
                let new =
                    tempo_loader::load_title_dll(file, &self.title_dir, &self.cache_dir, &wanted)?;
                let hle = tempo_hle::HleResolver::new(self.host.clone());
                let old = tempo_loader::WithTitleDlls {
                    inner: &hle,
                    dlls: &mapped,
                };
                let resolver = tempo_loader::WithTitleDlls {
                    inner: &old,
                    dlls: &new,
                };
                // As at startup: Bink imports of DLLs loaded later too.
                let resolver = tempo_hle::modules::bink::SkipMovies { inner: &resolver };
                for (name, dll) in &new {
                    println!(
                        "title dll      {name} at {:#x} (loaded by the title)",
                        dll.base()
                    );
                    show(name, dll.bind_imports(&resolver, self.policy)?);
                    set_image_path(dll.base(), &self.title_dir.join(name));
                }
                // Visible before their `DllMain`s run, which may load more.
                mapped.extend(new.iter().cloned());
                new
            };
            let failed = new.iter().enumerate().find_map(|(i, (name, dll))| {
                // SAFETY: bound above, dependencies attached first.
                let attached = unsafe { dll.attach() };
                attached
                    .err()
                    .map(|e| (i, e.context(format!("attaching {name}"))))
            });
            let Some((i, error)) = failed else {
                return Ok(new.last().map(|(_, dll)| dll.base()));
            };
            // As `LoadLibrary` does when a `DllMain` fails: detach what this
            // load attached (the failed one too) and unmap all of it.
            let bases: Vec<_> = new.iter().map(|(_, d)| d.base()).collect();
            self.mapped
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|(_, d)| !bases.contains(&d.base()));
            for (_, done) in new[..=i].iter().rev() {
                // SAFETY: attached (or failing to) on this thread just now.
                unsafe { done.detach() };
            }
            for (_, dll) in new {
                forget_image(dll.base());
                // SAFETY: detached, and no title code holds it yet.
                unsafe { dll.unload() };
            }
            Err(error)
        })
    }
}

/// The Windows loader lock's shape: one thread at a time, re-entered by
/// the thread that holds it.
#[derive(Default)]
struct LoaderLock {
    owner: std::sync::Mutex<(Option<std::thread::ThreadId>, usize)>,
    free: std::sync::Condvar,
}

impl LoaderLock {
    fn hold<T>(&self, f: impl FnOnce() -> T) -> T {
        let me = std::thread::current().id();
        let lock = || self.owner.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut owner = lock();
            while owner.0.is_some_and(|o| o != me) {
                owner = self.free.wait(owner).unwrap_or_else(|e| e.into_inner());
            }
            *owner = (Some(me), owner.1 + 1);
        }
        // Released on every path out of `hold`, including a panicking `f`:
        // otherwise a panic inside a DLL load leaves the count at 1 and the
        // owner at a dead thread, and every later `hold` waits forever.
        struct Release<'a>(&'a LoaderLock);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                let mut owner = self.0.owner.lock().unwrap_or_else(|e| e.into_inner());
                owner.1 -= 1;
                if owner.1 == 0 {
                    owner.0 = None;
                    self.0.free.notify_one();
                }
            }
        }
        let _release = Release(self);
        f()
    }
}

#[cfg(test)]
mod loader_lock_tests {
    use super::LoaderLock;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    /// A panicking closure inside `hold` must not leak the lock: later
    /// `hold`s from other threads must still get in (pre-fix they hang,
    /// because the owner stays `Some(dead thread)` and the count at 1).
    #[test]
    fn hold_releases_the_lock_when_the_closure_panics() {
        let lock = Arc::new(LoaderLock::default());
        let panicked = {
            let lock = lock.clone();
            // Keep the panic message out of the test log.
            let hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(|_| {}));
            let result = std::thread::spawn(move || {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    lock.hold(|| panic!("dll load failed"))
                }))
            })
            .join()
            .expect("the worker thread itself must not panic");
            std::panic::set_hook(hook);
            result
        };
        assert!(panicked.is_err(), "the panic must propagate out of hold");

        let counter = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();
        let worker = {
            let lock = lock.clone();
            let counter = counter.clone();
            std::thread::spawn(move || {
                lock.hold(|| {
                    counter.fetch_add(1, Ordering::SeqCst);
                });
                let _ = tx.send(());
            })
        };
        // Fail rather than hang if the lock leaked.
        assert!(
            rx.recv_timeout(Duration::from_secs(2)).is_ok(),
            "hold() deadlocked after a panicking load"
        );
        assert_eq!(counter.load(Ordering::SeqCst), 1);
        let _ = worker.join();
    }
}

/// What `TEMPO_PROMPTS` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PromptsAsked {
    /// `auto`, and unset, empty or unknown: chosen at start.
    Auto,
    /// `xbox`: the title's own prompts.
    Xbox,
    /// `playstation` (`ps`, `dualsense`) or `keys` (`keycaps`, `keyboard`, `kb`).
    Forced(tempo_game::prompts::Style),
}

/// `TEMPO_PROMPTS`'s word, case and spaces aside; an unknown word is `auto`
/// (with a warning).
fn prompts_asked(value: Option<&str>) -> PromptsAsked {
    use tempo_game::prompts::Style;
    let word = value.unwrap_or_default().trim().to_ascii_lowercase();
    match word.as_str() {
        "xbox" => PromptsAsked::Xbox,
        "playstation" | "ps" | "dualsense" => PromptsAsked::Forced(Style::PlayStation),
        "keys" | "keycaps" | "keyboard" | "kb" => PromptsAsked::Forced(Style::KeyCaps),
        "" | "auto" => PromptsAsked::Auto,
        other => {
            tracing::warn!("TEMPO_PROMPTS={other} is not auto, keys, playstation or xbox; auto");
            PromptsAsked::Auto
        }
    }
}

/// The prompt styles `TEMPO_PROMPTS=auto` picks at start, and the device
/// the prompts start with (`tempo_game::prompts::follow_pad`).
fn auto_prompt_styles() -> tempo_game::prompts::Styles {
    use tempo_hle::modules::gameinput;
    let mode = gameinput::controls_mode();
    let (styles, pad) = pick_prompt_styles(
        mode,
        gameinput::playstation_pad_present,
        gameinput::xinput_pad_present,
    );
    tempo_game::prompts::follow_pad(pad);
    tracing::info!(controls = ?mode, ?styles, start_with_pad = pad, "prompts: TEMPO_PROMPTS=auto picked the button styles");
    styles
}

/// [`auto_prompt_styles`]'s choice: with a pad in use, PlayStation symbols
/// with a PlayStation pad connected, else the title's own (`None`); with the
/// keyboard and mouse, key caps, unless only a pad is asked for
/// (`TEMPO_CONTROLS=pad`). The prompts start with a pad's if one is
/// connected (or only a pad is asked for); `TEMPO_CONTROLS=mnk`, which
/// leaves the pad working, does not keep them from it. XInput is asked only
/// when needed (an empty slot is slow to answer).
fn pick_prompt_styles(
    mode: tempo_hle::modules::gameinput::ControlsMode,
    playstation_pad: impl FnOnce() -> bool,
    xinput_pad: impl FnOnce() -> bool,
) -> (tempo_game::prompts::Styles, bool) {
    use tempo_game::prompts::{Style, Styles};
    use tempo_hle::modules::gameinput::ControlsMode;
    let playstation = playstation_pad();
    let styles = Styles {
        pad: playstation.then_some(Style::PlayStation),
        keys: (mode != ControlsMode::Pad).then_some(Style::KeyCaps),
    };
    let pad = mode == ControlsMode::Pad || playstation || xinput_pad();
    (styles, pad)
}

#[cfg(test)]
mod prompt_style_tests {
    use super::{PromptsAsked, pick_prompt_styles, prompts_asked};
    use tempo_game::prompts::{Style, Styles};
    use tempo_hle::modules::gameinput::ControlsMode;

    #[test]
    fn prompts_variable_maps_each_word_to_its_style() {
        assert_eq!(prompts_asked(None), PromptsAsked::Auto);
        assert_eq!(prompts_asked(Some("auto")), PromptsAsked::Auto);
        assert_eq!(prompts_asked(Some("")), PromptsAsked::Auto);
        assert_eq!(prompts_asked(Some("key")), PromptsAsked::Auto);
        assert_eq!(prompts_asked(Some("xbox")), PromptsAsked::Xbox);
        for v in ["playstation", "ps", "dualsense", " PS "] {
            assert_eq!(
                prompts_asked(Some(v)),
                PromptsAsked::Forced(Style::PlayStation),
                "{v:?}"
            );
        }
        for v in ["keys", "keycaps", "keyboard", "kb", "Keys\r"] {
            assert_eq!(
                prompts_asked(Some(v)),
                PromptsAsked::Forced(Style::KeyCaps),
                "{v:?}"
            );
        }
    }

    #[test]
    fn auto_follows_the_device_and_starts_with_a_connected_pad() {
        let never = || -> bool { panic!("the pad need not be asked") };
        let styles = |pad, keys| Styles { pad, keys };
        let keys = Some(Style::KeyCaps);
        // The keyboard and mouse asked for still start with a connected pad.
        assert_eq!(
            pick_prompt_styles(ControlsMode::Mnk, || false, || true),
            (styles(None, keys), true)
        );
        assert_eq!(
            pick_prompt_styles(ControlsMode::Mnk, || false, || false),
            (styles(None, keys), false)
        );
        assert_eq!(
            pick_prompt_styles(ControlsMode::Auto, || true, never),
            (styles(Some(Style::PlayStation), keys), true)
        );
        assert_eq!(
            pick_prompt_styles(ControlsMode::Pad, || false, never),
            (styles(None, None), true)
        );
    }
}
