//! The offline batch: every shader found goes through the translator, and
//! what it cannot handle yet is tallied (decision 0003).

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::Result;
use tempo_shader::emit::host::{self, Host};
use tempo_shader::emit::{self, validator::Validator};
use tempo_shader::structure::{self, Atom, LaneExit};
use tempo_shader::{
    Container, FourCC, HwStage, NativeProgram, RootType, ShaderError, ir, native::StageIo,
    native_programs,
};
use tempo_shader::{io, resource};

use crate::shader::{MAX_FILE, Source, sources};
use tempo_hle::modules::d3d12x::shader_replace;

#[derive(Default)]
struct Tally {
    containers: usize,
    duplicates: usize,
    programs: usize,
    translated: usize,
    instructions: usize,
    structured: usize,
    vector: usize,
    guarded: usize,
    /// Guards that read a mask the pass cannot see into.
    opaque: usize,
    lane_branches: usize,
    uniform_branches: usize,
    tracked: usize,
    loaded: usize,
    built: usize,
    constant: usize,
    /// Descriptors and scalar accesses with a computed address term.
    dynamic: usize,
    scalar: usize,
    used: usize,
    /// Used-resource entries whose root parameter no descriptor traces
    /// to, by resource and root type.
    untraced_used: BTreeMap<String, usize>,
    /// Root parameters descriptors trace to that no used entry names.
    unlisted: usize,
    /// With [`Asked::mnemonics`]: by instruction name and modifiers (`gfx10::form`), the
    /// programs that hold it and how many times they do.
    mnemonics: BTreeMap<String, [usize; 2]>,
    /// Vertex and pixel programs, and those whose I/O was raised.
    io_programs: usize,
    io_raised: usize,
    interpolated: usize,
    vertex_values: usize,
    /// Exports by target kind.
    exports: BTreeMap<&'static str, usize>,
    /// Exports still packed as f16 pairs after the export patch.
    compressed: usize,
    /// Vertex and pixel programs every earlier stage handled, and how far
    /// emission got with them.
    emit_programs: usize,
    emitted: usize,
    validated: usize,
    pipelines: usize,
    /// The same for compute programs.
    cs_programs: usize,
    cs_emitted: usize,
    cs_validated: usize,
    cs_pipelines: usize,
    /// The same for mesh programs.
    ms_programs: usize,
    ms_emitted: usize,
    ms_validated: usize,
    ms_pipelines: usize,
    /// Programs whose code was replaced by our own (`shader_replace`).
    replaced: usize,
    /// Pixel programs emitted whose killed lanes go on with their quad, their kills (a quad
    /// without a live lane leaves there; every lane goes on), and those translated with
    /// killed lanes leaving at the kill, as before (`structure::without_live_quads`).
    live_quads: usize,
    live_quad_kills: [usize; 2],
    live_quads_before: usize,
    /// Compute programs emitted as console waves in two host waves that meet around their LDS
    /// accesses (`emit::HostShader::lds_meetings`), and their meetings made and left out.
    lds_split: usize,
    lds_meetings: [usize; 2],
    /// Programs that read tables' constant views through root CBVs of their
    /// own (`emit::HostShader::promoted_cbvs`) and the views, by stage
    /// (vertex, pixel, compute, mesh); and the programs whose root signature
    /// dwords are past their stage's share (`emit::root_budget`), with the
    /// most a program takes.
    promoted: [[usize; 2]; 4],
    /// Likewise for tables' images read through one-view tables of their own
    /// (`emit::HostShader::promoted_images`).
    promoted_images: [[usize; 2]; 4],
    /// Likewise for tables' texture UAVs (`emit::HostShader::promoted_uavs`).
    promoted_uavs: [[usize; 2]; 4],
    /// Pixel programs the host tests depth and stencil before: because the
    /// console does, and because they have no effects
    /// (`emit::early_depth_lowered`).
    early_depth: [usize; 2],
    /// Programs whose scalar buffer loads read raw views 4 or 2 dwords at
    /// once, and those loads of 4 and of 2 (`emit::smem_chunks_lowered`).
    smem_chunks: [usize; 3],
    /// Programs the clean-up's integer bounds changed, the instructions
    /// whose value they gave, and those made one cast or clamp for two
    /// (`emit::int_range_done`).
    int_range: [usize; 3],
    /// Programs `TEMPO_F16_MATH` changed, and what it saw and did in all it looked at
    /// (`emit::half_math_done`).
    half_math: [usize; 6],
    past_budget: [usize; 4],
    most_dwords: [u32; 4],
    /// Per stage (vertex, pixel, compute, mesh): instructions after the
    /// clean-up, and raw buffer loads among them (`emit::size_emitted`).
    size: [[usize; 2]; 4],
    /// Per stage: the programs whose clean-up ran as `Standard`, `WideLoads`,
    /// `Balanced` and a profile named for them; then, of the values a thread
    /// holds at once after the clean-up, their sum over the programs, the
    /// most, the programs with 64 or more, and the programs
    /// (`emit::pressure_seen`).
    pressure: [[usize; 8]; 4],
    /// Reason → programs stopped by it, and the first one.
    failed: BTreeMap<String, (usize, String)>,
    /// With `--list`: one line per program and outcome.
    list: bool,
    lines: Vec<String>,
    /// With `--record` or `--against`: each program's outcome ([`Outcome`]), and the hash of the
    /// DXIL the program being translated came to (before validation, which signs it).
    recording: bool,
    record: Vec<(String, Outcome)>,
    dxil: Option<blake3::Hash>,
}

impl Tally {
    fn fail(&mut self, reason: String, example: impl FnOnce() -> String) {
        if self.list {
            let e = example();
            self.lines.push(format!("{e}  {reason}"));
            self.failed.entry(reason).or_insert((0, e)).0 += 1;
            return;
        }
        self.failed
            .entry(reason)
            .or_insert_with(|| (0, example()))
            .0 += 1;
    }

    /// An empty tally for one program, or one form of it, listing and recording as this one.
    fn fresh(&self) -> Tally {
        Tally {
            list: self.list,
            recording: self.recording,
            ..Tally::default()
        }
    }

    /// `other`'s counts, of a form of this tally's program that stands: its DXIL too.
    fn take(&mut self, other: Tally) {
        if other.dxil.is_some() {
            self.dxil = other.dxil;
        }
        self.merge(other);
    }

