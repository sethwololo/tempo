//! Translated shaders kept on disk (decision 0003): under the configured
//! cache folder, keyed by the container's content, by the translator
//! that translated it (the BLAKE3 of its sources and settings, [`build`]),
//! and by the rules by hash that apply to the container's program
//! (`tempo_shader::emit::rules_for`), so a changed translator never serves
//! an old translation, one that did not change keeps its translations
//! through a rebuild, and a rule by hash edited, added or removed translates
//! again only the programs it applies to. Entries go through
//! `tempo-pipeline`'s content-addressed cache, which writes them
//! atomically; an entry that does not read back is translated again.
//!
//! The entry is our own encoding of [`HostShader`]: a field added to it
//! must be added to `encode` and `decode` too (entries of older builds
//! are ignored anyway).

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use tempo_pipeline::{Cache, Converter};
use tempo_shader::emit::handed::{self, Handed};
use tempo_shader::emit::{HostShader, StaticSampler, UserData};
use tempo_shader::resource::RootIndexedView;
use tempo_shader::{HwStage, RootType};

static CACHE: OnceLock<Cache> = OnceLock::new();
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);

/// Keeps translated shaders in `dir` from now on.
pub fn use_shader_cache(dir: PathBuf) {
    match Cache::open(dir) {
        Ok(cache) => {
            let _ = CACHE.set(cache);
        }
        Err(e) => {
            tracing::warn!(error = %e, "shader cache: cannot be opened, every shader is translated afresh")
        }
    }
}

/// Shaders found in the cache and translated since the start.
pub(crate) fn counts() -> (u64, u64) {
    (HITS.load(Ordering::Relaxed), MISSES.load(Ordering::Relaxed))
}

/// What identifies this translator: the BLAKE3 of its sources
/// (`tempo_shader::SOURCES_HASH`: the rules by hash are not among them, each
/// program's key takes its own, [`cached`]), of this file (the entries' encoding), of
/// the package version, and of the translation settings it runs with (the loop limit, the view heap's null slot and the
/// end of the title's slots there, the clean-up passes, and every
/// `TEMPO_` switch a translation reads, `tempo_shader::SWITCHES`).
fn build() -> &'static [u8; 32] {
    static BUILD: OnceLock<[u8; 32]> = OnceLock::new();
    BUILD.get_or_init(|| {
        let limit = tempo_shader::emit::loop_limit();
        if limit != tempo_shader::emit::DEFAULT_LOOP_LIMIT {
            tracing::info!(
                limit,
                "TEMPO_SHADER_LOOP_LIMIT: translated loops stop sooner"
            );
        }
        let mut hash = blake3::Hasher::new();
        hash.update(&tempo_shader::SOURCES_HASH);
        let this = include_str!("shader_cache.rs");
        hash.update(&(this.len() as u64).to_le_bytes());
        hash.update(this.as_bytes());
        hash.update(env!("CARGO_PKG_VERSION").as_bytes());
        hash.update(&limit.to_le_bytes());
        // So are the view heap's null slot (it differs by host GPU) and the
        // null slot that ends the title's slots there (it follows from the
        // host's own regions, `descriptor/host.rs`): a translation cached
        // with another clamp must not be served.
        crate::descriptor::host::probe_view_limit();
        hash.update(&tempo_shader::emit::view_heap_limit().to_le_bytes());
        hash.update(&tempo_shader::emit::view_title_limit().to_le_bytes());
        // And whether the host runs waves of 32 (wave64 programs are made
        // for them then): known once the host is made, as it is now.
        hash.update(&[u8::from(tempo_shader::emit::host_uses_wave32())]);
        // And whether the host is NVIDIA's, whose graphics stages read user
        // data at rows the driver cannot know (`tempo_shader::emit::USER_ZERO`).
        hash.update(&[u8::from(tempo_shader::emit::host_nvidia())]);
        // So are the switches a translation reads: without them here a
        // run with a translator switch set is served the translations an
        // earlier run of the same executable cached with the switch unset.
        for name in tempo_shader::SWITCHES {
            hash.update(name.as_bytes());
            hash.update(b"=");
            if let Some(value) = std::env::var_os(name) {
                hash.update(value.as_encoded_bytes());
            }
            hash.update(&[0]);
        }
        // And which clean-up passes ran over the translated code.
        hash.update(&tempo_shader::emit::shader_opt().to_le_bytes());
        *hash.finalize().as_bytes()
    })
}

