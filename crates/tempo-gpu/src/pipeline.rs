//! Pipeline states. Both descriptions start as on PC: the root signature,
//! then the shader stages (five for graphics, one for compute); streams
//! carry the rest of the graphics state as subobjects of the standard
//! types.
//!
//! Host pipelines are made on a pipeline's first draw, not at creation:
//! The title creates some 60,000 pipelines in its first 20
//! seconds and draws with a few dozen (decision 0007, step 3). Shader
//! containers are shared by content hash and translated once, on first
//! use (decision 0003).
//!
//! shortcut: only vertex plus pixel pipelines from streams and compute
//! pipelines get host pipelines; mesh, tessellation and geometry stages,
//! and the plain graphics description, keep their containers only. The 32-byte
//! packet after the header stays zero: titles only copy it inline, which
//! our null command-list limits keep from running.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::HashMap;
use std::mem::offset_of;
use std::sync::{Arc, Mutex, OnceLock};

use crate::object::{self, E_INVALIDARG, HRESULT, Iid, Object, PIPELINE, Table, This, guid};
use crate::resource::PAGEABLE_IIDS;
use crate::shader_cache::Handing;

const PIPELINE_IIDS: [Iid; 4] = [
    guid(
        0x765a30f3,
        0xf624,
        0x4c6f,
        [0xa8, 0x28, 0xac, 0xe9, 0x48, 0x62, 0x24, 0x45],
    ),
    PAGEABLE_IIDS[0],
    PAGEABLE_IIDS[1],
    PAGEABLE_IIDS[2],
];

#[repr(C)]
pub(crate) struct Bytecode {
    code: *const u8,
    size: usize,
}

#[repr(C)]
pub(crate) struct GraphicsHead {
    root: This,
    /// Vertex, pixel, domain, hull, geometry.
    stages: [Bytecode; 5],
}

#[repr(C)]
pub(crate) struct ComputeHead {
    root: This,
    stage: Bytecode,
}

/// A shader container a title passed, shared by every pipeline with the
/// same bytes.
pub(crate) struct Shader {
    pub(crate) stage: &'static str,
    /// The first 8 bytes of its BLAKE3, as logged.
    pub(crate) hash: String,
    container: Vec<u8>,
    /// What its translations declare of what the program does: less than all of it in a
    /// pair that would hand on too much ([`fitted`]).
    handing: Handing,
    /// The form [`Shader::translated`] gives it: the program's own translation
    /// ([`Form::Plain`]), or what [`lighter`] runs in its place.
    form: Form,
    /// Whether it hands on more than D3D12 lets a mesh program.
    too_much: OnceLock<bool>,
    translated: OnceLock<Option<Translated>>,
    /// A pixel program's quad mask variant ([`Shader::quad_translated`]).
    quad: OnceLock<Option<Translated>>,
    /// The program, and its quad mask variant, with fewer bindings
    /// ([`Shader::unpromoted`]).
    unpromoted: [OnceLock<Option<Translated>>; 2],
    /// Part of the title's culling chain (`crate::cullfirst`, `TEMPO_CULL_FIRST`).
    pub(crate) cull: bool,
    /// One of the title's final composite programs (`crate::postfx`).
    pub(crate) composite: bool,
    /// The interface's program for plain shapes (`crate::start_screen`).
    pub(crate) shape: bool,
}

impl std::fmt::Debug for Shader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.stage, self.hash)
    }
}

/// Every container seen, by full content hash.
static SHADERS: Mutex<Option<HashMap<[u8; 32], Arc<Shader>>>> = Mutex::new(None);

/// For the memory lines: containers kept and their bytes, translations
/// kept and the bytes of their host code. None of them is ever let go.
static KEPT: [std::sync::atomic::AtomicU64; 4] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// What the shader table keeps in memory: containers and their bytes,
/// translations and their bytes.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn kept() -> [u64; 4] {
    use std::sync::atomic::Ordering::Relaxed;
    [
        KEPT[0].load(Relaxed),
        KEPT[1].load(Relaxed),
        KEPT[2].load(Relaxed),
        KEPT[3].load(Relaxed),
    ]
}