    fn merge(&mut self, other: Tally) {
        self.containers += other.containers;
        self.duplicates += other.duplicates;
        self.programs += other.programs;
        self.translated += other.translated;
        self.instructions += other.instructions;
        self.structured += other.structured;
        self.vector += other.vector;
        self.guarded += other.guarded;
        self.opaque += other.opaque;
        self.lane_branches += other.lane_branches;
        self.uniform_branches += other.uniform_branches;
        self.tracked += other.tracked;
        self.loaded += other.loaded;
        self.built += other.built;
        self.constant += other.constant;
        self.dynamic += other.dynamic;
        self.scalar += other.scalar;
        self.used += other.used;
        for (k, n) in other.untraced_used {
            *self.untraced_used.entry(k).or_default() += n;
        }
        self.unlisted += other.unlisted;
        for (name, [programs, times]) in other.mnemonics {
            let all = self.mnemonics.entry(name).or_default();
            all[0] += programs;
            all[1] += times;
        }
        self.io_programs += other.io_programs;
        self.io_raised += other.io_raised;
        self.interpolated += other.interpolated;
        self.vertex_values += other.vertex_values;
        self.compressed += other.compressed;
        self.emit_programs += other.emit_programs;
        self.emitted += other.emitted;
        self.validated += other.validated;
        self.pipelines += other.pipelines;
        self.cs_programs += other.cs_programs;
        self.cs_emitted += other.cs_emitted;
        self.cs_validated += other.cs_validated;
        self.cs_pipelines += other.cs_pipelines;
        self.ms_programs += other.ms_programs;
        self.ms_emitted += other.ms_emitted;
        self.ms_validated += other.ms_validated;
        self.ms_pipelines += other.ms_pipelines;
        self.replaced += other.replaced;
        self.live_quads += other.live_quads;
        self.live_quad_kills[0] += other.live_quad_kills[0];
        self.live_quad_kills[1] += other.live_quad_kills[1];
        self.live_quads_before += other.live_quads_before;
        self.lds_split += other.lds_split;
        self.lds_meetings[0] += other.lds_meetings[0];
        self.lds_meetings[1] += other.lds_meetings[1];
        self.early_depth[0] += other.early_depth[0];
        self.early_depth[1] += other.early_depth[1];
        for k in 0..3 {
            self.smem_chunks[k] += other.smem_chunks[k];
            self.int_range[k] += other.int_range[k];
        }
        for (sum, n) in self.half_math.iter_mut().zip(other.half_math) {
            *sum += n;
        }
        for k in 0..4 {
            self.promoted[k][0] += other.promoted[k][0];
            self.promoted[k][1] += other.promoted[k][1];
            self.promoted_images[k][0] += other.promoted_images[k][0];
            self.promoted_images[k][1] += other.promoted_images[k][1];
            self.promoted_uavs[k][0] += other.promoted_uavs[k][0];
            self.promoted_uavs[k][1] += other.promoted_uavs[k][1];
            self.past_budget[k] += other.past_budget[k];
            self.most_dwords[k] = self.most_dwords[k].max(other.most_dwords[k]);
            self.size[k][0] += other.size[k][0];
            self.size[k][1] += other.size[k][1];
            for n in [0, 1, 2, 3, 4, 6, 7] {
                self.pressure[k][n] += other.pressure[k][n];
            }
            self.pressure[k][5] = self.pressure[k][5].max(other.pressure[k][5]);
        }
        for (k, n) in other.exports {
            *self.exports.entry(k).or_default() += n;
        }
        self.lines.extend(other.lines);
        self.record.extend(other.record);
        for (reason, (n, example)) in other.failed {
            self.failed.entry(reason).or_insert((0, example)).0 += n;
        }
    }
}

/// The optional checks after emission, one set per thread.
struct Checks {
    validator: Option<Validator>,
    host: Option<(Host, emit::HostShader)>,
}

/// What `tempo translate` is asked to do besides translating.
pub struct Asked {
    pub validate: bool,
    pub pipelines: bool,
    pub list: bool,
    pub jobs: Option<usize>,
    /// The file each program's outcome is written to.
    pub record: Option<PathBuf>,
    /// A file written so before, the outcomes are compared with.
    pub against: Option<PathBuf>,
    /// Programs that have a Ray Reconstruction variant are translated as it
    /// (`emit::translate_rr_variant`).
    pub rr_variant: bool,
    /// Programs with a form of joined thread groups are translated as it (`emit::as_joined`).
    pub joined: bool,
    /// Every program is translated as the renderer form
    /// (`emit::as_renderer_form`).
    pub renderer: bool,
    /// Count the programs' instructions by name, and translate none.
    pub mnemonics: bool,
}

