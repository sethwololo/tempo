//! Rules for single programs, keyed by hash: what the general forms cannot give a program, and
//! what in its console code justifies the exception. The title is never updated, so a program's
//! code never changes and a rule here is for good. A rule belongs here when only that program
//! needs it; what many programs need is a rule of the translation itself.
//!
//! Three kinds of rule, each with the key available where it is consulted:
//!
//! - Replaced code ([`CODE`]): a stretch of the program's GFX10 code is swapped for other
//!   GFX10 code before the program is decoded (a program may have several such stretches),
//!   on a host of 32-lane waves or on every host as the rule says ([`replace_code`],
//!   consulted from [`crate::native::NativeProgram::patched_code`], which every translation
//!   path builds its IR from). What follows – IR, structurisation, lowering – then treats the
//!   program like any other. The key is the length and FNV-1a of the code, the only bytes
//!   that path holds.
//! - Lowering rules ([`Rules`], [`TABLE`]): what the lowering does differently for the
//!   program ([`rules`], entered in `emit` for every form tried). The key is the first 8
//!   bytes of the BLAKE3 hash of the container's `DXIL` part (the console code and its stage
//!   data): the 16 hex digits whose first 8 the `translate` tool prints as `~code` beside a
//!   container's `#hash`.
//!
//! - Rules by the program's own hash ([`Rule`], [`WHOLE`], [`IDLE_LDS_READS`], and the
//!   lowering lists [`ALIKE`], [`HALF_WAVE_LDS`], [`BATCHED_LANE_READS`], [`COUNTED_VIEWS`],
//!   [`CHOSEN_SAMPLERS`], [`OWN_BARRIERS`], [`ORDERED_VIEWS`], [`EXCHANGED_ADDS`],
//!   [`ROUNDED_POINT_SAMPLES`], [`STRIPPED_GONE`]): a
//!   form chosen for the program in `emit`, or a lowering detail ([`rule`], [`idle_lds_reads`],
//!   [`lowering`], [`stripped_gone`]: the lists' analyses are general, the lists say for which
//!   programs they are on). The key is the hash a program is known by ([`hash`]): the first 16 hex digits of the BLAKE3 of
//!   its container, which the saved shaders, the logs and the crash reports name it with.
//!
//! Containers that differ only around the code share either of the first two keys, so such a
//! rule holds for each of them; a rule of the third kind is for the one container.

use crate::dxbc::{Container, FourCC};
use crate::ir::Reg;

/// A stretch of one program's code replaced by other code.
pub(crate) struct Code {
    /// The key: the length in bytes and the FNV-1a (64-bit) of the program's GFX10 code as
    /// stored, which is what is replaced. (Containers that differ only around the code share a
    /// rule.)
    pub len: usize,
    pub fnv: u64,
    /// The bytes replaced, `from..to`: `words`, then `s_nop` up to `to`; more words than fit
    /// there go after the program's end, with a branch to them and one back to `to`.
    pub from: usize,
    pub to: usize,
    pub words: &'static [u32],
    /// Whether the rule holds on every host, or only on one of 32-lane waves (code that has
    /// no form there; a host with the console's waves runs the title's code as it is).
    pub every_host: bool,
}

/// The table.
pub(crate) const CODE: &[Code] = include!("by_hash/code.rs");

/// The replacement of CS_DefragHeap_ComputeRelocations' scan (0xcc..0x5dc), for the two builds
/// of the program in [`CODE`]: see the comment of the first.
const DEFRAG_SCAN: &[u32] = include!("by_hash/defrag_scan.rs");

const S_NOP: u32 = 0xBF80_0000;

/// `TEMPO_NO_VIGNETTE=1`: entries of [`CODE`]'s kind that leave out the title's vignette (the
/// darkening toward the screen's edges); see the file, and `super::postfx` for the rest of
/// what the switch takes out. Off, they apply to no program, so no
/// translation and no cache key changes ([`rules_for`] digests what [`code_rules`] gives).
/// (larp-dilih 1.2.3)
const NO_VIGNETTE: &[Code] = include!("by_hash/no_vignette.rs");

/// `TEMPO_NO_SCREEN_GRADIENT=1`: entries of [`CODE`]'s kind that leave out the screen gradient
/// of the six composites `super::postfx` does not find it in; see the file. Off, as
/// [`NO_VIGNETTE`].
const NO_SCREEN_GRADIENT_DM: &[Code] = include!("by_hash/no_screen_gradient_dm.rs");

/// `TEMPO_NO_LENS_FLARE=1`: entries of [`CODE`]'s kind that leave out the title's lens flares
/// (the ghosts and halos, and the star streaks of bright points); see the file. Off, as
/// [`NO_VIGNETTE`].
const NO_LENS_FLARE: &[Code] = include!("by_hash/no_lens_flare.rs");

/// The entries of [`CODE`]'s kind that make the cells the irradiance cache's own rays mark live 255
/// frames, not 64; see the file. On unless `TEMPO_RT_CACHE_CELLS=title` (the `rt_cache_cells` row).
const LONG_CACHE_CELLS: &[Code] = include!("by_hash/long_cache_cells.rs");

/// `TEMPO_RT_LIGHT_HISTORY=long` (the `rt_light_history` row): the entry of [`CODE`]'s kind that
/// makes the global illumination's screen probes hold 32 frames of history, not 16; see the file.
/// Off, as [`NO_VIGNETTE`].
const LIGHT_HISTORY: &[Code] = include!("by_hash/light_history.rs");

/// The entry of [`CODE`]'s kind that has the same probes hold their history in corners too; see
/// the file. On unless `TEMPO_RT_LIGHT_HISTORY=title` (the `rt_light_history` row).
const CORNER_HISTORY: &[Code] = include!("by_hash/corner_history.rs");

/// The entries of [`CODE`]'s kind that have the same probes walk their tile in the order of an even
/// sequence, not by chance; see the file. On as [`CORNER_HISTORY`].
const PROBE_PLACES: &[Code] = include!("by_hash/probe_places.rs");

/// The entry of [`CODE`]'s kind that has what a glass's reflection rays hit shaded, not copied from
/// the screen; see the file. On unless `TEMPO_RT_HIT_LIGHT=title` (the `rt_hit_light` row);
/// `super::hit_cells` is the rest of what the switch does.
const GLASS_HITS: &[Code] = include!("by_hash/glass_hits.rs");

/// The entry of [`CODE`]'s kind that has the opaque reflections' temporal resolve keep its history
/// where few of the frame's rays are around a pixel; see the file. On unless
/// `TEMPO_RT_REFLECTION_HISTORY=title`.
const FEW_RAYS: &[Code] = include!("by_hash/few_rays.rs");

/// The entries of [`CODE`]'s kind that start the march of the lamps' contact shadows two pixels
/// off the surface; see the file. On unless `TEMPO_CONTACT_SHADOWS=title`.
const CONTACT_SHADOWS: &[Code] = include!("by_hash/contact_shadows.rs");

/// The entries of [`CODE`]'s kind that have the reflections read the texture of every leaf their
/// rays meet; see the file. On unless `TEMPO_RT_REFLECTION_LEAVES=title`.
const REFLECTED_LEAVES: &[Code] = include!("by_hash/reflected_leaves.rs");

/// `TEMPO_PICTURE_FIXES=title` (the `clean_reflections` row): the corrections that have no row of their own
/// are off, as each one's switch at `title` turns it off.
fn title_picture() -> bool {
    tempo_switch::word!("TEMPO_PICTURE_FIXES", ["title"]).is_some()
}

/// `TEMPO_RT_YOUNG_LIGHT=title`: without [`super::young_light`].
fn title_young_light() -> bool {
    title_picture() || tempo_switch::word!("TEMPO_RT_YOUNG_LIGHT", ["title"]).is_some()
}

fn light_history() -> Option<&'static str> {
    tempo_switch::word!("TEMPO_RT_LIGHT_HISTORY", ["long", "title"])
}

fn title_reflection_history() -> bool {
    title_picture() || tempo_switch::word!("TEMPO_RT_REFLECTION_HISTORY", ["title"]).is_some()
}

fn title_contact_shadows() -> bool {
    title_picture() || tempo_switch::word!("TEMPO_CONTACT_SHADOWS", ["title"]).is_some()
}

fn title_reflected_leaves() -> bool {
    title_picture() || tempo_switch::word!("TEMPO_RT_REFLECTION_LEAVES", ["title"]).is_some()
}

fn long_cache_cells() -> bool {
    tempo_switch::word!("TEMPO_RT_CACHE_CELLS", ["long", "title"]) != Some("title")
}

fn no_lens_flare() -> bool {
    tempo_switch::flag!("TEMPO_NO_LENS_FLARE")
}

/// The rules of [`CODE`] (and, switched on, [`NO_VIGNETTE`], [`NO_SCREEN_GRADIENT_DM`],
/// [`NO_LENS_FLARE`], [`LONG_CACHE_CELLS`], [`LIGHT_HISTORY`], [`CORNER_HISTORY`],
/// [`PROBE_PLACES`], [`GLASS_HITS`], [`FEW_RAYS`], [`CONTACT_SHADOWS`], [`REFLECTED_LEAVES`] and
/// [`super::young_light`]; in the translation of a Ray Reconstruction variant,
/// [`rr_full_rate_count`]) for a program's GFX10 code as stored, on this host, in the table's
/// order: a program may have several, each a stretch of its own.
fn code_rules(code: &[u8]) -> impl Iterator<Item = &'static Code> {
    let (len, fnv) = (code.len(), code_key(code));
    let asked = super::postfx::asked();
    let opt_in = [
        (asked.vignette, NO_VIGNETTE),
        (asked.gradient, NO_SCREEN_GRADIENT_DM),
        (no_lens_flare(), NO_LENS_FLARE),
        (long_cache_cells(), LONG_CACHE_CELLS),
        (light_history() == Some("long"), LIGHT_HISTORY),
        (light_history() != Some("title"), CORNER_HISTORY),
        (light_history() != Some("title"), PROBE_PLACES),
        (super::hit_cells::asked(), GLASS_HITS),
        (!title_reflection_history(), FEW_RAYS),
        (!title_contact_shadows(), CONTACT_SHADOWS),
        (!title_reflected_leaves(), REFLECTED_LEAVES),
        // (Ray Reconstruction takes the reflections as they come)
        (
            !title_young_light() && !RR_VARIANT.get(),
            super::young_light::entries(),
        ),
    ];
    // (the Ray Reconstruction variant's, in its translation alone)
    let rr = RR_VARIANT.get().then(rr_full_rate_count).flatten();
    CODE.iter()
        .chain(
            opt_in
                .into_iter()
                .filter(|&(on, _)| on)
                .flat_map(|(_, entries)| entries),
        )
        .chain(rr)
        .filter(|r| r.every_host || super::host_uses_wave32())
        .filter(move |r| r.len == len && r.fnv == fnv)
}