/// The shared container for `bytes`.
fn shader(stage: &'static str, bytes: &[u8]) -> Arc<Shader> {
    let full = blake3::hash(bytes);
    let mut shaders = SHADERS.lock().unwrap_or_else(|e| e.into_inner());
    shaders
        .get_or_insert_with(HashMap::new)
        .entry(*full.as_bytes())
        .or_insert_with(|| {
            KEPT[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            KEPT[1].fetch_add(bytes.len() as u64, std::sync::atomic::Ordering::Relaxed);
            Arc::new(Shader {
                stage,
                hash: full.to_hex()[..16].to_owned(),
                container: bytes.to_vec(),
                handing: Handing::Declared,
                form: Form::Plain,
                too_much: OnceLock::new(),
                translated: OnceLock::new(),
                quad: OnceLock::new(),
                unpromoted: [const { OnceLock::new() }; 2],
                cull: crate::cullfirst::of_container(stage, bytes),
                composite: crate::postfx::is_composite(stage, &full.to_hex()[..16]),
                shape: crate::start_screen::is_shape(stage, &full.to_hex()[..16]),
            })
        })
        .clone()
}

/// A translated shader and the console resources its code reads.
pub(crate) struct Translated {
    pub(crate) host: tempo_shader::emit::HostShader,
    pub(crate) used: Vec<tempo_shader::UsedResource>,
    /// Whether the shader's code can store to buffer memory ([`stores`]);
    /// true when its code is not known.
    pub(crate) stores: bool,
    /// Whether it can store through raw addresses ([`stores_by_address`]);
    /// true when its code is not known.
    pub(crate) stores_by_address: bool,
    /// Whether it can store to textures through unordered access
    /// ([`stores_images`]); true when its code is not known.
    pub(crate) stores_images: bool,
    /// A compute program's thread-group size on the console (`numthreads`;
    /// a host group runs one console group, whatever its own size).
    pub(crate) threads: Option<[u32; 3]>,
    /// Its code is a replacement's (`crate::shader_replace`), not the translation's.
    pub(crate) replaced: bool,
}

impl Shader {
    /// The same program with `made` for its translation, which declares what `handing` says. Under
    /// the program's own hash: what is done by it holds for this one too.
    fn translated_as(&self, made: Translated, handing: Handing) -> Shader {
        Shader {
            handing,
            translated: OnceLock::from(Some(made)),
            ..self.in_form(self.form)
        }
    }

    /// The same program, under its own hash, to be translated in `form`.
    fn in_form(&self, form: Form) -> Shader {
        Shader {
            stage: self.stage,
            hash: self.hash.clone(),
            container: self.container.clone(),
            handing: self.handing.clone(),
            form,
            too_much: OnceLock::new(),
            translated: OnceLock::new(),
            quad: OnceLock::new(),
            unpromoted: [const { OnceLock::new() }; 2],
            cull: self.cull,
            composite: self.composite,
            shape: self.shape,
        }
    }

    /// The translation, made on first use; a shader that does not
    /// translate is logged once.
    pub(crate) fn translated(&self) -> Option<&Translated> {
        timed(&self.translated, || {
            let zone = tempo_tracy::zone!("shader translation", "{} {}", self.stage, self.hash);
            // A program with a replacement is translated with the interface the
            // replacement was made against (`shader_replace::has`).
            let form = if crate::shader_replace::has(&self.hash, self.stage) {
                Form::Unpromoted
            } else {
                self.form
            };
            let mut done = translate(&self.container, form, &self.handing);
            drop(zone);
            // A program that does not translate, with a replacement whose interface is made
            // from the console layout (`shader_replace::without_translation`).
            let mut without = false;
            if let Err(e) = &done
                && let Some(t) = untranslated(&self.container, &self.hash, self.stage)
            {
                tracing::debug!(
                    stage = self.stage,
                    hash = %self.hash,
                    error = %e,
                    "shader: does not translate, its replacement is used without a translation"
                );
                done = Ok(t);
                without = true;
            }
            // `TEMPO_SHADER_SAVE=<dir>`: each shader as the title gave it (`.cdxil`) and as
            // translated (`.dxil`), by the hash crash reports name it with
            // (a lighter form has the program's hash, and is not its translation)
            if let Some(dir) = std::env::var_os("TEMPO_SHADER_SAVE")
                && self.form == Form::Plain
            {
                let dir = std::path::PathBuf::from(dir);
                let _ = std::fs::create_dir_all(&dir);
                let stem = format!("{}.{}", self.hash, self.stage);
                let _ = std::fs::write(dir.join(format!("{stem}.cdxil")), &self.container);
                if let Ok(t) = &done {
                    let _ = std::fs::write(dir.join(format!("{stem}.dxil")), &t.host.dxil);
                }
            }
            // Our own code for the program in place of the translation's, its bindings the
            // translation's (`shader_replace`); after the save, which keeps the translator's
            // output.
            match &mut done {
                Ok(t) => {
                    let applied = crate::shader_replace::apply(&self.hash, self.stage, &mut t.host);
                    t.replaced = applied.is_some();
                    if without && applied.is_none() {
                        done = Err(
                            "it does not translate, and its replacement was refused".to_owned()
                        );
                    }
                }
                Err(_) => crate::shader_replace::untranslated(&self.hash, self.stage),
            }
            if let Ok(t) = &done {
                crate::halves::translated(&self.hash, self.stage, &t.host);
                #[cfg(feature = "diagnostics")]
                if let [made, left] = t.host.lds_meetings
                    && made + left > 0
                {
                    use std::sync::atomic::Ordering::Relaxed;
                    LDS_MEETINGS[0].fetch_add(1, Relaxed);
                    LDS_MEETINGS[1].fetch_add(u64::from(made), Relaxed);
                    LDS_MEETINGS[2].fetch_add(u64::from(left), Relaxed);
                    tracing::debug!(
                        hash = %self.hash,
                        made,
                        left,
                        "console waves in two host waves: LDS meetings made, and left out where no LDS write lies \
                         since they met"
                    );
                }
                KEPT[2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                KEPT[3].fetch_add(
                    t.host.dxil.len() as u64,
                    std::sync::atomic::Ordering::Relaxed,
                );
            }
            match &done {
                Ok(t) => tracing::trace!(
                    stage = self.stage,
                    hash = %self.hash,
                    user_data = t.host.user_data.len(),
                    samplers = t.host.samplers.len(),
                    "shader: translated"
                ),
                Err(e) if self.form != Form::Plain => tracing::warn!(
                    stage = self.stage,
                    hash = %self.hash,
                    form = ?self.form,
                    error = %e,
                    "shader: its lighter form cannot be made, the program runs as the title's"
                ),
                Err(e) => tracing::warn!(
                    stage = self.stage,
                    hash = %self.hash,
                    error = %e,
                    "shader: does not translate, its pipelines' draws are dropped"
                ),
            }
            if let Some(e) = tempo_shader::emit::live_quads_fell_back() {
                tracing::debug!(
                    hash = %self.hash,
                    error = %e,
                    "killed lanes: leave at the kill in this program, which does not translate with them going on \
                     with their quad"
                );
            }
            #[cfg(feature = "diagnostics")]
            if done.is_ok() && self.stage == "pixel" {
                let kills = tempo_shader::emit::live_quad_kills(&self.container);
                if kills > 0 {
                    use std::sync::atomic::Ordering::Relaxed;
                    LIVE_QUADS[0].fetch_add(1, Relaxed);
                    LIVE_QUADS[1].fetch_add(kills as u64, Relaxed);
                    tracing::trace!(hash = %self.hash, kills, "killed lanes go on with their quad");
                }
            }
            #[cfg(feature = "diagnostics")]
            if done.is_ok() {
                use std::sync::atomic::Ordering::Relaxed;
                for (k, n) in tempo_shader::emit::lane_reads(&self.container)
                    .into_iter()
                    .enumerate()
                {
                    if n > 0 {
                        LANE_READS[2 * k].fetch_add(1, Relaxed);
                        LANE_READS[2 * k + 1].fetch_add(n as u64, Relaxed);
                    }
                }
            }
            done.ok()
        })
    }

    /// The translation a stage of a host pipeline runs.
    pub(crate) fn runs(&self, runs: Runs) -> Option<&Translated> {
        match runs {
            Runs::Program => self.translated(),
            Runs::QuadMasked => self.quad_translated(),
            Runs::Unpromoted => self.unpromoted(false),
            Runs::QuadMaskedUnpromoted => self.unpromoted(true),
        }
    }

    /// The program's translation with no table view or image read through a
    /// binding of its own (with `quad`, its quad mask variant's), made on
    /// first use: for a pipeline whose stages' bindings do not fit one root
    /// signature together ([`Runs::fewer`]). None for a program that does not
    /// translate and for a replacement, which has the one interface.
    fn unpromoted(&self, quad: bool) -> Option<&Translated> {
        timed(&self.unpromoted[usize::from(quad)], || {
            if self.translated()?.replaced {
                return None;
            }
            let form = if quad {
                Form::QuadMaskedUnpromoted
            } else {
                Form::Unpromoted
            };
            translate(&self.container, form, &self.handing)
                .inspect_err(|e| {
                    tracing::warn!(hash = %self.hash, error = %e, "translation with fewer bindings: not made");
                })
                .ok()
        })
    }

    /// A pixel program's quad mask variant, made on first use: its translation
    /// that begins by killing the pixels the draw's quad sample mask leaves out
    /// and is depth-tested after it runs
    /// (`tempo_shader::emit::translate_quad_masked`). None for other stages, for
    /// a program that does not translate, and for one whose code is a
    /// replacement's (a replacement has no variant): its draws with a quad
    /// sample mask are drawn whole. Each is said once.
    pub(crate) fn quad_translated(&self) -> Option<&Translated> {
        timed(&self.quad, || {
            if self.stage != "pixel" || self.translated()?.replaced {
                if self.stage == "pixel" {
                    tracing::warn!(
                        hash = %self.hash,
                        "quad mask variant: none for a replaced pixel program, its draws with a quad sample \
                         mask are drawn whole"
                    );
                }
                return None;
            }
            let zone =
                tempo_tracy::zone!("shader translation (quad mask variant)", "{}", self.hash);
            let done = translate(&self.container, Form::QuadMasked, &self.handing);
            drop(zone);
            match done {
                Ok(t) => {
                    let first = depth_first(&self.container);
                    let stores = t.stores || t.stores_images;
                    tracing::trace!(
                        hash = %self.hash,
                        depth_tested_first_on_the_console = first,
                        stores,
                        "quad mask variant: translated"
                    );
                    #[cfg(feature = "diagnostics")]
                    crate::draw::quad_variant_translated(first, stores);
                    Some(t)
                }
                Err(e) => {
                    tracing::warn!(
                        hash = %self.hash,
                        error = %e,
                        "quad mask variant: does not translate, draws with a quad sample mask are drawn whole"
                    );
                    None
                }
            }
        })
    }
}

/// The time taken to have a shader's translation (or its quad mask
/// variant's), in ns since the start: by the thread that made it (with the
/// cache's read and the console program's parse; a variant's includes its
/// program's translation where that was made for it), and by threads that
/// waited for another's to be made. Read by the "host pipelines: all made" line.
pub(crate) static TRANSLATION_NS: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// `cell`'s translation, made by `init` on first use, its time counted in
/// [`TRANSLATION_NS`] unless it was there already.
fn timed(
    cell: &OnceLock<Option<Translated>>,
    init: impl FnOnce() -> Option<Translated>,
) -> Option<&Translated> {
    if let Some(t) = cell.get() {
        return t.as_ref();
    }
    let began = std::time::Instant::now();
    let mut made_here = false;
    let t = cell.get_or_init(|| {
        made_here = true;
        init()
    });
    let ns = u64::try_from(began.elapsed().as_nanos()).unwrap_or(u64::MAX);
    TRANSLATION_NS[usize::from(!made_here)].fetch_add(ns, std::sync::atomic::Ordering::Relaxed);
    t.as_ref()
}

/// Whether the console depth-tests the pixel program of `container` before it
/// runs (its depth control's test-before-the-program bit, 12, with no depth,
/// stencil or coverage export, bits 0 to 2 and 8). For the diagnostics'
/// counts: the translation declares such a program early depth and stencil
/// to the host unless its outputs' kinds forbid it (`tempo_shader`
/// `lower::early_depth`), and its quad mask variant does not.
fn depth_first(container: &[u8]) -> bool {
    use tempo_shader::{Container, FourCC, HwStage, native::StageIo};
    let Some(programs) = Container::parse(container)
        .ok()
        .and_then(|c| tempo_shader::native_programs(c.part(FourCC::DXIL)?.data).ok())
    else {
        return false;
    };
    programs.iter().any(|p| {
        matches!((p.stage, &p.io), (HwStage::Ps, StageIo::Ps { db_shader_control, .. })
            if db_shader_control & 1 << 12 != 0 && db_shader_control & (0b111 | 1 << 8) == 0)
    })
}

/// The pixel stage of the quad mask variant of a pipeline that has none, for
/// its first stage `first` (`tempo_shader::emit::quad_mask_ps`): it reads
/// nothing of the title's and stores nothing.
pub(crate) fn quad_mask_stage(first: &Shader) -> Option<Arc<Shader>> {
    let host = match tempo_shader::emit::quad_mask_ps(&first.translated()?.host.dxil) {
        Ok(host) => host,
        Err(e) => {
            tracing::warn!(first = %first.hash, error = %e, "quad mask variant: no pixel stage made");
            return None;
        }
    };
    let translated = OnceLock::new();
    let _ = translated.set(Some(Translated {
        host,
        used: Vec::new(),
        stores: false,
        stores_by_address: false,
        stores_images: false,
        threads: None,
        replaced: false,
    }));
    Some(Arc::new(Shader {
        stage: "pixel",
        // (not a program's hash: nothing is found by it)
        hash: format!("{}-quad-mask", first.hash),
        container: Vec::new(),
        handing: Handing::Declared,
        form: Form::Plain,
        too_much: OnceLock::new(),
        translated,
        quad: OnceLock::new(),
        unpromoted: [const { OnceLock::new() }; 2],
        cull: first.cull,
        composite: first.composite,
        shape: first.shape,
    }))
}

/// For a program that does not translate, what its replacement binds when
/// the folder has one with an interface (`shader_replace::without_translation`),
/// and the console resources its code reads, as [`translate`] gives them.
fn untranslated(container: &[u8], hash: &str, stage: &str) -> Option<Translated> {
    use tempo_shader::{Container, FourCC};
    let c = Container::parse(container).ok()?;
    let programs = tempo_shader::native_programs(c.part(FourCC::DXIL)?.data).ok()?;
    use tempo_shader::HwStage;
    let native = programs.iter().find(|p| {
        matches!(
            p.stage,
            HwStage::Vs | HwStage::Ps | HwStage::Ms | HwStage::Cs
        )
    })?;
    let host = crate::shader_replace::without_translation(hash, stage, native)?;
    Some(native_half(host, programs))
}

/// Which translation of its program a stage of a host pipeline runs
/// ([`Shader::runs`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Runs {
    Program,
    /// A pixel program's quad mask variant ([`Shader::quad_translated`]).
    QuadMasked,
    /// A pixel program's translation with fewer bindings ([`Shader::unpromoted`]):
    /// each stage is translated for its share of a root signature's 64 dwords
    /// (`tempo_shader::emit::root_budget`), and a vertex program whose user data
    /// alone takes more than its own leaves less than the pixel program's.
    Unpromoted,
    /// The same of its quad mask variant.
    QuadMaskedUnpromoted,
}

impl Runs {
    /// The same program with fewer bindings, if it has a translation that takes fewer.
    fn fewer(self) -> Option<Runs> {
        match self {
            Runs::Program => Some(Runs::Unpromoted),
            Runs::QuadMasked => Some(Runs::QuadMaskedUnpromoted),
            Runs::Unpromoted | Runs::QuadMaskedUnpromoted => None,
        }
    }
}

/// Which translation of a container [`translate`] makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// The program's translation.
    Plain,
    /// A pixel program's quad mask variant
    /// (`tempo_shader::emit::translate_quad_masked`).
    QuadMasked,
    /// The translation with no table view or image read through a binding of
    /// its own (`tempo_shader::emit::without_promotion`): the interface a
    /// replacement was made against, and the one of [`Runs::Unpromoted`].
    Unpromoted,
    /// The quad mask variant made so ([`Runs::QuadMaskedUnpromoted`]).
    QuadMaskedUnpromoted,
    /// A program's Ray Reconstruction variant
    /// (`tempo_shader::emit::translate_rr_variant`).
    RayReconstruction,
    /// A program of ours in the title's place (`crate::own_shaders`).
    Own,
    /// A program with several of the console's thread groups in one of the host's
    /// (`tempo_shader::emit::as_joined`).
    Joined,
}

