//! `tempo`: the command-line front end.
//!
//! Every command reads the user's own files and writes only to stdout or to
//! the user's cache directory (outside the repository).

mod agility;
mod audio_slots;
mod benchmark;
mod census;
mod check;
mod copyback;
mod heap_events;
mod hooks;
mod inspect;
mod jobs;
mod mfg;
mod mips;
mod mods;
mod native;
mod occlusion;
mod paired;
mod pairs;
mod pieces;
mod population;
mod precompile;
mod run;
mod shader;
mod subrender;
mod textures;
mod title;
mod translate;
mod weather;

use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};

/// The process's allocator: mimalloc v3 (3.3.2, as the `mimalloc` crate
/// bundles it with its default features), whose per-thread heaps keep the
/// translation workers and the recording threads from queueing on the
/// system heap's locks. It replaces no `malloc`: only what goes through
/// Rust's global allocator comes from mimalloc (ours, and the blocks
/// `XMemAllocDefault` takes with `std::alloc::alloc`), while the title's
/// CRT `malloc`, `XMemVirtualAlloc`, the graphics runtime and the driver
/// keep the system's heaps and `VirtualAlloc`, and no block is freed by an
/// allocator other than its own. Its memory comes from `VirtualAlloc` with
/// no fixed address, only a hint from 2 TiB up that falls back to an
/// address the OS picks when that range is taken, so its blocks normally
/// lie above 2^40 as the system heap's do: the same exposure, not a
/// guarantee. Freed pages are scheduled for decommit once
/// `MIMALLOC_PURGE_DELAY` (1000 ms by default) has passed, and that expiry
/// is checked while the allocator runs or collects, so idle time alone
/// does not promise the memory back.
#[cfg(not(feature = "diagnostics"))]
#[global_allocator]
static HEAP: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// In diagnostics builds every block of ours is counted on its way to
/// mimalloc (`tempo_gpu` `copystat`'s memory lines). Only this binary's own
/// `diagnostics` feature selects it: other binaries and the tests, and a
/// build that turns on just `tempo-gpu/diagnostics` (feature unification
/// included), leave their allocator uncounted and those counters at zero.
#[cfg(feature = "diagnostics")]
#[global_allocator]
static HEAP: tempo_gpu::Counting<mimalloc::MiMalloc> = tempo_gpu::Counting(mimalloc::MiMalloc);

#[derive(Parser)]
#[command(
    name = "tempo",
    version,
    about = "Run an Xbox Series title natively on Windows"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum PackEffort {
    Fast,
    Default,
    Small,
}