/// How much of what the console's program declares its translation declares
/// (`tempo_shader::emit::handed`): each is an entry of its own.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum Handing {
    Declared,
    /// A pixel program's inputs that it reads.
    Read,
    /// A mesh program's outputs that its pixel program reads.
    For(Vec<Handed>),
    /// These 16-bit values two to a component, in a mesh program and its pixel program
    /// (`handed::in_pairs`).
    Paired(Vec<Handed>),
}

impl Handing {
    fn scope<R>(&self, f: impl FnOnce() -> R) -> R {
        match self {
            Handing::Declared => f(),
            Handing::Read => handed::only_what_is_read(f),
            Handing::For(read) => handed::for_reader(read.clone(), f),
            Handing::Paired(values) => handed::in_pairs(values.clone(), f),
        }
    }

    /// The rules' digest in the key of a translation made so.
    fn key(&self, rules: [u8; 32]) -> [u8; 32] {
        let mut hash = blake3::Hasher::new();
        hash.update(&rules);
        match self {
            Handing::Declared => return rules,
            Handing::Read => {
                hash.update(b"what it reads");
            }
            Handing::For(values) | Handing::Paired(values) => {
                if matches!(self, Handing::Paired(_)) {
                    hash.update(b"two to a component");
                }
                for value in values {
                    hash.update(&(value.name.len() as u64).to_le_bytes());
                    hash.update(value.name.as_bytes());
                    hash.update(&value.index.to_le_bytes());
                }
            }
        }
        *hash.finalize().as_bytes()
    }
}

/// The translation of a console shader container, from the cache when
/// there is one.
pub(crate) fn host_shader(container: &[u8], handing: &Handing) -> Result<HostShader, String> {
    let translate = |c: &[u8]| tempo_shader::emit::translate(c).map_err(|e| e.to_string());
    translation(container, "shader.dxil", handing, translate)
}

/// The quad mask variant of a pixel program's translation
/// (`tempo_shader::emit::translate_quad_masked`), from the cache when there
/// is one: an entry of its own, beside the program's translation.
pub(crate) fn host_shader_quad_masked(
    container: &[u8],
    handing: &Handing,
) -> Result<HostShader, String> {
    let translate =
        |c: &[u8]| tempo_shader::emit::translate_quad_masked(c).map_err(|e| e.to_string());
    translation(container, "shader-quad-mask.dxil", handing, translate)
}

/// The Ray Reconstruction variant of a program's translation
/// (`tempo_shader::emit::translate_rr_variant`), from the cache when there is
/// one: an entry of its own, beside the program's translation.
pub(crate) fn host_shader_rr_variant(container: &[u8]) -> Result<HostShader, String> {
    let translate =
        |c: &[u8]| tempo_shader::emit::translate_rr_variant(c).map_err(|e| e.to_string());
    translation(container, "shader-rr.dxil", &Handing::Declared, translate)
}

/// The translation of a compute program with several of the console's thread groups in one of
/// the host's (`tempo_shader::emit::as_joined`), from the cache when there is one: an entry of
/// its own, beside the program's translation.
pub(crate) fn host_shader_joined(container: &[u8]) -> Result<HostShader, String> {
    let translate = |c: &[u8]| {
        tempo_shader::emit::as_joined(|| tempo_shader::emit::translate(c))
            .map_err(|e| e.to_string())
    };
    translation(
        container,
        "shader-joined.dxil",
        &Handing::Declared,
        translate,
    )
}