/// The translation of `container` in `form`, declaring what `handing` says.
fn translate(container: &[u8], form: Form, handing: &Handing) -> Result<Translated, String> {
    use tempo_shader::{Container, FourCC};
    // The translation depends on it (a view index past a capped heap).
    crate::descriptor::host::probe_view_limit();
    let c = Container::parse(container).map_err(|e| e.to_string())?;
    let programs = match c.part(FourCC::DXIL) {
        Some(part) => tempo_shader::native_programs(part.data).map_err(|e| e.to_string())?,
        None => Vec::new(),
    };
    let host = match form {
        Form::Plain => crate::shader_cache::host_shader(container, handing)?,
        Form::QuadMasked => crate::shader_cache::host_shader_quad_masked(container, handing)?,
        Form::Unpromoted => crate::shader_cache::host_shader_unpromoted(container, handing)?,
        Form::QuadMaskedUnpromoted => {
            crate::shader_cache::host_shader_quad_masked_unpromoted(container, handing)?
        }
        Form::RayReconstruction => crate::shader_cache::host_shader_rr_variant(container)?,
        Form::Own => crate::own_shaders::put(
            hash_of(container),
            crate::shader_cache::host_shader_unpromoted(container, handing)?,
        )?,
        Form::Joined => crate::shader_cache::host_shader_joined(container)?,
    };
    Ok(native_half(host, programs))
}