#[derive(Subcommand)]
enum Command {
    /// Summarise one PE image: headers, sections, imports, TLS, build id.
    Inspect {
        file: PathBuf,
        /// List every imported function.
        #[arg(long)]
        imports: bool,
        /// List every exported function.
        #[arg(long)]
        exports: bool,
    },
    /// Aggregate the imports of every PE image under the given paths and
    /// show which ones our runtime covers. Defaults to the game directory
    /// (`TEMPO_GAME_DIR`).
    Census {
        paths: Vec<PathBuf>,
        /// Do not count host pass-through as covered.
        #[arg(long)]
        strict: bool,
        /// List every missing `dll!function`, most used first.
        #[arg(long)]
        missing: bool,
    },
    /// Say what a paired measurement found: the windows of a run made with
    /// `TEMPO_AB=<switch>` are read from its log, taken four by four, and
    /// the switch's effect is said with the interval the run gives it.
    Paired {
        /// The run's log.
        log: PathBuf,
        /// The first window taken (a quartet is taken whole or not at all).
        #[arg(long)]
        from: Option<u64>,
        /// The last window taken.
        #[arg(long)]
        to: Option<u64>,
        /// Only quartets whose windows have this many draws a frame at
        /// least, to keep one view of a run that shows several.
        #[arg(long)]
        draws_from: Option<f64>,
        /// Only quartets whose windows have this many draws a frame at most.
        #[arg(long)]
        draws_to: Option<f64>,
    },
    /// List the `dll!export` pairs an import library describes.
    LibExports {
        lib: PathBuf,
        /// List every export, not just per-DLL counts.
        #[arg(long)]
        list: bool,
    },
    /// Find shader containers in files or directories (also inside engine
    /// archives, if uncompressed) and report their layout.
    ShaderInfo {
        paths: Vec<PathBuf>,
        /// Print one line per container found.
        #[arg(long)]
        verbose: bool,
        /// Also list the decoded native instructions (implies --verbose).
        #[arg(long)]
        disasm: bool,
    },
    /// Run every shader found (containers, SGD5 files) through the
    /// translator and report what it cannot handle yet.
    Translate {
        paths: Vec<PathBuf>,
        /// Check emitted DXIL with dxil.dll's validator (`TEMPO_DXIL`,
        /// else the newest Windows SDK's).
        #[arg(long)]
        validate: bool,
        /// Also create a host D3D12 pipeline for each emitted shader.
        #[arg(long)]
        pipelines: bool,
        /// Print one line per program and outcome.
        #[arg(long)]
        list: bool,
        /// Worker threads (default: every logical core).
        #[arg(long)]
        jobs: Option<usize>,
        /// Write each program's outcome (the hash of its DXIL, or why it was not emitted)
        /// to this file.
        #[arg(long)]
        record: Option<PathBuf>,
        /// Compare each program's outcome with a file written by --record, and list those
        /// that differ (a change that should not change the translation lists none).
        #[arg(long)]
        against: Option<PathBuf>,
        /// Translate the programs that have a Ray Reconstruction variant (the temporal resolve
        /// of the title's ray-traced reflections) as that variant.
        #[arg(long)]
        rr_variant: bool,
        /// Translate the programs that have a form of joined thread groups
        /// (docs/notes/thread-group-launch.md) as that form.
        #[arg(long)]
        joined: bool,
        /// Translate the form our own renderer binds (docs/notes/native-renderer.md), not
        /// the layer's.
        #[arg(long)]
        renderer: bool,
        /// Translate nothing: count the programs' instructions by name and modifiers (the
        /// programs that hold each, and how many times).
        #[arg(long)]
        mnemonics: bool,
    },
    /// Translate the stages of pipelines together, as they are drawn, and check that they fit
    /// (docs/notes/mesh-output-limit.md).
    Pairs {
        /// A line for each pipeline: the hash of its vertex or mesh program's container, then
        /// that of its pixel program's (or `-` for none).
        list: PathBuf,
        /// Files and folders with the containers.
        paths: Vec<PathBuf>,
        /// Translate the form our own renderer binds (docs/notes/native-renderer.md), not the
        /// layer's.
        #[arg(long)]
        renderer: bool,
        /// Also create each host D3D12 pipeline.
        #[arg(long)]
        pipelines: bool,
    },
    /// Prepare, map and bind a title executable; with --execute, run it.
    Run(RunArgs),
    /// Measure the title in a few scenes of it with the settings the player
    /// has, and write the result for the launcher (`<data>/benchmarks`). It
    /// starts straight into its world, needs no key, and leaves the player's
    /// saves alone; Escape ends it.
    Benchmark {
        exe: PathBuf,
        /// Scenes of one's own, in place of ours: a text as
        /// `apps/tempo/src/benchmark/scenes.txt`.
        #[arg(long, value_name = "FILE")]
        scenes: Option<PathBuf>,
    },
    /// Check this computer against what the layer needs: the card and its
    /// driver, the Direct3D 12 runtime, the processor, Windows.
    Check,
    /// Measure what the card reaches in place: heaps opened over the
    /// process's own memory (committed, write-watched, section views,
    /// aliases), their speed beside the card's memory, and a reserved buffer
    /// over their tiles. Runs no title.
    ProbeMemory {
        /// A compiled form of the probe's shader to run in place of FXC's
        /// (DXIL from `dxc -T cs_6_0`).
        #[arg(long, value_name = "FILE")]
        shader: Option<PathBuf>,
    },
    /// Make the host pipelines of every creation earlier runs listed, into
    /// the cache, so that the next start does not wait for them (after a
    /// driver update, or a cleared cache).
    Precompile,
    /// Pack the title's textures once, from the user's own copy into the
    /// cache, in a form the card unpacks by itself.
    Textures {
        /// The title's program, or its folder.
        game: PathBuf,
        /// Where the packs go, instead of the cache folder.
        #[arg(long)]
        to: Option<PathBuf>,
        /// Only the archives whose path has this text in it.
        #[arg(long)]
        only: Option<String>,
        /// How hard to pack: longer for smaller packs.
        #[arg(long, value_enum, default_value_t = PackEffort::Fast)]
        effort: PackEffort,
        /// Compare the packs there are with their archives, and make none.
        #[arg(long)]
        check: bool,
    },
    /// Put the larger shader heap into this program's NVIDIA driver profile,
    /// which a start tries and the driver refuses unless the program runs as
    /// administrator: run this once from an administrator prompt.
    NvProfile,
    /// Show the paths the environment gives (`TEMPO_GAME_DIR`,
    /// `TEMPO_CACHE_DIR`, `TEMPO_DATA_DIR`) and check them.
    Config,
}