/// [`Asked::rr_variant`], for every worker.
static RR_VARIANT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// [`Asked::joined`], for every worker.
static JOINED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// [`Asked::renderer`], for every worker.
static RENDERER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// [`Asked::mnemonics`], for every worker.
static MNEMONICS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn run(paths: Vec<PathBuf>, asked: Asked) -> Result<()> {
    let Asked {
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
    } = asked;
    RR_VARIANT.store(rr_variant, std::sync::atomic::Ordering::Relaxed);
    JOINED.store(joined, std::sync::atomic::Ordering::Relaxed);
    RENDERER.store(renderer, std::sync::atomic::Ordering::Relaxed);
    MNEMONICS.store(mnemonics, std::sync::atomic::Ordering::Relaxed);
    let recording = record.is_some() || against.is_some();
    // Read first: a file that cannot be read stops the run before its minutes are spent.
    let earlier = against
        .as_deref()
        .map(|path| read_record(path).map(|r| (path, r)))
        .transpose()?;
    let paths = crate::default_paths(paths)?;
    // As the layer does, with our replacements (`shader_replace`).
    shader_replace::open().map_err(anyhow::Error::msg)?;
    // `TEMPO_HOST_MAX_WAVE=32`: translate as for a host whose waves have
    // at most 32 lanes (as the runtime does on such a card).
    if let Some(n) = std::env::var("TEMPO_HOST_MAX_WAVE")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        tempo_shader::emit::set_host_max_wave(n);
    }
    // (the census counts the values a thread holds at once)
    tempo_shader::emit::measure_pressure(true);
    let dll = validate.then(Validator::default_path).flatten();
    if validate {
        Validator::load(dll.as_deref()).map_err(anyhow::Error::msg)?;
        println!(
            "validator    {}",
            dll.as_ref()
                .map_or("dxil.dll".into(), |p| p.display().to_string())
        );
    }
    if pipelines {
        Host::new().map_err(anyhow::Error::msg)?;
    }
    let threads =
        jobs.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()));
    // The files are read in batches of about `BATCH` bytes (a larger file alone), and all
    // the threads translate the sources of a batch together: a folder of one container per
    // file (a census) keeps them all busy, as one archive of many records does.
    const BATCH: u64 = 256 << 20;
    let mut seen = HashSet::new();
    let mut total = Tally::default();
    let named = AtomicUsize::new(0);
    // (each thread's checks, kept from one batch to the next: a validator and a device each)
    let kept: std::sync::Mutex<Vec<Checks>> = std::sync::Mutex::new(Vec::new());
    let mut translate_batch = |batch: &[(PathBuf, Vec<u8>)]| {
        let jobs: Vec<(&Path, Source)> = batch
            .iter()
            .flat_map(|(path, data)| sources(data).into_iter().map(move |s| (path.as_path(), s)))
            .collect();
        // Each source opened, then the first one with each code in the walk's order (the
        // one translated, the others listed as its duplicates), whichever thread ends first.
        let mut opened: Vec<Option<Opened>> = jobs.iter().map(|_| None).collect();
        for found in spread(threads, jobs.len(), Vec::new, |found, i| {
            found.push((i, open_source(&jobs[i].1)));
        }) {
            for (i, o) in found {
                opened[i] = Some(o);
            }
        }
        let opened: Vec<Opened> = opened.into_iter().map(|o| o.expect("opened")).collect();
        let first: Vec<bool> = opened
            .iter()
            .map(|o| o.code.is_none_or(|code| seen.insert(code)))
            .collect();
        let tallies = spread(
            threads,
            jobs.len(),
            || {
                if tempo_tracy::ON {
                    let n = named.fetch_add(1, Ordering::Relaxed);
                    tempo_tracy::thread_name(&format!("tempo-translate-{n}"));
                }
                let t = Tally {
                    list,
                    recording,
                    ..Tally::default()
                };
                let kept = kept.lock().unwrap_or_else(|e| e.into_inner()).pop();
                let checks = kept.unwrap_or_else(|| Checks {
                    validator: validate
                        .then(|| Validator::load(dll.as_deref()).ok())
                        .flatten(),
                    host: pipelines
                        .then(|| Host::new().ok().map(|h| (h, host::stub_ps())))
                        .flatten(),
                });
                (t, checks)
            },
            |(t, checks), i| {
                let (path, source) = &jobs[i];
                translate(source, &opened[i], first[i], path, t, checks);
            },
        );
        for (t, checks) in tallies {
            total.merge(t);
            kept.lock().unwrap_or_else(|e| e.into_inner()).push(checks);
        }
    };
    let mut batch: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut size = 0;
    for root in &paths {
        for entry in walkdir::WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
        {
            let len = entry.metadata().map_or(0, |m| m.len());
            if !entry.file_type().is_file() || len > MAX_FILE {
                continue;
            }
            let Ok(data) = std::fs::read(entry.path()) else {
                continue;
            };
            batch.push((entry.into_path(), data));
            size += len;
            if size >= BATCH {
                translate_batch(&batch);
                batch.clear();
                size = 0;
            }
        }
    }
    translate_batch(&batch);
    let t = total;
    println!(
        "containers   {} ({} duplicates skipped)",
        t.containers, t.duplicates
    );
    if mnemonics {
        println!(
            "programs     {} ({} failed to decode)",
            t.programs,
            t.failed.values().map(|f| f.0).sum::<usize>()
        );
        println!("{:<44} {:>8} {:>10}", "instruction", "programs", "times");
        for (name, [programs, times]) in &t.mnemonics {
            println!("{name:<44} {programs:>8} {times:>10}");
        }
        return Ok(());
    }
    println!(
        "programs     {} translated of {} ({} IR instructions)",
        t.translated, t.programs, t.instructions
    );
    println!(
        "structured   {} of {} ({} vector instructions, {} guarded, {} on opaque masks; \
         branches {} per lane, {} uniform)",
        t.structured,
        t.translated,
        t.vector,
        t.guarded,
        t.opaque,
        t.lane_branches,
        t.uniform_branches
    );
    println!(
        "resources    {} of {} tracked (descriptors {} loaded, {} built, {} constant; \
         {} scalar accesses; {} with a computed term)",
        t.tracked, t.translated, t.loaded, t.built, t.constant, t.scalar, t.dynamic
    );
    println!(
        "  used-resource entries {}: {} not traced {:?}; {} traced parameters not listed",
        t.used,
        t.untraced_used.values().sum::<usize>(),
        t.untraced_used,
        t.unlisted
    );
    println!(
        "I/O          {} of {} vertex and pixel programs raised ({} interpolations, \
         {} vertex values; exports {:?}, {} still f16 pairs)",
        t.io_raised, t.io_programs, t.interpolated, t.vertex_values, t.exports, t.compressed
    );
    println!(
        "DXIL         {} emitted of {} vertex and pixel programs; {} validated, {} pipelines",
        t.emitted, t.emit_programs, t.validated, t.pipelines
    );
    println!(
        "             {} emitted of {} compute programs; {} validated, {} pipelines",
        t.cs_emitted, t.cs_programs, t.cs_validated, t.cs_pipelines
    );
    println!(
        "             {} emitted of {} mesh programs; {} validated, {} pipelines",
        t.ms_emitted, t.ms_programs, t.ms_validated, t.ms_pipelines
    );
    println!(
        "live quads   {} pixel programs whose killed lanes go on with their quad ({} kills a quad \
         without a live lane leaves at, {} every lane goes on past; listed with --list); {} \
         translated with them leaving at the kill, as before",
        t.live_quads, t.live_quad_kills[0], t.live_quad_kills[1], t.live_quads_before
    );
    println!(
        "early depth  {} pixel programs tested before they run as the console tests them, {} more \
         because they have no effect the test could come after",
        t.early_depth[0], t.early_depth[1]
    );
    println!(
        "scalar loads {} programs read raw views by loads of 4 dwords ({}) and of 2 ({}) where loads of \
         one did",
        t.smem_chunks[0], t.smem_chunks[1], t.smem_chunks[2]
    );
    println!(
        "integer bounds {} programs: {} clamps, masks, maxima or tests of wrapping the bounds of their \
         operands make needless, {} casts or clamps made one of two",
        t.int_range[0], t.int_range[1], t.int_range[2]
    );
    let [programs, floats, full, unbound, done, conversions] = t.half_math;
    if floats > 0 {
        println!(
            "16-bit math  {programs} programs: of {floats} float operations {full} go into a place, a \
             direction or a distance, {unbound} have no bound known, {done} are done in 16 bits at \
             {conversions} conversions"
        );
    }
    println!(
        "code         instructions after the clean-up (raw buffer loads among them): {} ({}) vertex, {} ({}) \
         pixel, {} ({}) compute, {} ({}) mesh",
        t.size[0][0],
        t.size[0][1],
        t.size[1][0],
        t.size[1][1],
        t.size[2][0],
        t.size[2][1],
        t.size[3][0],
        t.size[3][1]
    );
    for (k, stage) in ["vertex", "pixel", "compute", "mesh"].iter().enumerate() {
        let [standard, wide, balanced, named, held, most, many, programs] = t.pressure[k];
        let programs = programs.max(1);
        println!(
            "code         {stage} profiles: {standard} standard, {wide} wide loads, {balanced} balanced, \
             {named} named; values a thread holds at once after the clean-up: {:.1} a program, {most} at \
             most, 64 or more in {many}",
            held as f64 / programs as f64
        );
    }
    println!(
        "LDS meetings {} compute programs whose console waves are two host waves meeting around their \
         LDS accesses: {} meetings made, {} left out where no LDS write lies since they met (listed with --list)",
        t.lds_split, t.lds_meetings[0], t.lds_meetings[1]
    );
    println!(
        "promoted     tables' views read as constants through root CBVs of their own: {} vertex programs ({} views), \
         {} pixel ({}), {} compute ({}), {} mesh ({}); tables' images through one-view tables of their own: {} \
         vertex ({}), {} pixel ({}), {} compute ({}), {} mesh ({}); tables' texture UAVs likewise: {} pixel ({}), \
         {} compute ({}); root signature dwords past the stage's share \
         (28, 36, 64, 28), with or without them: {} {} {} {} programs, the most {} {} {} {}",
        t.promoted[0][0],
        t.promoted[0][1],
        t.promoted[1][0],
        t.promoted[1][1],
        t.promoted[2][0],
        t.promoted[2][1],
        t.promoted[3][0],
        t.promoted[3][1],
        t.promoted_images[0][0],
        t.promoted_images[0][1],
        t.promoted_images[1][0],
        t.promoted_images[1][1],
        t.promoted_images[2][0],
        t.promoted_images[2][1],
        t.promoted_images[3][0],
        t.promoted_images[3][1],
        t.promoted_uavs[1][0],
        t.promoted_uavs[1][1],
        t.promoted_uavs[2][0],
        t.promoted_uavs[2][1],
        t.past_budget[0],
        t.past_budget[1],
        t.past_budget[2],
        t.past_budget[3],
        t.most_dwords[0],
        t.most_dwords[1],
        t.most_dwords[2],
        t.most_dwords[3],
    );
    let [_, refused, untranslated] = shader_replace::counts();
    println!(
        "replaced     {} programs by our own code; {refused} replacements refused, {untranslated} for programs that do not translate",
        t.replaced
    );
    let mut lines = t.lines;
    lines.sort();
    for l in lines {
        println!("{l}");
    }
    let mut failed: Vec<_> = t.failed.into_iter().collect();
    failed.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
    for (reason, (n, example)) in failed {
        println!("  {n:>7}  {reason}  (e.g. {example})");
    }
    let outcomes: BTreeMap<String, Outcome> = t.record.into_iter().collect();
    if let Some(path) = &record {
        write_record(path, &outcomes)?;
        println!(
            "record       {} programs written to {}",
            outcomes.len(),
            path.display()
        );
    }
    if let Some((path, earlier)) = earlier {
        compare_records(path, &earlier, &outcomes, list);
    }
    Ok(())
}