/// The hash of a container the rules by program go by (`Shader::hash`, as a number).
fn hash_of(container: &[u8]) -> u64 {
    let hash = blake3::hash(container);
    u64::from_be_bytes(hash.as_bytes()[..8].try_into().expect("8 bytes"))
}

/// [`Translated`] of `host` and the console programs of its container.
fn native_half(
    host: tempo_shader::emit::HostShader,
    programs: Vec<tempo_shader::NativeProgram>,
) -> Translated {
    use tempo_shader::HwStage;
    let stores = programs.is_empty() || programs.iter().any(stores);
    let stores_by_address = programs.is_empty() || programs.iter().any(stores_by_address);
    let stores_images = programs.is_empty() || programs.iter().any(stores_images);
    let threads = programs.iter().find_map(|p| match p.io {
        tempo_shader::native::StageIo::Cs(cs) => Some(cs.threads),
        _ => None,
    });
    let used = programs
        .into_iter()
        .find(|p| {
            matches!(
                p.stage,
                HwStage::Vs | HwStage::Ps | HwStage::Ms | HwStage::Cs
            )
        })
        .map(|p| p.used)
        .unwrap_or_default();
    Translated {
        host,
        used,
        stores,
        stores_by_address,
        stores_images,
        threads,
        replaced: false,
    }
}

/// The console's ray-tracing structure builder (`XboxBvhBuilder.dll`; its programs are the
/// ones with a spilled user-data table) never runs: its calls are answered by host structures
/// (`crate::bvh`), so its stages are dispatched only when those calls are not hooked. Its
/// pipelines are created by the DLL as any other; none gets a host pipeline, and a dispatch of
/// one is dropped (`draw.rs`).
/// Whether `shaders` are a pipeline of the structure builder.
fn of_builder(shaders: &[Arc<Shader>]) -> bool {
    use tempo_shader::{Container, FourCC};
    let [shader] = shaders else { return false };
    if shader.stage != "compute" {
        return false;
    }
    let Ok(c) = Container::parse(&shader.container) else {
        return false;
    };
    c.part(FourCC::DXIL)
        .and_then(|part| tempo_shader::native_programs(part.data).ok())
        .is_some_and(|programs| programs.iter().any(tempo_shader::spill::is_spilled))
}

/// Whether the title's pipeline `this` is one of the structure builder's.
pub(crate) fn is_builder(this: This) -> bool {
    !this.is_null() && pipeline(this).builder
}

/// Whether a console program can store to buffer memory: it has a buffer,
/// typed-buffer, scalar-memory, flat or global store or atomic, or code
/// that is not all known (an instruction of those kinds outside our table,
/// an indirect jump, code that does not decode). Stores to textures
/// (image instructions) and to the program's own scratch memory do not
/// count: neither reaches a buffer's host copy. After upstream #413,
/// which leaves scalar-memory stores out and counts image stores.
fn stores(program: &tempo_shader::NativeProgram) -> bool {
    use tempo_shader::gfx10::{Encoding, decode};
    let Ok(code) = decode(&program.code) else {
        return true;
    };
    code.iter().any(|i| {
        let name = i.name();
        match i.encoding {
            Encoding::Mubuf
            | Encoding::Mtbuf
            | Encoding::Smem
            | Encoding::Flat
            | Encoding::Global => name.is_none_or(|n| {
                (n.contains("store") || n.contains("atomic")) && !n.contains("scratch")
            }),
            Encoding::Sop1 => name.is_none_or(|n| matches!(n, "s_setpc_b64" | "s_swappc_b64")),
            _ => false,
        }
    })
}

/// Whether a console program can store to a texture through unordered
/// access: an image store or atomic, or code that does not decode. With
/// [`stores`] these are all of a program's unordered-access writes.
fn stores_images(program: &tempo_shader::NativeProgram) -> bool {
    use tempo_shader::gfx10::{Encoding, decode};
    let Ok(code) = decode(&program.code) else {
        return true;
    };
    code.iter().any(|i| {
        matches!(i.encoding, Encoding::Mimg)
            && i.name()
                .is_none_or(|n| n.contains("store") || n.contains("atomic"))
    })
}