#[derive(clap::Args)]
struct RunArgs {
    exe: PathBuf,
    /// What unimplemented imports do when called.
    #[arg(long, value_enum, default_value_t = Unimplemented::Trap)]
    unimplemented: Unimplemented,
    /// Disable host pass-through (everything must be implemented by us).
    #[arg(long)]
    strict: bool,
    /// Actually start the title. Without it, stop after binding.
    #[arg(long)]
    execute: bool,
    /// The console model the title sees (device type, memory). Without it, what
    /// `TEMPO_CONSOLE` says (the settings file's `console` gives it), else Series X.
    #[arg(long, value_enum)]
    console: Option<Console>,
    /// The title's budget for streamed memory (texture levels and
    /// geometry) in MB, in place of the one it sets for the console it
    /// sees: for a card with less memory than that console. Lower
    /// only; the title drops levels to fit. Without it, what `TEMPO_STREAM_BUDGET` says
    /// (the settings file's `stream_budget` gives it).
    #[arg(long, value_name = "MB")]
    stream_budget: Option<u64>,
    /// The budget of the card's memory the layer goes by, in MB, in
    /// place of the system's where it is lower: for a card other
    /// programs share, or to run as a smaller card. Without it, what `TEMPO_CARD_BUDGET`
    /// says (the settings file's `card_budget` gives it).
    #[arg(long, value_name = "MB")]
    card_budget: Option<u64>,
    /// The player the title sees: a profile with its own XUID, gamertag
    /// and saves, made on first use (`<data>/profiles.txt`). Without
    /// it, the profile in use: the one the launcher or the game's picker
    /// chose last, the default `Player` at first.
    #[arg(long, value_name = "NAME")]
    profile: Option<String>,
    /// Arguments for the title, after `--` (it reads the whole command
    /// line; a title that relaunches itself passes some).
    #[arg(last = true)]
    title_args: Vec<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Unimplemented {
    Trap,
    Zero,
}

#[derive(Clone, Copy, ValueEnum)]
enum Console {
    SeriesX,
    SeriesS,
    /// Experimental: the title takes itself for a PC.
    Pc,
    /// Experimental: the title takes itself for a devkit.
    Devkit,
}

/// bandaid (`--features pgo-gen`, with `-Cprofile-generate`): the profile counts are written at
/// `TEMPO_PGO_WRITE_AT` seconds after the start (default 360) by a thread of their own, as the run's end stops the
/// process without a normal exit.
#[cfg(feature = "pgo-gen")]
fn pgo_writer() {
    unsafe extern "C" {
        fn __llvm_profile_write_file() -> i32;
    }
    let at = std::env::var("TEMPO_PGO_WRITE_AT")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(360);
    let _ = std::thread::Builder::new()
        .name("tempo-pgo-write".into())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(at));
            // SAFETY: the profiler runtime's own call, linked in by -Cprofile-generate.
            let r = unsafe { __llvm_profile_write_file() };
            tracing::info!(r, "profile counts written (pgo-gen)");
        });
}

/// The file of pipeline keys `TEMPO_PIPE_PRELOAD` names by default: next to the executable when it lies
/// there, else in the cache folder.
const PIPE_PRELOAD_FILE: &str = "used-pipelines.txt";