/// What one program came to, in a record (`--record`): the hash of its DXIL, or the reasons
/// it was not emitted.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    Dxil(String),
    Fails(String),
}

impl Outcome {
    /// A program's outcome from its tally: its DXIL if one was made, else its failures.
    fn of(t: &Tally) -> Self {
        match t.dxil {
            Some(hash) => Self::Dxil(hash.to_hex()[..16].to_owned()),
            None => {
                let reasons: Vec<&str> = t.failed.keys().map(String::as_str).collect();
                Self::Fails(reasons.join("; "))
            }
        }
    }

    fn parse(text: &str) -> Option<Self> {
        if let Some(hash) = text.strip_prefix("dxil ") {
            Some(Self::Dxil(hash.to_owned()))
        } else {
            text.strip_prefix("fails ")
                .map(|why| Self::Fails(why.to_owned()))
        }
    }
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Dxil(hash) => write!(f, "dxil {hash}"),
            Self::Fails(why) => write!(f, "fails {why}"),
        }
    }
}

/// The record's file: a comment naming the translator's sources, then one line per program,
/// `<container hash> <program> <stage>`, a tab and its [`Outcome`], in the keys' order.
fn write_record(path: &Path, outcomes: &BTreeMap<String, Outcome>) -> Result<()> {
    let mut text = format!(
        "# tempo translate record; translator sources {}\n",
        blake3::Hash::from(tempo_shader::SOURCES_HASH).to_hex()
    );
    for (key, outcome) in outcomes {
        text.push_str(&format!("{key}\t{outcome}\n"));
    }
    std::fs::write(path, text).map_err(|e| anyhow::anyhow!("record {}: {e}", path.display()))
}

fn read_record(path: &Path) -> Result<BTreeMap<String, Outcome>> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| anyhow::anyhow!("record {}: {e}", path.display()))?;
    let mut outcomes = BTreeMap::new();
    for (n, line) in text.lines().enumerate() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let parsed = line
            .split_once('\t')
            .and_then(|(key, outcome)| Some((key.to_owned(), Outcome::parse(outcome)?)));
        let Some((key, outcome)) = parsed else {
            anyhow::bail!(
                "record {} line {}: not a program's outcome: {line}",
                path.display(),
                n + 1
            );
        };
        outcomes.insert(key, outcome);
    }
    Ok(outcomes)
}

/// This run's outcomes against an earlier record: how many are the same and, by kind, those
/// that are not (each, with `--list`; the first ones otherwise).
fn compare_records(
    path: &Path,
    earlier: &BTreeMap<String, Outcome>,
    now: &BTreeMap<String, Outcome>,
    list: bool,
) {
    const KINDS: [&str; 6] = [
        "changed",
        "translated now",
        "no longer translated",
        "failing otherwise",
        "new",
        "gone",
    ];
    let mut kinds: [Vec<String>; 6] = Default::default();
    let mut same = 0;
    for (key, outcome) in now {
        let kind = match (earlier.get(key), outcome) {
            (Some(before), _) if before == outcome => {
                same += 1;
                continue;
            }
            (Some(Outcome::Dxil(_)), Outcome::Dxil(_)) => 0,
            (Some(Outcome::Fails(_)), Outcome::Dxil(_)) => 1,
            (Some(Outcome::Dxil(_)), Outcome::Fails(_)) => 2,
            (Some(Outcome::Fails(_)), Outcome::Fails(_)) => 3,
            (None, _) => 4,
        };
        kinds[kind].push(format!("{key}\t{outcome}"));
    }
    kinds[5] = earlier
        .iter()
        .filter(|(key, _)| !now.contains_key(*key))
        .map(|(key, outcome)| format!("{key}\t{outcome}"))
        .collect();
    let counts: Vec<String> = KINDS
        .iter()
        .zip(&kinds)
        .map(|(kind, keys)| format!("{} {kind}", keys.len()))
        .collect();
    println!(
        "against      {}: {same} programs the same, {}",
        path.display(),
        counts.join(", ")
    );
    const SHOWN: usize = 20;
    for (kind, keys) in KINDS.iter().zip(&kinds) {
        let shown = if list {
            keys.len()
        } else {
            keys.len().min(SHOWN)
        };
        for key in &keys[..shown] {
            println!("  {kind:<20}  {key}");
        }
        if shown < keys.len() {
            println!(
                "  {kind:<20}  ... {} more (all with --list)",
                keys.len() - shown
            );
        }
    }
}

/// A source of a batch, opened: its container's bytes (`None`: a corrupt record) and the hash
/// of its code, the container's DXIL part (`None`: no container or no such part).
struct Opened<'a> {
    bytes: Option<Cow<'a, [u8]>>,
    code: Option<blake3::Hash>,
}