/// The translation of a container with no table view or image read through
/// a binding of its own (`tempo_shader::emit::without_promotion`), for a
/// program whose code is a replacement made against that interface
/// (`crate::shader_replace`): an entry of its own, beside the program's
/// translation.
pub(crate) fn host_shader_unpromoted(
    container: &[u8],
    handing: &Handing,
) -> Result<HostShader, String> {
    let translate = |c: &[u8]| {
        tempo_shader::emit::without_promotion(|| tempo_shader::emit::translate(c))
            .map_err(|e| e.to_string())
    };
    translation(container, "shader-unpromoted.dxil", handing, translate)
}

/// [`host_shader_quad_masked`]'s with no such binding either, for a pipeline
/// whose stages do not fit one root signature together (`crate::pipeline`
/// `Runs::QuadMaskedUnpromoted`): an entry of its own.
pub(crate) fn host_shader_quad_masked_unpromoted(
    container: &[u8],
    handing: &Handing,
) -> Result<HostShader, String> {
    let translate = |c: &[u8]| {
        tempo_shader::emit::without_promotion(|| tempo_shader::emit::translate_quad_masked(c))
            .map_err(|e| e.to_string())
    };
    translation(
        container,
        "shader-quad-mask-unpromoted.dxil",
        handing,
        translate,
    )
}

/// The form of a program's translation our own renderer binds
/// (`tempo_shader::emit::renderer`), from the cache when there is one: an entry
/// of its own, beside the program's translation.
pub fn renderer_shader(container: &[u8]) -> Result<HostShader, String> {
    let translate = |c: &[u8]| {
        tempo_shader::emit::as_renderer_form(|| tempo_shader::emit::translate(c))
            .map_err(|e| e.to_string())
    };
    translation(
        container,
        "shader-renderer.dxil",
        &Handing::Declared,
        translate,
    )
}

/// [`renderer_shader`] of a mesh program that hands on more than D3D12 lets one
/// (`handed::hands_on_too_much`), for a pixel program that reads `read` of it
/// (`handed::read_by`): an entry for each set of values read.
pub fn renderer_mesh(container: &[u8], read: &[Handed]) -> Result<HostShader, String> {
    let translate = |c: &[u8]| {
        tempo_shader::emit::as_renderer_form(|| tempo_shader::emit::translate(c))
            .map_err(|e| e.to_string())
    };
    let handing = Handing::For(read.to_vec());
    translation(container, "shader-renderer-mesh.dxil", &handing, translate)
}

fn translation(
    container: &[u8],
    id: &'static str,
    handing: &Handing,
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> Result<HostShader, String> {
    let rules = handing.key(tempo_shader::emit::rules_for(container));
    let translate = |c: &[u8]| handing.scope(|| translate(c));
    match CACHE.get() {
        Some(cache) => cached(
            cache,
            id,
            build(),
            tempo_shader::emit::host_uses_wave32(),
            tempo_shader::emit::differs_by_diagnostics(container),
            &rules,
            container,
            translate,
        ),
        None => translate(container),
    }
}

/// The cache entry's converter: the build, host wave mode, diagnostics mark,
/// rules and container in ([`KEYED`] bytes before the container), the encoded
/// translation out. `ran` tells a miss from a hit.
struct Translate<F> {
    /// The converter's name: the translation or its quad mask variant.
    id: &'static str,
    translate: F,
    ran: AtomicBool,
}

impl<F: Fn(&[u8]) -> Result<HostShader, String> + Send + Sync> Converter for Translate<F> {
    fn id(&self) -> &'static str {
        self.id
    }
    fn version(&self) -> u32 {
        // Version 1 did not distinguish translations made for 32-lane hosts.
        2
    }
    fn convert(&self, input: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.ran.store(true, Ordering::Relaxed);
        let shader = (self.translate)(&input[KEYED..]).map_err(anyhow::Error::msg)?;
        let _zone = tempo_tracy::zone!("shader cache: encode");
        Ok(encode(&shader))
    }
}