/// `code` (a program's GFX10 code as stored) with what [`CODE`] replaces in that program on
/// this host.
pub(crate) fn replace_code(code: &mut Vec<u8>) {
    let rules: Vec<&Code> = code_rules(code).collect();
    for rule in rules {
        put(code, rule);
    }
}

fn put(code: &mut Vec<u8>, rule: &Code) {
    let aside = [s_branch(rule.from, code.len())];
    let fits = 4 * rule.words.len() <= rule.to - rule.from;
    let words = if fits { rule.words } else { &aside };
    let words = words.iter().copied().chain(std::iter::repeat(S_NOP));
    for (at, word) in (rule.from..rule.to).step_by(4).zip(words) {
        code[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    if !fits {
        code.extend(rule.words.iter().flat_map(|w| w.to_le_bytes()));
        code.extend(s_branch(code.len(), rule.to).to_le_bytes());
    }
}

/// `s_branch` at byte `at` of the code to byte `to`, both whole words.
fn s_branch(at: usize, to: usize) -> u32 {
    let words = (to as isize - at as isize) / 4 - 1;
    0xBF82_0000 | u32::from(words as i16 as u16)
}

/// The FNV-1a (64-bit) of a program's code as stored: with the code's length, the key of a
/// [`Code`] rule.
pub fn code_key(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// What is overridden for one program. The default overrides nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Rules {
    /// `ds_swizzle_b32` gives 0 for a source lane outside EXEC, as the ISA has it (the
    /// instruction reads `thread_valid[j] ? data[j] : 0`), where every lane of the wave walks
    /// the code and EXEC is each lane's guard. Without the rule a swizzle reads whatever the
    /// source lane's register holds.
    pub swizzle_exec: bool,
    /// Registers whose values coming into a join over one of its edges the console never
    /// reads ([`Unread`]): the lowering takes those edges for dead (`Lower::live_edges`), so a
    /// value without a host form there stops nothing. The entry's comment says why no lane
    /// that comes that way reads them.
    pub unread: &'static [Unread],
}

/// Registers no lane carries to a read over one edge into a join: the join's and the
/// predecessor's block, each by the offset of its first instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Unread {
    pub join: usize,
    pub from: usize,
    pub regs: &'static [Reg],
}

/// (code hash, the saved container and the program's name, what is overridden).
const TABLE: &[(u64, &str, Rules)] = include!("by_hash/rules.rs");

/// The key of the program in `c`: see the module notes. None without a `DXIL` part.
fn key(c: &Container) -> Option<u64> {
    let code = c.part(FourCC::DXIL)?.data;
    let hash = blake3::hash(code);
    let mut first = [0u8; 8];
    first.copy_from_slice(&hash.as_bytes()[..8]);
    Some(u64::from_be_bytes(first))
}

/// The rules of the program in `c`.
pub(super) fn rules(c: &Container) -> Rules {
    let Some(key) = key(c) else {
        return Rules::default();
    };
    let Some(row) = TABLE.iter().find(|row| row.0 == key) else {
        return Rules::default();
    };
    row.2
}

thread_local! {
    /// The rules of the program being emitted on this thread ([`enter`]).
    static CURRENT: std::cell::Cell<Rules> =
        const { std::cell::Cell::new(Rules { swizzle_exec: false, unread: &[] }) };
}

/// Restores the rules that held before [`enter`] when dropped.
pub(super) struct Entered(Rules);

impl Drop for Entered {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

/// Makes `rules` the current ones on this thread until the result is dropped: the lowering
/// reads them ([`current`]) for every form of the program it tries.
pub(super) fn enter(rules: Rules) -> Entered {
    Entered(CURRENT.replace(rules))
}

/// The rules of the program being emitted on this thread; none outside [`enter`].
pub(super) fn current() -> Rules {
    CURRENT.get()
}

thread_local! {
    /// The hash of the program being emitted on this thread ([`enter_hash`]).
    static HASH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Restores the hash that held before [`enter_hash`] when dropped.
pub(super) struct EnteredHash(u64);

impl Drop for EnteredHash {
    fn drop(&mut self) {
        HASH.set(self.0);
    }
}

/// Makes `hash` ([`hash`]) the current program's on this thread until the result is dropped.
pub(super) fn enter_hash(hash: u64) -> EnteredHash {
    EnteredHash(HASH.replace(hash))
}

/// The hash of the program being emitted on this thread; 0 outside [`enter_hash`].
pub(super) fn current_hash() -> u64 {
    HASH.get()
}

/// What is done differently for a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rule {
    /// A console wave64 compute program whose thread group is one console wave, on a host of
    /// 32-lane waves: the program as it is, with the per-lane branches around its cross-lane
    /// code taken by the whole console wave (`widen` in the parent module) and the two host
    /// waves exchanging through group memory – before the forms that leave skips out and
    /// before any approximate form. For a program whose wave is its unit of work (a tile, a probe):
    /// each half-wave on its own would compute half-tile results.
    WaveWide,
    /// A console wave64 compute program on a host of 32-lane waves: before any other form
    /// for such a host, the program as the console runs it with every thread carrying two
    /// console lanes (`lane_pairs` in the parent module). A host wave then is a whole console
    /// wave and gives the wave-wide values itself: no group barrier, no group memory but the
    /// dword the host waves count themselves with. The entry's comment names the wave-wide
    /// values and why each half-wave's own would be wrong.
    LanePairs,
    /// A console wave64 compute program whose thread group is one console wave, on a host of
    /// 32-lane waves: before any approximate form, the program as the console runs it. The
    /// per-lane branches around its wave-wide values are taken by the whole console wave
    /// (`widen` in the parent module, on the program with every skip left in), and the two
    /// host waves exchange those values through group memory. The entry's comment names the
    /// wave-wide values and why each half-wave's own would be wrong.
    ///
    /// Unlike [`Rule::WaveWide`] it is tried after the exact forms, with the resources
    /// (waterfall proofs) tracked on the per-lane form of the program and with the lowering's
    /// rules for console branches (`lower::with_console_branches`: lane loops kept whole in
    /// their regions, values made of scalars read without an exchange).
    ConsoleBranches,
    /// [`Rule::ConsoleBranches`], with the first-lane reads of values made of scalars given as
    /// what each thread's scalars make (`lower::with_made`, `made`), a select on a lane mask
    /// that is EXEC or nothing by a scalar test among them, and with the per-lane branches
    /// whose regions write a scalar read outside them taken by the whole console wave. For a
    /// program whose first-lane reads of such values stand where not every lane runs (inside
    /// a loop each lane leaves on its own), where the two host waves cannot meet: each one's
    /// own first lane could be one outside EXEC.
    ConsoleBranchesMade,
    /// A console wave64 compute program whose thread group is one console wave, on a host of
    /// 32-lane waves: the program as it is, with the per-lane branches around its cross-lane
    /// code taken by the whole console wave (`widen` in the parent module) and the two host
    /// waves exchanging through group memory – before the forms that leave skips out and
    /// before any approximate form – and its first-lane reads of values made of scalars alone
    /// given as what each thread's scalars make (`lower::with_made`, `made`), with no
    /// exchange. For a program whose wave is its unit of work: each half-wave on its own would
    /// compute half-wave results.
    ///
    /// Not `emit`'s own wave-wide form, which starts from the program with its skips left
    /// out: there a wave with no lane in EXEC walks into loops the console never enters with
    /// EXEC empty, and a loop left by a VCC test (`s_cbranch_vccz` back while no lane's compare
    /// holds) never ends, since no lane's compare can hold. It runs to the iteration limit
    /// with every group barrier inside it, which is what stood on the card
    /// (`ptfx_CS_lightAtlas_Sprite`, 0x3898..0x612c, entered with the skip at 0x377c gone).
    WaveWideMade,
    /// A console wave64 compute program on a host of 32-lane waves whose only wave-wide values
    /// are the allocation idiom's (`lower::wave_local` proves it, or the rule does nothing):
    /// before any other form, each host wave as a wave of its own (`lower::with_local_waves`).
    /// Each host wave counts its own lanes and reserves its own slots with its own atomic add:
    /// no group barrier and no group memory but the dword the host waves count themselves with.
    /// For a program whose first form translates, with the two host waves exchanging lane masks
    /// and the reservation's base through group memory, and loses one host wave's slots on a
    /// host: the entry's comment says what was seen.
    LocalWaves,
}

const WHOLE: &[(u64, Rule)] = include!("by_hash/whole.rs");

/// Programs whose LDS reads stay inside the group's memory in the lanes outside EXEC
/// (`lower::with_idle_lds_reads`). Each of them runs on a host of 32-lane waves in a form that
/// leaves skips or early-outs out, so that every lane walks to the group barriers its LDS
/// accesses need; the lanes the console keeps out of a region then stand at its `ds_read`s
/// with whatever their address registers last held (the places of each program with its
/// entries).
// The same holds for every program that reads LDS under a guard; the rule is by hash only so
// that the other programs' translations stay as they are.
const IDLE_LDS_READS: &[u64] = include!("by_hash/idle_lds_reads.rs");

/// Whether the program in `c` is one of [`IDLE_LDS_READS`].
pub(super) fn idle_lds_reads(c: &Container) -> bool {
    idle_lds_reads_of(hash(c))
}

fn idle_lds_reads_of(h: u64) -> bool {
    IDLE_LDS_READS.contains(&h)
}

/// Programs that are one console wave per group and keep wave-uniform data in VGPRs: the
/// lowering asks [`super::alike`] what every lane of the console wave holds alike and which
/// blocks the wave reaches together, instead of the plainer `lower::lane_uniform` and
/// `lower::all_lane_blocks`. A first-lane read of a value alike in every lane is then the
/// lane's own value (no exchange), and a branch on such values is one the wave takes
/// together (the two host waves can meet behind it).
const ALIKE: &[u64] = include!("by_hash/alike.rs");

/// Programs whose LDS is read and written in one lane-branch region that only lanes of one
/// half of the console wave enter (`lower::lds_meetings` with the lane's number): one host wave
/// holds all of them, and the halves meet before and after the region.
const HALF_WAVE_LDS: &[u64] = include!("by_hash/half_wave_lds.rs");

/// Programs whose lane reads (`v_readlane_b32` at a lane of the other host wave, in a block
/// every lane runs) that stand together in one block share their two group barriers, one LDS
/// dword each (`Lower::lane_reads`).
const BATCHED_LANE_READS: &[u64] = include!("by_hash/batched_lane_reads.rs");

/// Programs that load a 4-dword buffer view from their table only to read its record count
/// (dword 2) as a number, and use the view for nothing else (`Lower::descriptor_data`): the
/// count is the host view's size over the stride of the program's used-resource entry, as for
/// a view an instruction uses.
const COUNTED_VIEWS: &[u64] = include!("by_hash/counted_views.rs");

/// Programs whose immediate sampler is one of two constants by the branch the wave took
/// (`Lower::chosen_samplers`): each constant gets a static sampler of its own, the sample is made
/// with each at the same place and coordinates, and each channel is taken from the sample of the
/// edge the wave came into the join by. The host has no sampler handle that control flow picks
/// (neither a phi nor a select of handles), so the program does not translate otherwise. What
/// the console code does, and the places of each program: with the entries.
const CHOSEN_SAMPLERS: &[u64] = include!("by_hash/chosen_samplers.rs");

/// Programs of several console waves per group, on a host of 32-lane waves, whose LDS needs no
/// barrier beyond the console's own when each host wave runs as a wave of its own (local waves,
/// `lower::with_local_waves`): between two of the console's `s_barrier`s, every LDS dword that
/// one lane writes and another lane reads is touched only by atomics, or by one lane alone. The
/// two host waves of a console wave then keep every order the program relies on without the
/// group barriers a console wave split in two otherwise gets before its LDS accesses
/// (`lower::lds_meetings`), and the wave-wide values are the allocation idiom's, whose
/// reservation may be an atomic add on a counter in LDS (`lower::wave_local`), shared by the
/// whole group as a buffer counter is by every group. These programs' local waves reserve no
/// exchange dwords. (The host waves' own count, `wave_base`, keeps its barrier in the prologue.)
///
/// The number is the LDS the program's own arrays take, in dwords (the console allocates in
/// 512-byte steps): the dword the host waves count themselves with (`wave_base`) goes after it,
/// inside the 32 KiB a host group may have. Every form of the program gets its LDS cut to that
/// number, so the program must not reach past it: say in the entry what bounds its addresses.
const OWN_BARRIERS: &[(u64, u32)] = include!("by_hash/own_barriers.rs");

/// Pixel programs whose unordered views are all rasterizer ordered on the console (its
/// primitive-ordered section, which waits for the earlier overlapping waves before it reads
/// and writes them): every UAV handle of the program is declared rasterizer ordered
/// (`Shader::heap_handle`). What in the console code shows which views the section orders:
/// with the entries.
const ORDERED_VIEWS: &[u64] = include!("by_hash/ordered_views.rs");

/// Compute programs whose LDS atomic adds (`ds_add_u32`, `ds_add_rtn_u32`) are emitted as a
/// compare-exchange loop on the dword (`lower::Lower::lds_exchanged_add`) instead of an
/// `atomicrmw add`: the same value stored, the same old value returned, for a host driver that
/// refuses the pipeline of the program with the atomic add. What the program adds and what
/// the driver refuses: with the entries.
const EXCHANGED_ADDS: &[u64] = include!("by_hash/exchanged_adds.rs");

/// Programs whose point samples through an immediate sampler that rounds (truncation bit clear)
/// move their coordinates up by 1/512 of a texel, half the 1/256 grid read back on PC RDNA2 (the
/// console's own is not measured), so the host reads the texel that grid rounds to at an edge
/// (`lower`, `point_rounds`). Each entry's comment says which samples read at texel edges and
/// what reading the texel before them breaks.
const ROUNDED_POINT_SAMPLES: &[u64] = include!("by_hash/rounded_point_samples.rs");

/// From LarpCity's #3261 as vodka carries it (skuza-oss/vodka cde79c7, GPL-3.0-or-later).
/// Programs whose scalar buffer reads (`s_buffer_load_dword*`) of a table's SRV at an offset
/// the code computes must stop at the title's view (`Lower::smem`): each such entry is taken
/// as a slot alone (`HostShader::slot_views`), so the host binds a raw view with the title's
/// bounds and D3D12 gives zero past it, as the console's range check does. Elsewhere the
/// entry may be served from the whole-heap view (`BYTES_IN_HEAP`), which keeps the view's
/// start but not its end. What the program reads past its view: with the entries.
const BOUNDED_SCALAR_READS: &[u64] = include!("by_hash/bounded_scalar_reads.rs");

/// From Clancy (ka1qux, clancy-larp 8fa21c2, `crates/clancy-shader/src/emit/by_hash.rs`;
/// GPL-3.0-or-later), after VIne-xmem 0eb13b2 (Tim-van-Oudheusden), which took the three of
/// LarpCity's pull request #669 to all of them.
/// The shadow programs that read and write the packed tile list and flags (an `R32_UINT` buffer)
/// through the typed view of table 0 dword 480 (user data 4): the tile classifiers, the raster
/// classifiers and the tiled distant-shadow traces. Their typed accesses there are unsigned
/// integers ([`Lowering::uint_buffer`]), not floats, a format the view does not have (checkered
/// shadows).
const UINT_TILE_LISTS: &[u64] = &[
    0x1580e5a72e54fcdf, // CS_ShadowTileSimpleClear
    0x67353810417f6c19, // CS_CalcRTClassificationListCounts
    0x4e9b58cc637d9272, // CS_WriteRTClassificationResults
    0x9991e29feaa26e3e, // CS_ShadowTileClassify
    0x7b2c3c1db2298f44, // CS_ShadowTileBalanceRTCost
    0x0c028454b58543f0, // CS_ShadowUnifiedClearRaster
    0xeae3498e6553afa8, // CS_CalcRasterClassificationListCounts
    0xb8f3f7979d6bbc50, // CS_WriteRasterClassificationResults
    0xa1b20bc47e3c9597, // CS_RTDistantShadowTrace32_Tiled
    0x17829ac71aab4e8d, // CS_RTDistantShadowTraceTemporalUpsample4X32_Tiled
    0xe8c962358d862e3f, // CS_RTDistantShadowTraceLeakPlug32_Tiled
    0xafeea48bbb9913ad, // CS_RTDistantShadowTraceLeakPlugTemporalUpsample4X32_Tiled
];

/// The tiled cascade and misc shadow programs: the tile list of [`UINT_TILE_LISTS`], and an
/// `R32_UINT` cascade view read through the typed view of table 0 dword 40
/// ([`Lowering::uint_srv`]). From Clancy 8fa21c2, as [`UINT_TILE_LISTS`].
const UINT_CASCADES: &[u64] = &[
    0x191ecaed66eea3b1, // CS_ShadowRenderTiledCascades
    0xab5455fc6abb804f, // CS_ShadowRenderTiledCascadesAlpha
    0xce79e9eba7ae0348, // CS_ShadowRenderTiledCascadesPPPC
    0xbe6ce5d849d51127, // CS_ShadowRenderTiledCascadesCB
    0xd7db57731ada919b, // CS_ShadowRenderTiledCascadesAlphaPPPC
    0x922e1d0ee1e19a85, // CS_ShadowRenderTiledCascadesAlphaCB
    0x20b78ee12ecdb57d, // CS_ShadowRenderTiledCascadesCBPPPC
    0xf133e35efed2a48a, // CS_ShadowRenderTiledCascadesAlphaCBPPPC
    0x804b342cb4b9d1e9, // CS_ShadowRenderTiledMiscCB
    0x65de113e23fa4fdd, // CS_ShadowRenderTiledMisc
    0x31d703207b51549a, // CS_ShadowRenderTiledMiscAlpha
    0x240cb516c1af0bc3, // CS_ShadowRenderTiledMiscHair
    0x1d44a723bdebbf27, // CS_ShadowRenderTiledMiscHairAlpha
    0x56f3bf2d9388e5a7, // CS_ShadowRenderTiledMiscCBPPPC
    0x466ec41d3f9d24c0, // CS_ShadowRenderTiledMiscPPPC
    0xb4b0427232707598, // CS_ShadowRenderTiledMiscHairPPPC
    0xabd7a22106898c66, // CS_ShadowRenderTiledMiscHairAlphaPPPC
    0xfa0bd10a35bfef3c, // CS_ShadowRenderTiledMiscAlphaPPPC
];

/// The lowering details switched on for one program. The default switches nothing on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Lowering {
    /// [`ALIKE`].
    pub alike: bool,
    /// [`HALF_WAVE_LDS`].
    pub halves: bool,
    /// [`BATCHED_LANE_READS`].
    pub batch: bool,
    /// [`COUNTED_VIEWS`].
    pub counted: bool,
    /// [`CHOSEN_SAMPLERS`].
    pub chosen_samplers: bool,
    /// [`OWN_BARRIERS`]: the dwords of LDS the program's own arrays take.
    pub own_barriers: Option<u32>,
    /// [`ORDERED_VIEWS`].
    pub ordered_views: bool,
    /// [`EXCHANGED_ADDS`].
    pub exchanged_adds: bool,
    /// [`ROUNDED_POINT_SAMPLES`].
    pub rounded_points: bool,
    /// [`BOUNDED_SCALAR_READS`].
    pub bounded_scalar_reads: bool,
    /// Table view containing a scalar unsigned UAV: user-data index and table dword.
    pub uint_buffer: Option<(u8, u32)>,
    /// Table view of a scalar unsigned SRV read through a typed load: user-data index and table
    /// dword.
    pub uint_srv: Option<(u8, u32)>,
}

/// The lowering details of the program in `c`.
pub(super) fn lowering(c: &Container) -> Lowering {
    lowering_of(hash(c))
}

fn lowering_of(h: u64) -> Lowering {
    Lowering {
        alike: ALIKE.contains(&h),
        halves: HALF_WAVE_LDS.contains(&h),
        batch: BATCHED_LANE_READS.contains(&h),
        counted: COUNTED_VIEWS.contains(&h),
        chosen_samplers: CHOSEN_SAMPLERS.contains(&h),
        own_barriers: OWN_BARRIERS.iter().find(|e| e.0 == h).map(|e| e.1),
        ordered_views: ORDERED_VIEWS.contains(&h),
        exchanged_adds: EXCHANGED_ADDS.contains(&h),
        rounded_points: ROUNDED_POINT_SAMPLES.contains(&h),
        bounded_scalar_reads: BOUNDED_SCALAR_READS.contains(&h),
        // The shadow programs access packed tile flags (and the cascades' view) through R32_UINT.
        uint_buffer: (UINT_TILE_LISTS.contains(&h) || UINT_CASCADES.contains(&h))
            .then_some((4, 480)),
        uint_srv: UINT_CASCADES.contains(&h).then_some((4, 40)),
    }
}

thread_local! {
    /// The lowering details of the program being emitted on this thread ([`enter_lowering`]).
    static LOWERING: std::cell::Cell<Lowering> =
        const { std::cell::Cell::new(Lowering {
            alike: false,
            halves: false,
            batch: false,
            counted: false,
            chosen_samplers: false,
            own_barriers: None,
            ordered_views: false,
            exchanged_adds: false,
            rounded_points: false,
            bounded_scalar_reads: false,
            uint_buffer: None,
            uint_srv: None,
        }) };
}

/// Restores the details that held before [`enter_lowering`] when dropped.
pub(super) struct EnteredLowering(Lowering);

impl Drop for EnteredLowering {
    fn drop(&mut self) {
        LOWERING.set(self.0);
    }
}

/// Makes `l` the current details on this thread until the result is dropped: the lowering
/// reads them ([`current_lowering`]) for every form of the program it tries.
pub(super) fn enter_lowering(l: Lowering) -> EnteredLowering {
    EnteredLowering(LOWERING.replace(l))
}

/// The lowering details of the program being emitted on this thread; none outside
/// [`enter_lowering`].
pub(super) fn current_lowering() -> Lowering {
    LOWERING.get()
}

/// Programs whose stripped forms (`ir::without_early_outs`, `ir::without_skips`, alone or under
/// the wave-wide branches) keep each `s_cbranch_execz` they leave out as a mark, and keep a wave
/// that has no lane left there from what the console does not run behind it (`ir::gone_on`,
/// `lower::Lower::gone`): at an early-out it ends; behind a skip it loads and stores nothing and
/// leaves every loop at its next test. What in the console code asks for it: with the entries.
///
/// Keyed by hash so that no other program reaches the code: CS_ClusterLightsWorldSpace
/// (d3e5b737ea7cc150), whose APPROXIMATE local-waves form also leaves early-outs out, chose
/// another form with it and stays as it was.
pub(super) const STRIPPED_GONE: &[u64] = include!("by_hash/stripped_gone.rs");

/// Clean-up passes held to these bits for these programs (`by_hash/opt_passes.rs`).
const OPT_PASSES: &[(u64, u32)] = include!("by_hash/opt_passes.rs");

/// The clean-up passes [`OPT_PASSES`] holds the program with hash `h` to, if any.
pub(super) fn opt_passes_of(h: u64) -> Option<u32> {
    OPT_PASSES.iter().find(|e| e.0 == h).map(|e| e.1)
}

/// The title's denoiser of its opaque ray-traced reflections, at their highest tier: the temporal
/// resolve `CS_TemporalResolve2_Opaque_FrameStatistics` and the neighbour blurs before it,
/// `CS_SpatialFilter_Std` and `CS_SpatialFilter`. Glass (`CS_TemporalResolve1_Alpha`,
/// `CS_Transmission`) is not among them: it is not in the G-buffer that Ray Reconstruction's
/// guides come from. (rickestrickster/larp v1.3.0-rr-release, GPL-3.0, by way of
/// larp-frontier `crates/larp-shader/src/emit/by_hash.rs`.)
const RT_OPAQUE_TEMPORAL_RESOLVE: u64 = 0x7188_3e40_620a_567a;
/// The temporal resolve of the opaque reflections where they are traced at full rate (the
/// `rt_reflection_rays = full` row: one ray a pixel), in place of [`RT_OPAQUE_TEMPORAL_RESOLVE`]:
/// a program of another shape, whose history weight is `1 - 1/n` over a count of frames `n`
/// it keeps per pixel, so its variant is a word of its code ([`rr_full_rate_count`]), not a pass
/// of `bitcode::opt` (`docs/notes/rt-reflection-denoiser.md`).
const RT_OPAQUE_TEMPORAL_RESOLVE_FULL: u64 = 0x4031_c6c0_5fa7_ec48;
const RT_OPAQUE_SPATIAL_FILTER_STD: u64 = 0x6338_1c32_50b2_87fa;
const RT_OPAQUE_SPATIAL_FILTER: u64 = 0xff6f_df23_ce0b_9048;
/// The temporal resolve of the reflections in glass (`CS_TemporalResolve1_Alpha`): it blends its
/// history as the opaque resolve does, and runs every frame with the title's settings as they
/// come. The water's (`CS_TemporalResolve2_Water`, `9a33a94e28209a2f`) is a program of another
/// shape, with no such blend, and has no variant (`docs/notes/rt-signals.md`).
const RT_GLASS_TEMPORAL_RESOLVE: u64 = 0x3499_2f2b_65a7_89a5;
/// The denoisers of the local lights' ray-traced shadow mask, which work in place over the
/// mask: `CS_DenoiseShadowMaskLDSPacked` at the title's own level of those shadows,
/// `CS_DenoiseShadowMaskPoissonDisc` and `CS_DenoiseShadowMaskLDS` above it
/// (`docs/notes/rt-signals.md`).
const RT_LOCAL_SHADOW_DENOISERS: [u64; 3] = [
    0x0ea6_fac3_8d09_6770,
    0xb1eb_5db3_61c1_0621,
    0xa7ea_75e2_653e_54d1,
];

/// A ray-traced signal of the title's whose denoiser can be held back while DLSS Ray
/// Reconstruction denoises: each is asked for apart (`tempo_gpu::rrsignal`), the opaque
/// reflections with Ray Reconstruction itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RrSignal {
    /// The opaque reflections: their temporal resolve's history is capped ([`rr_variant_of`]).
    Opaque,
    /// The reflections in glass: likewise.
    Glass,
    /// The local lights' shadow mask: its denoiser, which works in place, is not dispatched.
    LocalShadows,
}