fn open_source<'a>(source: &'a Source<'a>) -> Opened<'a> {
    let bytes = source.bytes();
    let code = bytes
        .as_deref()
        .and_then(|b| Container::parse(b).ok())
        .and_then(|c| c.part(FourCC::DXIL).map(|p| blake3::hash(p.data)));
    Opened { bytes, code }
}

/// `work` on `threads` threads (no more than `items`), each with a state of its own made by
/// `state` and taking the next of the indices `0..items` until none is left; the states.
pub(crate) fn spread<S: Send>(
    threads: usize,
    items: usize,
    state: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, usize) + Sync,
) -> Vec<S> {
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        let running: Vec<_> = (0..threads.min(items))
            .map(|_| {
                s.spawn(|| {
                    let mut own = state();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= items {
                            return own;
                        }
                        work(&mut own, i);
                    }
                })
            })
            .collect();
        running
            .into_iter()
            .map(|t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    })
}

/// Translates `source` ([`open_source`]: `opened`), unless an earlier source of the walk has
/// its code (`first` false): then it is listed as a duplicate.
fn translate(
    source: &Source,
    opened: &Opened,
    first: bool,
    path: &Path,
    t: &mut Tally,
    checks: &mut Checks,
) {
    let example = || format!("{}{}", path.display(), source.label());
    let Some(bytes) = opened.bytes.as_deref() else {
        return t.fail("corrupt record".into(), example);
    };
    // The hash a run's log names the shader by (`hash=` in "first bind",
    // "shader does not translate", "host pipeline refused").
    let hash = blake3::hash(bytes).to_hex()[..16].to_owned();
    let _zone = tempo_tracy::zone!("translate (offline)", "{hash}");
    let example = || format!("{}{} #{hash}", path.display(), source.label());
    t.containers += 1;
    let Ok(container) = Container::parse(bytes) else {
        return t.fail("no DXIL part (SM5 or older)".into(), example);
    };
    let (Some(dxil), Some(code)) = (container.part(FourCC::DXIL).map(|p| p.data), opened.code)
    else {
        return t.fail("no DXIL part (SM5 or older)".into(), example);
    };
    // `~`: the hash of the code alone; containers that differ only around
    // it are translated once, the others listed as duplicates of it.
    let code8 = code.to_hex()[..8].to_owned();
    let example = || format!("{} ~{code8}", example());
    if !first {
        t.duplicates += 1;
        if t.list {
            t.lines.push(format!("{}  duplicate", example()));
        }
        return;
    }
    let programs = match native_programs(dxil) {
        Ok(p) => p,
        Err(e) => return t.fail(e.to_string(), example),
    };
    translate_programs(&container, &hash, programs, &example, t, checks);
}

fn translate_programs(
    container: &Container,
    hash: &str,
    programs: Vec<NativeProgram>,
    example: &dyn Fn() -> String,
    t: &mut Tally,
    checks: &mut Checks,
) {
    for (i, p) in programs.into_iter().enumerate() {
        if MNEMONICS.load(std::sync::atomic::Ordering::Relaxed) {
            t.programs += 1;
            match tempo_shader::gfx10::decode(&p.code) {
                Ok(insts) => {
                    let mut times: BTreeMap<String, usize> = BTreeMap::new();
                    for inst in &insts {
                        let fields = inst.fields(p.wave64);
                        let mut form = tempo_shader::gfx10::form(inst, &fields);
                        // (a sign-extended SDWA source, which the form's name leaves out)
                        if let tempo_shader::gfx10::Fields::Valu(v) = &fields
                            && v.sdwa.is_some_and(|s| s.sext != 0)
                        {
                            form.push_str(" sext");
                        }
                        *times.entry(form).or_default() += 1;
                    }
                    for (name, n) in times {
                        let all = t.mnemonics.entry(name).or_default();
                        all[0] += 1;
                        all[1] += n;
                    }
                }
                Err(e) => t.fail(e.to_string(), || format!("{} {:?}", example(), p.stage)),
            }
            continue;
        }
        let key = format!("{hash} {i} {:?}", p.stage);
        let mut one = t.fresh();
        let joined = JOINED.load(std::sync::atomic::Ordering::Relaxed)
            && u64::from_str_radix(hash, 16).is_ok_and(emit::has_joined);
        let mut translate = || {
            let mut translate =
                || translate_program(container, hash, &p, example, &mut one, checks);
            if joined {
                emit::as_joined(translate)
            } else {
                translate()
            }
        };
        let rr = RR_VARIANT.load(std::sync::atomic::Ordering::Relaxed);
        match (rr, RENDERER.load(std::sync::atomic::Ordering::Relaxed)) {
            (false, false) => translate(),
            (true, false) => emit::as_rr_variant(translate),
            (false, true) => emit::as_renderer_form(translate),
            (true, true) => emit::as_renderer_form(|| emit::as_rr_variant(translate)),
        }
        if t.recording {
            t.record.push((key, Outcome::of(&one)));
        }
        t.merge(one);
    }
}

/// [`translate_programs`] of one program, in the forms the layer tries (`emit::translate`):
/// its listed structure walks as host ray queries, with the code of their candidate bodies
/// that assumes one candidate for the wave taken per lane (`emit::sites::with_own_lanes`), and
/// with its walks where that form does not translate. `t` is the program's own tally: the
/// counts of the form that stands.
fn translate_program(
    container: &Container,
    hash: &str,
    p: &NativeProgram,
    example: &dyn Fn() -> String,
    t: &mut Tally,
    checks: &mut Checks,
) {
    let _zone = tempo_tracy::zone!("translate program", "{:?}", p.stage);
    t.programs += 1;
    let emitted = match tempo_shader::spill::build(p) {
        Ok(program) => {
            let mut emitted = false;
            if let Some(rays) = emit::sites::substituted(container, p, &program) {
                let mut form = t.fresh();
                if emit::sites::with_own_lanes(container, || {
                    translate_form(container, hash, p, &rays, example, &mut form, checks)
                }) {
                    t.take(form);
                    emitted = true;
                } else if t.list {
                    t.lines.push(format!(
                        "{} {:?}  translated with its walks: its host ray queries do not translate",
                        example(),
                        p.stage
                    ));
                }
            }
            emitted || translate_form(container, hash, p, &program, example, t, checks)
        }
        Err(e) => {
            let reason = match e {
                ShaderError::Unsupported { what, .. } => format!("unsupported: {what}"),
                e => e.to_string(),
            };
            t.fail(reason, || format!("{} {:?}", example(), p.stage));
            false
        }
    };
    if !emitted && let Some(stage) = shader_replace::stage_name(p.stage) {
        // As the layer does: a replacement with an interface of its own made from the layout.
        let replaced =
            shader_replace::without_translation(hash, stage, p).and_then(|mut shader| {
                shader_replace::apply(hash, stage, &mut shader).map(|file| (shader, file))
            });
        match replaced {
            Some((shader, file)) => {
                t.replaced += 1;
                let label = || format!("{} {:?}", example(), p.stage);
                if t.list {
                    t.lines.push(format!(
                        "{}  replaced without a translation by {}",
                        label(),
                        file.display()
                    ));
                }
                check(shader, t, checks, label);
            }
            None => shader_replace::untranslated(hash, stage),
        }
    }
}