/// Whether a console program can store through a raw address (title
/// memory by address, `memory.rs`): a flat, global or scalar-memory store
/// or atomic, or code that is not all known. A program that reads by
/// address and stores only through its views writes no copy of title
/// memory by address.
fn stores_by_address(program: &tempo_shader::NativeProgram) -> bool {
    use tempo_shader::gfx10::{Encoding, decode};
    let Ok(code) = decode(&program.code) else {
        return true;
    };
    code.iter().any(|i| {
        let name = i.name();
        match i.encoding {
            Encoding::Smem | Encoding::Flat | Encoding::Global => name.is_none_or(|n| {
                (n.contains("store") || n.contains("atomic")) && !n.contains("scratch")
            }),
            Encoding::Sop1 => name.is_none_or(|n| matches!(n, "s_setpc_b64" | "s_swappc_b64")),
            _ => false,
        }
    })
}

#[repr(C)]
struct Pipeline {
    object: Object,
    packet: [u32; 8],
    /// Each used stage's container.
    shaders: Vec<Arc<Shader>>,
    /// Whether a list has bound it yet (its shaders are logged then).
    bound: std::sync::atomic::AtomicBool,
    /// What its host pipeline is made from, and the host pipeline once made
    /// (by a worker: the title may release the pipeline meanwhile).
    host: Arc<make::Pending>,
    /// Its quad mask variant's ([`quad_pipeline`]): the one queued at the
    /// start if the list had it (`make::listed`), else queued when a draw
    /// first asks for it.
    quad: OnceLock<Arc<make::Pending>>,
    /// Its Ray Reconstruction variant's ([`rr_pipeline`]), queued when a
    /// dispatch first asks for it; `None` for a pipeline that has none.
    rr: OnceLock<Option<Arc<make::Pending>>>,
    /// The ray-traced signal its program denoises ([`rr_signal`]), if one.
    rr_signal: OnceLock<Option<tempo_shader::emit::RrSignal>>,
    /// Its lighter form's, for the programs that have one ([`lighter`]), queued when a dispatch
    /// first asks for it.
    lighter: Option<(Form, OnceLock<Arc<make::Pending>>)>,
    /// One of the ray-tracing structure builder's ([`of_builder`]): never made nor run.
    builder: bool,
}
const _: () = assert!(offset_of!(Pipeline, packet) == 0x10);

/// Stage names, in description order.
const GRAPHICS_STAGES: [&str; 5] = ["vertex", "pixel", "domain", "hull", "geometry"];

fn pipeline<'a>(this: This) -> &'a Pipeline {
    // SAFETY: the title passes one of our pipelines.
    unsafe { &*this.cast::<Pipeline>() }
}

/// List method: logs each pipeline's shaders the first time a list binds
/// it, so a run lists the shaders its frames need first.
pub(crate) fn bound(this: This) {
    if this.is_null() {
        return;
    }
    let p = pipeline(this);
    // (Read first: a swap at every bind writes the pipeline's line under the other threads that read it.)
    use std::sync::atomic::Ordering::Relaxed;
    if p.bound.load(Relaxed) || p.bound.swap(true, Relaxed) {
        return;
    }
    let frame = crate::frame::current();
    for shader in &p.shaders {
        tracing::trace!(pipeline = ?this, frame, stage = shader.stage, size = shader.container.len(), hash = %shader.hash, "pipeline: first bind");
    }
}

/// The host pipeline of a title pipeline; `None` if one of its shaders does
/// not translate, the host refuses it, or it is still being made (its first
/// use starts that, see [`make`]).
pub(crate) fn host_pipeline<'a>(this: This) -> Option<&'a host::HostPipeline> {
    if this.is_null() {
        return None;
    }
    make::ready(&pipeline(this).host)
}

/// Step `step` of asking for what a bind of the title's pipeline `this` reads (`crate::ahead`):
/// each reads what the one before asked for. `planned`: a draw reads the lines of `HostPipeline`
/// alone.
pub(crate) fn ahead(this: This, step: usize, planned: bool) {
    use crate::ahead::ask;
    let p = std::ptr::from_ref(pipeline(this));
    match step {
        0 => {
            // SAFETY: the place alone, of one of our pipelines; nothing is read.
            unsafe {
                ask(&raw const (*p).host as usize);
                ask(&raw const (*p).shaders as usize);
            }
        }
        1 => make::ahead(&pipeline(this).host),
        2 => {
            for &line in make::lines(&pipeline(this).host, planned) {
                ask(line);
            }
        }
        _ => {}
    }
}

/// The quad mask variant of a title pipeline's host pipeline: its pixel
/// program's variant in place of the program (`Shader::quad_translated`), or a
/// pixel stage that kills by the mask where it has none, and the sample mask
/// all enabled (the quad mask takes the pipeline's place). Queued on first use;
/// `None` while it is being made, or if it cannot be made.
pub(crate) fn quad_pipeline<'a>(this: This) -> Option<&'a host::HostPipeline> {
    if this.is_null() {
        return None;
    }
    let p = pipeline(this);
    make::ready(
        p.quad
            .get_or_init(|| make::shared(make::Pending::quad_of(&p.host))),
    )
}

/// The ray-traced signal a title compute pipeline's program denoises, where
/// it is one whose denoiser can be held back while Ray Reconstruction
/// denoises (`tempo_shader::emit::rr_signal_of`, `crate::rrsignal`); `None`
/// for any other pipeline.
pub(crate) fn rr_signal(this: This) -> Option<tempo_shader::emit::RrSignal> {
    if this.is_null() {
        return None;
    }
    let p = pipeline(this);
    *p.rr_signal.get_or_init(|| {
        let [program] = &p.shaders[..] else {
            return None;
        };
        if program.stage != "compute" {
            return None;
        }
        u64::from_str_radix(&program.hash, 16)
            .ok()
            .and_then(tempo_shader::emit::rr_signal_of)
    })
}