/// The two switches whose default is not one value for every run, set in this process's environment
/// where it does not name them (a value the user set wins; `off` or an empty one leaves the feature
/// off, and a `tempo` the title relaunches inherits either): `TEMPO_PIPE_PRELOAD`, the file of
/// [`PIPE_PRELOAD_FILE`], and for `tempo precompile` `TEMPO_WARM=all`, since it makes every listed
/// pipeline, not only those earlier runs drew with.
///
/// Every other default is its reader's own (`tempo_switch::flag!(.., on)`, `tempo_switch::value_or`):
/// until 2026-12-21 a table here set 49 of bandaid's switches at each start (`docs/bandaid.md`,
/// "Default switches"), and the code's own defaults were paths no run took.
fn default_switches() {
    let unset = |name: &str| std::env::var_os(name).is_none();
    if std::env::args().nth(1).as_deref() == Some("precompile") && unset("TEMPO_WARM") {
        // SAFETY: called first thing in `main`, before any thread of this process is started and
        // before anything reads the environment; nothing else reads or writes it concurrently.
        unsafe { std::env::set_var("TEMPO_WARM", "all") };
    }
    // The file next to the executable when there is one, else the cache folder's (`TEMPO_CACHE_DIR`, else
    // `%LOCALAPPDATA%/tempo/cache`, as the other caches): game-derived data, kept outside the source tree.
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(PIPE_PRELOAD_FILE)));
    let preload = beside.filter(|f| f.is_file()).or_else(|| {
        let cache = tempo_core::Config::load()
            .ok()?
            .cache_subdir("pipelines")
            .ok()?;
        Some(cache.join(PIPE_PRELOAD_FILE))
    });
    if unset("TEMPO_PIPE_PRELOAD")
        && let Some(file) = preload
    {
        // SAFETY: as above.
        unsafe { std::env::set_var("TEMPO_PIPE_PRELOAD", file) };
    }
}

/// For `tempo run`: the options of the title's settings file read only at the start (its intro
/// movies, the Ultimate Edition's content, ...) given to this process as the launcher gives them
/// to the run it starts (`File::launch_vars`), but a variable already set keeps its value. Before
/// [`default_switches`], as in a run the launcher starts; the variables given, for the log.
fn launch_settings(exe: &Path) -> Vec<(&'static str, String)> {
    let Ok(config) = tempo_core::Config::load() else {
        return Vec::new();
    };
    let title = tempo_core::title::Title::beside(exe.parent().unwrap_or(Path::new("")));
    let path = config
        .data_dir
        .join(title.folder_name())
        .join("settings.ini");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| tempo_game::settings::file::default_text());
    let mut given = tempo_game::settings::file::File::parse(&text).launch_vars();
    given.retain(|(var, _)| std::env::var_os(var).is_none());
    for (var, value) in &given {
        // SAFETY: called first thing in `main`, before any thread of this process is started and
        // before anything reads the environment (as `default_switches`).
        unsafe { std::env::set_var(var, value) };
    }
    given
}

/// Safe mode (`TEMPO_SAFE_MODE`, which the settings file's `safe_mode` gives): the layer's own
/// picture options off for this run, each in the variable that wins over the settings file
/// (`tempo_game::settings::SAFE_MODE`). Whether it is on.
fn safe_mode() -> bool {
    use tempo_game::settings::{SAFE_MODE, SAFE_MODE_VAR};
    let on =
        std::env::var(SAFE_MODE_VAR).is_ok_and(|v| !matches!(v.trim(), "" | "0" | "off" | "false"));
    if on {
        for (var, value) in SAFE_MODE {
            // SAFETY: called first thing in `main`, before any thread of this process is started
            // and before anything reads the environment (as `default_switches`).
            unsafe { std::env::set_var(var, value) };
        }
    }
    on
}

/// What the variable `name` says, as `read` takes it; nothing where it is unset or empty. A value
/// `read` does not take stops the run, named.
fn asked<T>(name: &str, read: impl Fn(&str) -> Option<T>) -> Result<Option<T>> {
    match std::env::var(name) {
        Ok(v) if !v.trim().is_empty() => read(v.trim())
            .map(Some)
            .ok_or_else(|| anyhow::anyhow!("{name}={v}: not a value it takes")),
        _ => Ok(None),
    }
}