/// The key's bytes before the container: the build, the host wave mode, the
/// diagnostics mark and the rules.
const KEYED: usize = 32 + 1 + 1 + 32;

/// `diagnostics`: whether this build's translation of the container is one a
/// build without the diagnostics feature does not make
/// (`tempo_shader::emit::differs_by_diagnostics`). Only those entries are
/// kept apart: every other translation is the same in both builds, which
/// share them. `rules`: the digest of the rules by hash that apply to the
/// container's program (`tempo_shader::emit::rules_for`).
#[allow(clippy::too_many_arguments)]
fn cached(
    cache: &Cache,
    id: &'static str,
    build: &[u8; 32],
    wave32: bool,
    diagnostics: bool,
    rules: &[u8; 32],
    container: &[u8],
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> Result<HostShader, String> {
    let input = [
        &build[..],
        &[u8::from(wave32)],
        &[u8::from(diagnostics)],
        &rules[..],
        container,
    ]
    .concat();
    debug_assert_eq!(input.len(), KEYED + container.len());
    let converter = Translate {
        id,
        translate,
        ran: AtomicBool::new(false),
    };
    for _ in 0..2 {
        let path = cache
            .get_or_convert(&converter, &input)
            .map_err(|e| format!("{e:#}"))?;
        let read = {
            let _zone = tempo_tracy::zone!("shader cache: read");
            std::fs::read(&path).ok().and_then(|b| decode(&b))
        };
        if let Some(shader) = read {
            let (counter, what) = if converter.ran.load(Ordering::Relaxed) {
                (&MISSES, "translated and cached")
            } else {
                (&HITS, "from the cache")
            };
            counter.fetch_add(1, Ordering::Relaxed);
            tracing::trace!(path = %path.display(), "shader cache: {what}");
            return Ok(shader);
        }
        tracing::debug!(path = %path.display(), "shader cache: entry unreadable, translated again");
        let _ = std::fs::remove_file(&path);
    }
    MISSES.fetch_add(1, Ordering::Relaxed);
    (converter.translate)(container)
}

const MAGIC: &[u8; 4] = b"VSH1";
const STAGES: [HwStage; 8] = [
    HwStage::Ls,
    HwStage::Hs,
    HwStage::Es,
    HwStage::Gs,
    HwStage::Vs,
    HwStage::Ps,
    HwStage::Ms,
    HwStage::Cs,
];

fn root_code(r: RootType) -> u32 {
    match r {
        RootType::Constants => 0,
        RootType::Descriptor => 1,
        RootType::Table => 2,
        RootType::ImmediateSampler => 3,
        RootType::ResourceHeap => 4,
        RootType::SamplerHeap => 5,
        RootType::Other(x) => 6 + x,
    }
}

fn root_type(code: u32) -> RootType {
    match code {
        0 => RootType::Constants,
        1 => RootType::Descriptor,
        2 => RootType::Table,
        3 => RootType::ImmediateSampler,
        4 => RootType::ResourceHeap,
        5 => RootType::SamplerHeap,
        x => RootType::Other(x - 6),
    }
}

/// Little-endian words and length-prefixed lists.
fn encode(s: &HostShader) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let word = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
    let stage = STAGES.iter().position(|&x| x == s.stage).unwrap_or(0) as u32;
    word(&mut out, stage);
    word(&mut out, s.dxil.len() as u32);
    out.extend(&s.dxil);
    word(&mut out, s.user_data.len() as u32);
    for u in &s.user_data {
        for v in [u.index, u32::from(u.slot), root_code(u.root), u.dword] {
            word(&mut out, v);
        }
    }
    word(&mut out, s.samplers.len() as u32);
    for sampler in &s.samplers {
        for &v in sampler {
            word(&mut out, v);
        }
    }
    word(&mut out, s.static_samplers.len() as u32);
    for t in &s.static_samplers {
        let [u, v, w] = t.address;
        let words = [
            t.filter,
            u,
            v,
            w,
            t.mip_lod_bias.to_bits(),
            t.max_anisotropy,
            t.comparison,
            t.border,
            t.min_lod.to_bits(),
            t.max_lod.to_bits(),
        ];
        for v in words {
            word(&mut out, v);
        }
    }
    for slots in [&s.root_cbvs, &s.root_srvs, &s.root_uavs] {
        word(&mut out, slots.len() as u32);
        out.extend(slots);
    }
    word(&mut out, s.root_indexed_views.len() as u32);
    for view in &s.root_indexed_views {
        for value in [
            u32::from(view.table_slot),
            u32::from(view.constant_slot),
            view.constant_dword,
            view.byte_offset,
            u32::from(view.shift),
        ] {
            word(&mut out, value);
        }
    }
    word(&mut out, s.half_views.len() as u32);
    for &(slot, dword) in &s.half_views {
        word(&mut out, u32::from(slot));
        word(&mut out, dword);
    }
    word(&mut out, s.half_accesses);
    for n in s.lds_meetings {
        word(&mut out, n);
    }
    word(&mut out, s.constant_reads.len() as u32);
    for &(slot, dword, end, computed) in &s.constant_reads {
        for value in [u32::from(slot), dword, end, computed] {
            word(&mut out, value);
        }
    }
    word(&mut out, s.promoted_cbvs.len() as u32);
    for p in &s.promoted_cbvs {
        for value in [
            u32::from(p.register),
            u32::from(p.slot),
            p.entry,
            p.reach,
            u32::from(p.early),
        ] {
            word(&mut out, value);
        }
    }
    for promoted in [&s.promoted_images, &s.promoted_uavs] {
        word(&mut out, promoted.len() as u32);
        for p in promoted {
            for value in [u32::from(p.register), u32::from(p.slot), p.entry] {
                word(&mut out, value);
            }
        }
    }
    word(&mut out, s.slot_views.len() as u32);
    for &(slot, entry) in &s.slot_views {
        word(&mut out, u32::from(slot));
        word(&mut out, entry);
    }
    out
}