/// The Ray Reconstruction variant of a title compute pipeline's host
/// pipeline: its program's variant in place of the program
/// (`tempo_shader::emit::translate_rr_variant`: a temporal resolve of the
/// title's ray-traced reflections with its history held to fewer
/// frames, `docs/notes/rt-reflection-denoiser.md`). `None` for a pipeline
/// that has none (all but those), while it is being made, or if it cannot be made:
/// the dispatch then runs the program as the title's.
pub(crate) fn rr_pipeline<'a>(this: This) -> Option<&'a host::HostPipeline> {
    if this.is_null() {
        return None;
    }
    let p = pipeline(this);
    let variant = p.rr.get_or_init(|| {
        let [program] = &p.shaders[..] else {
            return None;
        };
        if program.stage != "compute"
            || !u64::from_str_radix(&program.hash, 16).is_ok_and(tempo_shader::emit::has_rr_variant)
            || program.translated()?.replaced
        {
            return None;
        }
        let made = match translate(&program.container, Form::RayReconstruction, &Handing::Declared) {
            Ok(made) => made,
            Err(e) => {
                tracing::warn!(
                    hash = %program.hash,
                    error = %e,
                    "Ray Reconstruction variant: does not translate, the program runs as the title's"
                );
                return None;
            }
        };
        tracing::debug!(hash = %program.hash, "Ray Reconstruction variant: translated");
        let shader = Arc::new(program.translated_as(made, Handing::Declared));
        Some(make::shared(make::Pending::variant_of(&p.host, shader, "ray reconstruction")))
    });
    make::ready(variant.as_ref()?)
}

/// The form of a title compute pipeline's program that costs the card less, if it has one
/// ([`lighter`]).
fn lighter_form(shaders: &[Arc<Shader>]) -> Option<Form> {
    let [program] = shaders else { return None };
    if program.stage != "compute" {
        return None;
    }
    let hash = u64::from_str_radix(&program.hash, 16).ok()?;
    if crate::own_shaders::has(hash) {
        Some(Form::Own)
    } else if tempo_shader::emit::has_joined(hash) {
        Some(Form::Joined)
    } else {
        None
    }
}

/// `TEMPO_JOIN_GROUPS`: whether the light programs of many small thread groups run with several
/// of the console's groups in one of the host's (`tempo_shader::emit::as_joined`), on a host with
/// waves of 32. On by default on NVIDIA, where it was measured
/// (`docs/notes/thread-group-launch.md`), and for the other vendors only when asked. Read at each
/// dispatch, so that `TEMPO_AB` can alternate it.
fn joins_groups() -> bool {
    let asked = if tempo_shader::emit::host_nvidia() {
        tempo_switch::flag!("TEMPO_JOIN_GROUPS", on)
    } else {
        tempo_switch::flag!("TEMPO_JOIN_GROUPS")
    };
    asked && crate::host::waves_of_32()
}

/// The host pipeline a dispatch of `x` thread groups in x runs with in place of the one of the
/// title's program, and how many of the console's groups each of its own holds: a program of ours
/// (`crate::own_shaders`), or the title's with its groups joined ([`joins_groups`]), which takes
/// only an `x` that divides. `None` for a pipeline that has neither (all but a few), while it is
/// being made, and where it cannot be made: the dispatch then runs the program as the title's.
pub(crate) fn lighter<'a>(this: This, x: u32) -> Option<(&'a host::HostPipeline, u32)> {
    if this.is_null() {
        return None;
    }
    let p = pipeline(this);
    let (form, made) = p.lighter.as_ref()?;
    let groups = match form {
        Form::Own if crate::own_shaders::on() => 1,
        Form::Joined if joins_groups() => tempo_shader::emit::JOINED_GROUPS,
        _ => return None,
    };
    let program = &p.shaders[0];
    if !x.is_multiple_of(groups) || crate::shader_replace::has(&program.hash, program.stage) {
        return None;
    }
    let pending = made.get_or_init(|| {
        let shader = Arc::new(program.in_form(*form));
        make::shared(make::Pending::variant_of(
            &p.host,
            shader,
            &format!("{form:?}"),
        ))
    });
    Some((make::if_made(pending)?, groups))
}

/// Host pipelines queued and not made yet.
pub(crate) fn making() -> u64 {
    make::waiting()
}

/// Host pipelines, for the performance panel: made (compiled by the
/// driver) and loaded from the library since the start; being made now (our
/// translation and the driver's compile), and queued and not made yet.
pub(crate) fn host_counts() -> [u64; 4] {
    use std::sync::atomic::Ordering::Relaxed;
    [
        blobs::MADE.load(Relaxed),
        blobs::LOADED.load(Relaxed),
        make::making_now(),
        make::waiting(),
    ]
}

/// Since the start: pipelines the title created, pipelines made, and the
/// microseconds title threads waited for them.
pub(crate) fn counts() -> [u64; 3] {
    make::counts()
}

/// Draws and dispatches dropped since the last [`take_drops`], by reason
/// (diagnostics).
#[cfg(feature = "diagnostics")]
static DROPS: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

/// Shader hashes as printed in the pipeline diagnostics.
fn parse_skip_hashes(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|hash| !hash.is_empty())
        .filter_map(|hash| {
            if hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                Some(hash.to_ascii_lowercase())
            } else {
                tracing::warn!(
                    hash,
                    "TEMPO_SKIP_PIPELINES: expects 16-digit shader hashes, this one is ignored"
                );
                None
            }
        })
        .collect()
}

fn skipped_shader(shaders: &[Arc<Shader>]) -> Option<&str> {
    static HASHES: OnceLock<Vec<String>> = OnceLock::new();
    let hashes = HASHES.get_or_init(|| {
        let value = std::env::var("TEMPO_SKIP_PIPELINES").unwrap_or_default();
        parse_skip_hashes(&value)
    });
    if hashes.is_empty() {
        return None;
    }
    // (`TEMPO_CULL_FIRST`) The culling chain is never skipped: draws would read another frame's counts.
    if crate::cullfirst::on() && shaders.iter().any(|shader| shader.cull) {
        return None;
    }
    shaders
        .iter()
        .find(|shader| hashes.contains(&shader.hash))
        .map(|shader| shader.hash.as_str())
}

/// When the host refused the title's pipeline `this` for good (no host pipeline will be made):
/// its shaders, by stage, hash and the title's name.
pub(crate) fn refused(this: This) -> Option<String> {
    if this.is_null() || !make::refused(&pipeline(this).host) {
        return None;
    }
    let shaders = &pipeline(this).shaders;
    let named: Vec<String> = shaders
        .iter()
        .map(|s| {
            format!(
                "{} {} {}",
                s.stage,
                s.hash,
                make::entry_name(&s.container).unwrap_or("?")
            )
        })
        .collect();
    Some(named.join(", "))
}

pub(crate) fn is_skipped(this: This) -> bool {
    !this.is_null() && skipped_shader(&pipeline(this).shaders).is_some()
}

/// Counts a draw or dispatch of `this` intentionally skipped or dropped
/// for want of a host pipeline (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn note_drop(this: This) {
    let why = if this.is_null() {
        Some("no pipeline set".to_owned())
    } else {
        let p = pipeline(this);
        skipped_shader(&p.shaders)
            .map(|hash| format!("skipped shader {hash}"))
            .or_else(|| {
                let why = make::missing(&p.host);
                if why.as_deref() == Some("being made") {
                    make::note_dropped(&p.host);
                }
                why
            })
    };
    if let Some(why) = why {
        note_why_of(this, why);
    }
}