/// Makes the process per-monitor DPI aware (v2), before any window is made or any display
/// is asked about: Windows then gives it every size in the monitor's own pixels, so the
/// default output size is the display's real one (a 3840x2160 display scaled to 150% is not
/// told 2560x1440) and the game's window and its swap chain are the size they show, never
/// stretched by the display's scaling.
fn dpi_aware() -> std::result::Result<(), std::io::Error> {
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    // SAFETY: a plain call on this process, made before it has any window.
    if unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn main() -> Result<()> {
    tempo_core::restart::keep_environment();
    let dpi = dpi_aware();
    let cli = Cli::parse();
    let from_settings = match &cli.command {
        Command::Run(RunArgs { exe, .. }) => launch_settings(exe),
        Command::Benchmark { exe, .. } => {
            for (var, value) in benchmark::VARIABLES {
                // SAFETY: before any thread of this process is started and before anything reads
                // the environment (as `default_switches`).
                unsafe { std::env::set_var(var, value) };
            }
            launch_settings(exe)
        }
        _ => Vec::new(),
    };
    let safe = safe_mode();
    default_switches();
    agility::choose();
    tempo_core::logging::init();
    if safe {
        tracing::info!(
            "safe mode: the upscaler, frame generation and Reflex are off for this run and no mod is loaded, whatever the settings say"
        );
    }
    if let Err(why) = dpi {
        tracing::warn!(
            "the process is not per-monitor DPI aware ({why}): Windows' display scaling may shrink the default output size and stretch the window"
        );
    }
    for stranger in tempo_switch::strangers() {
        let name = &stranger.name;
        match (stranger.retired, stranger.near) {
            (Some(became), _) => {
                tracing::warn!("{name} is set, and it is no switch any more: {became}")
            }
            (None, Some(near)) => tracing::warn!(
                "{name} is set, and no switch has that name: {near} is the nearest (docs/switches.md lists them)"
            ),
            (None, None) => tracing::warn!(
                "{name} is set, and no switch has that name (docs/switches.md lists them)"
            ),
        }
    }
    for (var, value) in from_settings {
        tracing::info!("settings.ini, read at the start: {var}={value}");
    }
    #[cfg(feature = "pgo-gen")]
    pgo_writer();
    tempo_tracy::thread_name("tempo-main");
    tempo_tracy::wait_for_profiler();
    match cli.command {
        Command::Inspect {
            file,
            imports,
            exports,
        } => inspect::run(&file, imports, exports),
        Command::Census {
            paths,
            strict,
            missing,
        } => census::run(paths, strict, missing),
        Command::Paired {
            log,
            from,
            to,
            draws_from,
            draws_to,
        } => paired::run(
            &log,
            paired::Kept {
                from,
                to,
                draws_from,
                draws_to,
            },
        ),
        Command::LibExports { lib, list } => inspect::lib_exports(&lib, list),
        Command::ShaderInfo {
            paths,
            verbose,
            disasm,
        } => shader::run(paths, verbose || disasm, disasm),
        Command::Translate {
            paths,
            validate,
            pipelines,
            list,
            jobs,
            record,
            against,
            rr_variant,
            joined,
            renderer,
            mnemonics,
        } => {
            // `TEMPO_VIEW_LIMIT=<null slot>`: translate as on a host whose view heap is capped
            // there, with the end of the title's slots that follows from it.
            if let Some(n) = std::env::var("TEMPO_VIEW_LIMIT")
                .ok()
                .and_then(|v| v.parse().ok())
            {
                tempo_hle::translate_as_host(n);
            }
            let asked = translate::Asked {
                validate,
                pipelines,
                list,
                jobs,
                record,
                against,
                rr_variant,
                joined,
                renderer,
                mnemonics,
            };
            translate::run(paths, asked)
        }
        Command::Pairs {
            list,
            paths,
            renderer,
            pipelines,
        } => pairs::run(&list, paths, renderer, pipelines),
        Command::Run(args) => run_title(args, None),
        Command::Benchmark { exe, scenes } => run_title(
            RunArgs {
                exe,
                unimplemented: Unimplemented::Trap,
                strict: false,
                execute: true,
                console: None,
                stream_budget: None,
                card_budget: None,
                profile: None,
                title_args: Vec::new(),
            },
            Some(benchmark::Asked::read(scenes.as_deref())?),
        ),
        Command::Precompile => precompile::run(),
        Command::Textures {
            game,
            to,
            only,
            effort,
            check,
        } => textures::run(textures::Asked {
            from: game,
            to,
            only,
            effort: match effort {
                PackEffort::Fast => tempo_gpu::directstorage::Effort::Fastest,
                PackEffort::Default => tempo_gpu::directstorage::Effort::Default,
                PackEffort::Small => tempo_gpu::directstorage::Effort::BestRatio,
            },
            check,
        }),
        Command::Check => check::run(),
        Command::ProbeMemory { shader } => {
            let shader = shader.map(std::fs::read).transpose()?;
            for line in tempo_gpu::memprobe::run(shader) {
                println!("{line}");
            }
            Ok(())
        }
        Command::NvProfile => {
            let said = tempo_gpu::nvprofile::set().map_err(anyhow::Error::msg)?;
            println!("{said}");
            Ok(())
        }
        Command::Config => show_config(),
    }
}

/// `tempo run`, and with `benchmark` `tempo benchmark`.
fn run_title(args: RunArgs, benchmark: Option<benchmark::Asked>) -> Result<()> {
    let RunArgs {
        exe,
        unimplemented,
        strict,
        execute,
        console,
        stream_budget,
        card_budget,
        profile,
        title_args,
    } = args;
    // What the command line leaves out, the variables say: the settings file's rows
    // (`launch_settings`), or the environment.
    let console = match console {
        Some(console) => console,
        None => {
            asked("TEMPO_CONSOLE", |v| Console::from_str(v, true).ok())?.unwrap_or(Console::SeriesX)
        }
    };
    let megabytes = |v: &str| match v {
        "0" | "off" => Some(None),
        v => v.parse::<u64>().ok().map(Some),
    };
    let stream_budget = match stream_budget {
        Some(mb) => Some(mb),
        None => asked("TEMPO_STREAM_BUDGET", megabytes)?.flatten(),
    };
    let card_budget = match card_budget {
        Some(mb) => Some(mb),
        None => asked("TEMPO_CARD_BUDGET", megabytes)?.flatten(),
    };
    if execute {
        // Before the D3D12 device and Streamline are made in `run`.
        mfg::load();
        // Before the title's image is loaded.
        mods::load();
    }
    run::run(
        &exe,
        unimplemented,
        strict,
        execute,
        run::Launch {
            console,
            stream_budget,
            card_budget,
            profile: profile.as_deref(),
            benchmark,
        },
        &title_args,
    )
}

fn show_config() -> Result<()> {
    let cfg = tempo_core::Config::load()?;
    let game = match &cfg.game_dir {
        Some(p) if p.exists() => format!("{}", p.display()),
        Some(p) => format!("{}  (does not exist)", p.display()),
        None => "(not set)".to_owned(),
    };
    println!("game_dir    : {game}");
    println!("cache_dir   : {}", cfg.cache_dir.display());
    println!("data_dir    : {}", cfg.data_dir.display());
    for p in cfg.game_dir.iter().chain([&cfg.cache_dir, &cfg.data_dir]) {
        if let Err(e) = tempo_core::ensure_outside_repo(p) {
            println!("POLICY VIOLATION: {e}");
        }
    }
    Ok(())
}

/// Paths given on the command line, or the game directory (`TEMPO_GAME_DIR`).
pub(crate) fn default_paths(paths: Vec<PathBuf>) -> Result<Vec<PathBuf>> {
    if !paths.is_empty() {
        return Ok(paths);
    }
    let game = tempo_core::Config::load()?.game_dir;
    anyhow::ensure!(
        game.is_some(),
        "no paths given and TEMPO_GAME_DIR is not set"
    );
    Ok(game.into_iter().collect())
}