fn decode(bytes: &[u8]) -> Option<HostShader> {
    struct Reader<'a>(&'a [u8]);
    impl<'a> Reader<'a> {
        fn take(&mut self, n: usize) -> Option<&'a [u8]> {
            let (head, rest) = self.0.split_at_checked(n)?;
            self.0 = rest;
            Some(head)
        }
        fn word(&mut self) -> Option<u32> {
            Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
        }
        fn list(&mut self) -> Option<Vec<u8>> {
            let n = self.word()? as usize;
            Some(self.take(n)?.to_vec())
        }
    }
    let mut r = Reader(bytes);
    if r.take(4)? != MAGIC {
        return None;
    }
    let stage = *STAGES.get(r.word()? as usize)?;
    let dxil = r.list()?;
    let n = r.word()? as usize;
    let mut user_data = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        user_data.push(UserData {
            index: r.word()?,
            slot: u8::try_from(r.word()?).ok()?,
            root: root_type(r.word()?),
            dword: r.word()?,
        });
    }
    let n = r.word()? as usize;
    let mut samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        samplers.push([r.word()?, r.word()?, r.word()?, r.word()?]);
    }
    let n = r.word()? as usize;
    let mut static_samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        static_samplers.push(StaticSampler {
            filter: r.word()?,
            address: [r.word()?, r.word()?, r.word()?],
            mip_lod_bias: f32::from_bits(r.word()?),
            max_anisotropy: r.word()?,
            comparison: r.word()?,
            border: r.word()?,
            min_lod: f32::from_bits(r.word()?),
            max_lod: f32::from_bits(r.word()?),
        });
    }
    let root_cbvs = r.list()?;
    let root_srvs = r.list()?;
    let root_uavs = r.list()?;
    let n = r.word()? as usize;
    let mut root_indexed_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        root_indexed_views.push(RootIndexedView {
            table_slot: u8::try_from(r.word()?).ok()?,
            constant_slot: u8::try_from(r.word()?).ok()?,
            constant_dword: r.word()?,
            byte_offset: r.word()?,
            shift: u8::try_from(r.word()?).ok().filter(|&s| s < 32)?,
        });
    }
    let n = r.word()? as usize;
    let mut half_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        half_views.push((u8::try_from(r.word()?).ok()?, r.word()?));
    }
    let half_accesses = r.word()?;
    let lds_meetings = [r.word()?, r.word()?];
    let n = r.word()? as usize;
    let mut constant_reads = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        constant_reads.push((
            u8::try_from(r.word()?).ok()?,
            r.word()?,
            r.word()?,
            r.word()?,
        ));
    }
    let n = r.word()? as usize;
    let mut promoted_cbvs = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        promoted_cbvs.push(tempo_shader::emit::PromotedCbv {
            register: u8::try_from(r.word()?).ok()?,
            slot: u8::try_from(r.word()?).ok()?,
            entry: r.word()?,
            reach: r.word()?,
            early: r.word()? != 0,
        });
    }
    let mut promoted = [Vec::new(), Vec::new()];
    for list in &mut promoted {
        let n = r.word()? as usize;
        list.reserve(n.min(256));
        for _ in 0..n {
            list.push(tempo_shader::emit::PromotedImage {
                register: u8::try_from(r.word()?).ok()?,
                slot: u8::try_from(r.word()?).ok()?,
                entry: r.word()?,
            });
        }
    }
    let [promoted_images, promoted_uavs] = promoted;
    let n = r.word()? as usize;
    let mut slot_views = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        slot_views.push((u8::try_from(r.word()?).ok()?, r.word()?));
    }
    r.0.is_empty().then_some(HostShader {
        stage,
        dxil,
        user_data,
        samplers,
        static_samplers,
        root_cbvs,
        root_srvs,
        root_uavs,
        root_indexed_views,
        half_views,
        half_accesses,
        lds_meetings,
        constant_reads,
        slot_views,
        promoted_cbvs,
        promoted_images,
        promoted_uavs,
        form: Default::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempo_shader::harness::bindings;

    /// What an entry keeps is what the translation gave, in the layer's form and the renderer's:
    /// the program reads through every kind of binding a table's views have.
    #[test]
    fn an_entry_reads_back_as_the_translation_it_was_made_of() {
        let program = bindings::program(bindings::Reads {
            buffer: 4,
            constants: 16,
        });
        let translate = || bindings::translate(&program).expect("translate");
        for mut shader in [translate(), tempo_shader::emit::as_renderer_form(translate)] {
            // (how it was translated is not kept)
            shader.form = Default::default();
            let bytes = encode(&shader);
            assert_eq!(decode(&bytes), Some(shader));
            assert_eq!(decode(&bytes[..bytes.len() - 4]), None);
        }
    }

    #[test]
    fn a_translation_that_hands_on_something_else_has_another_key() {
        let value = |name: &str, index| Handed {
            name: name.to_owned(),
            index,
        };
        let handings = [
            Handing::Declared,
            Handing::Read,
            Handing::For(vec![]),
            Handing::For(vec![value("a", 0)]),
            Handing::For(vec![value("a", 1)]),
            Handing::For(vec![value("a", 0), value("a", 1)]),
            Handing::For(vec![value("aa", 0)]),
            Handing::Paired(vec![value("a", 0)]),
            Handing::Paired(vec![value("a", 1)]),
        ];
        let keys: std::collections::HashSet<_> = handings.iter().map(|h| h.key([7; 32])).collect();
        assert_eq!(keys.len(), handings.len());
        // (a translation as declared is found where it always was)
        assert_eq!(Handing::Declared.key([7; 32]), [7; 32]);
    }
}