/// Counts a draw or dispatch dropped for `why` (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn note_why(why: String) {
    note_why_of(std::ptr::null_mut(), why);
}

/// [`note_why`] for a draw or dispatch of `this`: its listing line names
/// the pipeline's programs (and whether they are the structure builder's).
#[cfg(feature = "diagnostics")]
pub(crate) fn note_why_of(this: This, why: String) {
    crate::capture::op(0, || {
        let mut line = format!("DROPPED {why}");
        if !this.is_null() {
            let p = pipeline(this);
            for shader in &p.shaders {
                line.push_str(" | ");
                line.push_str(&shader.hash);
                if p.builder {
                    line.push_str(" (the structure builder's)");
                }
            }
        }
        line
    });
    let mut drops = DROPS.lock().unwrap_or_else(|e| e.into_inner());
    *drops
        .get_or_insert_with(HashMap::new)
        .entry(why)
        .or_default() += 1;
}

/// The drops counted since the last call, most first (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn take_drops() -> Vec<(String, u64)> {
    let drops = DROPS.lock().unwrap_or_else(|e| e.into_inner()).take();
    let mut drops: Vec<(String, u64)> = drops.into_iter().flatten().collect();
    // Frame reports only show the first 40 reasons. Keep ties ordered so
    // a HashMap iteration order change cannot change which reasons appear.
    drops.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    drops
}

/// The stage's container, if it has one.
fn copy(stage: &'static str, code: &Bytecode) -> Option<Arc<Shader>> {
    if code.code.is_null() || code.size == 0 {
        return None;
    }
    // SAFETY: the title passes `size` bytes of shader code.
    Some(shader(stage, unsafe {
        std::slice::from_raw_parts(code.code, code.size)
    }))
}

fn hand_out(
    shaders: Vec<Arc<Shader>>,
    graphics: Option<Box<host::GraphicsState>>,
    mut record: created::Record,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    tracing::trace!(?shaders, "pipeline: created");
    let host = make::Pending::new(shaders.clone(), graphics);
    let builder = of_builder(&shaders);
    // The structure builder's are never made; every other is queued for
    // the workers now, and listed for the next start.
    let host = if builder || shaders.is_empty() {
        Arc::new(host)
    } else {
        for s in &shaders {
            record.shader(s);
        }
        created::note(host.key(), &record, &shaders);
        make::created(host)
    };
    let quad = OnceLock::new();
    let pipeline = Box::new(Pipeline {
        object: Object::new(&FUNCTIONS),
        packet: [0; 8],
        host,
        quad,
        rr: OnceLock::new(),
        rr_signal: OnceLock::new(),
        lighter: lighter_form(&shaders).map(|form| (form, OnceLock::new())),
        builder,
        shaders,
        bound: std::sync::atomic::AtomicBool::new(false),
    });
    object::hand_out(PIPELINE, pipeline, iid, &PIPELINE_IIDS, out)
}

/// Device method.
pub(crate) extern "system" fn create_graphics(
    _: This,
    desc: *const GraphicsHead,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    let stages = GRAPHICS_STAGES.iter().zip(&desc.stages);
    let shaders = stages.filter_map(|(s, c)| copy(s, c)).collect();
    hand_out(shaders, None, created::Record::new(false), iid, out)
}

/// Device method.
pub(crate) extern "system" fn create_compute(
    _: This,
    desc: *const ComputeHead,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    hand_out(
        copy("compute", &desc.stage).into_iter().collect(),
        None,
        created::Record::new(false),
        iid,
        out,
    )
}

/// Device method 0x1f0: the plain compute description plus console
/// extensions `(desc, extension count, extensions, iid, out)`.
/// shortcut: the extensions (console shader settings) are ignored, as is
/// the rest of the description.
pub(crate) extern "system" fn create_compute_x(
    this: This,
    desc: *const ComputeHead,
    _extensions: u32,
    _extended: *const u8,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    create_compute(this, desc, iid, out)
}

/// A pipeline described as a stream: its size and the subobjects, each a
/// type then its data, padded to 8 bytes.
#[repr(C)]
pub(crate) struct StreamDesc {
    size: usize,
    stream: *const u8,
}

/// A subobject type's size (type included), and the stage it is if it is a
/// shader. The console numbers amplification and mesh shaders 23 and 24
/// (PC: 24 and 25); its own types from 25 on are not sized yet.
fn subobject(kind: u32) -> Option<(usize, Option<&'static str>)> {
    let stage = |name| Some((24, Some(name)));
    match kind {
        1 => stage("vertex"),
        2 => stage("pixel"),
        3 => stage("domain"),
        4 => stage("hull"),
        5 => stage("geometry"),
        6 => stage("compute"),
        23 => stage("amplification"),
        24 => stage("mesh"),
        0 => Some((16, None)),
        12 | 19 => Some((24, None)),
        7 | 15 => Some((40, None)),
        8 => Some((336, None)),
        10 => Some((48, None)),
        11 => Some((56, None)),
        17 => Some((16, None)),
        21 => Some((64, None)),
        22 => Some((32, None)),
        9 | 13 | 14 | 16 | 18 | 20 => Some((8, None)),
        _ => None,
    }
}

/// Device method: a pipeline from a stream; the shaders are kept, and the
/// graphics state for the host pipeline.
pub(crate) extern "system" fn create_stream(
    _: This,
    desc: *const StreamDesc,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    if desc.stream.is_null() {
        return E_INVALIDARG;
    }
    let mut shaders = Vec::new();
    let mut graphics = host::GraphicsState::default();
    let mut record = created::Record::new(true);
    let mut at = 0;
    while at + 8 <= desc.size {
        // SAFETY: inside the stream the title passes.
        let kind = unsafe { desc.stream.add(at).cast::<u32>().read_unaligned() };
        let Some((size, stage)) = subobject(kind) else {
            tracing::warn!(
                kind,
                at,
                "pipeline subobject: of unknown size, the rest of the description is ignored"
            );
            break;
        };
        if let Some(stage) = stage {
            // (From LarpCity e221ce2a, #5473, GPL-3.0-or-later: read unaligned.)
            // SAFETY: `subobject_end` checked that the 24-byte shader
            // subobject fits in `desc.stream`, with its `Bytecode` at +8.
            let code = unsafe { desc.stream.add(at + 8).cast::<Bytecode>().read_unaligned() };
            shaders.extend(copy(stage, &code));
        }
        // SAFETY: a whole subobject of this kind, `size` bytes, lies at `at`.
        unsafe {
            if graphics.read(kind, desc.stream.add(at)) {
                record.subobject(kind, desc.stream.add(at), size);
            }
        }
        at += size;
    }
    hand_out(shaders, Some(Box::new(graphics)), record, iid, out)
}