/// One form of a program ([`translate_program`]) as `emit::translate_built` takes it: a pixel
/// program whose killed lanes go on with their quad and does not translate so, once more with
/// them leaving at the kill (`structure::without_live_quads`, as programs of other stages are
/// taken). Whether it was emitted; `t`
/// gets the counts of the attempt that stands.
fn translate_form(
    container: &Container,
    hash: &str,
    p: &NativeProgram,
    program: &tempo_shader::ir::Program,
    example: &dyn Fn() -> String,
    t: &mut Tally,
    checks: &mut Checks,
) -> bool {
    if p.stage != HwStage::Ps {
        // Whole-quad mode is a pixel program's: no other stage has a kill that goes on.
        return structure::without_live_quads(|| {
            translate_built(container, hash, p, program, example, t, checks)
        });
    }
    let mut first = t.fresh();
    let emitted = translate_built(container, hash, p, program, example, &mut first, checks);
    if emitted || structure::live_quad_sources(program).is_empty() {
        t.take(first);
        return emitted;
    }
    let mut again = t.fresh();
    let emitted = structure::without_live_quads(|| {
        translate_built(container, hash, p, program, example, &mut again, checks)
    });
    if emitted {
        again.live_quads_before += 1;
        if again.list {
            // (the reason, and where: the example's offset)
            let why = first
                .failed
                .iter()
                .next()
                .map_or(String::new(), |(why, (_, e))| {
                    format!("{why}{}", e.rfind(" at 0x").map_or("", |at| &e[at..]))
                });
            again.lines.push(format!(
                "{} {:?}  killed lanes leave at the kill, as before (going on with their quad: {why})",
                example(),
                p.stage
            ));
        }
    }
    t.take(again);
    emitted
}

/// [`translate_form`] of one attempt: the program's resources, I/O and structure, its emission
/// and the checks asked for. Whether it was emitted.
fn translate_built(
    container: &Container,
    hash: &str,
    p: &NativeProgram,
    program: &tempo_shader::ir::Program,
    example: &dyn Fn() -> String,
    t: &mut Tally,
    checks: &mut Checks,
) -> bool {
    let mut emitted = false;
    t.translated += 1;
    t.instructions += program.blocks.iter().map(|b| b.insts.len()).sum::<usize>();
    // Per-lane descriptors are traced on the per-lane form; its
    // failure is listed after the resources' and I/O's.
    let structured = structure::structure(program);
    let lanes = structured.as_ref().ok();
    let res = match resource::track(program, &p.layout, p.stage, lanes) {
        Ok(r) => {
            tally_resources(p, &r, t);
            Some(r)
        }
        Err(ShaderError::Unsupported { offset, what }) => {
            t.fail(format!("resources: {what}"), || {
                format!("{} {:?} at {offset:#x}", example(), p.stage)
            });
            None
        }
        Err(e) => {
            t.fail(e.to_string(), || format!("{} {:?}", example(), p.stage));
            None
        }
    };
    let graphics = matches!(p.stage, HwStage::Vs | HwStage::Ps);
    let compute = p.stage == HwStage::Cs;
    let mut raised = None;
    if graphics || compute || p.stage == HwStage::Ms {
        t.io_programs += usize::from(graphics);
        match io::raise(program, p) {
            Ok(r) => {
                if graphics {
                    tally_io(&r, t);
                }
                raised = Some(r);
            }
            Err(ShaderError::Unsupported { offset, what }) => t
                .fail(format!("I/O: {what}"), || {
                    format!("{} {:?} at {offset:#x}", example(), p.stage)
                }),
            Err(e) => t.fail(e.to_string(), || format!("{} {:?}", example(), p.stage)),
        }
    }
    let structured = match structured {
        Ok(s) => {
            tally_structured(program, &s, t);
            Some(s)
        }
        Err(e) => {
            let reason = match e {
                ShaderError::Unsupported { what, .. } => format!("structure: {what}"),
                ShaderError::Isa { reason, .. } => format!("structure: {reason}"),
                e => e.to_string(),
            };
            t.fail(reason, || format!("{} {:?}", example(), p.stage));
            None
        }
    };
    if let (Some(r), Some(i), Some(s)) = (res, raised, structured) {
        let label = || format!("{} {:?}", example(), p.stage);
        *counter(t, p.stage, 0) += 1;
        // As the layer does: a program with a replacement is translated with
        // the interface the replacement was made against.
        let replacement = shader_replace::stage_name(p.stage)
            .is_some_and(|stage| shader_replace::has(hash, stage));
        let emitted_shader = if replacement {
            emit::without_promotion(|| emit::emit(container, p, program, &s, &i, &r))
        } else {
            emit::emit(container, p, program, &s, &i, &r)
        };
        match emitted_shader {
            Ok(mut shader) => {
                *counter(t, p.stage, 1) += 1;
                emitted = true;
                if shader.stage == HwStage::Ps {
                    let [console, recovered] = emit::early_depth_lowered();
                    t.early_depth[0] += usize::from(console);
                    t.early_depth[1] += usize::from(recovered);
                }
                let [fours, twos] = emit::smem_chunks_lowered();
                if fours + twos > 0 {
                    t.smem_chunks[0] += 1;
                    t.smem_chunks[1] += fours as usize;
                    t.smem_chunks[2] += twos as usize;
                }
                let [given, simpler] = emit::int_range_done();
                if given + simpler > 0 {
                    t.int_range[0] += 1;
                    t.int_range[1] += given as usize;
                    t.int_range[2] += simpler as usize;
                }
                let halved = emit::half_math_done();
                t.half_math[0] += usize::from(halved[3] > 0);
                for (sum, n) in t.half_math[1..].iter_mut().zip(halved) {
                    *sum += n as usize;
                }
                // Kills whose killed lanes go on with their quad.
                let [by_quad, on] = emit::live_quads_lowered();
                if by_quad + on > 0 {
                    t.live_quads += 1;
                    t.live_quad_kills[0] += by_quad as usize;
                    t.live_quad_kills[1] += on as usize;
                    if t.list {
                        t.lines.push(format!(
                            "{}  killed lanes go on with their quad: {by_quad} kills a quad without a live lane leaves at, {on} every lane goes on past",
                            label()
                        ));
                    }
                }
                if t.list
                    && let StageIo::Cs(cs) = &p.io
                {
                    let [x, y, z] = cs.threads;
                    let console = format!(
                        "wave{} {x}x{y}x{z}, LDS {} B",
                        if p.wave64 { 64 } else { 32 },
                        cs.lds_bytes()
                    );
                    t.lines.push(form_line(&label(), &console, &shader.form));
                }
                if let Some(k) = match shader.stage {
                    HwStage::Vs => Some(0),
                    HwStage::Ps => Some(1),
                    HwStage::Cs => Some(2),
                    HwStage::Ms => Some(3),
                    _ => None,
                } {
                    if !shader.promoted_cbvs.is_empty() {
                        t.promoted[k][0] += 1;
                        t.promoted[k][1] += shader.promoted_cbvs.len();
                    }
                    if !shader.promoted_images.is_empty() {
                        t.promoted_images[k][0] += 1;
                        t.promoted_images[k][1] += shader.promoted_images.len();
                    }
                    if !shader.promoted_uavs.is_empty() {
                        t.promoted_uavs[k][0] += 1;
                        t.promoted_uavs[k][1] += shader.promoted_uavs.len();
                    }
                    let dwords = shader.root_dwords();
                    t.past_budget[k] += usize::from(dwords > emit::root_budget(shader.stage));
                    t.most_dwords[k] = t.most_dwords[k].max(dwords);
                    let [insts, raw] = emit::size_emitted();
                    t.size[k][0] += insts as usize;
                    t.size[k][1] += raw as usize;
                    let [ran, _, held] = emit::pressure_seen();
                    if let Some(n) = (ran as usize).checked_sub(1) {
                        t.pressure[k][n] += 1;
                    }
                    t.pressure[k][4] += held as usize;
                    t.pressure[k][5] = t.pressure[k][5].max(held as usize);
                    t.pressure[k][6] += usize::from(held >= 64);
                    t.pressure[k][7] += 1;
                }
                let [made, left] = shader.lds_meetings;
                if made + left > 0 {
                    t.lds_split += 1;
                    t.lds_meetings[0] += made as usize;
                    t.lds_meetings[1] += left as usize;
                    if t.list {
                        t.lines.push(format!(
                            "{}  LDS meetings: {made} made, {left} left out",
                            label()
                        ));
                    }
                }
                // As the layer does, our own code in place of
                // the translation's; the checks below are then of it.
                let replaced = shader_replace::stage_name(shader.stage)
                    .and_then(|stage| shader_replace::apply(hash, stage, &mut shader));
                if let Some(file) = replaced {
                    t.replaced += 1;
                    if t.list {
                        t.lines
                            .push(format!("{}  replaced by {}", label(), file.display()));
                    }
                }
                check(shader, t, checks, label);
            }
            Err(ShaderError::Unsupported { offset, what }) => t
                .fail(format!("emit: {what}"), || {
                    format!("{} at {offset:#x}", label())
                }),
            Err(e) => t.fail(format!("emit: {e}"), label),
        }
    }
    emitted
}