impl RrSignal {
    /// Whether the signal's programs are left out of the frame (their dispatches not made)
    /// rather than run as a variant of their translation.
    pub fn left_out(self) -> bool {
        matches!(self, RrSignal::LocalShadows)
    }
}

/// The signal the program with hash `h` denoises, if it is one Ray Reconstruction can take
/// the place of.
pub(super) fn rr_signal_of(h: u64) -> Option<RrSignal> {
    match h {
        RT_OPAQUE_TEMPORAL_RESOLVE
        | RT_OPAQUE_TEMPORAL_RESOLVE_FULL
        | RT_OPAQUE_SPATIAL_FILTER_STD
        | RT_OPAQUE_SPATIAL_FILTER => Some(RrSignal::Opaque),
        RT_GLASS_TEMPORAL_RESOLVE => Some(RrSignal::Glass),
        h if RT_LOCAL_SHADOW_DENOISERS.contains(&h) => Some(RrSignal::LocalShadows),
        _ => None,
    }
}

thread_local! {
    /// The program being emitted on this thread is its Ray Reconstruction variant
    /// ([`as_rr_variant`]).
    static RR_VARIANT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` (a [`super::translate`]) as the translation of a program's Ray Reconstruction
/// variant: [`rr_reflections_of`] then says what the variant leaves out.
pub(super) fn as_rr_variant<R>(f: impl FnOnce() -> R) -> R {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            RR_VARIANT.set(self.0);
        }
    }
    let _back = Back(RR_VARIANT.replace(true));
    f()
}

/// The most the temporal resolve of the opaque reflections weighs its history in its Ray
/// Reconstruction variant: 0.9, about ten frames in place of the title's thirty-odd. Lower, the
/// frame's rays reach Ray Reconstruction less blended, and their bright outliers on rough ground
/// come through it as points that flicker: none at 0.9, as with the title's own weight, and
/// more the lower the cap (`docs/notes/rt-reflection-denoiser.md`). `TEMPO_RR_RT_BLEND` (an
/// experiment's switch) gives another: `0` the frame's own rays, `0.5` about two frames, `0.75`
/// about four; `1` and above keep the title's history (`None`).
fn rr_rt_blend() -> Option<f32> {
    match tempo_switch::number!("TEMPO_RR_RT_BLEND", f32) {
        None => Some(0.9),
        Some(c) => (c.is_finite() && c < 0.999).then(|| c.clamp(0.0, 0.99)),
    }
}

/// The cap of the glass resolve's history weight in its Ray Reconstruction variant, from its
/// switch's number read as [`rr_rt_blend`] reads the opaque resolve's: 0.9 unset.
fn rr_blend(given: Option<f32>) -> Option<f32> {
    match given {
        None => Some(0.9),
        Some(c) => (c.is_finite() && c < 0.999).then(|| c.clamp(0.0, 0.99)),
    }
}

/// Whether the neighbour blurs before the temporal resolve take no samples in their Ray
/// Reconstruction variant: only with `TEMPO_RR_RT_BLUR=0` (an experiment's switch). They are
/// kept: without them the outliers are more, and the picture no cleaner.
fn rr_rt_no_blur() -> bool {
    tempo_switch::number!("TEMPO_RR_RT_BLUR", u32) == Some(0)
}

/// What [`rr_reflections_of`] gives: what is left out of a program of the reflections'
/// denoiser. The default leaves nothing out.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct RrReflections {
    /// The cap of the temporal resolve's history weight
    /// (`bitcode::opt`'s `cap_rt_temporal_resolve`).
    pub history_cap: Option<f32>,
    /// The neighbour blur takes no samples (`bitcode::opt`'s `bypass_rt_spatial_filter`).
    pub no_blur: bool,
    /// The most frames the full-rate resolve's history counts, 1 to 64: 1 the frame's own
    /// rays, `k` a weight of at most `1 - 1/k` ([`rr_full_rate_count`]).
    pub history_frames: Option<u8>,
}

/// The frames of history a cap of the history weight `cap` (as [`rr_rt_blend`] gives it) stands
/// for in a resolve that weighs its history `1 - 1/n`: the `n` whose weight is nearest.
fn frames_of(cap: f32) -> u8 {
    (1.0 / (1.0 - cap.clamp(0.0, 0.99)))
        .round()
        .clamp(1.0, 64.0) as u8
}

/// The full-rate resolve's code ([`RT_OPAQUE_TEMPORAL_RESOLVE_FULL`]) as stored: its length and
/// FNV-1a, and where it bounds the count of frames its history weight is `1 - 1/n` over. At
/// 0x1e54, `v_min_i32 v12, v19, v12` holds one more than the pixel's count (v12) to the most the
/// constants allow (v19, 31 at most); the variant puts an inline constant `k` in place of v19.
/// Pixels the frame traced no ray for keep the weight the program gives them apart (1 or 0.9,
/// the `v_cndmask_b32` at 0x1e98), as in the title's.
const FULL_RATE_CODE: (usize, u64) = (8768, 0xe827_beb1_db4e_c962);
const FULL_RATE_COUNT_AT: usize = 0x1e54;

/// `v_min_i32 v12, k, v12` for each `k` from 1 to 64 (VOP2, `src0` the inline integer
/// `128 + k`).
static COUNT_WORDS: [u32; 64] = {
    let mut words = [0; 64];
    let mut k = 0;
    while k < 64 {
        words[k] = 0x2218_1800 | (129 + k as u32);
        k += 1;
    }
    words
};

/// The [`Code`] rule of the full-rate resolve's Ray Reconstruction variant: its history held to
/// the frames [`rr_variant_of`] gives ([`FULL_RATE_CODE`]). Applied only in the translation of
/// the variant ([`code_rules`] while [`as_rr_variant`] runs).
fn rr_full_rate_count() -> Option<&'static Code> {
    static RULE: std::sync::OnceLock<Option<Code>> = std::sync::OnceLock::new();
    RULE.get_or_init(|| {
        let k = rr_variant_of(RT_OPAQUE_TEMPORAL_RESOLVE_FULL).history_frames?;
        Some(Code {
            len: FULL_RATE_CODE.0,
            fnv: FULL_RATE_CODE.1,
            from: FULL_RATE_COUNT_AT,
            to: FULL_RATE_COUNT_AT + 4,
            words: std::slice::from_ref(&COUNT_WORDS[usize::from(k.clamp(1, 64)) - 1]),
            every_host: true,
        })
    })
    .as_ref()
}

/// What the Ray Reconstruction variant of the program with hash `h` leaves out; the default
/// for a program that has no variant.
pub(super) fn rr_variant_of(h: u64) -> RrReflections {
    match h {
        RT_OPAQUE_TEMPORAL_RESOLVE => RrReflections {
            history_cap: rr_rt_blend(),
            ..RrReflections::default()
        },
        // (The same cap, as the count of frames it stands for.)
        RT_OPAQUE_TEMPORAL_RESOLVE_FULL => RrReflections {
            history_frames: rr_rt_blend().map(frames_of),
            ..RrReflections::default()
        },
        RT_OPAQUE_SPATIAL_FILTER_STD | RT_OPAQUE_SPATIAL_FILTER => RrReflections {
            no_blur: rr_rt_no_blur(),
            ..RrReflections::default()
        },
        // (`TEMPO_RR_GLASS_BLEND`: an experiment's switch, as `TEMPO_RR_RT_BLEND` is the opaque
        // resolve's.)
        RT_GLASS_TEMPORAL_RESOLVE => RrReflections {
            history_cap: rr_blend(tempo_switch::number!("TEMPO_RR_GLASS_BLEND", f32)),
            ..RrReflections::default()
        },
        _ => RrReflections::default(),
    }
}

/// What is left out of the program with hash `h` in the translation being made on this thread:
/// [`rr_variant_of`] in a variant's ([`as_rr_variant`]), nothing in the program's own, which
/// runs whenever Ray Reconstruction does not.
pub(super) fn rr_reflections_of(h: u64) -> RrReflections {
    if RR_VARIANT.get() {
        rr_variant_of(h)
    } else {
        RrReflections::default()
    }
}

/// Optimization profile selected for a single program by hash (`PROFILES` or
/// `TEMPO_SHADER_PROFILES`), trading cross-block CSE, hoisting, and
/// rematerialization against Wave32 register pressure and occupancy
/// (`bitcode::opt`'s `PROFILES` pass; `opt/pressure.rs` says what each runs).
/// From vodka `crates/larp-shader/src/emit/by_hash.rs` (`OptProfile`,
/// `parse_profile_spec`, `opt_profile_of`), adapted there from @frizzynero
/// (nerofrizzy/Whiskey v0.1.1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) enum OptProfile {
    /// Default pressure-aware heuristic (`Balanced` / `WideLoads` / `Standard`).
    #[default]
    Auto,
    /// Pure baseline: full cross-block CSE, `DOM_LOADS`, descriptor hoisting, LICM.
    Standard,
    /// Pressure-aware relief: local handles/host-table/fixed/const-int,
    /// no `DOM_LOADS`, no heap-handle hoisting, capped header LICM & loop handles.
    Balanced,
    /// Full pressure relief: all CSE block-local, no `DOM_LOADS`,
    /// no `place_descriptors`, no heap-handle hoisting, no LICM.
    Aggressive,
    /// Baseline minus `place_descriptors`, `hoist_heap_handles`, and cross-block
    /// `FIXED`/`DOM_LOADS`; keeps full cross-block pure `REUSE` and LICM.
    NoFixed,
    /// Baseline minus `place_descriptors`, `hoist_heap_handles`, and LICM;
    /// keeps full cross-block pure `REUSE` and `FIXED`/`DOM_LOADS`.
    NoHoist,
    /// Baseline + Phase 1 cross-block sinking + Phase 2 selective rematerialization.
    RematOnly,
    /// `Balanced` + Phase 1 cross-block sinking + Phase 2 selective rematerialization.
    BalancedRemat,
    /// `Balanced` + Phase 1 + Phase 2 + Phase 3 intra-block sinking.
    BalancedSinkRemat,
    /// `Aggressive` + Phase 1 cross-block sinking + Phase 2 selective rematerialization.
    AggressiveRemat,
    /// `Aggressive` + Phase 1 + Phase 2 + Phase 3 intra-block sinking.
    AggressiveSinkRemat,
    /// `NoHoist` + Phase 1 cross-block sinking + Phase 2 selective rematerialization.
    NoHoistRemat,
    /// `NoFixed` + Phase 1 cross-block sinking + Phase 2 selective rematerialization.
    NoFixedRemat,
    /// `Standard` + aggressive shifted & reassociated 128-bit `Load4` raw-buffer vectorization.
    WideLoads,
    /// `Balanced` + `wide_shifted_loads`.
    BalancedWide,
    /// `BalancedRemat` + `wide_shifted_loads`.
    BalancedRematWide,
    /// `BalancedSinkRemat` + `wide_shifted_loads`.
    BalancedSinkRematWide,
    /// `NoHoist` + `wide_shifted_loads`.
    NoHoistWide,
    /// `AggressiveSinkRemat` + `wide_shifted_loads`.
    AggressiveSinkRematWide,
    /// `Standard` CSE/LICM/dom_loads, but `place_descriptors` hoists only loop descriptors.
    LoopOnlyDesc,
    /// `LoopOnlyDesc` + `wide_shifted_loads`.
    LoopOnlyDescWide,
}

impl OptProfile {
    fn tag(self) -> u64 {
        match self {
            Self::Auto => 0,
            Self::Standard => 1,
            Self::Balanced => 2,
            Self::Aggressive => 3,
            Self::NoFixed => 4,
            Self::NoHoist => 5,
            Self::RematOnly => 6,
            Self::BalancedRemat => 7,
            Self::BalancedSinkRemat => 8,
            Self::AggressiveRemat => 9,
            Self::AggressiveSinkRemat => 10,
            Self::NoHoistRemat => 11,
            Self::NoFixedRemat => 12,
            Self::WideLoads => 13,
            Self::BalancedWide => 14,
            Self::BalancedRematWide => 15,
            Self::BalancedSinkRematWide => 16,
            Self::NoHoistWide => 17,
            Self::AggressiveSinkRematWide => 18,
            Self::LoopOnlyDesc => 19,
            Self::LoopOnlyDescWide => 20,
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "default" => Some(Self::Auto),
            "standard" | "std" | "baseline" => Some(Self::Standard),
            "balanced" | "bal" | "exp9b" => Some(Self::Balanced),
            "aggressive" | "agg" | "exp9" => Some(Self::Aggressive),
            "nofixed" | "no_fixed" => Some(Self::NoFixed),
            "nohoist" | "no_hoist" => Some(Self::NoHoist),
            "rematonly" | "remat_only" | "remat" => Some(Self::RematOnly),
            "balancedremat" | "balanced_remat" | "balremat" => Some(Self::BalancedRemat),
            "balancedsinkremat" | "balanced_sink_remat" | "balsink" | "exp10" => {
                Some(Self::BalancedSinkRemat)
            }
            "aggressiveremat" | "aggressive_remat" | "aggremat" => Some(Self::AggressiveRemat),
            "aggressivesinkremat" | "aggressive_sink_remat" | "aggsink" => {
                Some(Self::AggressiveSinkRemat)
            }
            "nohoistremat" | "nohoist_remat" | "no_hoist_remat" => Some(Self::NoHoistRemat),
            "nofixedremat" | "nofixed_remat" | "no_fixed_remat" => Some(Self::NoFixedRemat),
            "wideloads" | "wide_loads" | "load4" => Some(Self::WideLoads),
            "balancedwide" | "balanced_wide" => Some(Self::BalancedWide),
            "balancedrematwide" | "balanced_remat_wide" => Some(Self::BalancedRematWide),
            "balancedsinkrematwide" | "balanced_sink_remat_wide" => {
                Some(Self::BalancedSinkRematWide)
            }
            "nohoistwide" | "no_hoist_wide" => Some(Self::NoHoistWide),
            "aggressivesinkrematwide" | "aggressive_sink_remat_wide" => {
                Some(Self::AggressiveSinkRematWide)
            }
            "looponlydesc" | "loop_only_desc" => Some(Self::LoopOnlyDesc),
            "looponlydescwide" | "loop_only_desc_wide" => Some(Self::LoopOnlyDescWide),
            _ => None,
        }
    }
}

const PROFILES: &[(u64, OptProfile)] = include!("by_hash/profiles.rs");

struct EnvProfiles {
    map: std::collections::HashMap<u64, OptProfile>,
    wildcard: Option<OptProfile>,
}

fn parse_profile_spec(spec: &str) -> EnvProfiles {
    let mut map = std::collections::HashMap::new();
    let mut wildcard = None;
    for raw_line in spec.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        for token in line.split([',', ';']) {
            let token = token.trim();
            if token.is_empty() {
                continue;
            }
            let Some((lhs, rhs)) = token.split_once('=') else {
                continue;
            };
            let Some(prof) = OptProfile::parse(rhs) else {
                continue;
            };
            let key = lhs.trim();
            if key == "*" {
                wildcard = Some(prof);
            } else {
                let hex = key
                    .strip_prefix("0x")
                    .or_else(|| key.strip_prefix("0X"))
                    .unwrap_or(key);
                if let Ok(h) = u64::from_str_radix(hex, 16) {
                    map.insert(h, prof);
                }
            }
        }
    }
    EnvProfiles { map, wildcard }
}

fn env_profiles() -> &'static EnvProfiles {
    static ENV: std::sync::OnceLock<EnvProfiles> = std::sync::OnceLock::new();
    ENV.get_or_init(|| {
        let Some(val) = std::env::var("TEMPO_SHADER_PROFILES").ok() else {
            return EnvProfiles {
                map: std::collections::HashMap::new(),
                wildcard: None,
            };
        };
        let trimmed = val.trim();
        let text = if let Some(path) = trimmed.strip_prefix('@') {
            std::fs::read_to_string(path).unwrap_or_default()
        } else {
            trimmed.to_owned()
        };
        parse_profile_spec(&text)
    })
}

/// The resolved optimization profile for program hash `h`.
/// Returns `OptProfile::Auto` for `h == 0` (synthetic modules outside `enter_hash`).
pub(crate) fn opt_profile_of(h: u64) -> OptProfile {
    if h == 0 {
        return OptProfile::Auto;
    }
    let env = env_profiles();
    if let Some(&prof) = env.map.get(&h) {
        return prof;
    }
    if let Some(prof) = env.wildcard {
        return prof;
    }
    PROFILES
        .iter()
        .find(|e| e.0 == h)
        .map_or(OptProfile::Auto, |e| e.1)
}

/// The resolved optimization profile of the program currently being emitted on this thread.
pub(crate) fn current_opt_profile() -> OptProfile {
    opt_profile_of(current_hash())
}

/// Whether the program in `c` is one of [`STRIPPED_GONE`].
pub(super) fn stripped_gone(c: &Container) -> bool {
    stripped_gone_of(hash(c))
}

fn stripped_gone_of(h: u64) -> bool {
    STRIPPED_GONE.contains(&h)
}

/// The hash `c` is known by, as a number (its 16 hex digits).
pub(super) fn hash(c: &Container) -> u64 {
    let h = blake3::hash(c.raw);
    u64::from_be_bytes(h.as_bytes()[..8].try_into().expect("8 bytes"))
}

/// The rule for the program in `c`, if it has one.
pub(super) fn rule(c: &Container) -> Option<Rule> {
    rule_of(hash(c))
}

fn rule_of(h: u64) -> Option<Rule> {
    WHOLE.iter().find(|e| e.0 == h).map(|e| e.1)
}

/// [`rules_for`] of a program no table names.
pub const NO_RULES: [u8; 32] = [0; 32];

/// The rules by hash that apply to the program in `container`, as one digest of their values
/// (not of their source text, so that a comment or the order of a table's entries changes
/// nothing): what each lookup above gives for it, the same lookups [`super::translate`]
/// consults, and the [`super::sites`] entry ([`super::sites::feed`]), each in a canonical
/// encoding behind a tag of its own; [`NO_RULES`] when none applies. The shader cache keys
/// each translation on it (`tempo-gpu` `shader_cache`), and the tables' data files
/// (`by_hash/`, `sites/`) are not among the translator's sources ([`crate::sources`]): an
/// entry edited, added or removed changes the key of the programs it applies to and of no
/// other. What an entry's fields mean is this file's and the lowering's code, which are.
pub fn rules_for(container: &[u8]) -> [u8; 32] {
    let Ok(c) = Container::parse(container) else {
        return NO_RULES;
    };
    let h = hash(&c);
    let mut f = Feed(blake3::Hasher::new());
    let mut any = false;
    // [`CODE`], by the code of the program `translate` builds from
    // (`NativeProgram::patched_code`), on this host
    let program = super::translated_program(&c).ok();
    for rule in program.iter().flat_map(|p| code_rules(&p.code)) {
        let Code {
            len,
            fnv,
            from,
            to,
            words,
            every_host,
        } = rule;
        f.u64(1);
        f.usize(*len);
        f.u64(*fnv);
        f.usize(*from);
        f.usize(*to);
        f.list(words, |f, &w| f.u32(w));
        f.bool(*every_host);
        any = true;
    }
    // the hits' light as the mean of the cache's cells (tag 14): the pass is this crate's code, so
    // that whether it is asked for is all the key needs
    if super::hit_cells::asked() && program.iter().any(|p| super::hit_cells::may_have(&p.code)) {
        f.u64(14);
        any = true;
    }
    // [`TABLE`], by the code's key
    let r = rules(&c);
    if r != Rules::default() {
        let Rules {
            swizzle_exec,
            unread,
        } = r;
        f.u64(2);
        f.bool(swizzle_exec);
        f.list(unread, |f, u| {
            let Unread { join, from, regs } = u;
            f.usize(*join);
            f.usize(*from);
            f.list(regs, |f, &r| f.reg(r));
        });
        any = true;
    }
    // [`WHOLE`]
    if let Some(rule) = rule_of(h) {
        f.u64(3);
        f.u64(match rule {
            Rule::WaveWide => 0,
            Rule::LanePairs => 1,
            Rule::ConsoleBranches => 2,
            Rule::WaveWideMade => 3,
            Rule::LocalWaves => 4,
            Rule::ConsoleBranchesMade => 5,
        });
        any = true;
    }
    // the lowering lists
    let l = lowering_of(h);
    if l != Lowering::default() {
        let Lowering {
            alike,
            halves,
            batch,
            counted,
            chosen_samplers,
            own_barriers,
            ordered_views,
            exchanged_adds,
            rounded_points,
            bounded_scalar_reads,
            uint_buffer,
            uint_srv,
        } = l;
        f.u64(4);
        for on in [alike, halves, batch, counted, chosen_samplers] {
            f.bool(on);
        }
        match own_barriers {
            None => f.u64(0),
            Some(dwords) => {
                f.u64(1);
                f.u32(dwords);
            }
        }
        f.bool(ordered_views);
        f.bool(exchanged_adds);
        if let Some((user_data, dword)) = uint_buffer {
            f.u64(8);
            f.u64(u64::from(user_data));
            f.u32(dword);
        }
        // (fed only when on, so the keys of the programs listed before it stay as they were)
        if rounded_points {
            f.u64(9);
        }
        // (the same)
        if bounded_scalar_reads {
            f.u64(10);
        }
        // (the same)
        if let Some((user_data, dword)) = uint_srv {
            f.u64(11);
            f.u64(u64::from(user_data));
            f.u32(dword);
        }
        any = true;
    }
    if idle_lds_reads_of(h) {
        f.u64(5);
        any = true;
    }
    if stripped_gone_of(h) {
        f.u64(6);
        any = true;
    }
    // (tag 7)
    any |= super::sites::feed(h, &mut f);
    // [`OPT_PASSES`] (tag 9)
    if let Some(passes) = opt_passes_of(h) {
        f.u64(9);
        f.u32(passes);
        any = true;
    }
    // the program's optimization profile ([`PROFILES`] or `TEMPO_SHADER_PROFILES`; tag 12, as
    // vodka's)
    let prof = opt_profile_of(h);
    if prof != OptProfile::Auto {
        f.u64(12);
        f.u64(prof.tag());
        any = true;
    }
    // the PostFX words of the picture switches that are on (`super::postfx`; tag 10, 8 is the
    // lowering's `uint_buffer` here)
    if let Some(p) = program.as_ref().filter(|p| !p.postfx.is_empty()) {
        f.u64(10);
        f.list(&p.postfx, |f, &(at, word)| {
            f.usize(at);
            f.u32(word);
        });
        any = true;
    }
    // what the program's Ray Reconstruction variant leaves out, where `TEMPO_RR_RT_BLEND` makes
    // it other than the frame's own rays (tag 13): the variant's entry in the cache is beside the
    // program's, under the same rules
    let rr = rr_variant_of(h);
    if rr != RrReflections::default()
        && (tempo_switch::number!("TEMPO_RR_RT_BLEND", f32).is_some()
            || tempo_switch::number!("TEMPO_RR_RT_BLUR", u32).is_some()
            || tempo_switch::number!("TEMPO_RR_GLASS_BLEND", f32).is_some())
    {
        f.u64(13);
        match rr.history_cap {
            None => f.u64(0),
            Some(cap) => {
                f.u64(1);
                f.u32(cap.to_bits());
            }
        }
        f.bool(rr.no_blur);
        match rr.history_frames {
            None => f.u64(0),
            Some(k) => {
                f.u64(1);
                f.u32(u32::from(k));
            }
        }
        any = true;
    }
    if any {
        *f.0.finalize().as_bytes()
    } else {
        NO_RULES
    }
}

/// The encoding [`rules_for`] digests: every number as 8 bytes little-endian, a list with its
/// length first, a choice by a number of its own.
pub(super) struct Feed(blake3::Hasher);

impl Feed {
    pub(super) fn u64(&mut self, v: u64) {
        self.0.update(&v.to_le_bytes());
    }

    pub(super) fn usize(&mut self, v: usize) {
        self.u64(v as u64);
    }

    pub(super) fn u32(&mut self, v: u32) {
        self.u64(u64::from(v));
    }

    pub(super) fn u8(&mut self, v: u8) {
        self.u64(u64::from(v));
    }

    pub(super) fn bool(&mut self, v: bool) {
        self.u64(u64::from(v));
    }

    pub(super) fn reg(&mut self, r: Reg) {
        match r {
            Reg::S(n) => {
                self.u64(0);
                self.u8(n);
            }
            Reg::Scc => self.u64(1),
            Reg::V(n) => {
                self.u64(2);
                self.u8(n);
            }
        }
    }

    pub(super) fn list<T>(&mut self, items: &[T], mut each: impl FnMut(&mut Self, &T)) {
        self.usize(items.len());
        for item in items {
            each(self, item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The temporal resolve of the reflections' denoiser holds its history to fewer frames in
    /// its Ray Reconstruction variant alone: its own translation, which runs whenever Ray
    /// Reconstruction does not, keeps the title's, and no other program has a variant.
    #[test]
    fn the_reflections_history_is_capped_in_the_variant_alone() {
        // (`TEMPO_RR_RT_BLEND` and `TEMPO_RR_RT_BLUR` make the variant another.)
        if std::env::var_os("TEMPO_RR_RT_BLEND").is_some()
            || std::env::var_os("TEMPO_RR_RT_BLUR").is_some()
        {
            return;
        }
        let capped = RrReflections {
            history_cap: Some(0.9),
            ..RrReflections::default()
        };
        let h = RT_OPAQUE_TEMPORAL_RESOLVE;
        assert_eq!(rr_reflections_of(h), RrReflections::default());
        assert_eq!(as_rr_variant(|| rr_reflections_of(h)), capped);
        assert_eq!(rr_reflections_of(h), RrReflections::default());
        assert!(super::super::has_rr_variant(h));
        // (the neighbour blurs are kept)
        for h in [RT_OPAQUE_SPATIAL_FILTER_STD, RT_OPAQUE_SPATIAL_FILTER] {
            assert_eq!(
                as_rr_variant(|| rr_reflections_of(h)),
                RrReflections::default()
            );
            assert!(!super::super::has_rr_variant(h));
        }
        // (the glass's resolve: a variant too, asked for apart; the water's has none)
        if std::env::var_os("TEMPO_RR_GLASS_BLEND").is_none() {
            let h = RT_GLASS_TEMPORAL_RESOLVE;
            assert_eq!(rr_reflections_of(h), RrReflections::default());
            assert_eq!(as_rr_variant(|| rr_reflections_of(h)), capped);
            assert!(super::super::has_rr_variant(h));
        }
        assert!(!super::super::has_rr_variant(0x9a33_a94e_2820_9a2f));
        // (the full-rate resolve: the same cap, as ten frames, by a word of its code that only
        // the variant's translation is given)
        let h = RT_OPAQUE_TEMPORAL_RESOLVE_FULL;
        assert_eq!(rr_reflections_of(h), RrReflections::default());
        assert_eq!(
            as_rr_variant(|| rr_reflections_of(h)).history_frames,
            Some(10)
        );
        assert!(super::super::has_rr_variant(h));
        let code = [0u8; FULL_RATE_CODE.0];
        assert!(code_rules(&code).all(|r| r.len != FULL_RATE_CODE.0));
    }

    /// Words that do not fit where they go are put after the program's end: the stretch branches
    /// to them, and they back to what follows it.
    #[test]
    fn words_that_do_not_fit_go_after_the_programs_end() {
        const END: u32 = 0xBF81_0000; // s_endpgm
        const MOVE: u32 = 0x7E00_0280; // v_mov_b32 v0, 0
        let program = || [MOVE, MOVE, MOVE, END].map(u32::to_le_bytes).concat();
        let read = |code: &[u8]| -> Vec<(usize, String)> {
            let insts = crate::gfx10::decode(code).unwrap();
            insts.iter().map(|i| (i.offset, i.text(false))).collect()
        };
        let rule = |words| Code {
            len: 16,
            fnv: 0,
            from: 4,
            to: 12,
            every_host: true,
            words,
        };
        let mut code = program();
        put(&mut code, &rule(&[MOVE]));
        assert_eq!(code.len(), 16);
        assert_eq!(read(&code)[2].1, "s_nop 0x0000");
        let mut code = program();
        put(&mut code, &rule(&[MOVE, MOVE, MOVE]));
        assert_eq!(code.len(), 32);
        let read = read(&code);
        assert_eq!(read[1], (4, "s_branch label_0010".to_owned()));
        assert_eq!(read.last().unwrap().1, "s_branch label_000C");
    }

    /// The added stretches are whole instructions, whose branches stay among them.
    #[test]
    fn the_added_stretches_are_whole_instructions() {
        for rule in super::super::young_light::entries() {
            let words = rule.words.iter().copied().chain([0xBF81_0000]); // s_endpgm
            let code: Vec<u8> = words.flat_map(u32::to_le_bytes).collect();
            let insts = crate::gfx10::decode(&code).unwrap();
            assert!(insts.iter().all(|i| i.name().is_some()), "{:#x}", rule.from);
            let words: usize = insts.iter().map(|i| i.words.len()).sum();
            assert_eq!(4 * words, code.len(), "{:#x}", rule.from);
        }
    }

    /// A cap of the history weight stands for the count of frames whose weight `1 - 1/n` is
    /// nearest, and the full-rate resolve's word holds that count where v19 was.
    #[test]
    fn a_cap_is_a_count_of_frames_in_the_full_rate_resolve() {
        assert_eq!(frames_of(0.0), 1);
        assert_eq!(frames_of(0.5), 2);
        assert_eq!(frames_of(0.75), 4);
        assert_eq!(frames_of(0.9), 10);
        assert_eq!(frames_of(0.99), 64);
        // `v_min_i32 v12, v19, v12` as stored, and with the inline 1 and 31 in place of v19
        // (the program's own `v_min_i32 v19, 31, v19` at 0x1d0c is 0x2226269f)
        let stored: u32 = 0x2218_1913;
        assert_eq!(stored & !0x1ff, COUNT_WORDS[0] & !0x1ff);
        assert_eq!(COUNT_WORDS[0], 0x2218_1881);
        assert_eq!(COUNT_WORDS[30] & 0x1ff, 0x9f);
    }

    /// The longer history of the screen probes fills the stretch it replaces with whole
    /// instructions, and doubles a full count of 16 alone.
    #[test]
    fn a_longer_light_history_doubles_a_full_count_alone() {
        let ([entry], [corner]) = (LIGHT_HISTORY, CORNER_HISTORY) else {
            panic!("one entry each");
        };
        assert_eq!((entry.len, entry.fnv), (corner.len, corner.fnv));
        assert!(corner.to <= entry.from, "the two do not overlap");
        for e in [entry, corner] {
            assert_eq!(e.words.len() * 4, e.to - e.from);
        }
        // (with an `s_endpgm` after it, which the decoder ends at)
        let words = entry.words.iter().chain(&[0xBF81_0000]);
        let code: Vec<u8> = words.flat_map(|w| w.to_le_bytes()).collect();
        let insts = crate::gfx10::decode(&code).expect("whole instructions");
        let text: Vec<String> = insts.iter().map(|i| i.text(true)).collect();
        let shift = ["v_lshrrev_b32 v27, 4, v24", "v_lshlrev_b32 v24, v27, v24"];
        assert!(
            text.windows(2)
                .any(|w| w[0].contains(shift[0]) && w[1].contains(shift[1])),
            "{text:?}"
        );
        for n in 1..=16u32 {
            assert_eq!(n << (n >> 4), if n == 16 { 32 } else { n });
        }
    }

    /// The entries that order the probes' places fill what they replace, in order and apart, and
    /// both programs end their hash with the frame added to it: the index into the sequence.
    #[test]
    fn the_probes_places_take_the_frame_as_an_index() {
        let text = |e: &Code| -> Vec<String> {
            assert_eq!(e.words.len() * 4, e.to - e.from, "{:#x}", e.from);
            // (with an `s_endpgm` after it, which the decoder ends at)
            let words = e.words.iter().chain(&[0xBF81_0000]);
            let code: Vec<u8> = words.flat_map(|w| w.to_le_bytes()).collect();
            let insts = crate::gfx10::decode(&code).expect("whole instructions");
            insts.iter().map(|i| i.text(true)).collect()
        };
        for pair in PROBE_PLACES.windows(2) {
            assert!(pair[0].fnv != pair[1].fnv || pair[0].to <= pair[1].from);
        }
        let at = |from: usize| text(PROBE_PLACES.iter().find(|e| e.from == from).unwrap());
        for (from, last) in [
            (0x00f0, "s_and_b32 s45, s2, 15"),
            (0x024c, "v_add3_u32 v6, v6, v9, s45"),
            (0x0750, "v_add3_u32 v16, v18, v16, s45"),
            (0x10e8, "s_add_i32 s95, s95, s67"),
        ] {
            let lines = at(from);
            assert!(lines[lines.len() - 2].contains(last), "{lines:?}");
        }
        assert!(at(0x0fd4)[0].contains("s_and_b32 s67, s7, 15"));
    }

    /// Each walk of the reflected leaves' programs has its two entries, in order and apart: the
    /// count's compare, which keeps the test off where the title has it off, then the bit's.
    #[test]
    fn the_reflected_leaves_have_two_entries_a_walk() {
        assert_eq!(REFLECTED_LEAVES.len(), 2 * 12);
        for walk in REFLECTED_LEAVES.chunks(2) {
            assert_eq!(walk[0].fnv, walk[1].fnv);
            assert!(walk[1].from - walk[0].from < 0x40);
            assert!(
                walk.iter()
                    .all(|e| e.to - e.from == 4 && e.words.len() == 1)
            );
            let code: Vec<u8> = [walk[0].words[0], walk[1].words[0], 0xBF81_0000]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect();
            let insts = crate::gfx10::decode(&code).expect("whole instructions");
            assert!(insts[0].text(false).contains("v_cmpx_ne_u32 exec_lo, 0, v"));
            assert!(insts[1].text(false).contains("s_nop"));
        }
        for pair in REFLECTED_LEAVES.windows(2) {
            assert!(pair[0].fnv != pair[1].fnv || pair[0].to <= pair[1].from);
        }
    }

    /// The entry of the reflections' resolve adds the mean's square over the rays' count to the
    /// variance, then takes its root: two whole instructions in the room of one.
    #[test]
    fn few_rays_widen_the_spread_of_the_reflections() {
        let [entry] = FEW_RAYS else {
            panic!("one entry");
        };
        assert_eq!(entry.words.len() * 4, entry.to - entry.from);
        // (with an `s_endpgm` after it, which the decoder ends at)
        let words = entry.words.iter().chain(&[0xBF81_0000]);
        let code: Vec<u8> = words.flat_map(|w| w.to_le_bytes()).collect();
        let insts = crate::gfx10::decode(&code).expect("whole instructions");
        let text: Vec<String> = insts.iter().map(|i| i.text(true)).collect();
        assert!(text[0].contains("v_fmac_f32 v34, v39, v36"), "{text:?}");
        assert!(text[1].contains("v_sqrt_f32 v17, v34"), "{text:?}");
    }

    /// The march of the lamps' contact shadows starts off the surface by the larger of the
    /// title's distance and two pixels, in every program that has it, before the frame's draw.
    #[test]
    fn contact_shadows_start_two_pixels_off() {
        assert_eq!(CONTACT_SHADOWS.len(), 3);
        for e in CONTACT_SHADOWS {
            // (more words than the stretch has: they run after the program's end)
            assert_eq!((e.to - e.from, e.words.len()), (16, 12));
            let words = e.words.iter().chain(&[0xBF81_0000]);
            let code: Vec<u8> = words.flat_map(|w| w.to_le_bytes()).collect();
            let insts = crate::gfx10::decode(&code).expect("whole instructions");
            let text: Vec<String> = insts.iter().map(|i| i.text(true)).collect();
            let wanted = [
                "s_buffer_load_dword s20, s[16:19], 0x000004",
                "s_buffer_load_dword s21, s[16:19], 0x000050",
                "s_buffer_load_dword s16, s[16:19], 0x000104",
                "s_waitcnt",
                "v_mul_legacy_f32 v46, s20, v10",
                "v_mul_legacy_f32 v46, s21, v46",
                "v_mul_legacy_f32 v46, 4.0, v46",
                "v_max_f32 v46, s16, v46",
                "v_mul_legacy_f32 v46, v43, v46",
                "s_endpgm",
            ];
            assert_eq!(text.len(), wanted.len(), "{text:?}");
            for (got, want) in text.iter().zip(wanted) {
                assert!(got.contains(want), "{got} is not {want}");
            }
        }
    }

    /// Each program of a denoiser Ray Reconstruction can take the place of names its signal,
    /// the shadow mask's are left out of the frame and have no variant, and no other program
    /// names one.
    #[test]
    fn a_denoiser_names_its_signal() {
        assert_eq!(
            rr_signal_of(RT_OPAQUE_TEMPORAL_RESOLVE),
            Some(RrSignal::Opaque)
        );
        assert_eq!(
            rr_signal_of(RT_OPAQUE_SPATIAL_FILTER),
            Some(RrSignal::Opaque)
        );
        assert_eq!(
            rr_signal_of(RT_OPAQUE_TEMPORAL_RESOLVE_FULL),
            Some(RrSignal::Opaque)
        );
        assert_eq!(
            rr_signal_of(RT_GLASS_TEMPORAL_RESOLVE),
            Some(RrSignal::Glass)
        );
        for h in RT_LOCAL_SHADOW_DENOISERS {
            assert_eq!(rr_signal_of(h), Some(RrSignal::LocalShadows));
            assert!(RrSignal::LocalShadows.left_out());
            assert!(!super::super::has_rr_variant(h));
        }
        assert!(!RrSignal::Glass.left_out());
        // (the glass's transmission pass, and a program of no denoiser)
        assert_eq!(rr_signal_of(0xcad2_edef_5ece_a3ba), None);
        assert_eq!(rr_signal_of(0), None);
    }

    /// Each program once per table: of a hash [`TABLE`], [`WHOLE`] or [`OWN_BARRIERS`] names
    /// twice only the first entry would be read, and a list that names one twice holds a copy
    /// meant for another program. ([`CODE`] may hold several stretches of one program's code.)
    /// The tables are grouped by program family, not sorted; lookups and [`rules_for`] do not
    /// depend on the order.
    /// Each program [`ROUNDED_POINT_SAMPLES`] names gets the move in its lowering details, and
    /// a program it does not name does not.
    #[test]
    fn rounded_point_samples_reach_the_lowering() {
        assert!(!ROUNDED_POINT_SAMPLES.is_empty());
        for &h in ROUNDED_POINT_SAMPLES {
            assert!(lowering_of(h).rounded_points, "{h:016x}");
        }
        assert!(!lowering_of(0).rounded_points);
    }

    #[test]
    fn tables_name_each_program_once() {
        let tables: [(&str, Vec<u64>); 15] = [
            ("PROFILES", PROFILES.iter().map(|e| e.0).collect()),
            ("TABLE", TABLE.iter().map(|e| e.0).collect()),
            ("WHOLE", WHOLE.iter().map(|e| e.0).collect()),
            ("OWN_BARRIERS", OWN_BARRIERS.iter().map(|e| e.0).collect()),
            ("IDLE_LDS_READS", IDLE_LDS_READS.to_vec()),
            ("ALIKE", ALIKE.to_vec()),
            ("HALF_WAVE_LDS", HALF_WAVE_LDS.to_vec()),
            ("BATCHED_LANE_READS", BATCHED_LANE_READS.to_vec()),
            ("COUNTED_VIEWS", COUNTED_VIEWS.to_vec()),
            ("CHOSEN_SAMPLERS", CHOSEN_SAMPLERS.to_vec()),
            ("ORDERED_VIEWS", ORDERED_VIEWS.to_vec()),
            ("EXCHANGED_ADDS", EXCHANGED_ADDS.to_vec()),
            ("ROUNDED_POINT_SAMPLES", ROUNDED_POINT_SAMPLES.to_vec()),
            ("BOUNDED_SCALAR_READS", BOUNDED_SCALAR_READS.to_vec()),
            ("STRIPPED_GONE", STRIPPED_GONE.to_vec()),
        ];
        for (name, table) in tables {
            let mut seen = std::collections::HashSet::new();
            let twice: Vec<String> = table
                .iter()
                .filter(|&&h| !seen.insert(h))
                .map(|h| format!("{h:016x}"))
                .collect();
            assert!(twice.is_empty(), "{name} names {twice:?} more than once");
        }
    }

    #[test]
    fn parses_profile_specs() {
        use super::{OptProfile, parse_profile_spec};
        let spec =
            "# comment\n922e1d0ee1e19a85=BalancedSinkRemat\n0xbba90b2f00000001 = agg, *=Standard\n";
        let parsed = parse_profile_spec(spec);
        assert_eq!(
            parsed.map.get(&0x922e1d0ee1e19a85),
            Some(&OptProfile::BalancedSinkRemat)
        );
        assert_eq!(
            parsed.map.get(&0xbba90b2f00000001),
            Some(&OptProfile::Aggressive)
        );
        assert_eq!(parsed.wildcard, Some(OptProfile::Standard));
    }

    /// The decoration blur's two programs, and no other, read their table's SRV with bounds.
    #[test]
    fn bounded_scalar_reads_name_the_decoration_blur_only() {
        for h in [0xfd67_a8f1_ed9d_bd52, 0x99c7_7b68_6a2d_332c] {
            let on = Lowering {
                bounded_scalar_reads: true,
                ..Lowering::default()
            };
            assert_eq!(lowering_of(h), on, "{h:016x}");
        }
        assert!(!lowering_of(0xfd67_a8f1_ed9d_bd53).bounded_scalar_reads);
        assert_eq!(BOUNDED_SCALAR_READS.len(), 2);
    }
}