extern "system" fn query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    let found = object::is(iid, &PIPELINE_IIDS).then_some(this);
    object::answer(PIPELINE, iid, found, out)
}
extern "system" fn release(this: This) -> u32 {
    object::release_boxed::<Pipeline>(this)
}

/// Lets go of a pipeline a list's notes held (`crate::defer` `Notes::pin`).
pub(crate) fn unpin(this: This) {
    if !this.is_null() {
        release(this);
    }
}

/// IUnknown 3, object 4, device child 1, pipeline 3.
static FUNCTIONS: Table<24> = {
    let mut f = object::d3d12_object(object::missing_table::<PIPELINE, 24>());
    f[0] = query as *const ();
    f[2] = release as *const ();
    f[7] = object::parent_device as *const (); // 0x38
    Table(f)
};

mod blobs;
mod created;
mod fitted;
pub(crate) mod host;
mod make;
pub(crate) mod samplers;
/// bandaid (`TEMPO_PIPE_SKIP=wide`): the draw about to ask for its pipeline is inside an occlusion query.
pub(crate) use make::set_query_open as make_set_query_open;
pub(crate) use make::skip_report;

/// Has the blobs' writer append to the lists of the title's creations
/// (`blobs::save_soon`); called by the host's sweep.
pub(crate) fn save_lists_soon() {
    blobs::save_soon();
}

/// The pipelines' part of the report when the host device is removed
/// (`blobs::removal_note`).
pub(crate) fn removal_note() -> String {
    blobs::removal_note()
}

/// `dump` prints every thread's stack (`tempo_loader::dump_stacks`); the
/// stall observer calls it once a run, at its second report of a stall
/// (`crate::stall`).
pub fn stacks_at_stall(dump: fn()) {
    crate::stall::stacks_with(dump);
}

/// Keeps compiled host pipelines, and the list of the pipelines the title
/// creates, in `dir` (a folder of the cache) across runs.
/// The pipeline cache folder, if there is one.
pub(crate) fn cache_dir() -> Option<&'static std::path::PathBuf> {
    blobs::dir()
}

pub fn use_pipeline_cache(dir: std::path::PathBuf) {
    blobs::use_pipeline_cache(dir);
}

/// The title's watchdog heartbeat is at `at` (`tempo_loader::watchdog_heartbeat`):
/// while the title's threads wait for pipelines it is fed ([`make`]).
pub fn feed_watchdog_at(at: usize) {
    make::feed_watchdog_at(at);
}

/// Whether the title is kept at its menu while its pipelines are made
/// (`make::holding_input`).
pub fn holding_input() -> bool {
    make::holding_input()
}

/// Holds the calling title thread until every queued pipeline is made
/// (`make::wait_until_all_made`).
pub fn wait_until_all_made() {
    make::wait_until_all_made();
}

/// Makes the pipelines of earlier runs' lists with no title, for the
/// cache (`make::make_listed`); `None` with no host device.
pub fn make_listed(report: impl FnMut(u64, u64)) -> Option<u64> {
    crate::host::host()?;
    Some(make::make_listed(report))
}

/// Before the host device is made (`blobs::prepare_host`).
pub(crate) fn prepare_host() {
    blobs::prepare_host();
}

/// At the end of a run: the pipelines' blobs still queued are written
/// (`blobs::end`), and the title's creations the lists on disk lack
/// (`created::save`).
pub fn save_pipeline_cache() {
    blobs::end();
    blobs::save_created();
}

/// The diagnostics report's line of the pipeline blobs (`blobs::report`).
#[cfg(feature = "diagnostics")]
pub(crate) fn blobs_report() {
    blobs::report();
}

/// Pixel programs translated (or taken from the cache) whose killed lanes go on with their
/// quad, and their kills (`tempo_shader::emit::live_quad_kills`).
#[cfg(feature = "diagnostics")]
static LIVE_QUADS: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// Compute programs translated (or taken from the cache), not replaced, whose console waves run
/// as two host waves that meet around their LDS accesses, with their meetings made and left out
/// (`tempo_shader::emit::HostShader::lds_meetings`).
#[cfg(feature = "diagnostics")]
static LDS_MEETINGS: [std::sync::atomic::AtomicU64; 3] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 3];

/// The diagnostics report's line of [`LDS_MEETINGS`].
#[cfg(feature = "diagnostics")]
pub(crate) fn lds_meetings_report() {
    use std::sync::atomic::Ordering::Relaxed;
    tracing::debug!(
        "compute programs whose console waves are two host waves meeting around their LDS accesses: {} \
         translated since the start, {} meetings made in them and {} left out where no LDS write lies since \
         they met (each named in a line \"console waves in two host waves\")",
        LDS_MEETINGS[0].load(Relaxed),
        LDS_MEETINGS[1].load(Relaxed),
        LDS_MEETINGS[2].load(Relaxed)
    );
}

/// Programs translated (or taken from the cache) that read other lanes as the console's lanes, and
/// those instructions, by kind (`tempo_shader::emit::lane_reads`): pixel reads within a quad,
/// compute samples with implicit derivatives, `ds_bpermute_b32` in a compute wave of 64.
#[cfg(feature = "diagnostics")]
static LANE_READS: [std::sync::atomic::AtomicU64; 6] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 6];

/// The diagnostics report's line of [`LANE_READS`].
#[cfg(feature = "diagnostics")]
pub(crate) fn lane_reads_report() {
    use std::sync::atomic::Ordering::Relaxed;
    let n = |k: usize| LANE_READS[k].load(Relaxed);
    tracing::debug!(
        "cross-lane reads as the console's, translated since the start: pixel programs reading within their \
         quads through quad operations (helper lanes included) {} ({} reads); compute programs sampling by \
         gradients from their quads {} ({} samples); compute programs permuting within each half of a wave of \
         64 {} ({} permutes)",
        n(0),
        n(1),
        n(2),
        n(3),
        n(4),
        n(5)
    );
}

/// The diagnostics report's line of [`LIVE_QUADS`].
#[cfg(feature = "diagnostics")]
pub(crate) fn live_quads_report() {
    use std::sync::atomic::Ordering::Relaxed;
    tracing::debug!(
        "pixel programs whose killed lanes go on with their quad (structure::live_quad_sources): {} \
         translated since the start, {} kills in them (each named in a line \"killed lanes go on \
         with their quad\")",
        LIVE_QUADS[0].load(Relaxed),
        LIVE_QUADS[1].load(Relaxed)
    );
}