/// The `--list` line of a compute program's form ([`emit::Form`]): the form that translated,
/// how the console's waves sit in the host's, the wave size required, each place whose value
/// of the console's whole wave was taken over a host wave, and the loops that keep the
/// iteration limit.
fn form_line(label: &str, console: &str, form: &emit::Form) -> String {
    let wave = form
        .wave
        .map_or_else(|| "any".to_owned(), |w| w.to_string());
    let mut line = format!(
        "{label}  form ({console}): {}; {}; host wave {wave}",
        form.name, form.layout
    );
    if !form.per_host_wave.is_empty() {
        let mut places: Vec<String> = Vec::new();
        for &(at, why) in &form.per_host_wave {
            let place = format!("{at:#x} {why}");
            if !places.contains(&place) {
                places.push(place);
            }
        }
        line.push_str(&format!("; per host wave: {}", places.join(", ")));
    }
    if !form.limited.is_empty() {
        let headers: Vec<String> = form.limited.iter().map(|at| format!("{at:#x}")).collect();
        line.push_str(&format!("; loops with the limit: {}", headers.join(", ")));
    }
    if !form.first_thread.is_empty() {
        let entries: Vec<String> = form
            .first_thread
            .iter()
            .map(|at| format!("{at:#x}"))
            .collect();
        line.push_str(&format!("; first thread alone: {}", entries.join(", ")));
    }
    line
}

/// Validates an emitted shader if asked to.
fn check(
    mut shader: emit::HostShader,
    t: &mut Tally,
    checks: &mut Checks,
    label: impl Fn() -> String,
) {
    if t.recording {
        t.dxil = Some(blake3::hash(&shader.dxil));
    }
    if t.list && !shader.half_views.is_empty() {
        t.lines.push(format!(
            "{}  moves halves as unsigned integers through table places {:?} ({} accesses)",
            label(),
            shader.half_views,
            shader.half_accesses
        ));
    }
    if t.list && !shader.slot_views.is_empty() {
        t.lines.push(format!(
            "{}  takes as a view's slot alone the table entries (table, entry) {:?}",
            label(),
            shader.slot_views
        ));
    }
    if t.list && shader.root_srvs.contains(&emit::SLOT_SHIFTS) {
        t.lines
            .push(format!("{}  adds raw view shifts (t253)", label()));
    }
    // `TEMPO_EMIT_DUMP` with `--list`: every emitted shader as a file.
    if t.list
        && let Ok(dir) = std::env::var("TEMPO_EMIT_DUMP")
    {
        let name: String = label()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let _ = std::fs::write(
            format!("{dir}/{}.dxil", &name[name.len().saturating_sub(100)..]),
            &shader.dxil,
        );
    }
    if let Some((h, stub_ps)) = &checks.host {
        let made = match shader.stage {
            HwStage::Vs => h.pipeline(&shader, stub_ps).map(drop),
            HwStage::Cs => h.compute_pipeline(&shader).map(drop),
            HwStage::Ms => h.mesh_pipeline(&shader, stub_ps).map(drop),
            _ => host::stub_vs(&shader).and_then(|vs| h.pipeline(&vs, &shader).map(drop)),
        };
        match made {
            Ok(()) => {
                *counter(t, shader.stage, 3) += 1;
                if t.list {
                    t.lines.push(format!("{}  pipeline created", label()));
                }
            }
            Err(e) => t.fail(format!("pipeline: {e}"), &label),
        }
    }
    let Some(v) = checks.validator.as_mut() else {
        return;
    };
    match v.validate(&mut shader.dxil) {
        Ok(()) => {
            *counter(t, shader.stage, 2) += 1;
            if t.list {
                t.lines.push(format!("{}  validated", label()));
            }
        }
        Err(text) => {
            let first = text
                .lines()
                .find(|l| l.contains("error"))
                .unwrap_or(text.lines().next().unwrap_or(""))
                .to_owned();
            if let Ok(dir) = std::env::var("TEMPO_EMIT_DUMP") {
                let n = t
                    .failed
                    .get(&format!("validator: {first}"))
                    .map_or(0, |f| f.0);
                if n < 3 {
                    let name = format!(
                        "{dir}/{}_{n}",
                        first
                            .chars()
                            .filter(char::is_ascii_alphanumeric)
                            .take(40)
                            .collect::<String>()
                    );
                    let _ = std::fs::write(format!("{name}.dxil"), &shader.dxil);
                    let _ = std::fs::write(format!("{name}.txt"), format!("{}\n{text}", label()));
                }
            }
            t.fail(format!("validator: {first}"), label);
        }
    }
}

/// Emission counts of `stage`'s kind: 0 programs, 1 emitted, 2 validated,
/// 3 pipelines.
fn counter(t: &mut Tally, stage: HwStage, k: usize) -> &mut usize {
    let [a, b, c, d] = match stage {
        HwStage::Cs => [
            &mut t.cs_programs,
            &mut t.cs_emitted,
            &mut t.cs_validated,
            &mut t.cs_pipelines,
        ],
        HwStage::Ms => [
            &mut t.ms_programs,
            &mut t.ms_emitted,
            &mut t.ms_validated,
            &mut t.ms_pipelines,
        ],
        _ => [
            &mut t.emit_programs,
            &mut t.emitted,
            &mut t.validated,
            &mut t.pipelines,
        ],
    };
    [a, b, c, d].into_iter().nth(k).expect("0 to 3")
}

fn tally_io(r: &io::Io, t: &mut Tally) {
    t.io_raised += 1;
    for (_, i) in &r.interps {
        match i {
            io::Interp::Interpolated { .. } => t.interpolated += 1,
            io::Interp::Vertex { .. } => t.vertex_values += 1,
            io::Interp::Weighted { .. } => t.interpolated += 1,
        }
    }
    for e in &r.exports {
        let kind = match e.target {
            io::Target::Color(_) => "color",
            io::Target::Depth => "depth",
            io::Target::Null => "null",
            io::Target::Position(_) => "position",
            io::Target::Param { .. } => "param",
            io::Target::Unread => "unread param",
            io::Target::Primitive => "primitive",
            io::Target::PrimitiveParam { .. } => "primitive param",
        };
        *t.exports.entry(kind).or_default() += 1;
        t.compressed += usize::from(e.compressed);
    }
}

fn tally_resources(p: &NativeProgram, r: &resource::Resources, t: &mut Tally) {
    t.tracked += 1;
    t.scalar += r.scalar.len();
    t.dynamic += r.scalar.iter().filter(|s| s.1.dynamic.is_some()).count();
    let address = |load| r.scalar.iter().find(|s| s.0 == load).map(|s| s.1);
    let mut traced = HashSet::new();
    for leaf in r.descriptors.iter().flat_map(|d| d.source.leaves()) {
        let a = match *leaf {
            resource::Source::Loaded { load, .. } | resource::Source::Fetched { load, .. } => {
                t.loaded += 1;
                address(load)
            }
            resource::Source::Built { address, .. } => {
                t.built += 1;
                t.dynamic += usize::from(address.dynamic.is_some());
                Some(address)
            }
            resource::Source::Constant(_) => {
                t.constant += 1;
                None
            }
            resource::Source::Phi { .. }
            | resource::Source::Select { .. }
            | resource::Source::Lanes { .. }
            | resource::Source::LanePhi { .. } => {
                unreachable!("leaves are no phis, selects or per-lane choices")
            }
        };
        // Heaps hold dynamic resources, which no used entry lists; code
        // tables are no root parameter.
        if let Some(a) = a
            && a.param != resource::CODE
            && !matches!(
                p.layout[a.param].root,
                RootType::ResourceHeap | RootType::SamplerHeap
            )
        {
            traced.insert(p.layout[a.param].user_data);
        }
    }
    // Root constants are listed as a CBV, read straight from the SGPRs.
    traced.extend(
        r.params
            .iter()
            .map(|&(_, param, _)| &p.layout[param])
            .filter(|l| l.root == RootType::Constants)
            .map(|l| l.user_data),
    );
    let listed: HashSet<u8> = p.used.iter().map(|u| u.user_data).collect();
    t.used += p.used.len();
    // Immediate samplers are literals in the code: the distinct sampler
    // values (decoded) are matched against the listed entries, which do not
    // say which value is whose.
    let mut values: Vec<emit::StaticSampler> = Vec::new();
    for d in r
        .descriptors
        .iter()
        .filter(|d| d.role == resource::Role::Sampler)
    {
        for leaf in d.source.leaves() {
            if let resource::Source::Constant(words) = leaf
                && let Ok(w) = <[u32; 4]>::try_from(&words[..words.len().min(4)])
            {
                let s = emit::StaticSampler::from_words(w);
                if !values.contains(&s) {
                    values.push(s);
                }
            }
        }
    }
    // Engines often declare equal samplers at several registers, so equal
    // values may stand for several entries, but never more values than
    // entries.
    let immediate = p
        .used
        .iter()
        .filter(|u| u.root == RootType::ImmediateSampler)
        .count();
    let samplers_match = !values.is_empty() && values.len() <= immediate;
    let matched = |u: &&tempo_shader::UsedResource| {
        if u.root == RootType::ImmediateSampler {
            samplers_match
        } else {
            traced.contains(&u.user_data)
        }
    };
    for u in p.used.iter().filter(|u| !matched(u)) {
        *t.untraced_used
            .entry(format!("{:?} via {:?}", u.kind, u.root))
            .or_default() += 1;
    }
    t.unlisted += traced.difference(&listed).count();
}

fn tally_structured(program: &ir::Program, s: &structure::Structured, t: &mut Tally) {
    t.structured += 1;
    for (block, guards) in program.blocks.iter().zip(&s.guards) {
        t.vector += block
            .insts
            .iter()
            .filter(|i| i.read(ir::Reg::S(ir::EXEC)).is_some())
            .count();
        for &g in guards.iter().flatten() {
            t.guarded += 1;
            let support = s.bools.support(g);
            t.opaque += usize::from(support.iter().any(|a| matches!(a, Atom::Opaque(..))));
        }
    }
    for exit in &s.exits {
        if let LaneExit::Branch { when, .. } = *exit {
            if s.bools
                .support(when)
                .iter()
                .all(|a| matches!(a, Atom::Uniform(_)))
            {
                t.uniform_branches += 1;
            } else {
                t.lane_branches += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Outcome, read_record, write_record};
    use std::collections::BTreeMap;

    #[test]
    fn a_record_reads_back_as_written() {
        let outcomes: BTreeMap<String, Outcome> = [
            (
                "0123456789abcdef 0 Cs",
                Outcome::Dxil("fedcba9876543210".into()),
            ),
            (
                "0123456789abcdef 1 Ps",
                Outcome::Fails("emit: a; I/O: b".into()),
            ),
            ("1123456789abcdef 0 Vs", Outcome::Fails(String::new())),
        ]
        .into_iter()
        .map(|(k, o)| (k.to_owned(), o))
        .collect();
        let dir = std::env::temp_dir().join(format!("tempo-record-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("record.txt");
        write_record(&path, &outcomes).unwrap();
        assert_eq!(read_record(&path).unwrap(), outcomes);
        std::fs::write(&path, "# a comment\n0123456789abcdef 0 Cs\tmaybe\n").unwrap();
        assert!(
            read_record(&path).is_err(),
            "an outcome that is neither dxil nor fails"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
