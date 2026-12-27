//! IR to DXIL, one machine instruction at a time (decision 0003).
//!
//! Every register dword is an `i32` (SCC an `i1`); float operations bitcast
//! their operands. Lane masks exist only as the per-lane booleans of
//! structurisation; branches and guards are built from them. A value the
//! emitter cannot express is `Missing` with a reason, and only fails the
//! program when something with an effect (an export, a branch) needs it.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::UserData;
use super::bitcode::{Attr, Bin, Cast, Rmw, Term, V, pred};
use super::container::SigElement;
use super::renderer;
use super::shader::{
    PROMOTED_CBV_BASE, PROMOTED_CBV_MOST, PROMOTED_IMAGE_BASE, PROMOTED_IMAGE_MOST,
    PROMOTED_IN_HEAP_UAV, PROMOTED_UAV_BASE, PROMOTED_UAV_MOST, Shader, USER_PROMOTED_SHIFTS,
    USER_PROMOTED_SLOT, flags,
};
use crate::ShaderError;
use crate::gfx10::{Dpp, Fields, NULL, Operand};
use crate::io::{Barycentric, Export, Input, Interp, Io, Target};
use crate::ir::{EXEC, Exit, Inst, Program, Reg, Value};
use crate::native::{HwStage, NativeProgram, ResourceType, RootType, StageIo, Usage, UsedResource};
use crate::resource::{Address, CODE, MEMORY, Resources, Role, Site, Source};
use crate::structure::{Atom, Bool, LaneExit, Reordered, Structured};

/// Typed buffer accesses that move 16-bit halves, a child module likewise.
#[path = "halves.rs"]
mod halves;
/// The ray-tracing node test (`image_bvh_intersect_ray`), a child module so
/// it shares the emitter's state.
#[path = "intersect.rs"]
pub(super) mod intersect;
/// Host ray queries in place of structure walks (`emit::sites`), a child module likewise.
#[path = "rayquery.rs"]
mod rayquery;

#[path = "levers.rs"]
mod levers;

// The emitter's methods by family, each a child module (`lower/`) with an `impl` block of its own.
mod control;
mod descriptors;
mod export;
mod image;
mod inputs;
mod interp;
mod lds;
mod memory;
mod operands;
mod promoted;
mod scalar;
mod valu;
#[cfg(test)]
pub(in crate::emit) use valu::emit_float_class;
mod waves;

type Why = &'static str;

/// How an interpolation evaluates an input channel.
#[derive(Debug, Clone, Copy)]
enum Eval {
    /// Loaded with this DXIL interpolation mode (1: constant, P0).
    Mode(u8),
    /// From the vertex values of a constant element: P0 when `p0`, plus
    /// i (P1 - P0), plus j (P2 - P0), weights as floats.
    Weights {
        p0: bool,
        i: Option<V>,
        j: Option<V>,
    },
}

#[derive(Debug, Clone, Copy)]
enum Val {
    I32(V),
    Bit(V),
    Missing(Why),
}

pub(crate) struct Lowered {
    pub dxil: Vec<u8>,
    #[cfg(all(test, windows))]
    pub(super) typed_buffer_accesses: Vec<(String, [i64; 2], Option<i64>)>,
    /// For tests: the component mask of each `rawBufferLoad` of the lowered IR.
    #[cfg(all(test, windows))]
    pub(super) raw_load_masks: Vec<i64>,
    /// For tests: each user-data `cbufferLoadLegacy` of the lowered IR, before clean-up, as
    /// (constant row, the value added to it if any; see `bitcode::Module::cbuffer_rows`).
    #[cfg(test)]
    pub(super) user_rows: Vec<(i64, Option<V>)>,
    /// Bit n: immediate sampler n is used for comparisons.
    pub cmp_samplers: u64,
    pub root_cbvs: Vec<u8>,
    pub root_srvs: Vec<u8>,
    pub root_uavs: Vec<u8>,
    /// See [`super::HostShader::half_views`].
    pub half_views: Vec<(u8, u32)>,
    /// See [`super::HostShader::half_accesses`].
    pub half_accesses: u32,
    /// See [`super::HostShader::constant_reads`].
    pub constant_reads: Vec<(u8, u32, u32, u32)>,
    /// See [`super::HostShader::slot_views`].
    pub slot_views: Vec<(u8, u32)>,
    /// See [`super::HostShader::promoted_cbvs`].
    pub promoted_cbvs: Vec<super::PromotedCbv>,
    /// See [`super::HostShader::promoted_images`].
    pub promoted_images: Vec<super::PromotedImage>,
    /// See [`super::HostShader::promoted_uavs`].
    pub promoted_uavs: Vec<super::PromotedImage>,
    /// See [`super::HostShader::lds_meetings`].
    pub lds_meetings: [u32; 2],
    /// For tests: the fences made before the LDS accesses of a wave that is not cut
    /// ([`levers::lds_wave_fence_on`]).
    #[cfg(test)]
    pub(super) lds_fences: u32,
    /// See [`super::Form::layout`].
    pub layout: &'static str,
    /// See [`super::Form::per_host_wave`].
    pub per_host_wave: Vec<(usize, Why)>,
    /// See [`super::Form::limited`].
    pub limited: Vec<usize>,
    /// See [`super::Form::first_thread`].
    pub first_thread: Vec<usize>,
    pub user_data: Vec<UserData>,
    pub samplers: Vec<[u32; 4]>,
    /// The wave size the shader requires of the host, if any.
    pub wave_size: Option<u32>,
}

pub(crate) struct Parts<'a> {
    pub native: &'a NativeProgram,
    pub p: &'a Program,
    pub st: &'a Structured,
    pub io: &'a Io,
    pub res: &'a Resources,
    pub inputs: Vec<SigElement>,
    pub outputs: Vec<SigElement>,
    pub prims: Vec<SigElement>,
    /// Mesh: what the group id arrives multiplied by.
    pub mesh_stride: u32,
}

enum Stop {
    /// A phi whose incoming value has no DXIL form was read: redo with it missing.
    Retry(Value, Why),
    /// Branches a stripped form left out (by block) with a meeting of the group behind
    /// them: redo with the whole group asked there whether a lane is left ([`Lower::gone`]);
    /// and those behind which lanes may not leave loops on their own ([`Lower::exit`]);
    /// and those of the first where each console wave can answer for itself
    /// ([`Lower::gone`]).
    Ask(Vec<usize>, Vec<usize>, Vec<usize>),
    Fail(ShaderError),
}

/// From LarpCity's #3260 as vodka carries it (skuza-oss/vodka cde79c7, GPL-3.0-or-later).
/// DXIL signature element for each hardware color export. The full-width
/// patches can number EXPs densely across the nonzero CB_SHADER_MASK nibbles.
/// Decide for the whole program: a compact slot can itself be a valid row.
///
/// The compact mapping is taken only when the exports cover exactly
/// `mrt0..mrtN-1` for the N enabled rows. A program that exports a strict
/// subset of its enabled rows (e.g. the mask enables rows 0 and 2 but only
/// `mrt0` is written) deliberately keeps the direct mapping: such slots fit
/// either numbering, and the direct one is what every program used before,
/// so an ambiguous program translates as it always did. (larp #3260, #3259)
fn color_outputs(
    stage: &StageIo,
    outputs: &[SigElement],
    exports: &[Export],
) -> [Option<usize>; 8] {
    let mut direct = [None; 8];
    let StageIo::Ps { cb_shader_mask, .. } = stage else {
        return direct;
    };
    for (id, output) in outputs.iter().enumerate() {
        if output.kind == 16
            && let Some(row @ 0..=7) = output.row
        {
            direct[row as usize].get_or_insert(id);
        }
    }
    let mut compact = [None; 8];
    let mut count = 0;
    for (row, id) in direct.iter().enumerate() {
        if (cb_shader_mask >> (4 * row)) & 0xf != 0 {
            let Some(id) = *id else { return direct };
            compact[count] = Some(id);
            count += 1;
        }
    }
    let mut slots = 0u16;
    for export in exports {
        if let Target::Color(n @ 0..=7) = export.target {
            slots |= 1 << n;
        }
    }
    if slots == (1 << count) - 1 {
        compact
    } else {
        direct
    }
}

pub(crate) fn lower(parts: &Parts) -> Result<Lowered, ShaderError> {
    let _zone = tempo_tracy::zone!("shader: lower");
    super::joined::check(parts.native)?;
    let mut bad = HashMap::new();
    let (mut ask, mut together, mut wavewise) = (HashSet::new(), HashSet::new(), HashSet::new());
    // The root signature dwords the stage may spend on the tables' views it
    // reads through bindings of their own (`promoted`): first as estimated,
    // then, when what the translation binds takes more than the stage's
    // share, fewer.
    let mut allow = promoted::first_allow(parts.native);
    // And whether their bindings may begin early (`USER_PROMOTED_SHIFTS`),
    // which also promotes buffer views read as constants: until the dword
    // that says by how much takes the stage past its share.
    let mut early = true;
    loop {
        // The kills are counted for the attempt that stands, not for each one tried.
        LIVE_QUADS.set([0; 2]);
        SMEM_CHUNKS.set([0; 2]);
        let mut low = Lower::new(parts, &bad, &ask, &together, &wavewise);
        low.promote_allow = allow;
        low.promote_early = early;
        match low.run() {
            Ok(l) => {
                let (used, budget) = (
                    promoted::root_dwords(&l),
                    super::root_budget(parts.native.stage),
                );
                let tables = (l.promoted_images.len() + l.promoted_uavs.len()) as u32;
                let spent = 2 * l.promoted_cbvs.len() as u32 + tables;
                if used <= budget || spent == 0 {
                    return Ok(l);
                }
                // A stage that promotes no image or UAV gives up the early
                // bindings' dword first (it keeps its views: the mesh
                // stage's), one that does the views worth least.
                let over = used - budget;
                if early && (tables == 0 || over >= spent) {
                    early = false;
                    continue;
                }
                allow = spent.saturating_sub(over);
            }
            Err(Stop::Retry(v, why)) => {
                if bad.insert(v, why).is_some() {
                    return Err(ShaderError::Unsupported {
                        offset: 0,
                        what: "a phi that does not settle",
                    });
                }
            }
            Err(Stop::Ask(sites, held, own)) => {
                let before = ask.len() + together.len() + wavewise.len();
                ask.extend(sites);
                together.extend(held);
                wavewise.extend(own);
                if ask.len() + together.len() + wavewise.len() == before {
                    return Err(ShaderError::Unsupported {
                        offset: 0,
                        what: "branches left out that do not settle",
                    });
                }
            }
            Err(Stop::Fail(e)) => return Err(e),
        }
    }
}

const TWO_PI: f32 = std::f32::consts::TAU;
/// `s_sendmsg` id of a mesh or NGG stage's output allocation request.
const GS_ALLOC_REQ: u16 = 9;

/// The f16 bits of inline float constant `c` (240..=248: 0.5, -0.5, 1.0,
/// -1.0, 2.0, -2.0, 4.0, -4.0, 1/(2 pi)).
fn inline_f16(c: u8) -> u32 {
    [
        0x3800, 0xB800, 0x3C00, 0xBC00, 0x4000, 0xC000, 0x4400, 0xC400, 0x3118,
    ][usize::from(c - 240)]
}

/// The bits of inline constant `c` as a 64-bit operand reads it: the integers
/// (128..=208) sign-extended, the floats (240..=248) as doubles, not as the f32
/// bits a 32-bit operand reads (`s_mov_b64 s[0:1], 1.0` sets s1 to 0x3FF00000;
/// LLVM's `getInlineImmVal64`). The hardware's 1/(2 pi) is 0x3FC45F306DC9C882,
/// one below the nearest double.
fn inline64(c: u8) -> Option<u64> {
    const FLOATS: [u64; 9] = [
        0x3FE0_0000_0000_0000,
        0xBFE0_0000_0000_0000,
        0x3FF0_0000_0000_0000,
        0xBFF0_0000_0000_0000,
        0x4000_0000_0000_0000,
        0xC000_0000_0000_0000,
        0x4010_0000_0000_0000,
        0xC010_0000_0000_0000,
        0x3FC4_5F30_6DC9_C882,
    ];
    match c {
        128..=208 => crate::resource::inline(c).map(|x| i64::from(x as i32) as u64),
        240..=248 => Some(FLOATS[usize::from(c - 240)]),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Numeric {
    Unorm,
    Snorm,
    Uscaled,
    Sscaled,
    Uint,
    Sint,
    Float,
}

/// A GFX10 buffer format (the unified format of typed buffer loads): the
/// channel widths from the lowest bits up, and how the channels convert.
/// Formats are numbered in families (`8`, `16`, `8_8`, ...: AMD names
/// list channels from the highest bits), each with its numeric formats in
/// the order unorm, snorm, uscaled, sscaled, uint, sint, float.
fn buffer_format(format: u8) -> Option<(&'static [u32], Numeric)> {
    use Numeric::*;
    const NORM: &[Numeric] = &[Unorm, Snorm, Uscaled, Sscaled, Uint, Sint];
    const ALL: &[Numeric] = &[Unorm, Snorm, Uscaled, Sscaled, Uint, Sint, Float];
    const WIDE: &[Numeric] = &[Uint, Sint, Float];
    // Numbers and order from LLVM's `UfmtGFX10` (`SIDefines.h`); the GFX10
    // buffer formats have no 5_9_9_9. Channel order from Mesa
    // (`ac_formats.c`): R11G11B10_FLOAT is 10_11_11, and 10_10_10_2 has
    // its 2-bit channel in the lowest bits.
    const FAMILIES: [(&[u32], &[Numeric]); 14] = [
        (&[8], NORM),
        (&[16], ALL),
        (&[8, 8], NORM),
        (&[32], WIDE),
        (&[16, 16], ALL),
        (&[11, 11, 10], ALL),     // 10_11_11
        (&[10, 11, 11], ALL),     // 11_11_10
        (&[2, 10, 10, 10], NORM), // 10_10_10_2
        (&[10, 10, 10, 2], NORM), // 2_10_10_10
        (&[8, 8, 8, 8], NORM),
        (&[32, 32], WIDE),
        (&[16, 16, 16, 16], ALL),
        (&[32, 32, 32], WIDE),
        (&[32, 32, 32, 32], WIDE),
    ];
    let mut n = usize::from(format.checked_sub(1)?);
    for (bits, numerics) in FAMILIES {
        if n < numerics.len() {
            return Some((bits, numerics[n]));
        }
        n -= numerics.len();
    }
    None
}

/// How far a float channel of `width` bits (16, or the unsigned 11- and
/// 10-bit floats of the packed formats) shifts up to be a half:
/// the small floats are a half's exponent (5 bits, biased 15) and the top
/// of its mantissa, without the sign, so `legacyF16ToF32` widens them
/// exactly, denormals, infinities and NaNs included.
fn half_shift(width: u32) -> u32 {
    debug_assert!(matches!(width, 10 | 11 | 16), "{width}-bit float");
    if width == 16 { 0 } else { 15 - width }
}

/// Who reads each value of a program, and which descriptors each load's dwords make; built once
/// per lowering for [`Lower::read_as_numbers`], which asks it at every descriptor load. Walking
/// the whole program there instead (every phi until nothing changes, then every descriptor and
/// every instruction) made the question grow with the square of the program's size: over half of
/// all translation time.
struct Readers {
    /// The phis a value is an argument of.
    phis: HashMap<Value, Vec<Value>>,
    /// The instructions that read a value.
    insts: HashMap<Value, Vec<Site>>,
    /// The descriptors built from what a load loads.
    taken: HashMap<Site, HashSet<Site>>,
}

impl Readers {
    fn of(p: &Program, res: &Resources) -> Self {
        let mut r = Readers {
            phis: HashMap::new(),
            insts: HashMap::new(),
            taken: HashMap::new(),
        };
        for (b, block) in p.blocks.iter().enumerate() {
            for phi in &block.phis {
                for &a in &phi.args {
                    r.phis.entry(a).or_default().push(phi.value);
                }
            }
            for (i, at) in block.insts.iter().enumerate() {
                for &(_, v) in &at.reads {
                    r.insts.entry(v).or_default().push((b, i));
                }
            }
        }
        for d in &res.descriptors {
            for leaf in d.source.leaves() {
                if let Source::Loaded { load, .. } | Source::Fetched { load, .. } = leaf {
                    r.taken.entry(*load).or_default().insert(d.site);
                }
            }
        }
        r
    }
}

struct Lower<'a> {
    s: Shader,
    x: &'a Parts<'a>,
    bad: &'a HashMap<Value, Why>,
    lane_fail: HashMap<Value, Why>,
    vals: HashMap<Value, Val>,
    floats: HashMap<Value, V>,
    /// DXIL block per IR block (unreachable: none).
    block: Vec<Option<usize>>,
    cur: usize,
    /// The code of lane booleans by DXIL block, by node of [`Self::reordered`] (`true`)
    /// or of the structurisation's table ([`Self::lowered`]).
    bools: HashMap<(usize, bool, Bool), V>,
    /// The lane booleans as they are lowered ([`Self::boolean`]).
    reordered: Reordered,
    lane_bits: HashMap<Value, V>,
    /// IR phi location by value.
    phi_at: HashMap<Value, (usize, usize)>,
    /// Who reads each value, for [`Self::read_as_numbers`].
    readers: Readers,
    /// Descriptor dwords with no host value (addresses, formats, all of a constant
    /// buffer's): no program reads them as numbers ([`Self::dead`]).
    stale: HashSet<Value>,
    mask_phis: HashMap<Value, V>,
    pending_masks: Vec<(V, usize, usize)>,
    data_phis: Vec<(V, usize, usize)>,
    read_phis: HashSet<Value>,
    params: HashMap<Value, (usize, u32)>,
    user_data: Option<V>,
    user_reads: BTreeMap<u32, UserData>,
    /// Table places the code moves halves through
    /// ([`super::HostShader::half_views`]), as lowered so far, and the
    /// accesses lowered so.
    half_views: std::collections::BTreeSet<(u8, u32)>,
    half_accesses: u32,
    /// Tables' constant views read, by table place
    /// ([`super::HostShader::constant_reads`]): the end of the bytes read
    /// at fixed offsets, and the reads at computed ones.
    constant_reads: BTreeMap<(u8, u32), (u32, u32)>,
    /// Table entries (root parameter, entry) whose word the code takes as
    /// a view's slot alone, as lowered so far: a handle that does not take
    /// a list's word either way ([`Self::listed`]) was made of it; every
    /// entry of a table ([`super::EVERY_ENTRY`]) where one was made at a
    /// place the code does not fix. ([`super::HostShader::slot_views`].)
    slot_entries: std::collections::BTreeSet<(u8, u32)>,
    /// [`Self::places_read_as_halves`], found before the code is lowered.
    halves_only: std::collections::BTreeSet<(u8, u32)>,
    /// The most tables' views the stage reads through root CBVs of their
    /// own; whether their bindings may begin early (and buffer views read as
    /// constants are among them, [`USER_PROMOTED_SHIFTS`]); and those it
    /// reads so, by table place (root parameter, entry): register and reach
    /// ([`Self::plan_promoted`]). The most is in root signature dwords.
    promote_allow: u32,
    promote_early: bool,
    promoted: BTreeMap<(u8, u32), (u8, u32)>,
    /// [`Self::promoted_shift`], by register.
    promoted_shifts: HashMap<u8, V>,
    /// The tables' images the stage reads through one-view tables of their
    /// own, by table place: their register ([`Self::plan_promoted`]).
    promoted_images: BTreeMap<(u8, u32), u8>,
    /// The tables' texture UAVs the stage reads and writes through one-view
    /// tables of their own, by table place: their register and the view
    /// properties every use takes ([`Self::plan_promoted`]).
    promoted_uavs: BTreeMap<(u8, u32), (u8, (u32, u32))>,
    samplers: Vec<[u32; 4]>,
    descriptors: HashMap<(Site, bool), &'a Source>,
    scalar: HashMap<Site, Address>,
    exports: HashMap<Site, &'a Export>,
    /// DXIL output element per hardware color export slot ([`color_outputs`]).
    color_outputs: [Option<usize>; 8],
    interps: HashMap<Site, &'a Interp>,
    handles: HashMap<(usize, Site, u8, bool, (u32, u32)), V>,
    /// Element strides read from the host's table by heap slot
    /// ([`super::shader::SLOT_STRIDES`]), by block and descriptor load.
    strides: HashMap<(usize, Site, u8), V>,
    /// View shifts read from the host's table by heap slot
    /// ([`super::shader::SLOT_SHIFTS`]), by block and descriptor load.
    shifts: HashMap<(usize, Site, u8), V>,
    /// The handle and first byte of a table's constant view
    /// ([`Self::table_constants`]), by block and descriptor load.
    constants: HashMap<(usize, Site, u8), (V, V)>,
    /// Blocks splitting the edge from one IR block to another.
    edges: HashMap<(usize, usize), usize>,
    /// Per IR block: a `done` export is behind every lane entering it.
    exported: Vec<bool>,
    /// Reverse-postorder index per IR block.
    rpo: Vec<usize>,
    /// DXIL block each IR block ends in (guarded stores split blocks).
    tail: Vec<Option<usize>>,
    /// The program writes UAVs: barriers fence them too.
    writes_uavs: bool,
    /// With `TEMPO_BARRIER_UAV=1`, the barriers that keep the UAV fence
    /// (`levers::uav_fences`); `None`: every one when `writes_uavs`.
    uav_fences: Option<HashSet<(usize, usize)>>,
    /// src0 of the current instruction as DPP fetched it.
    src0: Option<V>,
    /// Compute code that reads other lanes: thread ids follow the host
    /// lanes, so lane n is console lane n.
    console_lanes: bool,
    /// Mesh: the thread index in the group (made in the entry block).
    flat: Option<V>,
    /// Mesh: IR blocks whose `s_barrier` is left out.
    no_barrier: HashSet<usize>,
    /// A group barrier before every LDS access (a console wave run as two host waves), but where
    /// `lds_left` leaves it out.
    split_lds: bool,
    /// With `split_lds`, LDS accesses in lane branches: per IR block whether every lane runs
    /// it, and where the host waves meet at its start and before its exit ([`lds_meetings`]).
    lds_meet: Option<(Vec<bool>, Vec<Meetings>)>,
    /// With `split_lds`: the meetings left out where no LDS write can lie since the halves last
    /// met ([`lds_left_out`]).
    lds_left: LdsLeft,
    /// With `split_lds`: the LDS meetings made and those left out, for the log.
    lds_counts: [u32; 2],
    /// For tests: see [`Lowered::lds_fences`].
    #[cfg(test)]
    lds_fences: u32,
    /// LDS accesses held to the program's allocation as the console holds them
    /// ([`super::held`]): the addresses (IR values) so held, the program's dwords, and the
    /// dword past the translation's own that takes a write made outside them.
    lds_held: Option<(HashSet<Value>, u32, u32)>,
    /// The cross-lane instructions whose value was taken over this host wave where the
    /// console's is over its whole wave ([`super::Form::per_host_wave`]).
    per_host_wave: Vec<(usize, Why)>,
    /// The loop headers that count their passes against the iteration limit
    /// ([`super::Form::limited`]), by console offset.
    limited: Vec<usize>,
    /// A console wave64 program run as two host waves of 32 that exchange through LDS: the first
    /// of two exchange dwords, whether the group has no upper half (32 threads or fewer), and per
    /// IR block whether every lane runs it (exchanges need both halves there).
    exchange: Option<(u32, bool, Vec<bool>)>,
    /// With `exchange`: nothing is exchanged, each host wave acts as a wave
    /// of its own ([`with_local_waves`]).
    local: bool,
    /// The instruction being lowered may read a lane mask as a number under
    /// `local` (a bit count, a first set bit, `v_mbcnt`).
    local_ok: bool,
    /// With `local`: every mask read and lane read is taken per host wave
    /// ([`with_local_waves_any`]).
    local_any: bool,
    /// With `exchange`: VGPR values every lane holds alike ([`lane_uniform`]); a first-lane
    /// read of one needs nothing from the other host wave.
    uniform: HashSet<Value>,
    /// Per IR block whether every lane runs it ([`all_lane_blocks`]); None with an indirect
    /// exit. A descriptor joined where a predecessor is not such a block can differ between
    /// lanes ([`Self::joined_alike`]).
    whole_blocks: Option<Vec<bool>>,
    /// With `exchange` and `by_hash::ALIKE`: what every lane of the console wave holds
    /// alike and where the wave stands together ([`super::alike`]), instead of `uniform`.
    alike: Option<super::alike::Alike>,
    /// With `exchange` and `by_hash::BATCHED_LANE_READS`: LDS dwords for the lane reads of one block
    /// (the first, and how many per console wave), and the reads already fetched with an
    /// earlier one of their block, by IR block and machine offset ([`Self::lane_reads`]).
    batch_slots: Option<(u32, u32)>,
    lane_batch: HashMap<(usize, usize), V>,
    /// With `exchange`: the wave ORs that only steer a loop over each lane's own bits, which
    /// a host wave takes over its own lanes wherever they stand ([`super::own_bits`]).
    own_bits: super::own_bits::OwnBits,
    /// Per IR block: only the group's first thread runs it, alone in its console wave
    /// ([`first_thread_regions`]); and the regions' entries, for the log.
    first_thread: Vec<bool>,
    first_entries: Vec<usize>,
    /// The console lane (0..63) of this thread, made in the entry block.
    clane: Option<V>,
    /// The first exchange dword of this thread's console wave ([`Self::exchange_pair`]).
    pair: Option<V>,
    /// A console wave64 program in host waves of 32: the LDS dword counting the console threads
    /// handed to host waves (`wave_base`), and the base made in the entry block.
    halves: Option<u32>,
    wave_base: Option<V>,
    /// Vertex and mesh outputs holding 16-bit values: row, whether two per
    /// dword, and the row packed after it.
    half_outputs: HashMap<u8, (bool, Option<u8>)>,
    /// How lane masks become data.
    mask_data: MaskData,
    /// The instruction being lowered may read lane masks as data.
    mask_ok: bool,
    /// Ballots of masks read as data, by low dword: (low, high).
    ballots: HashMap<Value, (V, V)>,
    /// Masks whose ballot is being built: a mask whose lane bit needs its
    /// own value as a number (an opaque mask keyed by a dword it shares
    /// with another) would otherwise recurse until the stack overflows.
    balloting: HashSet<Value>,
    /// Block writing each value.
    def_block: HashMap<Value, usize>,
    /// IR block being lowered.
    cur_ir: usize,
    /// The console instruction being lowered: its block and index there.
    cur_site: (usize, usize),
    /// [`with_console_branches`]: the VGPR values made of scalars ([`scalar_made`]), the number
    /// each was made as (the same in every lane of the console wave), and the joins of such
    /// numbers still to fill (the phi, the IR block and its phi).
    made_of: Made,
    made: HashMap<Value, V>,
    made_phis: Vec<(V, usize, usize)>,
    /// An instruction is being evaluated for every lane, whatever EXEC ([`Self::make`]).
    unguarded: bool,
    /// Index of the instruction being lowered in its IR block.
    cur_inst: usize,
    /// With `exchange` and [`with_made`]: the values made of scalars alone and the first-lane
    /// reads they serve ([`super::made`]).
    scalars: super::made::Made,
    /// For the values of `scalars`: what the scalars make, computed by every thread whether or
    /// not its lane is in EXEC (the instruction's result before its guard picks between it
    /// and the register's old value).
    free: HashMap<Value, V>,
    /// The instruction being lowered is one of `scalars`: its VGPR operands are read as what
    /// the scalars make ([`Self::get`]).
    free_on: bool,
    /// The joins of `free` values, filled like the other joins: (phi, IR block, phi index).
    free_phis: Vec<(V, usize, usize)>,
    /// Lane masks (low dwords) written by a compare of `scalars.compares` lowered that way:
    /// `lane_bits` holds the compare's answer for them in every thread.
    free_bits: HashSet<Value>,
    /// Whole-wave sections by block and start index.
    sections: HashMap<usize, HashMap<usize, super::wave::Section>>,
    /// Values written in a section that code outside it reads.
    section_out: HashSet<Value>,
    /// The program's constant table (the code from the first byte read
    /// through `s_getpc_b64` on): global, first byte, dwords.
    code_table: Option<(V, u32, u32)>,
    /// Loop headers' iteration counters (see [`LOOP_LIMIT`]): the phi by
    /// IR block, and its incoming (value, DXIL block) pairs.
    counters: HashMap<usize, (V, Vec<(V, usize)>)>,
    /// Latches whose count the branch into them tested ([`Lower::jump_latch`]): the
    /// count each gives its header.
    latch_counts: HashMap<usize, V>,
    /// The block a loop stopped by [`LOOP_LIMIT`] leaves the program from.
    abort: Option<usize>,
    /// What is overridden for this one program ([`super::by_hash`]).
    rules: super::by_hash::Rules,
    /// Whether the program tests a float's class (`v_cmp_class_*`): its legacy products
    /// stay exact ([`bitcode::opt::MUL`]), since it looks at infinities and NaNs itself.
    class_check: bool,
    /// IR blocks in which the lowering put a group barrier.
    meets: Vec<usize>,
    /// The branches a stripped form left out ([`crate::ir::left`]): where the console's
    /// wave leaves (or skips a region) when it has no lane left, and every lane goes on
    /// here. See [`Self::gone`].
    left: Vec<crate::ir::Left>,
    /// Per IR block: the innermost of `left` whose region holds it.
    inner: Vec<Option<usize>>,
    /// Per IR block: the way a wave with no lane left takes at its branch
    /// ([`crate::ir::ways`]).
    ways: Vec<Option<crate::ir::Way>>,
    /// Per branch of `left` asked so far: [`Gone`].
    gone: HashMap<usize, Gone>,
    /// The branches of `left` (by block) where the whole thread group answers together.
    ask: &'a HashSet<usize>,
    /// The branches of `left` (by block) behind which a lane leaves loops only with its
    /// wave ([`Self::exit`]).
    together: &'a HashSet<usize>,
    /// The branches of `ask` where each console wave of the group answers for itself
    /// ([`Self::gone`]).
    wavewise: &'a HashSet<usize>,
    /// The first of the LDS dwords the host waves of a group answer through, one each.
    gone_slot: Option<u32>,
    /// This thread's dword of those (made in the entry block).
    gone_own: Option<V>,
    /// Per IR block: every lane runs it ([`all_lane_blocks`]); with `left` only.
    every: Option<Vec<bool>>,
    /// Each [`Atom::QuadLive`] as its kill's branch takes it ([`Self::quad_live`]), and
    /// those taken as true there.
    quad_live: HashMap<Value, V>,
    quad_live_on: HashSet<Value>,
    /// [`quad_blocks`], made at the first kill.
    quad_whole: Option<Option<Vec<bool>>>,
    /// A pixel lane's position in its quad, once asked ([`Self::quad_position`]).
    quad_pos: Option<V>,
    /// [`all_lane_blocks`], made at a compute program's first sample with derivatives
    /// ([`Self::quad_lanes`]).
    quad_every: Option<Option<Vec<bool>>>,
    /// Loads being lowered behind `gone`: see [`Span`].
    span: Option<Span>,
    /// A guard and "the wave is not gone" together, by DXIL block and guard.
    live_guards: HashMap<(usize, V), V>,
    /// The round mode of 16-bit float results (MODE bits 3:2) each IR block starts with, and
    /// the one in force at the instruction being lowered ([`round16`]).
    round16: Vec<Option<u8>>,
    mode16: Option<u8>,
    /// The queries of the sites with a candidate body, by site ordinal
    /// ([`rayquery::OpenQuery`]).
    ray_queries: HashMap<u32, rayquery::OpenQuery>,
    /// The [`super::shader::USER_ZERO`] dword once loaded, and whether it is
    /// being loaded ([`Self::user_at`]).
    user_zero: Option<V>,
    user_zero_loading: bool,
}

/// The round mode of 16-bit float results (MODE bits 3:2: 0 nearest even, 3 toward zero)
/// after `inst`, from `mode` before it (`None`: not known). The title writes that field
/// alone, with a constant (`s_setreg_imm32_b32 hwreg(HW_REG_MODE, 2, 2)`, 0 or 3).
fn round16_after(inst: &Inst, mode: Option<u8>) -> Option<u8> {
    match (inst.name(), &inst.fields) {
        ("s_round_mode", Fields::Sopp { imm }) => Some((imm >> 2 & 3) as u8),
        (
            "s_setreg_imm32_b32" | "s_setreg_b32",
            Fields::Sop {
                src, imm: Some(h), ..
            },
        ) => {
            let (id, off, size) = (h & 0x3F, h >> 6 & 0x1F, (h >> 11 & 0x1F) + 1);
            // (register 1 is MODE; a write that misses bits 3:2 leaves them)
            if id != 1 || off >= 4 || off + size <= 2 {
                return mode;
            }
            match src.first() {
                Some(&Operand::Literal(x)) if off <= 2 && off + size >= 4 => {
                    Some((x >> (2 - off) & 3) as u8)
                }
                _ => None,
            }
        }
        _ => mode,
    }
}

/// The round mode of 16-bit float results each block starts with: nearest even at the
/// program's start, then as the MODE writes on the way set it; `None` where paths that set
/// it differently join (or a write is not a constant). (The start: every program record of
/// the title holds 0xC0 at +0x44, read as its FLOAT_MODE: every rounding to nearest even.)
fn round16(p: &Program) -> Vec<Option<u8>> {
    // None: not reached yet; Some(m): the mode (m None: not known).
    let mut entry: Vec<Option<Option<u8>>> = vec![None; p.blocks.len()];
    entry[0] = Some(Some(0));
    let order = crate::ir::reverse_postorder(&p.blocks);
    loop {
        let mut changed = false;
        for &b in &order {
            let Some(mut m) = entry[b] else { continue };
            for inst in &p.blocks[b].insts {
                m = round16_after(inst, m);
            }
            for s in p.blocks[b].exit.successors() {
                let new = match entry[s] {
                    None => Some(m),
                    Some(old) if old == m => continue,
                    Some(_) => Some(None),
                };
                if entry[s] != new {
                    entry[s] = new;
                    changed = true;
                }
            }
        }
        if !changed {
            return entry.into_iter().map(Option::flatten).collect();
        }
    }
}

/// What a thread knows behind a branch a stripped form left out ([`Lower::gone`]).
#[derive(Debug, Clone, Copy)]
struct Gone {
    /// No lane of the wave (the host wave, or every wave of the group) was left in EXEC
    /// at the branch, and that some was.
    gone: V,
    live: V,
    /// This lane was not in EXEC at the branch (or at one around it), and that it was.
    leaves: V,
    stays: V,
    /// The branch is an early-out and a gone wave ended there, as on the console: behind
    /// it the wave is never gone, and nothing needs keeping from it.
    ended: bool,
}

/// A run of memory loads in a region a stripped form's branch would have skipped
/// ([`Lower::gone`]): lowered into a block of their own that a wave with no lane left
/// does not enter.
struct Span {
    /// The block that branches around the loads, and where both ways join.
    head: usize,
    join: usize,
    /// What the loads wrote, with what a wave that did not run them holds instead: the
    /// register's old value for a VGPR (its lanes keep it), zero for a scalar.
    written: Vec<(Value, V)>,
}

/// Iterations after which a loop is left (per entry into it), unless
/// [`super::loop_limit`] says otherwise. The console runs a loop as long as
/// its data says; data the host has not mirrored yet (a null view reads
/// zeros) can make that four billion iterations, which hangs the host GPU
/// until the driver resets it. A lane that reaches the limit leaves the
/// loop by its own way out where the test that keeps it in is the branch
/// back, or the branch into a block that only jumps back
/// ([`Lower::jump_latch`]); else it leaves the program as killed (a pixel
/// discards).
// shortcut: a genuine loop of more iterations than this is cut short too.
pub(super) const LOOP_LIMIT: u32 = 1 << 20;

/// Lane masks read as numbers (`s_bcnt1`, `s_ff1`, `v_mbcnt`, scalar
/// compares, bit tests) are ballots of the lanes' booleans, taken where the
/// mask is written: structurisation's `active` masks hold only lanes that
/// reach that block, so the ballot misses none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MaskData {
    /// Compute: host lane n is console lane n (the program declares the
    /// console's wave size), so ballots are the console's masks bit for bit
    /// and any use is exact.
    Console,
    /// Pixel and vertex programs: ballots over the host's wave, whatever its
    /// size. Only uses that mean the same on any wave are allowed: counts,
    /// the first lane, the count below a lane, equality (the HLSL wave
    /// operations the console compiler expands). Lanes taken out of a mask
    /// are host lanes (`s_ff1`, then `v_readlane` at a computed lane). The
    /// lane's own number (`v_mbcnt` of all lanes) stays in the console's wave:
    /// a wave32 program counts 0 to 31, and the host may run it in waves of 64
    /// (RADV does with pixel programs, and neither a pixel nor a vertex
    /// program can declare its wave size), which are then two of its waves.
    Host,
    /// Mesh programs: their lanes and waves (LDS per console wave) are the
    /// console's but no host wave size can be declared.
    None,
}

/// What a value holding a lane mask read as a number stops with.
pub(super) const LANE_MASK: Why = "a lane mask read as data";
/// A mask with lanes outside EXEC where it is written, read as a number where the lanes that
/// run that block are not all of the wave.
pub(super) const MASK_ELSEWHERE: Why = "a lane mask holding lanes elsewhere read as data";

/// Instructions that read a lane mask (not EXEC implicitly, not a lane's
/// bit) as a number.
/// Per IR block: every lane of the wave that started the program runs it – no per-lane branch
/// separates it from the entry (it lies in no lane branch's region: the blocks reachable from
/// the branch that do not post-dominate it). None with an indirect exit (not followed).
pub(super) fn all_lane_blocks(st: &Structured) -> Option<Vec<bool>> {
    let n = st.exits.len();
    let mut all = vec![true; n];
    for (_, region) in lane_regions(st)? {
        for b in (0..n).filter(|&b| region[b]) {
            all[b] = false;
        }
    }
    Some(all)
}

/// Every per-lane branch (by its block) with its region: the blocks reachable from it that do
/// not post-dominate it, which only some lanes run. Not the branches the wave takes together
/// ([`Structured::wide`]), nor those on scalar conditions. None with an indirect exit.
pub(super) fn lane_regions(st: &Structured) -> Option<Vec<(usize, Vec<bool>)>> {
    branch_regions(st, false)
}

/// [`lane_regions`]; with `every`, of every branch (a wave-wide or uniform one too).
pub(super) fn branch_regions(st: &Structured, every: bool) -> Option<Vec<(usize, Vec<bool>)>> {
    let n = st.exits.len();
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (b, e) in st.exits.iter().enumerate() {
        match *e {
            LaneExit::Jump(t) => succ[b].push(t),
            LaneExit::Branch {
                taken, not_taken, ..
            } => {
                succ[b].push(taken);
                succ[b].push(not_taken);
            }
            LaneExit::End => {}
            LaneExit::Indirect => return None,
        }
    }
    // post-dominators (bitsets; a virtual exit after every End)
    let words = n.div_ceil(64);
    let full = vec![u64::MAX; words];
    let mut pdom: Vec<Vec<u64>> = (0..n)
        .map(|b| {
            if succ[b].is_empty() {
                let mut v = vec![0; words];
                v[b / 64] |= 1 << (b % 64);
                v
            } else {
                full.clone()
            }
        })
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for b in (0..n).rev() {
            if succ[b].is_empty() {
                continue;
            }
            let mut v = full.clone();
            for &t in &succ[b] {
                for w in 0..words {
                    v[w] &= pdom[t][w];
                }
            }
            v[b / 64] |= 1 << (b % 64);
            if v != pdom[b] {
                pdom[b] = v;
                changed = true;
            }
        }
    }
    let mut regions = Vec::new();
    for (d, e) in st.exits.iter().enumerate() {
        let LaneExit::Branch { when, .. } = *e else {
            continue;
        };
        if !every
            && (st.wide.contains(&d)
                || st
                    .bools
                    .support(when)
                    .iter()
                    .all(|a| matches!(a, Atom::Uniform(_))))
        {
            continue; // a wave-wide or uniform branch: all lanes go the same way
        }
        // blocks reachable from the lane branch that do not post-dominate it
        let own = CONSOLE_BRANCHES.get();
        let mut seen = vec![false; n];
        let mut stack: Vec<usize> = succ[d].clone();
        while let Some(b) = stack.pop() {
            if seen[b] || !(own && b == d) && pdom[d][b / 64] >> (b % 64) & 1 == 1 {
                continue;
            }
            seen[b] = true;
            stack.extend(succ[b].iter().copied());
        }
        // [`with_console_branches`]: a branch that is reached again that way closes a loop the
        // lanes go around on their own, so after the first round its own block holds only the
        // lanes still going around. What else is not whole depends on the side the console's
        // wave takes as soon as one lane asks for it ([`Structured::wave_any`]), carrying the
        // other lanes along masked. If that side stays in the loop (a loop each lane leaves on
        // its own), the lanes that left wait where the loop ends and the wave arrives there
        // whole, once. If it is the side that leaves the loop (lanes that step out and come
        // back: a `continue` with work, a `break` that may yet return), the console runs that
        // side's blocks once per round with every lane, but here only the lanes that asked
        // come, each in its own round: those blocks, as far as they lead back to the
        // branch, are not whole either.
        if own && seen[d] {
            seen[d] = true;
            let reach = |from: usize, inside: Option<&[bool]>, back: bool| {
                let mut r = vec![false; n];
                let mut stack = vec![from];
                while let Some(b) = stack.pop() {
                    if std::mem::replace(&mut r[b], true) || inside.is_some_and(|i| !i[b]) {
                        continue;
                    }
                    if back {
                        stack.extend((0..n).filter(|&q| succ[q].contains(&b)));
                    } else {
                        stack.extend(succ[b].iter().copied());
                    }
                }
                r
            };
            let LaneExit::Branch {
                taken, not_taken, ..
            } = *e
            else {
                unreachable!()
            };
            let sides = match st.wave_any.get(d).copied().flatten() {
                Some(true) => vec![taken],
                Some(false) => vec![not_taken],
                None => vec![taken, not_taken],
            };
            let before = reach(d, None, true);
            for side in sides {
                if seen[side] && reach(side, Some(&seen), false)[d] {
                    continue; // the wave's side is the loop itself
                }
                let after = reach(side, None, false);
                for b in 0..n {
                    seen[b] |= after[b] && before[b];
                }
            }
        }
        regions.push((d, seen));
    }
    Some(regions)
}

/// Per IR block: it ends in a per-lane branch that is reached again from itself by way of
/// blocks only some lanes run ([`lane_regions`]), and the lanes it lets go come together again
/// with those that stay (the branch has a post-dominator) – the test of a loop each lane
/// leaves on its own. Every lane runs such a block once ([`all_lane_blocks`] counts it in),
/// but a further round holds only the lanes still going around: the threads of a group pass
/// through it a different number of times, and all of them run on behind the loop. None with
/// an indirect exit.
pub(super) fn own_loop_tests(st: &Structured) -> Option<Vec<bool>> {
    let n = st.exits.len();
    let succ = |b: usize| -> Vec<usize> {
        match st.exits[b] {
            LaneExit::Jump(t) => vec![t],
            LaneExit::Branch {
                taken, not_taken, ..
            } => vec![taken, not_taken],
            LaneExit::End | LaneExit::Indirect => Vec::new(),
        }
    };
    let mut tests = vec![false; n];
    for (d, region) in lane_regions(st)? {
        // what the branch leads to: its region, and the blocks the region ends at
        let next: Vec<usize> = (0..n)
            .filter(|&b| b == d || region[b])
            .flat_map(succ)
            .collect();
        let again = region[d] || next.contains(&d);
        let rejoin = next.iter().any(|&b| b != d && !region[b]);
        tests[d] = again && rejoin;
    }
    Some(tests)
}

/// Per IR block: the lanes of a quad are in it together, all of them or none, so quad reads
/// there see the whole quad. No per-lane branch whose lanes can differ within a quad
/// separates the block from the entry: branches on uniform conditions, those the wave takes
/// together, and those whose condition is made of whole-quad answers ([`Atom::Quad`],
/// [`Atom::QuadLive`]) do not. A kill's way out ([`Atom::QuadLive`]) is not followed: a
/// quad takes it whole, or no lane does ([`Lower::quad_live`]), so it does not keep the
/// lanes of another branch from meeting again. None with an indirect exit.
pub(super) fn quad_blocks(st: &Structured) -> Option<Vec<bool>> {
    let n = st.exits.len();
    let by_quad = |d: usize, when: Bool| {
        st.wide.contains(&d)
            || st
                .bools
                .support(when)
                .iter()
                .all(|a| matches!(a, Atom::Uniform(_) | Atom::Quad(_) | Atom::QuadLive(_)))
    };
    let kill = |when: Bool| {
        st.bools
            .support(when)
            .iter()
            .any(|a| matches!(a, Atom::QuadLive(_)))
    };
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (b, e) in st.exits.iter().enumerate() {
        match *e {
            LaneExit::Jump(t) => succ[b].push(t),
            // (the way out of a kill: the side the lanes of a quad without a live lane take)
            LaneExit::Branch {
                when,
                taken,
                not_taken,
            } if by_quad(b, when) && kill(when) => {
                let leaves = |t: usize| matches!(st.exits[t], LaneExit::End);
                match (leaves(taken), leaves(not_taken)) {
                    (true, false) => succ[b].push(not_taken),
                    (false, true) => succ[b].push(taken),
                    _ => succ[b].extend([taken, not_taken]),
                }
            }
            LaneExit::Branch {
                taken, not_taken, ..
            } => succ[b].extend([taken, not_taken]),
            LaneExit::End => {}
            LaneExit::Indirect => return None,
        }
    }
    // post-dominators (bitsets; a virtual exit after every End)
    let words = n.div_ceil(64);
    let full = vec![u64::MAX; words];
    let mut pdom: Vec<Vec<u64>> = (0..n)
        .map(|b| {
            let mut v = if succ[b].is_empty() {
                vec![0; words]
            } else {
                full.clone()
            };
            v[b / 64] |= 1 << (b % 64);
            v
        })
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for b in (0..n).rev().filter(|&b| !succ[b].is_empty()) {
            let mut v = full.clone();
            for &t in &succ[b] {
                for w in 0..words {
                    v[w] &= pdom[t][w];
                }
            }
            v[b / 64] |= 1 << (b % 64);
            if v != pdom[b] {
                pdom[b] = v;
                changed = true;
            }
        }
    }
    let mut whole = vec![true; n];
    for (d, e) in st.exits.iter().enumerate() {
        let LaneExit::Branch { when, .. } = *e else {
            continue;
        };
        if by_quad(d, when) {
            continue;
        }
        // the blocks reachable from the branch that do not post-dominate it
        let mut seen = vec![false; n];
        let mut stack = succ[d].clone();
        while let Some(b) = stack.pop() {
            if seen[b] || pdom[d][b / 64] >> (b % 64) & 1 == 1 {
                continue;
            }
            seen[b] = true;
            stack.extend(succ[b].iter().copied());
        }
        for b in (0..n).filter(|&b| seen[b]) {
            whole[b] = false;
        }
    }
    Some(whole)
}

/// Scalars (SGPR values that are not lane masks, and SCC) written where only some lanes run
/// (in the region of a per-lane branch) and read where the others run too: (code offset of
/// the block that writes, of the block that reads). A thread that was not in the region
/// holds another value there than one that was, where the console has one value for the
/// wave; a wave-wide branch, a scalar branch or an exchange that depends on such a value
/// would not be the same in every thread. None with an indirect exit.
pub(super) fn scalar_escapes(p: &Program, st: &Structured) -> Option<Vec<(usize, usize)>> {
    let is_mask = |v: Value| st.masks.contains_key(&v) || st.highs.contains_key(&v);
    let scalar = |r: Reg, v: Value| match r {
        Reg::S(c) => c != EXEC && c != EXEC + 1 && !is_mask(v),
        Reg::Scc => !st.scc_some.contains_key(&v),
        _ => false,
    };
    let mut def: HashMap<Value, usize> = HashMap::new();
    for (b, block) in p.blocks.iter().enumerate() {
        for phi in &block.phis {
            if scalar(phi.reg, phi.value) {
                def.insert(phi.value, b);
            }
        }
        for inst in &block.insts {
            for &(r, w) in &inst.writes {
                if scalar(r, w) {
                    def.insert(w, b);
                }
            }
        }
    }
    let mut out = Vec::new();
    for (_, region) in lane_regions(st)? {
        let inside = |b: usize| region.get(b).copied().unwrap_or(false);
        for (b, block) in p.blocks.iter().enumerate() {
            if inside(b) {
                continue;
            }
            for phi in &block.phis {
                // (a join outside the region takes what the region's edges bring)
                for &q in &block.preds {
                    if inside(q) && scalar(phi.reg, phi.value) {
                        out.push((p.blocks[q].offset, p.blocks[b].offset));
                    }
                }
            }
            for inst in &block.insts {
                for &(_, v) in &inst.reads {
                    if let Some(&d) = def.get(&v)
                        && inside(d)
                    {
                        out.push((p.blocks[d].offset, p.blocks[b].offset));
                    }
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    Some(out)
}

/// A conditional scalar assignment is one assignment per console wave, not per
/// thread. Select the whole-wave branch when a live numeric scalar joins the
/// bypass edge. Mask registers are represented separately by structurisation.
pub(super) fn escaping_execz_branches(
    program: &Program,
    structured: &Structured,
) -> HashSet<usize> {
    let mut branches = HashSet::new();
    for (guard, block) in program.blocks.iter().enumerate() {
        let Exit::Branch { taken, not_taken } = block.exit else {
            continue;
        };
        if !block
            .insts
            .last()
            .is_some_and(|inst| inst.name() == "s_cbranch_execz")
        {
            continue;
        }
        let arm = &program.blocks[not_taken];
        if arm.preds != [guard] || arm.exit != Exit::Jump(taken) {
            continue;
        }
        let join = &program.blocks[taken];
        let Some(edge) = join.preds.iter().position(|&pred| pred == not_taken) else {
            continue;
        };
        let Some(restore) = join.insts.first() else {
            continue;
        };
        if !matches!(
            restore.name(),
            "s_mov_b32" | "s_mov_b64" | "s_or_b32" | "s_or_b64"
        ) || restore.write(Reg::S(EXEC)).is_none()
        {
            continue;
        }
        if join.phis.iter().any(|phi| matches!(phi.reg, Reg::S(0..=105))
            && !structured.masks.contains_key(&phi.value) && !structured.highs.contains_key(&phi.value)
            && arm.insts.iter().any(|inst| matches!(inst.fields, Fields::Sop { .. }) && inst.write(phi.reg) == Some(phi.args[edge]))
            && join.insts.iter().skip(1).any(|inst| matches!(&inst.fields, Fields::Valu(valu) if valu.src.iter().any(|operand| matches!(operand, Operand::Scalar { code, .. } if Reg::S(*code) == phi.reg))) && inst.read(phi.reg) == Some(phi.value))) {
            branches.insert(guard);
        }
    }
    branches
}

/// The per-lane branches (by block) whose regions hold a block of `needs` (blocks where two
/// host waves must meet, [`take_needs`]): the ones to take wave-wide
/// ([`crate::structure::structure_wide`]) so that every lane runs those blocks. None if one
/// of them is a branch whose wave-wide meaning is not known ([`Structured::wave_any`]).
pub(super) fn branches_around(st: &Structured, needs: &[usize]) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    for (d, region) in lane_regions(st)? {
        if needs
            .iter()
            .any(|&b| region.get(b).copied().unwrap_or(false))
        {
            st.wave_any.get(d).copied().flatten()?;
            out.push(d);
        }
    }
    Some(out)
}

/// [`branches_around`] for the program being emitted: with `by_hash::ALIKE`, the branches
/// at which lanes may part are those [`super::alike`] finds.
pub(super) fn branches_around_of(
    p: &Program,
    st: &Structured,
    res: &crate::resource::Resources,
    needs: &[usize],
) -> Option<Vec<usize>> {
    if super::by_hash::current_lowering().alike {
        return super::alike::find(p, st, &res.waterfall.reads)?.branches_around(p, st, needs);
    }
    branches_around(st, needs)
}

/// Whether a refusal is of code that needs every lane of the wave where it stands (two host
/// waves meeting there), which the other forms of the program may give it.
pub(super) fn needs_every_lane(what: &str) -> bool {
    what.ends_with("where not every lane runs") || what == MASK_ELSEWHERE
}

thread_local! {
    /// [`with_split_joins`].
    static SPLIT_JOINS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with a descriptor joined where lanes that took a per-lane branch meet again made
/// each lane's own, a non-uniform handle ([`Lower::split_join`]), not asked of the retry that
/// takes the branch wave-wide: the form after that retry failed. The setting before is back
/// when `f` returns or unwinds (a compile worker that catches a panic goes on with it).
pub(super) fn with_split_joins<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            SPLIT_JOINS.set(self.0);
        }
    }
    let _restore = Restore(SPLIT_JOINS.replace(true));
    f()
}

/// The blocks where the last lowering on this thread wanted every lane and did not have it
/// (its "... where not every lane runs" refusals), which it forgets.
pub(super) fn take_needs() -> Vec<usize> {
    NEEDS.take()
}

thread_local! {
    /// [`take_live_quads`].
    static LIVE_QUADS: std::cell::Cell<[u32; 2]> = const { std::cell::Cell::new([0; 2]) };
    /// [`take_smem_chunks`].
    static SMEM_CHUNKS: std::cell::Cell<[u32; 2]> = const { std::cell::Cell::new([0; 2]) };
}

/// Whether scalar buffer loads from raw views read 4 or 2 dwords at once
/// where they can (`Lower::raw_dwords`; `TEMPO_SMEM_CHUNKS`, on but for `0`).
fn smem_chunks() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("TEMPO_SMEM_CHUNKS").map_or(true, |v| v.trim() != "0"))
}

/// The raw loads of 4 and of 2 dwords the lowerings on this thread made
/// since the last call for scalar buffer loads (`Lower::raw_dwords`).
pub(super) fn take_smem_chunks() -> [u32; 2] {
    SMEM_CHUNKS.take()
}

/// The kills of the lowerings on this thread since the last call whose branch a lane takes
/// by its quad ([`Lower::quad_live`]): those whose quads with no live lane leave there, and
/// those whose lanes all go on (the kill sits where a quad's lanes may be apart).
pub(super) fn take_live_quads() -> [u32; 2] {
    LIVE_QUADS.take()
}

fn need(block: usize) {
    NEEDS.with_borrow_mut(|n| {
        if !n.contains(&block) {
            n.push(block);
        }
    });
}

/// VGPR values that are the same in every lane holding them (`all` is [`all_lane_blocks`]):
/// written by an instruction every arriving lane runs (no guard), lane by lane, from scalars,
/// constants and such values; or loaded from an address made of them. The compiler keeps
/// wave-uniform data in VGPRs and fetches it with `v_readfirstlane`.
/// shortcut: a value joined by a phi counts only where every predecessor is a block all lanes
/// run (no lane branch can have split the arriving lanes); loop-carried values never do.
pub(super) fn lane_uniform(p: &Program, st: &Structured, all: &[bool]) -> HashSet<Value> {
    let is_mask = |v: Value| st.masks.contains_key(&v) || st.highs.contains_key(&v);
    let mut same: HashSet<Value> = HashSet::new();
    for b in crate::ir::reverse_postorder(&p.blocks) {
        let block = &p.blocks[b];
        let whole = block
            .preds
            .iter()
            .all(|&q| all.get(q).copied().unwrap_or(false));
        for phi in &block.phis {
            if matches!(phi.reg, Reg::V(_)) && whole && phi.args.iter().all(|a| same.contains(a)) {
                same.insert(phi.value);
            }
        }
        for (i, inst) in block.insts.iter().enumerate() {
            let name = inst.name();
            let ops: Vec<Operand> = match &inst.fields {
                Fields::Valu(v)
                    if v.dpp.is_none()
                        && v.sdwa.is_none()
                        && !name.starts_with("v_mbcnt")
                        && !name.starts_with("v_cmpx")
                        && !name.contains("lane") =>
                {
                    v.src.clone()
                }
                _ => continue,
            };
            if st.guards[b][i].is_some() {
                continue; // lanes outside EXEC keep another value
            }
            let alike = ops.iter().all(|op| match *op {
                Operand::Vector { reg, .. } => {
                    // every dword of the operand the instruction reads from that register on
                    let read: Vec<Value> = inst
                        .reads
                        .iter()
                        .filter(|r| matches!(r.0, Reg::V(x) if x >= reg))
                        .map(|r| r.1)
                        .collect();
                    !read.is_empty() && read.iter().all(|x| same.contains(x))
                }
                // a scalar is one value; a lane mask is not, unless a compare of such values made it
                Operand::Scalar { code, .. } if code != NULL => inst
                    .read(Reg::S(code))
                    .is_none_or(|x| !is_mask(x) || same.contains(&x)),
                _ => true,
            });
            if alike {
                same.extend(inst.writes.iter().filter(|w| w.0 != Reg::Scc).map(|w| w.1));
            }
        }
    }
    same
}

/// VGPR values made of scalars ([`scalar_made`]).
#[derive(Default)]
struct Made {
    /// The instructions and VGPR joins that make such a value.
    makes: HashSet<Value>,
    /// The instructions among them, by site: evaluated once more in every lane, whatever EXEC.
    evals: HashSet<(usize, usize)>,
    /// `v_readfirstlane_b32` sites that read one where the lanes in EXEC hold it.
    reads: HashSet<(usize, usize)>,
}

/// The compiler computes with scalars in VGPRs (a float operation has no scalar form) and
/// takes the result back with `v_readfirstlane_b32`: every lane in EXEC holds the same number,
/// a function of scalars. Two host waves need not exchange such a read (two or four group
/// barriers): each lane computes the number itself, with the operation's operands replaced by
/// the numbers they were made as, whether it is in EXEC or not (a lane outside EXEC keeps
/// its register, which the value proper still says).
///
/// A value is made of scalars when a plain operation (or a buffer load at such an address)
/// writes it from constants, scalars the whole console wave shares, and such values; or a
/// join brings such values over edges the wave takes together (`all`: the blocks every lane
/// runs). An operand, and the read at the end, must stand where the lanes in EXEC all hold
/// the made number: the write was not masked (every lane that passed it has it), or it was
/// masked by an EXEC that holds every lane of the EXEC here and that no block between the
/// two can have changed (`covers`).
/// `shared` are the scalars that are not the wave's: a waterfall loop's first-lane reads and
/// what a loop over a wave OR's own bits keeps per host wave, with all that derives from them.
// shortcut: with no lane in EXEC the console's first-lane read gives lane 0's register, which
// such a lane does not hold as made; the made number is given all the same. The compiler reads
// a first lane only for values it uses under that EXEC.
fn scalar_made(p: &Program, st: &Structured, all: &[bool], per_lane: &[Value]) -> Made {
    const PLAIN: &[&str] = &[
        "v_mov_b32",
        "v_add_f32",
        "v_sub_f32",
        "v_subrev_f32",
        "v_mul_f32",
        "v_mul_legacy_f32",
        "v_rcp_f32",
        "v_rcp_iflag_f32",
        "v_rsq_f32",
        "v_sqrt_f32",
        "v_max_f32",
        "v_min_f32",
        "v_fma_f32",
        "v_mad_f32",
        "v_mad_legacy_f32",
        "v_cvt_f32_u32",
        "v_cvt_f32_i32",
        "v_cvt_u32_f32",
        "v_cvt_i32_f32",
        "v_add_nc_u32",
        "v_sub_nc_u32",
        "v_subrev_nc_u32",
        "v_mul_lo_u32",
        "v_mul_hi_u32",
        "v_lshlrev_b32",
        "v_lshrrev_b32",
        "v_ashrrev_i32",
        "v_and_b32",
        "v_or_b32",
        "v_xor_b32",
        "v_not_b32",
        "v_lshl_add_u32",
        "v_add3_u32",
        "v_min_u32",
        "v_max_u32",
        "v_floor_f32",
        "v_trunc_f32",
        "v_rndne_f32",
        "v_ceil_f32",
        "v_cvt_f32_f16",
        "v_cvt_f32_ubyte0",
        "v_cvt_f32_ubyte1",
        "v_cvt_f32_ubyte2",
        "v_cvt_f32_ubyte3",
        "v_fma_mix_f32",
    ];
    let n = p.blocks.len();
    let is_mask = |v: Value| st.masks.contains_key(&v) || st.highs.contains_key(&v);
    // scalars that derive from a per-lane or per-host-wave scalar (through scalars: what a
    // VGPR or a lane mask gives back to a scalar is a first lane, a lane or a ballot)
    let scalar =
        |r: Reg| matches!(r, Reg::Scc) || matches!(r, Reg::S(c) if c != EXEC && c != EXEC + 1);
    let mut tainted: HashSet<Value> = per_lane.iter().copied().collect();
    let mut def: HashMap<Value, usize> = HashMap::new();
    for (b, block) in p.blocks.iter().enumerate() {
        def.extend(block.phis.iter().map(|phi| (phi.value, b)));
        def.extend(
            block
                .insts
                .iter()
                .flat_map(|i| i.writes.iter().map(move |w| (w.1, b))),
        );
    }
    let mut changed = !tainted.is_empty();
    while changed {
        changed = false;
        for block in &p.blocks {
            for phi in &block.phis {
                if scalar(phi.reg) && phi.args.iter().any(|a| tainted.contains(a)) {
                    changed |= tainted.insert(phi.value);
                }
            }
            for inst in &block.insts {
                if inst
                    .reads
                    .iter()
                    .any(|r| scalar(r.0) && tainted.contains(&r.1))
                {
                    for w in inst.writes.iter().filter(|w| scalar(w.0)) {
                        changed |= tainted.insert(w.1);
                    }
                }
            }
        }
    }
    // The blocks that can run after block `from` before one of `walls` runs again (the walls
    // themselves where reached).
    let onward = |from: usize, walls: &[(usize, usize)]| -> Vec<bool> {
        let mut seen = vec![false; n];
        let mut stack = p.blocks[from].exit.successors();
        while let Some(x) = stack.pop() {
            if !std::mem::replace(&mut seen[x], true) && !walls.iter().any(|w| w.0 == x) {
                stack.extend(p.blocks[x].exit.successors());
            }
        }
        seen
    };
    // Whether the lanes in EXEC at `at` were in EXEC at each of `sites` (the writes a made
    // value comes from; a lane that holds the value passed the one that wrote it last).
    let bools = std::cell::RefCell::new(st.bools.clone());
    let covers = |sites: &[(usize, usize)], at: (usize, usize)| -> bool {
        let here = st.guards[at.0][at.1];
        sites.iter().all(|&(b, i)| {
            let there = st.guards[b][i];
            let Some(g) = there else {
                return true; // no lane passed that write outside EXEC
            };
            // EXEC here is that EXEC or a part of it (as functions of the lanes' mask bits;
            // what holds in every lane that enters this block counts for the lanes here)
            if there != here
                && !here.is_some_and(|h| bools.borrow_mut().implies(h, g))
                && !bools.borrow_mut().implies(st.reach[at.0], g)
            {
                return false;
            }
            if b == at.0 && i < at.1 {
                return true;
            }
            // That function names the same lanes as it did at the write, unless a value it
            // reads was written anew on the way from that write to here. A way that passes
            // another of the writes does not count: the value is then that one's.
            let after = onward(b, sites);
            st.bools.support(g).iter().all(|a| {
                a.values().all(|v| {
                    def.get(&v).is_none_or(|&d| {
                        !after[d]
                            || !(d == at.0
                                || !sites.iter().any(|w| w.0 == d) && onward(d, sites)[at.0])
                    })
                })
            })
        })
    };
    let sections: Vec<_> = (0..n).map(|b| super::wave::sections(p, b)).collect();
    let mut sites: HashMap<Value, Vec<(usize, usize)>> = HashMap::new();
    let mut out = Made::default();
    let order = crate::ir::reverse_postorder(&p.blocks);
    let mut changed = true;
    while changed {
        changed = false;
        for &b in &order {
            let block = &p.blocks[b];
            for phi in &block.phis {
                if !matches!(phi.reg, Reg::V(_))
                    || sites.contains_key(&phi.value)
                    || !block
                        .preds
                        .iter()
                        .all(|&q| all.get(q).copied().unwrap_or(false))
                    || !phi.args.iter().all(|a| sites.contains_key(a))
                {
                    continue;
                }
                let mut from: Vec<(usize, usize)> =
                    phi.args.iter().flat_map(|a| sites[a].clone()).collect();
                from.sort_unstable();
                from.dedup();
                sites.insert(phi.value, from);
                out.makes.insert(phi.value);
                changed = true;
            }
            for (i, inst) in block.insts.iter().enumerate() {
                let name = inst.name();
                if sections[b].iter().any(|(s, sec)| i > *s && i < sec.end) {
                    continue;
                }
                let made_at = |reg: u8, sites: &HashMap<Value, Vec<(usize, usize)>>, covers: &dyn Fn(&[(usize, usize)], (usize, usize)) -> bool| {
                    inst.read(Reg::V(reg)).is_some_and(|y| sites.get(&y).is_some_and(|s| covers(s, (b, i))))
                };
                if name == "v_readfirstlane_b32" {
                    if let Fields::Valu(v) = &inst.fields
                        && let Some(&Operand::Vector { reg, .. }) = v.src.first()
                        && made_at(reg, &sites, &covers)
                    {
                        changed |= out.reads.insert((b, i));
                    }
                    continue;
                }
                if out.evals.contains(&(b, i)) {
                    continue;
                }
                // (scalars: the wave's own, and no lane mask but EXEC)
                if inst
                    .reads
                    .iter()
                    .any(|&(r, x)| scalar(r) && (tainted.contains(&x) || is_mask(x)))
                    || inst.writes.iter().any(|w| !matches!(w.0, Reg::V(_)))
                    || inst.writes.is_empty()
                {
                    continue;
                }
                let ok = match &inst.fields {
                    Fields::Valu(v) => {
                        PLAIN.contains(&name)
                            && v.dpp.is_none()
                            && v.sdwa.is_none()
                            && inst.writes.len() == 1
                            && matches!(v.dst, Some(Operand::Vector { dwords: 1, .. }))
                            && v.src.iter().all(|op| match *op {
                                Operand::Vector { reg, dwords } => {
                                    dwords == 1 && made_at(reg, &sites, &covers)
                                }
                                Operand::Scalar { .. }
                                | Operand::Const(_)
                                | Operand::Literal(_) => true,
                                _ => false,
                            })
                    }
                    Fields::Buffer {
                        addr,
                        soffset,
                        offen,
                        idxen,
                        lds,
                        tfe,
                        ..
                    } => {
                        name.starts_with("buffer_load_")
                            && !lds
                            && !tfe
                            && matches!(soffset, Operand::Scalar { .. } | Operand::Const(_))
                            && match *addr {
                                Operand::Vector { reg, dwords } if *offen || *idxen => {
                                    (0..dwords).all(|k| made_at(reg + k, &sites, &covers))
                                }
                                _ => true,
                            }
                    }
                    Fields::Image { addr, .. } => {
                        matches!(name, "image_load" | "image_load_mip")
                            && addr.iter().all(|op| match *op {
                                Operand::Vector { reg, dwords } => {
                                    (0..dwords).all(|k| made_at(reg + k, &sites, &covers))
                                }
                                _ => false,
                            })
                    }
                    _ => false,
                };
                if ok {
                    for w in &inst.writes {
                        sites.insert(w.1, vec![(b, i)]);
                        out.makes.insert(w.1);
                    }
                    out.evals.insert((b, i));
                    changed = true;
                }
            }
        }
    }
    out
}

/// What a register value holds, for [`wave_local`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wave {
    /// Nothing that depends on how the threads are divided into waves.
    Plain,
    /// The number of the wave's first lane in a mask (`s_ff1`).
    First,
    /// A reduction over the wave's lanes: a count, a sum, a minimum...
    Total(super::wave::Op),
    /// A count or sum over the lanes below this one.
    Prefix,
    /// Derived from what a first-lane atomic returned: the slots the wave reserved.
    Base,
    /// A mix the idiom does not make.
    Mixed,
}

/// Whether a console wave64 program may run with each host wave as a wave of its own
/// ([`with_local_waves`]): its wave-wide values are used only as the allocation idiom uses
/// them, which does not care how the threads are divided into waves. A first-lane number only
/// picks the first lane; a count or sum only goes into that lane's atomic on a shared counter;
/// a prefix only goes onto the base that atomic returned; the first lane does nothing else.
/// Anything else done with them takes one wave to be the whole thread group (a tile's result,
/// say) and is refused, with the offset and what was found.
/// Lane masks read as numbers by other instructions and lane reads outside whole-wave sections
/// are stopped by the lowering itself.
// shortcut: `v_readfirstlane` of a value that differs between lanes is taken as it is (this
// host wave's first lane), and a guarded write of a plain value over a wave-dependent one is
// the only mix of old and new lanes that is looked at.
pub(super) fn wave_local(p: &Program, st: &Structured) -> Result<(), (usize, &'static str)> {
    use super::wave::{Op, Shape};
    const FIRST: Why = "a wave's first-lane number used as data";
    const TOTAL: Why = "a count or sum over the wave used as data";
    const PREFIX: Why = "a count or sum over the lanes below used without a reserved base";
    const MIXED: Why = "a value that depends on the wave on some paths only";
    const EFFECT: Why = "a write by the wave's first lane other than its reservation";
    // by hash ([`super::by_hash::OWN_BARRIERS`]): the reservation may be on a counter in LDS
    let lds_counter = super::by_hash::current_lowering().own_barriers.is_some();
    fn of(kind: &HashMap<Value, Wave>, v: Option<Value>) -> Wave {
        v.and_then(|v| kind.get(&v).copied()).unwrap_or(Wave::Plain)
    }
    fn put(kind: &mut HashMap<Value, Wave>, v: Value, k: Wave) {
        if k == Wave::Plain {
            kind.remove(&v);
        } else {
            kind.insert(v, k);
        }
    }
    let wild = |k: Wave| !matches!(k, Wave::Plain | Wave::Base);
    let why = |k: Wave| match k {
        Wave::First => FIRST,
        Wave::Total(_) => TOTAL,
        Wave::Prefix => PREFIX,
        _ => MIXED,
    };
    // a mask (by its low dword) under which only a wave's first lane runs
    let first_mask = |firsts: &HashSet<Value>, m: Option<Value>| {
        m.and_then(|m| st.masks.get(&m)).is_some_and(|&b| {
            st.bools
                .support(b)
                .iter()
                .any(|a| matches!(a, Atom::Lane(v) if firsts.contains(v)))
        })
    };
    // One instruction outside a section: the kind of what it writes, and whether it is a
    // first lane's reservation.
    let step = |inst: &Inst,
                kind: &HashMap<Value, Wave>,
                firsts: &mut HashSet<Value>|
     -> Result<(Wave, bool), Why> {
        let name = inst.name();
        let val = |op: &Operand| match *op {
            Operand::Vector { reg, .. } => inst.read(Reg::V(reg)),
            Operand::Scalar { code, .. } if code != NULL => inst.read(Reg::S(code)),
            _ => None,
        };
        let ops: Vec<Operand> = match &inst.fields {
            Fields::Valu(v) => v.src.clone(),
            Fields::Sop { dst, src, .. } => {
                let mut o = src.clone();
                if matches!(name, "s_addk_i32" | "s_mulk_i32") {
                    o.extend(dst.iter().copied());
                }
                o
            }
            Fields::Buffer { data, .. }
                if name.contains("_atomic_") || name.contains("_store_") =>
            {
                data.iter().copied().collect()
            }
            Fields::Ds { data, .. } if name == "ds_add_rtn_u32" && lds_counter => data.clone(),
            _ => Vec::new(),
        };
        let kinds: Vec<Wave> = ops.iter().map(|o| of(kind, val(o))).collect();
        // Everything else it reads (addresses, descriptors, SCC, the high dwords of wide
        // operands) must not depend on the wave. Not EXEC, and not the old value of a VGPR it
        // writes, which only the lanes outside EXEC keep.
        let named: Vec<Value> = ops.iter().filter_map(&val).collect();
        for &(r, v) in &inst.reads {
            let kept = matches!(r, Reg::V(_)) && inst.writes.iter().any(|w| w.0 == r);
            if matches!(r, Reg::S(c) if c == EXEC || c == EXEC + 1) || kept || named.contains(&v) {
                continue;
            }
            let k = of(kind, Some(v));
            if wild(k) {
                return Err(why(k));
            }
        }
        let w = kinds
            .iter()
            .copied()
            .find(|&k| wild(k))
            .unwrap_or(Wave::Mixed);
        let sum = |k: Wave| k == Wave::Total(Op::AddU);
        let is_mask = |o: &Operand| {
            val(o).is_some_and(|v| st.masks.contains_key(&v) || st.highs.contains_key(&v))
        };
        let mut reserved = false;
        let out = match (name, &kinds[..]) {
            ("s_ff1_i32_b64" | "s_ff1_i32_b32", _) if ops.first().is_some_and(is_mask) => {
                Wave::First
            }
            ("s_bcnt1_i32_b64" | "s_bcnt1_i32_b32", _) if ops.first().is_some_and(is_mask) => {
                Wave::Total(Op::AddU)
            }
            // bits of a mask below the lane; with -1 for the mask, the lane's number
            ("v_mbcnt_lo_u32_b32" | "v_mbcnt_hi_u32_b32", [_, b]) => {
                match (matches!(ops[0], Operand::Scalar { .. }), *b) {
                    (_, Wave::Prefix) | (true, Wave::Plain | Wave::Base) => Wave::Prefix,
                    (false, Wave::Plain | Wave::Base) => Wave::Plain,
                    (_, k) => return Err(why(k)),
                }
            }
            // nothing wave-dependent goes in; what derives from a reserved base stays marked
            _ if !kinds.iter().any(|&k| wild(k)) => {
                let derives = matches!(inst.fields, Fields::Valu(_) | Fields::Sop { .. });
                if derives && kinds.contains(&Wave::Base) {
                    Wave::Base
                } else {
                    Wave::Plain
                }
            }
            ("v_mov_b32" | "s_mov_b32", [k]) => *k,
            ("v_cmp_eq_i32" | "v_cmp_eq_u32" | "v_cmpx_eq_i32" | "v_cmpx_eq_u32", [a, b]) => {
                // the lane whose own number is the first lane's
                let lane = match (*a, *b) {
                    (Wave::First, k) if !wild(k) => &ops[1],
                    (k, Wave::First) if !wild(k) => &ops[0],
                    _ => return Err(why(w)),
                };
                if !matches!(lane, Operand::Vector { .. }) {
                    return Err(FIRST);
                }
                let mask = match &inst.fields {
                    _ if name.starts_with("v_cmpx") => inst.write(Reg::S(EXEC)),
                    Fields::Valu(v) => match v.dst {
                        Some(Operand::Scalar { code, .. }) => inst.write(Reg::S(code)),
                        _ => None,
                    },
                    _ => None,
                };
                firsts.extend(mask);
                Wave::Plain
            }
            ("v_add_nc_u32" | "s_add_i32", [a, b]) => match (*a, *b) {
                (Wave::Prefix, Wave::Base) | (Wave::Base, Wave::Prefix) => Wave::Base,
                (Wave::Prefix, Wave::Plain | Wave::Prefix) | (Wave::Plain, Wave::Prefix) => {
                    Wave::Prefix
                }
                (x, y) if sum(x) && sum(y) => x,
                _ => return Err(why(w)),
            },
            ("v_sub_nc_u32" | "s_sub_i32", [a, b]) => match (*a, *b) {
                (Wave::Base, Wave::Prefix) => Wave::Base,
                (Wave::Prefix, Wave::Plain) => Wave::Prefix,
                (Wave::Plain, y) if sum(y) && matches!(ops[0], Operand::Const(128)) => y,
                _ => return Err(why(w)),
            },
            ("s_mul_i32" | "v_mul_lo_u32" | "v_mul_u32_u24", [a, b]) => match (*a, *b) {
                (x, Wave::Plain) | (Wave::Plain, x) if sum(x) || x == Wave::Prefix => x,
                _ => return Err(why(w)),
            },
            ("s_lshl_b32", [x, Wave::Plain]) | ("v_lshlrev_b32", [Wave::Plain, x])
                if sum(*x) || *x == Wave::Prefix =>
            {
                *x
            }
            ("v_lshl_add_u32", [Wave::Prefix, Wave::Plain, c]) if !wild(*c) => {
                if *c == Wave::Base {
                    Wave::Base
                } else {
                    Wave::Prefix
                }
            }
            // The multiply and the add above in one instruction: a prefix times a plain size,
            // onto the reserved base or not. The compiler makes it where every lane takes the
            // same number of slots (the first lane reserves count * size, each lane takes
            // base + prefix * size; CS_ScanMip0-3 at 0x6b4 / 0x61c).
            ("v_mad_u32_u24", [Wave::Prefix, Wave::Plain, c] | [Wave::Plain, Wave::Prefix, c])
                if !wild(*c) =>
            {
                if *c == Wave::Base {
                    Wave::Base
                } else {
                    Wave::Prefix
                }
            }
            // the same on a counter in the group's LDS, which every wave of the group shares
            ("ds_add_rtn_u32", [Wave::Total(Op::AddU)]) if lds_counter => {
                if !first_mask(firsts, inst.read(Reg::S(EXEC))) {
                    return Err(TOTAL);
                }
                reserved = true;
                Wave::Base
            }
            // the reservation: the first lane adds its wave's total to a shared counter
            (_, [Wave::Total(op)]) if name.contains("_atomic_") => {
                let want = match op {
                    Op::AddU => "buffer_atomic_add",
                    Op::MinU => "buffer_atomic_umin",
                    Op::MaxU => "buffer_atomic_umax",
                    Op::MinI => "buffer_atomic_smin",
                    Op::MaxI => "buffer_atomic_smax",
                    Op::Or => "buffer_atomic_or",
                    Op::And => "buffer_atomic_and",
                    Op::Xor => "buffer_atomic_xor",
                    _ => "",
                };
                if name != want || !first_mask(firsts, inst.read(Reg::S(EXEC))) {
                    return Err(TOTAL);
                }
                reserved = true;
                Wave::Base
            }
            _ => return Err(why(w)),
        };
        Ok((out, reserved))
    };
    let sections: Vec<_> = (0..p.blocks.len())
        .map(|b| super::wave::sections(p, b))
        .collect();
    let order = crate::ir::reverse_postorder(&p.blocks);
    let pass = |kind: &mut HashMap<Value, Wave>,
                firsts: &mut HashSet<Value>,
                check: bool|
     -> Result<(), (usize, Why)> {
        // Values a guarded write made plain in its own lanes only, with the block and the
        // guard: the lanes outside the guard keep a wave-dependent old value.
        let mut own: HashMap<Value, (usize, Bool)> = HashMap::new();
        for &b in &order {
            let block = &p.blocks[b];
            for phi in &block.phis {
                let mut k = Wave::Plain;
                for (n, &a) in phi.args.iter().enumerate() {
                    let x = of(kind, Some(a));
                    k = match (k, x) {
                        _ if n == 0 => x,
                        (k, x) if k == x => k,
                        (Wave::Plain, m @ (Wave::Base | Wave::Prefix))
                        | (m @ (Wave::Base | Wave::Prefix), Wave::Plain) => m,
                        _ => Wave::Mixed,
                    };
                }
                put(kind, phi.value, k);
            }
            for (i, inst) in block.insts.iter().enumerate() {
                // inside a whole-wave section: what the simulation found each value to be
                if let Some((_, sec)) = sections[b].iter().find(|(s, sec)| i > **s && i < sec.end) {
                    for &(_, w) in &inst.writes {
                        let k = match sec.shapes.get(&w) {
                            None => Wave::Mixed,
                            Some(&Shape::K(_)) => Wave::Plain,
                            Some(&Shape::Value(v)) => of(kind, Some(v)),
                            Some(&Shape::Masked(src, _, _)) => of(kind, Some(src)),
                            Some(&Shape::Active(op, src, mask, _)) => match of(kind, Some(src)) {
                                Wave::Plain | Wave::Base => Wave::Total(op),
                                // the first lane's own sum of a total is that total
                                Wave::Total(o) if o == op && first_mask(firsts, Some(mask)) => {
                                    Wave::Total(op)
                                }
                                _ => Wave::Mixed,
                            },
                            Some(&Shape::Prefix(Op::AddU, src, mask, _, _)) => {
                                match of(kind, Some(src)) {
                                    Wave::Plain | Wave::Base => Wave::Prefix,
                                    Wave::Total(Op::AddU) if first_mask(firsts, Some(mask)) => {
                                        Wave::Prefix
                                    }
                                    _ => Wave::Mixed,
                                }
                            }
                            Some(_) => Wave::Mixed,
                        };
                        put(kind, w, k);
                    }
                    continue;
                }
                let name = inst.name();
                if name.starts_with("s_cbranch") {
                    continue; // with the block's exit, below
                }
                // An instruction under the same guard in the same block reads such a value only
                // in the lanes that hold the plain one (a guard is a function of register
                // values, which one run of a block does not change): plain to it.
                let held: Vec<Value> = match st.guards[b][i] {
                    Some(g) => inst
                        .reads
                        .iter()
                        .map(|r| r.1)
                        .filter(|v| {
                            own.get(v) == Some(&(b, g)) && kind.get(v) == Some(&Wave::Mixed)
                        })
                        .collect(),
                    None => Vec::new(),
                };
                for v in &held {
                    kind.remove(v);
                }
                let stepped = step(inst, kind, firsts);
                for &v in &held {
                    kind.insert(v, Wave::Mixed);
                }
                let (k, reserved) = match stepped {
                    Ok(r) => r,
                    Err(why) if check => return Err((inst.machine.offset, why)),
                    Err(_) => (Wave::Mixed, false),
                };
                // the same test as `Lower::inst`'s `effect`
                let effect = matches!(inst.fields, Fields::Exp { .. })
                    || matches!(inst.fields, Fields::Flat { .. })
                        && !name.starts_with("global_load_")
                    || name.contains("store")
                    || name.contains("atomic")
                    || matches!(inst.fields, Fields::Ds { .. })
                        && !(name.starts_with("ds_read")
                            || name.starts_with("ds_swizzle")
                            || name.contains("permute"));
                if check && effect && !reserved && first_mask(firsts, inst.read(Reg::S(EXEC))) {
                    return Err((inst.machine.offset, EFFECT));
                }
                let guard = st.guards[b][i];
                for &(r, w) in &inst.writes {
                    let mut kw = match r {
                        // "some lane is counted" keeps the count's kind; any other SCC is one bit of data
                        Reg::Scc if !name.starts_with("s_bcnt1") => {
                            if wild(k) {
                                Wave::Mixed
                            } else {
                                Wave::Plain
                            }
                        }
                        _ => k,
                    };
                    // A guarded write leaves the old value in the lanes outside EXEC: mixed,
                    // but plain to what reads it under the same guard (`own`). The compiler
                    // reuses a register that held a prefix for the record the lanes store
                    // (CS_TemporalResolve2_Opaque_FrameStatistics at 0x2098: v4, the count
                    // below from 0x2060, becomes a copy of the record under the guard of the
                    // store at 0x20a4).
                    if let Some(g) = guard
                        && matches!(r, Reg::V(_))
                        && kw == Wave::Plain
                    {
                        let old = inst.read(r);
                        let was = of(kind, old);
                        if matches!(was, Wave::First | Wave::Total(_) | Wave::Prefix)
                            || was == Wave::Mixed && old.is_some_and(|o| own.contains_key(&o))
                        {
                            kw = Wave::Mixed;
                            own.insert(w, (b, g));
                        }
                    }
                    put(kind, w, kw);
                }
            }
            // a branch on "some lane is counted": fine where the structure made it the lane's
            // own bit (the mask is EXEC under a scalar condition)
            if check
                && let Some(last) = block.insts.last()
                && last.name().starts_with("s_cbranch_scc")
                && let Some(scc) = last.read(Reg::Scc)
                && wild(of(kind, Some(scc)))
            {
                let own = matches!(st.exits[b], LaneExit::Branch { when, .. }
                    if !st.bools.support(when).iter().any(|a| matches!(a, Atom::Uniform(v) if *v == scc)));
                if !own {
                    return Err((last.machine.offset, TOTAL));
                }
            }
        }
        Ok(())
    };
    let mut kind: HashMap<Value, Wave> = HashMap::new();
    let mut firsts: HashSet<Value> = HashSet::new();
    // to a fixpoint (values carried around loops), then once more to say what is wrong
    let mut settled = false;
    for _ in 0..16 {
        let before = (kind.clone(), firsts.len());
        pass(&mut kind, &mut firsts, false)?;
        if (&before.0, before.1) == (&kind, firsts.len()) {
            settled = true;
            break;
        }
    }
    if !settled {
        return Err((0, MIXED));
    }
    pass(&mut kind, &mut firsts, true)
}

/// The mode of a group barrier the translation adds (host waves meeting):
/// a wait for the group with a shared-memory fence.
const MEETING_MODE: u32 = 1 | 8;

/// The mode of the fence before an LDS access of a wave that is not cut
/// ([`levers::lds_wave_fence_on`]): group memory, with no wait for the group's threads.
const LDS_FENCE_MODE: u32 = 8;

/// LDS accesses of a console wave run as two host waves, where some sit in blocks that only
/// some lanes run (`all` is [`all_lane_blocks`]): per IR block, whether the host waves meet (a
/// group barrier) at its start and before its exit. `None` if barriers cannot keep the
/// console's order.
///
/// The console runs the wave's lanes in step, so an LDS write is seen by every later read. Two
/// host waves keep that order if they meet between any two accesses of which one writes. A
/// barrier must be run by every thread, so it cannot stand in a lane branch's region; but
/// every way into and out of such a region passes a block all lanes run, and the waves meet
/// there: before the exit of an all-lane block into a region with LDS accesses, and at the
/// start of an all-lane block entered from one. Accesses in all-lane blocks get their own
/// barrier as before. What that cannot order is a write and a read inside one region (blocks
/// joined without an all-lane block between them): refused.
/// shortcut: two writes in one region are taken not to hit the same dword from both halves.
///
/// `lane`: the lanes' numbers in a thread group that is one console wave ([`half_lane`]). A
/// region that only lanes of one half of the console wave enter (lanes 0..31, or 32..63: one
/// host wave) may then read and write: that host wave runs its lanes in step, as the console
/// runs the wave, and the other half is not there. Only for a region of one block that an
/// all-lane block's branch skips to the block the region ends in (`if (lane < 16) { ... }`):
/// the lanes in it run the same instructions in the same order, and the other half goes
/// straight from the meeting before the region to the meeting after it.
///
/// `first`: the blocks only the group's first thread runs, alone in its console wave
/// ([`first_thread_regions`]). A region of such blocks may read and write too, whatever its
/// shape: its one lane makes its accesses in the console's order, and the meetings before and
/// after it order them with the rest of the group's.
fn lds_meetings(
    p: &crate::ir::Program,
    st: &Structured,
    all: &[bool],
    lane: Option<Value>,
    first: &[bool],
) -> Option<Vec<Meetings>> {
    let n = st.exits.len();
    let succ = |b: usize| -> Vec<usize> {
        match st.exits[b] {
            LaneExit::Jump(t) => vec![t],
            LaneExit::Branch {
                taken, not_taken, ..
            } => vec![taken, not_taken],
            LaneExit::End | LaneExit::Indirect => Vec::new(),
        }
    };
    // regions: blocks not every lane runs, joined by the edges between them
    let mut region: Vec<usize> = (0..n).collect();
    fn find(region: &mut [usize], mut b: usize) -> usize {
        while region[b] != b {
            region[b] = region[region[b]];
            b = region[b];
        }
        b
    }
    for b in 0..n {
        for t in succ(b) {
            if !all[b] && !all[t] {
                let (x, y) = (find(&mut region, b), find(&mut region, t));
                region[x] = y;
            }
        }
    }
    // per region: LDS reads, LDS writes
    let mut reads = vec![false; n];
    let mut writes = vec![false; n];
    for (b, block) in p.blocks.iter().enumerate().take(n) {
        if all[b] {
            continue;
        }
        let r = find(&mut region, b);
        for i in &block.insts {
            let name = i.name();
            if !matches!(i.fields, Fields::Ds { .. })
                || name.starts_with("ds_swizzle")
                || name.contains("permute")
            {
                continue;
            }
            if name.starts_with("ds_read") {
                reads[r] = true;
            } else {
                writes[r] = true;
            }
        }
    }
    let halves = lane.map(|v| half_atoms(p, v));
    let mut memo = HashMap::new();
    for r in (0..n).filter(|&r| reads[r] && writes[r]) {
        let blocks: Vec<usize> = (0..n)
            .filter(|&b| !all[b] && find(&mut region, b) == r)
            .collect();
        // (the first thread alone)
        if blocks
            .iter()
            .all(|&b| first.get(b).copied().unwrap_or(false))
        {
            continue;
        }
        // the region's one block, between a branch of an all-lane block and that branch's
        // other way
        let one_half = match (&blocks[..], &halves) {
            (&[b], Some((lower, upper))) => {
                let skipped = match (&p.blocks[b].preds[..], st.exits[b]) {
                    (&[d], LaneExit::Jump(j)) => all[d] && all[j] && succ(d).contains(&j),
                    _ => false,
                };
                let only = |atoms: &[Atom], memo: &mut HashMap<(Bool, Atom, bool), bool>| {
                    atoms
                        .iter()
                        .any(|&a| holds_only_with(st, st.reach[b], a, true, memo))
                };
                skipped && (only(lower, &mut memo) || only(upper, &mut memo))
            }
            _ => false,
        };
        if !one_half {
            return None;
        }
    }
    let mut meet = vec![Meetings::default(); n];
    for b in 0..n {
        for t in succ(b) {
            if all[b] && !all[t] {
                let r = find(&mut region, t);
                meet[b].exit |= reads[r] || writes[r];
                meet[b].exit_writes |= writes[r];
            } else if !all[b] && all[t] {
                let r = find(&mut region, b);
                meet[t].start |= reads[r] || writes[r];
            }
        }
    }
    Some(meet)
}

/// [`lds_meetings`] for one IR block that every lane runs.
#[derive(Clone, Copy, Default)]
struct Meetings {
    /// The host waves meet at its start: it is entered from a region with LDS accesses.
    start: bool,
    /// They meet before its exit: it enters a region with LDS accesses.
    exit: bool,
    /// One of the regions it enters writes LDS.
    exit_writes: bool,
}

/// The LDS meetings of a split program ([`Lower::split_lds`]) that are left out
/// ([`lds_left_out`]).
#[derive(Default)]
struct LdsLeft {
    /// LDS reads in blocks every lane runs, by (IR block, instruction).
    reads: HashSet<(usize, usize)>,
    /// Per IR block: the meetings of [`lds_meetings`] at its start and before its exit.
    start: Vec<bool>,
    exit: Vec<bool>,
}

/// What an instruction is to the order of LDS accesses ([`lds_left_out`]).
#[derive(PartialEq)]
pub(super) enum LdsUse {
    Read,
    Write,
    /// The program's own `s_barrier`.
    Barrier,
    None,
}

pub(super) fn lds_use(inst: &Inst) -> LdsUse {
    let name = inst.name();
    match &inst.fields {
        Fields::Ds { .. } if name.starts_with("ds_swizzle") || name.contains("permute") => {
            LdsUse::None
        }
        // (as `lds_meetings` and `Lower::inst` tell them)
        Fields::Ds { .. } if name.starts_with("ds_read") => LdsUse::Read,
        Fields::Ds { .. } => LdsUse::Write,
        // (a load into LDS, which the lowering refuses: taken to write all the same)
        Fields::Buffer { lds: true, .. } | Fields::Flat { lds: true, .. } => LdsUse::Write,
        Fields::Sopp { .. } if name == "s_barrier" => LdsUse::Barrier,
        _ => LdsUse::None,
    }
}

/// The LDS meetings of a split program left out:
/// a meeting not before a write, where no LDS write lies after the last meeting kept on any way
/// from the program's entry. The two host waves met there, or since the entry neither wrote; no
/// write lies between that meeting and the next one kept either (a write's own meeting, and the
/// one before a region that writes, always stay), so leaving it out joins two stretches between
/// meetings that hold only reads, which need no order between the halves.
///
/// `all`: the blocks every lane runs, where each LDS access gets its meeting (with `meet` `None`,
/// every block, which then holds all the accesses). `meet`: [`lds_meetings`]. The program's
/// `s_barrier` in such a block counts as a meeting kept; the barriers the lowering adds for its
/// own dwords (`group_sync`) do not count.
fn lds_left_out(p: &Program, st: &Structured, all: &[bool], meet: Option<&[Meetings]>) -> LdsLeft {
    let n = p.blocks.len().min(st.exits.len()).min(all.len());
    let none = Meetings::default();
    let meet_at = |b: usize| meet.map_or(none, |m| m.get(b).copied().unwrap_or(none));
    // each access in such a block gets its own meeting ([`Lower::inst`], `lds_barrier`)
    let own = |b: usize| meet.is_none() || all[b];
    // the instructions of a whole-wave section past its first, which `Lower::inst` does not
    // lower (no meeting is made for them)
    let inside: Vec<HashSet<usize>> = (0..n)
        .map(|b| {
            super::wave::sections(p, b)
                .iter()
                .flat_map(|(&start, sec)| start + 1..sec.end)
                .collect()
        })
        .collect();
    let succ = |b: usize| -> Vec<usize> {
        match st.exits[b] {
            LaneExit::Jump(t) => vec![t],
            LaneExit::Branch {
                taken, not_taken, ..
            } => vec![taken, not_taken],
            LaneExit::End | LaneExit::Indirect => Vec::new(),
        }
    };
    // Through block `b` entered with `dirty` (a write may lie after the last meeting kept): the
    // state at its exit; with `left`, the meetings left out on the way are noted.
    let walk = |b: usize, mut dirty: bool, mut left: Option<&mut LdsLeft>| -> bool {
        let m = meet_at(b);
        if m.start {
            if !dirty && let Some(l) = left.as_deref_mut() {
                l.start[b] = true;
            }
            dirty = false;
        }
        for (i, inst) in p.blocks[b].insts.iter().enumerate() {
            let lowered = !inside[b].contains(&i);
            match lds_use(inst) {
                LdsUse::Write => dirty = true,
                LdsUse::Read if lowered && own(b) => {
                    if !dirty && let Some(l) = left.as_deref_mut() {
                        l.reads.insert((b, i));
                    }
                    dirty = false;
                }
                LdsUse::Barrier if lowered && all[b] => dirty = false,
                _ => {}
            }
        }
        if m.exit {
            if !dirty
                && !m.exit_writes
                && let Some(l) = left.as_deref_mut()
            {
                l.exit[b] = true;
            }
            dirty = false;
        }
        dirty
    };
    // to the fixpoint: a block's entry is dirty if the exit of a block before it is
    let mut dirty_in = vec![false; n];
    loop {
        let mut changed = false;
        for b in 0..n {
            if !walk(b, dirty_in[b], None) {
                continue;
            }
            for t in succ(b) {
                if t < n && !dirty_in[t] {
                    dirty_in[t] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut left = LdsLeft {
        reads: HashSet::new(),
        start: vec![false; n],
        exit: vec![false; n],
    };
    for b in 0..n {
        walk(b, dirty_in[b], Some(&mut left));
    }
    left
}

/// The value of the lanes' numbers (0..63) in a console wave64 compute program whose thread
/// group is one console wave in a row (64 x 1 x 1: the thread id's x on entry, `v0`), where
/// `by_hash` asks for it (`by_hash::HALF_WAVE_LDS`).
fn half_lane(p: &Program, native: &crate::native::NativeProgram) -> Option<Value> {
    let StageIo::Cs(cs) = &native.io else {
        return None;
    };
    if !super::by_hash::current_lowering().halves || !native.wave64 || cs.threads != [64, 1, 1] {
        return None;
    }
    p.inputs.iter().find(|i| i.0 == Reg::V(0)).map(|i| i.1)
}

/// The compares of the lane number `lane` (0..63) with a constant that only lanes of the lower
/// half of the console wave pass (0..31), and those only lanes of the upper half pass, as the
/// atoms of their results.
fn half_atoms(p: &Program, lane: Value) -> (Vec<Atom>, Vec<Atom>) {
    let (mut lower, mut upper) = (Vec::new(), Vec::new());
    for inst in p.blocks.iter().flat_map(|b| &b.insts) {
        let Fields::Valu(v) = &inst.fields else {
            continue;
        };
        let name = inst.name();
        let Some(rest) = name
            .strip_prefix("v_cmpx_")
            .or_else(|| name.strip_prefix("v_cmp_"))
        else {
            continue;
        };
        let Some(test) = rest
            .strip_suffix("_u32")
            .or_else(|| rest.strip_suffix("_i32"))
        else {
            continue;
        };
        if v.dpp.is_some() || v.sdwa.is_some() {
            continue;
        }
        let k = |o: &Operand| match *o {
            Operand::Const(c) => crate::resource::inline(c).filter(|&k| k < 64),
            Operand::Literal(x) if x < 64 => Some(x),
            _ => None,
        };
        let is_lane = |o: &Operand| matches!(*o, Operand::Vector { reg, .. } if inst.read(Reg::V(reg)) == Some(lane));
        // (the lane's number on the left of the test)
        let (test, k) = match &v.src[..] {
            [a, b] if is_lane(b) => match (k(a), test) {
                (Some(k), "gt") => ("lt", k),
                (Some(k), "lt") => ("gt", k),
                (Some(k), "ge") => ("le", k),
                (Some(k), "le") => ("ge", k),
                (Some(k), "eq") => ("eq", k),
                _ => continue,
            },
            [a, b] if is_lane(a) => match k(b) {
                Some(k) => (test, k),
                None => continue,
            },
            _ => continue,
        };
        let low = match test {
            "lt" if k <= 32 => true,
            "le" if k <= 31 => true,
            "eq" => k <= 31,
            "gt" if k >= 31 => false,
            "ge" if k >= 32 => false,
            _ => continue,
        };
        let atoms = inst
            .writes
            .iter()
            .filter(|w| matches!(w.0, Reg::S(_)))
            .map(|w| Atom::Lane(w.1));
        if low {
            lower.extend(atoms)
        } else {
            upper.extend(atoms)
        }
    }
    (lower, upper)
}

/// Whether `b` holds only in lanes where `a` is `value`.
fn holds_only_with(
    st: &Structured,
    b: Bool,
    a: Atom,
    value: bool,
    memo: &mut HashMap<(Bool, Atom, bool), bool>,
) -> bool {
    if b == Bool::FALSE {
        return true;
    }
    if let Some(&r) = memo.get(&(b, a, value)) {
        return r;
    }
    let r = match st.bools.node(b) {
        None => false,
        // (the lanes where `a` is not `value` must have `b` false)
        Some((x, lo, hi)) if x == a => (if value { lo } else { hi }) == Bool::FALSE,
        Some((_, lo, hi)) => {
            holds_only_with(st, lo, a, value, memo) && holds_only_with(st, hi, a, value, memo)
        }
    };
    memo.insert((b, a, value), r);
    r
}

/// The compares of the thread id `id` (one dimension of the thread's place in its group, as
/// the hardware loads it) with 0, as the atoms of their results: with `true`, a lane's bit is
/// set exactly where its id is 0 (`v_cmp_eq_u32 vcc, 0, v0`); with `false`, exactly where it
/// is not (`v_cmp_ne_u32`).
fn first_thread_atoms(p: &Program, id: Value) -> Vec<(Atom, bool)> {
    let mut out = Vec::new();
    for inst in p.blocks.iter().flat_map(|b| &b.insts) {
        let Fields::Valu(v) = &inst.fields else {
            continue;
        };
        let name = inst.name();
        let Some(rest) = name
            .strip_prefix("v_cmpx_")
            .or_else(|| name.strip_prefix("v_cmp_"))
        else {
            continue;
        };
        let Some(test) = rest
            .strip_suffix("_u32")
            .or_else(|| rest.strip_suffix("_i32"))
        else {
            continue;
        };
        if v.dpp.is_some() || v.sdwa.is_some() || v.abs != 0 || v.neg != 0 {
            continue;
        }
        let zero = |o: &Operand| match *o {
            Operand::Const(c) => crate::resource::inline(c) == Some(0),
            Operand::Literal(x) => x == 0,
            _ => false,
        };
        let is_id = |o: &Operand| matches!(*o, Operand::Vector { reg, .. } if inst.read(Reg::V(reg)) == Some(id));
        let set_at_zero = match (&v.src[..], test) {
            ([a, b], "eq") if zero(a) && is_id(b) || is_id(a) && zero(b) => true,
            ([a, b], "ne") if zero(a) && is_id(b) || is_id(a) && zero(b) => false,
            _ => continue,
        };
        out.extend(
            inst.writes
                .iter()
                .filter(|w| matches!(w.0, Reg::S(_)))
                .map(|w| (Atom::Lane(w.1), set_at_zero)),
        );
    }
    out
}

/// Per IR block: it is in the region of a per-lane branch ([`lane_regions`]) that only the
/// first thread of the group can enter, and that the console's first wave runs as that one
/// lane alone. In such a region the thread is the whole wave: its first-lane reads are its
/// own values, and its LDS accesses come in the order it makes them, so the region is a host
/// branch with no exchange and no meeting inside ([`Lower::first_thread`], [`lds_meetings`]).
/// The console's other waves have no lane there and skip it, as the host's other threads do
/// (docs/notes/translation.md, "A region only the group's first thread enters").
///
/// A region counts when:
/// - every lane that enters any of its blocks has thread id 0 in each dimension of the group
///   that has more than one thread: what holds there ([`Structured::reach`]) implies the
///   result of a compare of that id with 0 ([`first_thread_atoms`]);
/// - none of its blocks holds the program's own group barrier (`s_barrier`), which the
///   group's other threads would never reach;
/// - nothing after it sees a scalar it wrote: no instruction outside it reads a scalar
///   register (EXEC, VCC and M0 included) or SCC that it wrote, and no join after it takes from
///   it another value than the one the way around it brings. On the console the region's
///   scalar code runs for the whole first wave, whose other lanes skip it here.
///
/// The entries of the regions (the console offset of each one's first block, outermost only)
/// come with it.
pub(super) fn first_thread_regions(
    p: &Program,
    st: &Structured,
    inputs: &[(Value, Input)],
    threads: [u32; 3],
) -> (Vec<bool>, Vec<usize>) {
    let n = st.exits.len().min(p.blocks.len());
    let none = (vec![false; n], Vec::new());
    let mut atoms = Vec::new();
    for c in (0..3u8).filter(|&c| threads[usize::from(c)] > 1) {
        let Some(&(id, _)) = inputs.iter().find(|(_, i)| *i == Input::ThreadIdInGroup(c)) else {
            return none;
        };
        let found = first_thread_atoms(p, id);
        if found.is_empty() {
            return none;
        }
        atoms.push(found);
    }
    if atoms.is_empty() {
        return none;
    }
    let mut memo = HashMap::new();
    let first: Vec<bool> = (0..n)
        .map(|b| {
            atoms.iter().all(|dim| {
                dim.iter()
                    .any(|&(a, value)| holds_only_with(st, st.reach[b], a, value, &mut memo))
            })
        })
        .collect();
    let Some(mut regions) = lane_regions(st) else {
        return none;
    };
    regions.sort_by_key(|(d, _)| p.blocks[*d].offset);
    let scalar = |r: Reg| matches!(r, Reg::S(_) | Reg::Scc);
    let (mut out, mut entries) = (vec![false; n], Vec::new());
    for (d, region) in regions {
        let inside = |b: usize| region.get(b).copied().unwrap_or(false);
        let blocks: Vec<usize> = (0..n).filter(|&b| inside(b)).collect();
        if blocks.is_empty()
            || !blocks.iter().all(|&b| first[b])
            || blocks
                .iter()
                .any(|&b| p.blocks[b].insts.iter().any(|i| i.name() == "s_barrier"))
        {
            continue;
        }
        let written: HashSet<Value> = blocks
            .iter()
            .flat_map(|&b| {
                let block = &p.blocks[b];
                block
                    .insts
                    .iter()
                    .flat_map(|i| i.writes.iter().copied())
                    .chain(block.phis.iter().map(|phi| (phi.reg, phi.value)))
            })
            .filter(|&(r, _)| scalar(r))
            .map(|(_, v)| v)
            .collect();
        let seen = (0..p.blocks.len()).filter(|&t| !inside(t)).any(|t| {
            let block = &p.blocks[t];
            let joined = block.phis.iter().filter(|phi| scalar(phi.reg)).any(|phi| {
                let from = |within: bool| {
                    block
                        .preds
                        .iter()
                        .zip(&phi.args)
                        .filter(move |(q, _)| inside(**q) == within)
                        .map(|(_, &a)| a)
                };
                let around: Vec<Value> = from(false).collect();
                from(true).any(|a| !around.contains(&a))
            });
            joined
                || block
                    .insts
                    .iter()
                    .any(|i| i.reads.iter().any(|r| written.contains(&r.1)))
        });
        if seen {
            continue;
        }
        if !out[d] {
            entries.push(
                blocks
                    .iter()
                    .map(|&b| p.blocks[b].offset)
                    .min()
                    .unwrap_or(0),
            );
        }
        for b in blocks {
            out[b] = true;
        }
    }
    (out, entries)
}

/// Masks held as numbers or constant lane sets in guards or lane branches: the lane tests its
/// own bit by its console lane.
fn lane_constant_masks(st: &Structured) -> bool {
    let whens = st.exits.iter().filter_map(|e| match *e {
        LaneExit::Branch { when, .. } => Some(when),
        _ => None,
    });
    let mut work: Vec<Bool> = st
        .guards
        .iter()
        .flatten()
        .flatten()
        .copied()
        .chain(whens)
        .collect();
    // Through lane-mask joins too: an edge that brings a number or a constant lane set needs
    // the lane's own bit of it.
    // shortcut: masks only selects read (`v_cndmask_b32`, carries in) are not followed; such
    // a program still stops with "a constant lane mask" or "an opaque lane mask".
    let (mut seen, mut joins) = (HashSet::new(), HashSet::new());
    while let Some(g) = work.pop() {
        if !seen.insert(g) {
            continue;
        }
        for a in st.bools.support(g) {
            match a {
                Atom::Opaque(..) | Atom::Constant(_) => return true,
                Atom::Phi(id) if joins.insert(id) => {
                    if let Some(edges) = st.phi_masks.get(&id) {
                        work.extend(edges.iter().copied());
                    }
                }
                _ => {}
            }
        }
    }
    false
}

thread_local! {
    /// See [`own_lane`].
    static OWN_LANES: std::cell::RefCell<Vec<(usize, usize)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Runs `f` with the code from C to J of each of `bodies` taken per lane ([`own_lane`]).
pub(super) fn with_own_lanes<R>(bodies: Vec<(usize, usize)>, f: impl FnOnce() -> R) -> R {
    let before = OWN_LANES.replace(bodies);
    let r = f();
    OWN_LANES.set(before);
    r
}

/// Whether the console instruction at `offset` is in a candidate body whose scalar code
/// assumes one candidate for the console's wave ([`super::sites::own_lane_bodies`]): on the
/// host each lane is at its own candidate, so there a first-lane read is the lane's own value,
/// and a scalar load's address and a descriptor it loads are the lane's own (non-uniform).
pub(super) fn own_lane(offset: usize) -> bool {
    OWN_LANES.with_borrow(|v| v.iter().any(|&(c, j)| (c..j).contains(&offset)))
}

/// The widest wave the host GPU runs (0: not known – no host-specific forms); see
/// [`set_host_max_wave`].
static HOST_MAX_WAVE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[cfg(test)]
thread_local! {
    /// For tests on this thread: the ways out to the program's end that lowerings made for
    /// loops stopped by [`LOOP_LIMIT`] ([`Lower::abort_block`]).
    pub(super) static TEST_ABORTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// For tests on this thread: [`host_uses_wave32`] as if the host's widest wave were 32
    /// lanes (`Some(true)`) or 64 (`Some(false)`), whatever [`set_host_max_wave`] said.
    pub(super) static TEST_HOST_WAVE32: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the host GPU is NVIDIA's; see [`set_host_nvidia`].
static HOST_NVIDIA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    /// For tests on this thread: whether user-data rows add the host's zero
    /// ([`user_zero_wanted`]), whatever the host and the stage.
    pub(super) static TEST_USER_ZERO: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// For tests on this thread: whether the host is NVIDIA's for [`user_zero_wanted`], whatever
    /// [`set_host_nvidia`] said (the stage still decides, as on a real host).
    pub(super) static TEST_HOST_NVIDIA: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the host GPU is NVIDIA's: its graphics stages add the host's zero to their
/// user-data rows (`super::shader::USER_ZERO` says why).
pub fn set_host_nvidia(nvidia: bool) {
    HOST_NVIDIA.store(nvidia, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the host GPU is NVIDIA's ([`set_host_nvidia`]).
pub fn host_nvidia() -> bool {
    HOST_NVIDIA.load(std::sync::atomic::Ordering::Relaxed)
}

/// The layer's own compute program that checks what the host's structure gives for a hit
/// triangle's positions ([`super::sites::structure_positions`]): one thread traces the ray
/// from `origin` along `direction` to `reach` through the structure at
/// `t<`[`super::sites::SLOT_RTAS`]`>` and stores [`STRUCTURE_CHECK_DWORDS`] dwords into `u0`
/// (both in the root views' space): the query's committed status (1: a triangle), then the
/// nine coordinates of the committed triangle as the structure holds them, as bits, in the
/// order of its indices. It reads them through `u<`[`super::sites::SLOT_STRUCTURE`]`>`, as
/// a translation does.
pub fn structure_check(origin: [f32; 3], direction: [f32; 3], reach: f32) -> Vec<u8> {
    rayquery::structure_check(origin, direction, reach)
}

/// The dwords [`structure_check`] stores.
pub const STRUCTURE_CHECK_DWORDS: usize = rayquery::STRUCTURE_CHECK_DWORDS;

/// Whether a program of `stage` adds the host's zero to its user-data rows: on NVIDIA, in the
/// stages of a graphics pipeline (`super::shader::USER_ZERO`); compute programs and other
/// GPUs read their rows as before.
fn user_zero_wanted(stage: HwStage) -> bool {
    #[cfg(test)]
    if let Some(wanted) = TEST_USER_ZERO.get() {
        return wanted;
    }
    #[cfg(test)]
    if let Some(nvidia) = TEST_HOST_NVIDIA.get() {
        return user_zero_for(nvidia, stage);
    }
    user_zero_for(host_nvidia(), stage)
}

/// [`user_zero_wanted`] on a host that is NVIDIA's (`nvidia`) or not.
fn user_zero_for(nvidia: bool, stage: HwStage) -> bool {
    nvidia && stage != HwStage::Cs
}

/// The host GPU's `WaveLaneCountMax`: 32 lets console wave64 compute programs whose cross-lane
/// code stays inside 32-lane halves run in waves of 32 instead of being refused.
pub fn set_host_max_wave(lanes: u32) {
    HOST_MAX_WAVE.store(lanes, std::sync::atomic::Ordering::Relaxed);
}

/// The host GPU's `WaveLaneCountMax` (`0` when unknown): what a finished module's wave
/// operations run on, whatever form the lowering gave the program (`bitcode::opt`).
pub fn host_max_wave() -> u32 {
    #[cfg(test)]
    if let Some(wave32) = TEST_HOST_WAVE32.get() {
        return if wave32 { 32 } else { 64 };
    }
    HOST_MAX_WAVE.load(std::sync::atomic::Ordering::Relaxed)
}

thread_local! {
    /// See [`take_needs`].
    static NEEDS: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    /// See [`with_console_branches`].
    static CONSOLE_BRANCHES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// See [`with_local_waves`].
    static LOCAL_WAVES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// See [`with_idle_lds_reads`].
    static IDLE_LDS_READS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// See [`with_local_waves_any`].
    static LOCAL_ANY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// See [`with_made`].
    static MADE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with console wave64 programs on 32-lane hosts lowered with their first-lane
/// reads of values made of scalars alone given as what the scalars make ([`super::made`]):
/// no wave operation and no exchange between the two host waves for those. Exact; asked for
/// per program (`super::by_hash`), so that every other program's translation stays as it is.
pub(super) fn with_made<R>(f: impl FnOnce() -> R) -> R {
    let was = MADE.replace(true);
    let r = f();
    MADE.set(was);
    r
}

/// Whether [`with_made`] holds on this thread.
pub(super) fn made_on() -> bool {
    MADE.get()
}

/// Runs `f` with the lowering of a program taken as the console runs it
/// ([`super::by_hash::Rule::ConsoleBranches`]): a console wave as two host waves that exchange,
/// with the rules that keep the exchanges (two group barriers each) to the values that do
/// depend on the other half. Those rules are only on here, so every other program is lowered
/// as before.
pub(super) fn with_console_branches<R>(f: impl FnOnce() -> R) -> R {
    let was = CONSOLE_BRANCHES.replace(true);
    let r = f();
    CONSOLE_BRANCHES.set(was);
    r
}

/// As [`with_local_waves`], with every other use of a lane mask as a number
/// and every lane read and write taken per host wave too: the program runs
/// as it would on a console of 32-lane waves, lanes numbered 0..31 or
/// 32..63 by half. Right for code that only relies on what HLSL's wave
/// operations promise; a program that takes one wave to be its whole
/// thread group gets per-half results. The last resort for programs that
/// do not translate otherwise.
pub(super) fn with_local_waves_any<R>(f: impl FnOnce() -> R) -> R {
    let was = LOCAL_ANY.replace(true);
    let r = with_local_waves(f);
    LOCAL_ANY.set(was);
    r
}

/// Runs `f` with (`on`) the LDS reads of lanes outside EXEC kept inside the group's memory:
/// such a lane reads dword 0, where it otherwise reads at whatever its address register
/// holds (the result is dropped either way; `Lower::ds`). For the programs
/// [`super::by_hash::idle_lds_reads`] names, so that every other program is lowered as
/// before.
pub(super) fn with_idle_lds_reads<R>(on: bool, f: impl FnOnce() -> R) -> R {
    let was = IDLE_LDS_READS.replace(on);
    let r = f();
    IDLE_LDS_READS.set(was);
    r
}

/// Runs `f` with console wave64 programs on 32-lane hosts lowered with each
/// host wave as a wave of its own ("local"): no exchange between the two
/// halves of a console wave, so no barriers and no need for every lane to
/// reach the code. What HLSL's wave operations promise holds for any
/// division of the threads into waves, and the idiom the title's compute
/// programs use them for does not care which wave a thread is in: count or
/// sum over the wave, the first lane reserves that many slots with an atomic
/// add, every lane takes the base (`WaveReadLaneFirst`) plus its prefix.
/// Each lane still gets a slot of its own; only the order differs.
/// Only that idiom's operations are lowered this way: a lane mask read as
/// a number by anything but a bit count, a first-set-bit or `v_mbcnt`, and
/// lane reads and writes outside whole-wave sections, stop the translation.
/// shortcut: where a count or sum goes is not checked. A program that uses
/// a wave-wide result as data for the whole console wave (a tile's maximum,
/// say, with one wave per thread group) gets its half's result. It is used
/// only for programs that do not translate otherwise.
pub(super) fn with_local_waves<R>(f: impl FnOnce() -> R) -> R {
    let was = LOCAL_WAVES.replace(true);
    let r = f();
    LOCAL_WAVES.set(was);
    r
}

/// The refusal of a descriptor load that no instruction uses.
pub(super) const ONLY_DATA: &str = "a descriptor read only as data";

thread_local! {
    /// See [`with_measured_descriptors`].
    static MEASURED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with eight-dword descriptor loads no instruction uses taken for 2D images
/// whose size the program reads (Trexies c62ce6f6, 5b18c7ed: the title's
/// PS_PuddleDetect programs). Only for programs refused otherwise: a refused load is
/// harmless where nothing needs its dwords, and those programs must keep translating as
/// they did.
pub(super) fn with_measured_descriptors<R>(f: impl FnOnce() -> R) -> R {
    let was = MEASURED.replace(true);
    let r = f();
    MEASURED.set(was);
    r
}

thread_local! {
    /// See [`with_lane_pairs`].
    static LANE_PAIRS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// See [`with_quad_mask`].
    static QUAD_MASK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// See [`without_promotion`].
    static UNPROMOTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` with no table view or image promoted ([`promoted`]): the stage
/// reads them all through its lists, with the user data and root views it
/// had before there were promoted bindings. For a program whose code is a
/// replacement made against that interface (`tempo-gpu` `shader_replace`),
/// which reads its user data at the dwords it was made with.
pub(super) fn without_promotion<R>(f: impl FnOnce() -> R) -> R {
    let was = UNPROMOTED.replace(true);
    let r = f();
    UNPROMOTED.set(was);
    r
}

/// Runs `f` with pixel programs lowered as their quad mask variant
/// ([`super::translate_quad_masked`]): the program begins by killing the pixel
/// whose bit of the [`super::shader::USER_QUAD_MASK`] dword is clear, reads
/// `SV_Position` for it (declared if the program does not), and is not
/// depth-tested before it runs (a killed pixel must not write depth or
/// stencil). Every other translation is as before.
pub(super) fn with_quad_mask<R>(f: impl FnOnce() -> R) -> R {
    let was = QUAD_MASK.replace(true);
    let r = f();
    QUAD_MASK.set(was);
    r
}

/// Runs `f` with console wave64 compute programs lowered as for a host of 64-lane waves and
/// then rewritten so that every host thread carries console lanes `n` and `n + 32`
/// ([`super::shader::Shader::pair_lanes`]): a host wave of 32 then is a whole console wave.
/// For the program as the console runs it (every branch on a lane mask taken by the wave,
/// [`crate::structure::structure_wide`]); other programs are refused by the rewrite.
pub(super) fn with_lane_pairs<R>(f: impl FnOnce() -> R) -> R {
    let was = LANE_PAIRS.replace(true);
    let r = f();
    LANE_PAIRS.set(was);
    r
}

/// Whether an instruction of this name samples with implicit derivatives, which the console
/// takes from the lanes of a quad (in a compute program: [`Lower::quad_lanes`]).
fn implicit_derivatives(name: &str) -> bool {
    matches!(
        name,
        "image_sample"
            | "image_sample_o"
            | "image_sample_cl"
            | "image_sample_b"
            | "image_sample_b_cl"
    )
}

/// Whether a `ds_swizzle_b32` of this offset reads within each quad: its 2-bit selectors, or
/// and/or/xor masks that keep a lane's quad bits (2..4) and change only the two below.
fn quad_swizzle(offset: u32) -> bool {
    offset & 0x8000 != 0 || offset & 0x1C == 0x1C && offset & 0x380 == 0 && offset >> 10 & 0x1F < 4
}

/// The instructions of `p` (a program of `stage`) that read other lanes as the console's
/// lanes, by kind: a pixel program's reads within its quads (`ds_swizzle` and DPP quad
/// permutations: [`Lower::quad_read`]); a compute program's samples with implicit derivatives
/// ([`Lower::quad_lanes`]); its `ds_bpermute_b32` in a wave of 64 (each half on its own).
pub(super) fn lane_reads(p: &Program, stage: HwStage, wave64: bool) -> [usize; 3] {
    let mut n = [0; 3];
    for inst in p.blocks.iter().flat_map(|b| &b.insts) {
        let name = inst.name();
        match (stage, &inst.fields) {
            (
                HwStage::Ps,
                Fields::Ds {
                    offset0, offset1, ..
                },
            ) if name == "ds_swizzle_b32" => {
                n[0] += usize::from(quad_swizzle(u32::from(*offset0) | u32::from(*offset1) << 8));
            }
            (HwStage::Ps, Fields::Valu(v)) => {
                n[0] += usize::from(matches!(v.dpp, Some(Dpp::Row { ctrl: 0..=0xFF, .. })));
            }
            (HwStage::Cs, _) if implicit_derivatives(name) => n[1] += 1,
            (HwStage::Cs, _) if wave64 && name == "ds_bpermute_b32" => n[2] += 1,
            _ => {}
        }
    }
    n
}

/// Whether lowering uses the forms for an adapter limited to 32 lanes.
pub fn host_uses_wave32() -> bool {
    // (lane pairs: lowered for waves of 64, which the pairing then makes of the host's)
    if LANE_PAIRS.get() {
        return false;
    }
    #[cfg(test)]
    if let Some(wave32) = TEST_HOST_WAVE32.get() {
        return wave32;
    }
    HOST_MAX_WAVE.load(std::sync::atomic::Ordering::Relaxed) == 32
}

pub(super) fn reads_mask_as_data(st: &Structured, i: &Inst) -> bool {
    let is_mask = |v: Value| st.masks.contains_key(&v) || st.highs.contains_key(&v);
    let ops: Vec<&Operand> = match &i.fields {
        // A mask operation (its result a mask) is no data use.
        Fields::Sop { .. }
            if i.writes
                .iter()
                .any(|&(r, w)| matches!(r, Reg::S(_)) && is_mask(w)) =>
        {
            return false;
        }
        Fields::Sop { src, .. } => src.iter().collect(),
        Fields::Valu(v)
            if !matches!(i.name(), "v_cndmask_b32") && !i.name().contains("_co_ci_") =>
        {
            v.src.iter().collect()
        }
        _ => return false,
    };
    ops.into_iter().any(|op| match *op {
        Operand::Scalar { code, .. } if code != NULL => i.read(Reg::S(code)).is_some_and(is_mask),
        _ => false,
    })
}

/// The parameters packing 16-bit rows two per dword and where each lays
/// its elements out: (first row, [(dword, register, column, columns)]).
///
/// The console gives every 16-bit element whole dwords. A parameter leads
/// with the first element of its first row, then the first element of its
/// second row. An element that shares a register behind another one (the
/// signature packs a short element into the free columns of an earlier
/// register) is NOT in that row's halves: it follows in the first
/// parameter, in row order, that has whole dwords left.
/// The title's packed pedestrian shaders show both cases: TEXCOORD7 (register 1,
/// columns 2-3, behind the two columns of TEXCOORD0) is exported in dword 3
/// of parameter 0, after TEXCOORD1's two dwords; TEXCOORD6 (register 4,
/// column 3, behind the three columns of TEXCOORD4) in dword 3 of
/// parameter 3, after TEXCOORD5 and TEXCOORD7, while the high half of
/// TEXCOORD4's second dword stays zero.
type PackedLayout = Vec<(u8, Vec<(u8, u8, u8, u8)>)>;

fn packed_layout(elements: &[SigElement], packs: &[(u8, Option<u8>)]) -> PackedLayout {
    let of_row = |r: u8| {
        let mut of: Vec<&SigElement> = elements
            .iter()
            .filter(|e| e.row == Some(u32::from(r)))
            .collect();
        of.sort_by_key(|e| e.col);
        of
    };
    let mut packs = packs.to_vec();
    packs.sort_unstable();
    packs.dedup_by_key(|p| p.0);
    // Per parameter: its first row, the dwords used, the elements.
    let mut layout: Vec<(u8, u8, Vec<(u8, u8, u8, u8)>)> = Vec::new();
    let mut behind = Vec::new();
    for &(a, b) in &packs {
        let mut placed = Vec::new();
        let mut at = 0u8;
        if !of_row(a).is_empty() {
            for r in [Some(a), b].into_iter().flatten() {
                let of = of_row(r);
                let Some((lead, more)) = of.split_first() else {
                    continue;
                };
                placed.push((at, r, lead.col, lead.cols));
                at += lead.cols.div_ceil(2);
                behind.extend(more.iter().map(|e| (r, e.col, e.cols)));
            }
        }
        layout.push((a, at, placed));
    }
    behind.sort_unstable();
    for (r, col, cols) in behind {
        let need = cols.div_ceil(2);
        if let Some(p) = layout.iter_mut().find(|p| p.1 + need <= 4) {
            p.2.push((p.1, r, col, cols));
            p.1 += need;
        }
    }
    layout.into_iter().map(|(a, _, of)| (a, of)).collect()
}

/// Where half `h` (dword h / 2, the high half when odd) of the parameter
/// whose first 16-bit row is `a` comes from: a register and column of
/// `elements`, none for padding ([`packed_layout`]; `packs` lists every
/// parameter packing two 16-bit rows per dword).
fn packed_half(
    elements: &[SigElement],
    packs: &[(u8, Option<u8>)],
    a: u8,
    h: u8,
) -> Option<(u8, u8)> {
    let layout = packed_layout(elements, packs);
    let (_, of) = layout.iter().find(|p| p.0 == a)?;
    of.iter().find_map(|&(dword, row, col, cols)| {
        let k = h.checked_sub(2 * dword)?;
        (k < cols).then_some((row, col + k))
    })
}

/// The pixel inputs packing two 16-bit rows per dword, as (first row,
/// second row) ([`packed_layout`]).
fn input_packs(io: &StageIo, inputs: &[SigElement]) -> Vec<(u8, Option<u8>)> {
    let StageIo::Ps {
        inputs: entries, ..
    } = io
    else {
        return Vec::new();
    };
    let partners = half_input_partners(io, inputs);
    entries
        .iter()
        .filter(|i| i.fp16 && i.pack2)
        .map(|i| {
            let b = if i.row2 != i.row {
                Some(i.row2)
            } else {
                partners.get(&i.row).copied()
            };
            (i.row, b)
        })
        .collect()
}

/// Vertex or mesh outputs of 16-bit values (see [`Lower::half_outputs`]):
/// a packed row's partner is the next 16-bit row of the signature that no
/// output entry names, taken in row order.
fn half_outputs(io: &StageIo, outputs: &[SigElement]) -> HashMap<u8, (bool, Option<u8>)> {
    let entries = match io {
        StageIo::Vs { outputs, .. } => outputs,
        StageIo::Ms(ms) => &ms.outputs,
        _ => return HashMap::new(),
    };
    let per_vertex = || entries.iter().filter(|o| o.param & 0x80 == 0);
    let mut free: Vec<u8> = outputs
        .iter()
        .filter(|e| e.half && e.kind == 0)
        .filter_map(|e| u8::try_from(e.row?).ok())
        .filter(|&r| !per_vertex().any(|o| o.row == r))
        .collect();
    free.sort_unstable();
    free.dedup();
    let mut halves: Vec<_> = per_vertex().filter(|o| o.fp16).collect();
    halves.sort_by_key(|o| o.row);
    halves
        .into_iter()
        .map(|o| {
            let b = o
                .pack2
                .then(|| free.iter().position(|&r| r > o.row))
                .flatten();
            (o.row, (o.pack2, b.map(|i| free.remove(i))))
        })
        .collect()
}

/// Pixel inputs packing two 16-bit rows per dword whose second row the
/// metadata leaves out (`row2` = `row`): as for outputs
/// ([`half_outputs`]), the next 16-bit row of the signature that no input
/// entry names, taken in row order (rows the metadata does give are taken
/// first).
fn half_input_partners(io: &StageIo, inputs: &[SigElement]) -> HashMap<u8, u8> {
    let StageIo::Ps {
        inputs: entries, ..
    } = io
    else {
        return HashMap::new();
    };
    let packed = || entries.iter().filter(|i| i.fp16 && i.pack2);
    let mut free: Vec<u8> = inputs
        .iter()
        .filter(|e| e.half && e.kind == 0)
        .filter_map(|e| u8::try_from(e.row?).ok())
        .filter(|&r| !entries.iter().any(|i| i.row == r))
        .filter(|&r| !packed().any(|i| i.row2 != i.row && i.row2 == r))
        .collect();
    free.sort_unstable();
    free.dedup();
    let mut missing: Vec<_> = packed().filter(|i| i.row2 == i.row).collect();
    missing.sort_by_key(|i| i.row);
    let mut partners = HashMap::new();
    for i in missing {
        if let Some(k) = free.iter().position(|&r| r > i.row) {
            partners.insert(i.row, free.remove(k));
        }
    }
    partners
}

fn unsupported(offset: usize, what: Why) -> Stop {
    Stop::Fail(ShaderError::Unsupported { offset, what })
}

/// Whether the console runs a pixel program's depth and stencil tests
/// before the program (`DB_SHADER_CONTROL` bit 12, DEPTH_BEFORE_SHADER:
/// what HLSL's `[earlydepthstencil]` sets), and the host can be told the
/// same (ShaderFlags ForceEarlyDepthStencil): not for a program that
/// exports depth, a stencil value or a coverage mask (bits 0 to 2 and 8,
/// or such an output), which the host cannot test before it has run.
/// Without it the host tests after the program, and what the program
/// stores through unordered views is stored for pixels the test rejects.
pub(super) fn early_depth(io: &StageIo, outputs: &[SigElement]) -> bool {
    const DEPTH_BEFORE_SHADER: u32 = 1 << 12;
    // Z_EXPORT_ENABLE, STENCIL_TEST_VAL_EXPORT_ENABLE,
    // STENCIL_OP_VAL_EXPORT_ENABLE, MASK_EXPORT_ENABLE.
    const EXPORTS: u32 = 0b111 | 1 << 8;
    let StageIo::Ps {
        db_shader_control, ..
    } = io
    else {
        return false;
    };
    // Coverage, depth, depth less-equal, depth greater-equal, stencil ref.
    db_shader_control & DEPTH_BEFORE_SHADER != 0
        && db_shader_control & EXPORTS == 0
        && !outputs
            .iter()
            .any(|o| matches!(o.kind, 14 | 17 | 18 | 19 | 20))
}

impl<'a> Lower<'a> {
    fn new(
        x: &'a Parts<'a>,
        bad: &'a HashMap<Value, Why>,
        ask: &'a HashSet<usize>,
        together: &'a HashSet<usize>,
        wavewise: &'a HashSet<usize>,
    ) -> Self {
        let p = x.p;
        let mut phi_at = HashMap::new();
        for (b, block) in p.blocks.iter().enumerate() {
            for (i, phi) in block.phis.iter().enumerate() {
                phi_at.insert(phi.value, (b, i));
            }
        }
        let mut s = Shader::new(x.native.stage == HwStage::Ps);
        s.inputs = x.inputs.clone();
        s.outputs = x.outputs.clone();
        let quad_mask = s.pixel && QUAD_MASK.get();
        if quad_mask && !s.inputs.iter().any(|e| e.kind == 3) {
            // (in a row of its own after the program's)
            let row = s
                .inputs
                .iter()
                .filter_map(|e| e.row)
                .map(|r| r + 1)
                .max()
                .unwrap_or(0);
            s.inputs.push(SigElement {
                name: "SV_Position".into(),
                index: 0,
                kind: 3,
                comp: 9,
                interp: 4,
                row: Some(row),
                col: 0,
                cols: 4,
                usage: 0,
                half: false,
            });
        }
        if !quad_mask && early_depth(&x.native.io, &x.outputs) {
            s.flags |= flags::EARLY_DEPTH;
        }
        s.ordered_views = super::by_hash::current_lowering().ordered_views;
        let insts = || p.blocks.iter().flat_map(|b| &b.insts);
        let writes_uavs = insts().any(|i| {
            matches!(i.fields, Fields::Image { .. } | Fields::Buffer { .. })
                && (i.name().contains("store") || i.name().contains("atomic"))
        });
        let mut console_lanes = false;
        // LDS accesses get a group barrier each (a console wave split in two host waves)
        let mut split_lds = false;
        // with `split_lds`, LDS accesses in lane branches: the blocks every lane runs, and
        // where the host waves meet around those branches (`lds_meetings`)
        let mut lds_meet: Option<(Vec<bool>, Vec<Meetings>)> = None;
        // with `split_lds`, the meetings left out (`lds_left_out`)
        let mut lds_left = LdsLeft::default();
        // a console wave64 program in two host waves of 32 (`exchange`)
        let mut exchange: Option<(u32, bool, Vec<bool>)> = None;
        // a console wave64 program in host waves of 32: the LDS dword of `wave_base`'s counter
        let mut halves: Option<u32> = None;
        // by hash: the blocks every lane runs are those the whole console wave reaches together
        let mut alike: Option<super::alike::Alike> = None;
        let mut batch_slots: Option<(u32, u32)> = None;
        let mut gone_slot: Option<u32> = None;
        let mut lds_held = None;
        // a console wave64 program in host waves of 32: the regions only the group's first
        // thread runs (`first_thread_regions`)
        let mut first_thread = (Vec::new(), Vec::new());
        if let StageIo::Cs(cs) = x.native.io {
            s.threads = Some(cs.threads);
            let joined = super::joined::asked();
            if joined {
                s.join();
            }
            s.lds_dwords = cs.lds_bytes() / 4;
            // by hash: the LDS the program's own arrays take, short of what the console allocates
            let own_barriers = super::by_hash::current_lowering().own_barriers;
            if let Some(own) = own_barriers {
                s.lds_dwords = s.lds_dwords.min(own);
            }
            let program_dwords = s.lds_dwords;
            // each host wave on its own, with no barrier but the console's ([`super::by_hash::OWN_BARRIERS`])
            let own_barriers = own_barriers.is_some() && LOCAL_WAVES.get();
            // Code reading other lanes needs the console's wave size and
            // lane order; so do lane masks read as numbers, and LDS shared
            // within one wave, where the console compiler leaves out barriers.
            console_lanes = insts().any(|i| {
                let n = i.name();
                implicit_derivatives(n)
                    || n.starts_with("ds_swizzle")
                    || n.contains("permute")
                    // (from Clancy e565a71, `crates/clancy-shader/src/emit/lower.rs`) reads
                    // other lanes within a 32-lane half: the console's wave and lane order
                    || n.starts_with("v_permlane")
                    || n.starts_with("v_mbcnt")
                    || matches!(n, "v_readlane_b32" | "v_writelane_b32")
                    || matches!(&i.fields, Fields::Valu(v) if v.dpp.is_some())
                    || reads_mask_as_data(x.st, i)
            }) || lane_constant_masks(x.st)
                // (a branch the wave takes together asks the wave)
                || !x.st.wide.is_empty();
            let mut wave = if x.native.wave64 { 64 } else { 32 };
            let group = cs.threads.iter().product::<u32>();
            let one_wave = group <= wave;
            // A host whose waves are at most 32 lanes (NVIDIA) refuses `WaveSize(64)`. A console
            // wave64 program whose cross-lane code stays inside 32-lane halves – DPP rows,
            // `ds_swizzle`, `v_permlane16` / `v_permlanex16`, which the ISA confines there – runs
            // exactly in waves of 32: the thread relabelling makes each host wave one half of a
            // console wave (lanes 32k..32k+31); so does `ds_bpermute`, which permutes within
            // each half of a wave of 64. Not when it crosses halves (`v_mbcnt`,
            // `v_readlane`, `v_writelane`, `ds_permute`, masks as numbers or lane-constant
            // masks), nor when LDS may be shared within the console wave without barriers (a
            // group over 32 threads with LDS): those still need 64-lane waves.
            if wave == 64 && host_uses_wave32() && (console_lanes || one_wave && s.lds_dwords > 0) {
                let crosses = insts().any(|i| {
                    let n = i.name();
                    n.starts_with("v_mbcnt")
                        || matches!(n, "v_readlane_b32" | "v_writelane_b32")
                        || n.starts_with("ds_permute")
                        || reads_mask_as_data(x.st, i)
                }) || lane_constant_masks(x.st)
                    || !x.st.wide.is_empty();
                if !crosses && (s.lds_dwords == 0 || group <= 32) {
                    wave = 32;
                } else {
                    // (Groups of several console waves too: each console wave is two host
                    // waves, which exchange through their own pair of dwords.)
                    // LDS the console shares within its one wave without barriers: split into
                    // two waves of 32, a group barrier before every LDS access keeps their order
                    // – where every thread of the group gets there (no lane branch around it,
                    // no guard), else a barrier would hang the group
                    let lds = |i: &Inst| {
                        matches!(i.fields, Fields::Ds { .. })
                            && !(i.name().starts_with("ds_swizzle") || i.name().contains("permute"))
                    };
                    if super::by_hash::current_lowering().alike {
                        alike = super::alike::find(p, x.st, &x.res.waterfall.reads);
                    }
                    let every = match &alike {
                        Some(a) => Some(a.all.clone()),
                        None => all_lane_blocks(x.st),
                    };
                    if let Some(all) = every {
                        first_thread = first_thread_regions(p, x.st, &x.io.inputs, cs.threads);
                        let within = |blocks: &[bool]| {
                            p.blocks.iter().enumerate().all(|(b, blk)| {
                                blk.insts.iter().all(|inst| {
                                    !lds(inst) || blocks.get(b).copied().unwrap_or(false)
                                })
                            })
                        };
                        let split = s.lds_dwords > 0 && group > 32;
                        let mut lds_ok = !split || within(&all);
                        // A barrier is passed by every thread of the group, each time: not so
                        // in the test of a loop each lane leaves on its own, which the lanes
                        // pass a different number of times ([`own_loop_tests`]) – a thread
                        // that left early would wait at the barrier behind the loop while the
                        // others wait at this one, and from there on the group's barriers are
                        // no longer the same ones for all (CS_SortRayTiles, a1bf269d5b19f025:
                        // its four loops over a thread's share of the tile list, `ds_add_u32`
                        // and `ds_add_rtn_u32` in them; on an RTX 5090 tiles drop out of the
                        // list whenever the host waves of the group go around a different
                        // number of times). For the accesses' barriers such a block counts
                        // with those only some lanes run: the waves meet before the loop and
                        // behind it ([`lds_meetings`]), as the console has no barrier in the
                        // loop either. Where that cannot keep the order (a read and a write
                        // in the loop) the accesses keep their barriers as before.
                        let tests = own_loop_tests(x.st).unwrap_or_default();
                        let once: Vec<bool> = all
                            .iter()
                            .enumerate()
                            .map(|(b, &a)| a && !tests.get(b).copied().unwrap_or(false))
                            .collect();
                        if split && !own_barriers && !within(&once) {
                            let lane = half_lane(p, x.native);
                            let first = &first_thread.0;
                            if let Some(meet) = lds_meetings(p, x.st, &once, lane, first) {
                                lds_meet = Some((once, meet));
                                lds_ok = true;
                            } else if !lds_ok
                                && let Some(meet) = lds_meetings(p, x.st, &all, lane, first)
                            {
                                lds_meet = Some((all.clone(), meet));
                                lds_ok = true;
                            }
                        }
                        if !lds_ok && !own_barriers {
                            // (the blocks whose LDS accesses not every lane runs: with the
                            // branches around them taken wave-wide they get their barriers)
                            for (b, blk) in p.blocks.iter().enumerate() {
                                if !all.get(b).copied().unwrap_or(false)
                                    && blk.insts.iter().any(lds)
                                {
                                    need(b);
                                }
                            }
                        }
                        if lds_ok || own_barriers {
                            wave = 32;
                            split_lds = s.lds_dwords > 0 && group > 32 && !own_barriers;
                            if split_lds {
                                // (over the blocks the accesses' meetings were placed by: with
                                // `lds_meet`, its own, which leave out the tests of loops each
                                // lane leaves on its own)
                                let (blocks, meet) = match &lds_meet {
                                    Some((blocks, meet)) => (&blocks[..], Some(&meet[..])),
                                    None => (&all[..], None),
                                };
                                lds_left = lds_left_out(p, x.st, blocks, meet);
                            }
                            if crosses {
                                // lanes 32..63 are the other host wave: masks, lane reads and lane
                                // numbers go through two exchange dwords past the program's LDS
                                // (none for host waves on their own, which exchange nothing)
                                exchange = Some((s.lds_dwords, group <= 32, all));
                                if !own_barriers {
                                    s.lds_dwords += 2 * group.div_ceil(64);
                                }
                                // by hash: a dword for each lane read of the block that has
                                // the most, per console wave
                                if super::by_hash::current_lowering().batch && group > 32 {
                                    let most = p
                                        .blocks
                                        .iter()
                                        .map(|blk| {
                                            blk.insts
                                                .iter()
                                                .filter(|i| i.name() == "v_readlane_b32")
                                                .count()
                                        })
                                        .max()
                                        .unwrap_or(0)
                                        as u32;
                                    if most > 1 {
                                        batch_slots = Some((s.lds_dwords, most));
                                        s.lds_dwords += most * group.div_ceil(64);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if wave == 32 && x.native.wave64 {
                // console threads go to host waves in the order the waves take them (`wave_base`)
                halves = Some(s.lds_dwords);
                s.lds_dwords += 1;
            }
            // a stripped form: one dword per host wave of a group, for the waves to say
            // together whether a lane is left at a branch the form left out (`gone`)
            if group > 32 && crate::ir::gone_on() && !crate::ir::left(p).is_empty() {
                gone_slot = Some(s.lds_dwords);
                s.lds_dwords += group.div_ceil(32);
            }
            // the dword a write outside the program's LDS goes to, past the translation's own
            // (not where a by-hash form gives the program's arrays less than the console
            // allocates: the dwords between are the translation's)
            if program_dwords > 0 && program_dwords == cs.lds_bytes() / 4 {
                let bytes = program_dwords * 4;
                let held = super::held::group_made_lds(p, x.st, &x.io.inputs, cs.threads, bytes);
                if !held.is_empty() {
                    lds_held = Some((held, program_dwords, s.lds_dwords));
                    s.lds_dwords += 1;
                }
            }
            // (a joined group's console groups of one wave are each a host wave)
            let waves_apart = joined && super::joined::is_one_wave(x.native.wave64, group);
            if console_lanes || one_wave && s.lds_dwords > 0 || waves_apart {
                s.wave_size = Some(wave);
            }
            s.join_lds();
        }
        let mut no_barrier = HashSet::new();
        if let StageIo::Ms(ms) = &x.native.io {
            s.prims = x.prims.clone();
            s.threads = Some([ms.threads, 1, 1]);
            s.lds_dwords = ms.lds_bytes.div_ceil(4);
            s.mesh = Some(super::shader::Mesh {
                max_vertices: ms.max_vertices,
                max_primitives: ms.max_primitives,
                topology: ms.topology,
            });
            // Barriers order the lanes' LDS accesses; the console's
            // allocation request needs them too, but the host does not. One
            // lane sends that request, and what it dominates (the path for
            // counts out of range) runs in that lane alone, so its barrier
            // would hang the host.
            let order = crate::ir::reverse_postorder(&p.blocks);
            let mut index = vec![usize::MAX; p.blocks.len()];
            for (n, &b) in order.iter().enumerate() {
                index[b] = n;
            }
            let idom = crate::ir::idoms(&p.blocks, &order, &index);
            let alloc: Vec<usize> = (0..p.blocks.len())
                .filter(|&b| {
                    p.blocks[b].insts.iter().any(|i| {
                        i.name() == "s_sendmsg"
                            && matches!(i.fields, Fields::Sopp { imm } if imm & 0xF == GS_ALLOC_REQ)
                    })
                })
                .collect();
            for &b in &order {
                let mut d = b;
                let dominated = loop {
                    if alloc.contains(&d) {
                        break true;
                    }
                    if idom[d] == d || idom[d] == usize::MAX {
                        break false;
                    }
                    d = idom[d];
                };
                if ms.lds_bytes == 0 || dominated {
                    no_barrier.insert(b);
                }
            }
        }
        let own_bits: super::own_bits::OwnBits = match &exchange {
            Some((_, false, _)) if !LOCAL_WAVES.get() => super::own_bits::find(p, x.st),
            _ => Default::default(),
        };
        let made_of = match &exchange {
            Some((_, false, all)) if CONSOLE_BRANCHES.get() && !LOCAL_WAVES.get() => {
                let mut per_lane = x.res.waterfall.reads.clone();
                per_lane.extend(own_bits.totals.iter().chain(&own_bits.alike).copied());
                scalar_made(p, x.st, all, &per_lane)
            }
            _ => Made::default(),
        };
        // a console wave in two host waves that exchange: the first-lane reads that need no
        // exchange ([`with_made`])
        let scalars = match &exchange {
            Some((_, false, all)) if !LOCAL_WAVES.get() && MADE.get() => {
                super::made::find(p, x.st, all)
            }
            _ => Default::default(),
        };
        Lower {
            s,
            x,
            bad,
            lane_fail: HashMap::new(),
            vals: HashMap::new(),
            floats: HashMap::new(),
            block: vec![None; p.blocks.len()],
            cur: 0,
            bools: HashMap::new(),
            reordered: Reordered::new(&x.st.bools),
            lane_bits: HashMap::new(),
            phi_at,
            readers: Readers::of(p, x.res),
            mask_phis: HashMap::new(),
            pending_masks: Vec::new(),
            data_phis: Vec::new(),
            read_phis: HashSet::new(),
            stale: HashSet::new(),
            params: x.res.params.iter().map(|&(v, p, d)| (v, (p, d))).collect(),
            user_data: None,
            user_reads: BTreeMap::new(),
            half_views: Default::default(),
            half_accesses: 0,
            constant_reads: BTreeMap::new(),
            slot_entries: Default::default(),
            halves_only: Default::default(),
            promote_allow: 0,
            promote_early: false,
            promoted: BTreeMap::new(),
            promoted_shifts: HashMap::new(),
            promoted_images: BTreeMap::new(),
            promoted_uavs: BTreeMap::new(),
            samplers: Vec::new(),
            descriptors: x
                .res
                .descriptors
                .iter()
                .map(|d| ((d.site, d.role == Role::Sampler), &d.source))
                .collect(),
            scalar: x.res.scalar.iter().copied().collect(),
            exports: x.io.exports.iter().map(|e| (e.site, e)).collect(),
            color_outputs: color_outputs(&x.native.io, &x.outputs, &x.io.exports),
            interps: {
                let mut m: HashMap<Site, &Interp> =
                    x.io.interps.iter().map(|(s, i)| (*s, i)).collect();
                // A first half whose result is also read as data (an f16 second half keeps
                // the other half of its dst, PS_DeferredTextured): evaluated as the pair it
                // starts. Approximate for those other bits (P0 + i P10 on the console); a
                // first half only the second half reads is gone before lowering.
                for (_, i) in &x.io.interps {
                    if let Interp::Interpolated { first, .. } = i {
                        for s in first {
                            m.entry(*s).or_insert(i);
                        }
                    }
                }
                m
            },
            handles: HashMap::new(),
            strides: HashMap::new(),
            shifts: HashMap::new(),
            whole_blocks: all_lane_blocks(x.st),
            constants: HashMap::new(),
            edges: HashMap::new(),
            exported: vec![false; p.blocks.len()],
            rpo: vec![usize::MAX; p.blocks.len()],
            tail: vec![None; p.blocks.len()],
            writes_uavs,
            uav_fences: levers::uav_fences(p, writes_uavs, &no_barrier),
            src0: None,
            console_lanes,
            split_lds,
            lds_meet,
            lds_left,
            lds_counts: [0; 2],
            #[cfg(test)]
            lds_fences: 0,
            lds_held,
            per_host_wave: Vec::new(),
            limited: Vec::new(),
            local: exchange.is_some() && LOCAL_WAVES.get(),
            local_ok: false,
            local_any: LOCAL_ANY.get(),
            uniform: match &exchange {
                Some((_, false, all)) if !LOCAL_WAVES.get() => lane_uniform(p, x.st, all),
                _ => HashSet::new(),
            },
            alike: if exchange.as_ref().is_some_and(|e| !e.1) && !LOCAL_WAVES.get() {
                alike
            } else {
                None
            },
            batch_slots: if LOCAL_WAVES.get() { None } else { batch_slots },
            lane_batch: HashMap::new(),
            own_bits,
            exchange,
            first_entries: first_thread.1,
            first_thread: first_thread.0,
            clane: None,
            pair: None,
            halves,
            wave_base: None,
            flat: None,
            no_barrier,
            half_outputs: half_outputs(&x.native.io, &x.outputs),
            mask_data: match x.native.stage {
                HwStage::Cs => MaskData::Console,
                HwStage::Ps | HwStage::Vs => MaskData::Host,
                _ => MaskData::None,
            },
            mask_ok: false,
            ballots: HashMap::new(),
            balloting: HashSet::new(),
            def_block: p
                .blocks
                .iter()
                .enumerate()
                .flat_map(|(b, block)| {
                    block
                        .insts
                        .iter()
                        .flat_map(move |i| i.writes.iter().map(move |w| (w.1, b)))
                        .chain(block.phis.iter().map(move |phi| (phi.value, b)))
                })
                .collect(),
            cur_ir: 0,
            cur_site: (0, 0),
            made_of,
            made: HashMap::new(),
            made_phis: Vec::new(),
            unguarded: false,
            cur_inst: 0,
            scalars,
            free: HashMap::new(),
            free_on: false,
            free_phis: Vec::new(),
            free_bits: HashSet::new(),
            sections: HashMap::new(),
            section_out: HashSet::new(),
            code_table: None,
            counters: HashMap::new(),
            latch_counts: HashMap::new(),
            abort: None,
            rules: super::by_hash::current(),
            class_check: p.blocks.iter().flat_map(|b| &b.insts).any(|i| {
                matches!(
                    i.name(),
                    "v_cmp_class_f32" | "v_cmp_class_f16" | "v_cmpx_class_f32" | "v_cmpx_class_f16"
                )
            }),
            meets: Vec::new(),
            every: if crate::ir::left(p).is_empty() {
                None
            } else {
                all_lane_blocks(x.st)
            },
            quad_live: HashMap::new(),
            quad_live_on: HashSet::new(),
            quad_whole: None,
            quad_pos: None,
            quad_every: None,
            left: if crate::ir::gone_on() {
                crate::ir::left(p)
            } else {
                Vec::new()
            },
            inner: vec![None; p.blocks.len()],
            ways: Vec::new(),
            gone: HashMap::new(),
            ask,
            together,
            wavewise,
            gone_slot,
            gone_own: None,
            span: None,
            live_guards: HashMap::new(),
            round16: round16(p),
            mode16: Some(0),
            ray_queries: HashMap::new(),
            user_zero: None,
            user_zero_loading: false,
        }
    }

    /// The dword of the program's code at byte `byte` (a constant table
    /// the compiler appends to the code), as an internal constant array.
    // shortcut: an index outside the table reads its last dword (the
    // console would read whatever memory follows the code).
    fn code_dword(&mut self, byte: V) -> Result<V, Why> {
        let (g, base, len) = match self.code_table {
            Some(t) => t,
            None => {
                let first = self
                    .x
                    .res
                    .scalar
                    .iter()
                    .map(|s| s.1)
                    .chain(self.x.res.descriptors.iter().flat_map(|d| {
                        d.source.leaves().into_iter().filter_map(|l| match l {
                            Source::Built { address, .. } => Some(*address),
                            _ => None,
                        })
                    }))
                    .filter(|a| a.param == CODE)
                    .map(|a| a.offset & !3)
                    .min()
                    .ok_or("a code table")?;
                // The table is what the compiler appends after the last
                // instruction. An address whose constant part lies lower
                // (the `s_getpc_b64` base with the table's offset in its
                // computed term) took the instructions in as well: 4432
                // and 4592 dwords for 77a7af30c430cd16 and d9978c76c746d809,
                // that now keep 165 and 158. The host keeps the array per
                // thread in local memory (NVIDIA: 17744 and 18384 bytes), and
                // that times the card's resident threads passes 2^32 bytes.
                let code_end = self
                    .x
                    .p
                    .blocks
                    .iter()
                    .flat_map(|b| b.insts.iter())
                    .map(|i| i.machine.offset + 4 * i.machine.words.len())
                    .max()
                    .unwrap_or(0) as u32;
                // (No bytes after the instructions: keep the old table.)
                let first = if (code_end as usize) < self.x.native.code.len() {
                    first.max(code_end & !3)
                } else {
                    first
                };
                let code = &self.x.native.code;
                let words: Vec<u32> = code
                    .get(first as usize..)
                    .ok_or("a code table past the code")?
                    .chunks(4)
                    .map(|c| {
                        let mut w = [0u8; 4];
                        w[..c.len()].copy_from_slice(c);
                        u32::from_le_bytes(w)
                    })
                    .collect();
                if words.is_empty() {
                    return Err("a code table past the code");
                }
                let elems: Vec<V> = words.iter().map(|&w| self.s.m.i32(w)).collect();
                let arr = self.s.m.array(words.len() as u32, self.s.t.i32);
                let init = self.s.m.aggregate(arr, &elems);
                let g = self.s.m.constant_global("code", init);
                let t = (g, first, words.len() as u32);
                self.code_table = Some(t);
                t
            }
        };
        let c = self.cur;
        let k = self.s.m.i32(base);
        let rel = self.s.m.bin(c, Bin::Sub, byte, k);
        let two = self.s.m.i32(2);
        let index = self.s.m.bin(c, Bin::LShr, rel, two);
        let last = self.s.m.i32(len - 1);
        let over = self.s.m.cmp(c, pred::IUGT, index, last);
        let index = self.s.m.select(c, over, last, index);
        let at = self.s.m.element(c, g, index);
        Ok(self.s.m.load(c, at))
    }

    /// A global memory load (`global_load_*`): from the program's constant
    /// table, or from a root SRV at the address the title sets.
    fn flat(&mut self, inst: &Inst, b: usize, i: usize) -> Result<(), Why> {
        let Fields::Flat { dst, .. } = &inst.fields else {
            unreachable!()
        };
        let name = inst.name();
        if self.scalar.get(&(b, i)).is_some_and(|a| a.param == MEMORY) {
            return self.memory_flat(inst, b, i);
        }
        let rest = name
            .strip_prefix("global_load_")
            .ok_or("a global memory write")?;
        let (n, sub) = match rest {
            "dword" => (1, None),
            "dwordx2" => (2, None),
            "dwordx3" => (3, None),
            "dwordx4" => (4, None),
            "ubyte" => (1, Some((8, false))),
            "sbyte" => (1, Some((8, true))),
            "ushort" => (1, Some((16, false))),
            "sshort" => (1, Some((16, true))),
            _ => return Err(name),
        };
        let a = *self
            .scalar
            .get(&(b, i))
            .ok_or("an untracked global address")?;
        let guard = self.guard(b, i)?;
        let Some(Operand::Vector { reg, .. }) = *dst else {
            return Err("a global load result");
        };
        let c = self.cur;
        let mut off = self.s.m.i32(a.offset);
        if let Some(d) = a.dynamic {
            let d = self.i32_of(d)?;
            off = self.s.m.bin(c, Bin::Add, off, d);
        }
        let h = if a.param == CODE {
            None
        } else {
            let src = Source::Built {
                address: a,
                bits: 0,
                words: [0, 0],
            };
            if let Some(bias) = self.root_bias(a.param) {
                off = self.s.m.bin(c, Bin::Add, off, bias);
            }
            Some(self.handle((b, i), &src, false, (11, 0))?)
        };
        let dword = |l: &mut Self, byte: V| -> Result<V, Why> {
            match h {
                None => l.code_dword(byte),
                Some(h) => {
                    let c = l.cur;
                    let (u, mask, al) = (l.s.m.undef(l.s.t.i32), l.s.m.i8(1), l.s.m.i32(4));
                    let r = l.s.op(
                        c,
                        "rawBufferLoad.f32",
                        Attr::ReadOnly,
                        l.s.t.res_ret,
                        139,
                        &[h, byte, u, mask, al],
                    );
                    let x = l.s.m.extract(c, r, 0);
                    Ok(l.as_int(x))
                }
            }
        };
        for k in 0..n {
            let x = match sub {
                None => {
                    let four = self.s.m.i32(4 * k);
                    let at = self.s.m.bin(c, Bin::Add, off, four);
                    dword(self, at)?
                }
                Some((width, signed)) => {
                    // shortcut: the field is taken not to cross a dword.
                    let (not3, three) = (self.s.m.i32(!3), self.s.m.i32(3));
                    let at = self.s.m.bin(c, Bin::And, off, not3);
                    let w = dword(self, at)?;
                    let byte = self.s.m.bin(c, Bin::And, off, three);
                    let sh = self.s.m.bin(c, Bin::Shl, byte, three);
                    let x = self.s.m.bin(c, Bin::LShr, w, sh);
                    let left = self.s.m.i32(32 - width);
                    let x = self.s.m.bin(c, Bin::Shl, x, left);
                    self.s
                        .m
                        .bin(c, if signed { Bin::AShr } else { Bin::LShr }, x, left)
                }
            };
            self.write(inst, Reg::V(reg + k as u8), x, guard);
        }
        Ok(())
    }

    /// Finds the whole-wave sections and the values they leave.
    fn find_sections(&mut self) {
        let p = self.x.p;
        let mut inside: HashMap<Value, (usize, usize, usize)> = HashMap::new();
        for b in 0..p.blocks.len() {
            let found = super::wave::sections(p, b);
            for (&start, sec) in &found {
                for i in start + 1..sec.end {
                    for &(_, w) in &p.blocks[b].insts[i].writes {
                        inside.insert(w, (b, start, sec.end));
                    }
                }
            }
            if !found.is_empty() {
                self.sections.insert(b, found);
            }
        }
        if inside.is_empty() {
            return;
        }
        for (b, block) in p.blocks.iter().enumerate() {
            for phi in &block.phis {
                self.section_out
                    .extend(phi.args.iter().filter(|a| inside.contains_key(a)));
            }
            for (i, inst) in block.insts.iter().enumerate() {
                for &(_, r) in &inst.reads {
                    if let Some(&(sb, start, end)) = inside.get(&r)
                        && !(sb == b && i > start && i < end)
                    {
                        self.section_out.insert(r);
                    }
                }
            }
        }
    }

    /// An instruction inside a whole-wave section: the values that leave
    /// the section are made from what the simulation found them to be.
    fn section_inst(&mut self, b: usize, i: usize, start: usize) {
        const UNKNOWN: Why = "a whole-wave section step the simulation does not follow";
        let inst = &self.x.p.blocks[b].insts[i];
        for &(_, w) in &inst.writes {
            let val = if self.section_out.contains(&w) {
                let shape = self.sections[&b][&start].shapes.get(&w).copied();
                let own = self.own_bits.totals.contains(&w);
                match shape.ok_or(UNKNOWN).and_then(|sh| self.shape(sh, own)) {
                    Ok(x) => Val::I32(x),
                    Err(why) => Val::Missing(why),
                }
            } else {
                Val::Missing(UNKNOWN)
            };
            self.vals.insert(w, val);
        }
    }

    /// A value a whole-wave section leaves, as DXIL wave operations over the
    /// host's active lanes: the console's result with console lanes; on
    /// another wave size, what the HLSL wave operation the console compiler
    /// expanded gives on that wave.
    ///
    /// `own`: a wave OR that only steers a loop over each lane's own bits
    /// ([`super::own_bits`]); where two host waves cannot exchange their halves' ORs it is
    /// this host wave's.
    fn shape(&mut self, shape: super::wave::Shape, own: bool) -> Result<V, Why> {
        use super::wave::{Op, Shape};
        let (op, src, mask, ident, prefix) = match shape {
            Shape::K(k) => return Ok(self.s.m.i32(k)),
            Shape::Value(v) => return self.i32_of(v),
            Shape::Active(op, src, mask, ident) => (op, src, mask, ident, None),
            Shape::ActiveF64(lo, hi, mask, high) => {
                return self.active_f64_sum(lo, hi, mask, high);
            }
            Shape::Masked(src, mask, ident) => {
                let c = self.cur;
                let &m = self
                    .x
                    .st
                    .masks
                    .get(&mask)
                    .ok_or("a wave reduction's untracked mask")?;
                let on = self.boolean(m, c)?;
                let x = self.i32_of(src)?;
                let id = self.s.m.i32(ident);
                return Ok(self.s.m.select(c, on, x, id));
            }
            Shape::Prefix(op, src, mask, ident, inclusive) => {
                (op, src, mask, ident, Some(inclusive))
            }
        };
        // Mesh: no host wave size can be declared, so a reduction is over this host wave
        // only. A minimum or maximum is taken that way: the compiler's "next distinct
        // value" loop (the wave's minimum, then the lanes that hold it) serves every
        // lane however the lanes are divided into waves. A sum, a bit reduction or a
        // prefix would be of part of a console wave: still refused.
        if self.mask_data == MaskData::None
            && (prefix.is_some()
                || !matches!(
                    op,
                    Op::MinU | Op::MaxU | Op::MinI | Op::MaxI | Op::MinF | Op::MaxF
                ))
        {
            return Err("a wave reduction in a mesh shader");
        }
        let c = self.cur;
        let &m = self
            .x
            .st
            .masks
            .get(&mask)
            .ok_or("a wave reduction's untracked mask")?;
        let on = self.boolean(m, c)?;
        let x = self.i32_of(src)?;
        let id = self.s.m.i32(ident);
        let x = self.s.m.select(c, on, x, id);
        self.s.flags |= flags::WAVE_OPS;
        if op == Op::AddH {
            return match prefix {
                Some(_) => Err("a wave prefix of an operation other than a sum"),
                None => self.half_sum(x),
            };
        }
        let float = matches!(op, Op::AddF | Op::MinF | Op::MaxF);
        let (i32t, f32t) = (self.s.t.i32, self.s.t.f32);
        let arg = if float { self.as_float(x) } else { x };
        let ty = if float { f32t } else { i32t };
        let sfx = if float { "f32" } else { "i32" };
        let r = match (op, prefix) {
            (Op::AddU | Op::AddF, Some(inclusive)) => {
                let (k0, k1) = (self.s.m.i8(0), self.s.m.i8(1));
                let r = self.s.op(
                    c,
                    &format!("wavePrefixOp.{sfx}"),
                    Attr::NoUnwind,
                    ty,
                    121,
                    &[arg, k0, k1],
                );
                if inclusive {
                    self.s.m.bin(c, Bin::Add, r, arg)
                } else {
                    r
                }
            }
            (_, Some(_)) => return Err("a wave prefix of an operation other than a sum"),
            (Op::Or | Op::And | Op::Xor, None) => {
                let k = self.s.m.i8(match op {
                    Op::And => 0,
                    Op::Or => 1,
                    _ => 2,
                });
                self.s
                    .op(c, "waveActiveBit.i32", Attr::NoUnwind, i32t, 120, &[arg, k])
            }
            (_, None) => {
                let (code, unsigned) = match op {
                    Op::AddU => (0, 1),
                    Op::AddF => (0, 0),
                    Op::MinU => (2, 1),
                    Op::MaxU => (3, 1),
                    Op::MinI | Op::MinF => (2, 0),
                    _ => (3, 0),
                };
                let (k, u) = (self.s.m.i8(code), self.s.m.i8(unsigned));
                self.s.op(
                    c,
                    &format!("waveActiveOp.{sfx}"),
                    Attr::NoUnwind,
                    ty,
                    119,
                    &[arg, k, u],
                )
            }
        };
        // two host waves of 32 hold the console's 64 lanes: their results combine
        let r = if self.local || self.exchange.as_ref().is_some_and(|e| e.1) {
            // this host wave's own result (and prefix): each wave on its own, or a group of
            // 32 threads or fewer, which one host wave holds whole (combining with the 0 a
            // missing half "gives" broke AND, MIN and signed MAX)
            if self.local && self.local_any && !self.exchange.as_ref().is_some_and(|e| e.1) {
                self.note_per_host_wave("wave reduction over the host wave");
            }
            r
        } else if own && prefix.is_none() && op == Op::Or && !self.all_lanes(self.cur_ir) {
            // each thread walks the bits of this value and works only at its own, which the
            // host wave's OR holds: the same run as with the console wave's OR
            self.note_per_host_wave("wave OR of the host wave, a walk of each lane's own bits");
            r
        } else if self.exchange.is_some() {
            if !self.all_lanes(self.cur_ir) {
                need(self.cur_ir);
                return Err("a wave reduction where not every lane runs");
            }
            let bits = |l: &mut Self, v: V| if float { l.as_int(v) } else { v };
            let back = |l: &mut Self, v: V| if float { l.as_float(v) } else { v };
            match prefix {
                Some(_) => {
                    // the upper half adds the lower half's total to its prefix
                    let (k0, ku) = (self.s.m.i8(0), self.s.m.i8(u8::from(!float)));
                    let total = self.s.op(
                        c,
                        &format!("waveActiveOp.{sfx}"),
                        Attr::NoUnwind,
                        ty,
                        119,
                        &[arg, k0, ku],
                    );
                    let tb = bits(self, total);
                    let c = self.cur;
                    let (lo, _) = self.exchange_halves(c, tb);
                    let lo = back(self, lo);
                    let cl = self.console_lane();
                    let k32 = self.s.m.i32(32);
                    let upper = self.s.m.cmp(c, pred::IUGE, cl, k32);
                    let zero = if float {
                        self.s.m.f32(0)
                    } else {
                        self.s.m.i32(0)
                    };
                    let add = self.s.m.select(c, upper, lo, zero);
                    self.s.m.bin(c, Bin::Add, r, add)
                }
                None => {
                    let rb = bits(self, r);
                    let c = self.cur;
                    let (lo, hi) = self.exchange_halves(c, rb);
                    let (lo, hi) = (back(self, lo), back(self, hi));
                    match op {
                        Op::AddU | Op::AddF => self.s.m.bin(c, Bin::Add, lo, hi),
                        Op::Or => self.s.m.bin(c, Bin::Or, lo, hi),
                        Op::And => self.s.m.bin(c, Bin::And, lo, hi),
                        Op::Xor => self.s.m.bin(c, Bin::Xor, lo, hi),
                        _ => {
                            // FMax 35, FMin 36, IMax 37, IMin 38, UMax 39, UMin 40
                            let code = match op {
                                Op::MaxF => 35,
                                Op::MinF => 36,
                                Op::MinU => 40,
                                Op::MaxU => 39,
                                Op::MinI => 38,
                                _ => 37,
                            };
                            self.s.op(
                                c,
                                &format!("binary.{sfx}"),
                                Attr::ReadNone,
                                ty,
                                code,
                                &[lo, hi],
                            )
                        }
                    }
                }
            }
        } else {
            if self.split_wave() {
                self.note_per_host_wave("wave reduction over the host wave");
            }
            r
        };
        let r = if float { self.as_int(r) } else { r };
        // From Clancy (ka1qux, clancy-larp e073e64, `crates/clancy-shader/src/emit/lower.rs`;
        // GPL-3.0-or-later), after LarpRTX 7493619 and funk-larp d996b82 (finn). A pixel
        // program's helper lane takes the reduction over its own (masked) value, as
        // `helper_reads_own` does for `v_readfirstlane_b32`: the host's wave operations leave
        // helper lanes out, so the console compiler's "next distinct value" loop (a MIN, then
        // the lanes that hold it) never lets a helper lane leave and runs to [`LOOP_LIMIT`].
        // Only for the operations a lane's own value is a fixed point of; a helper lane's
        // result only feeds derivatives.
        let idempotent = matches!(
            op,
            Op::MinU | Op::MaxU | Op::MinI | Op::MaxI | Op::MinF | Op::MaxF | Op::Or | Op::And
        );
        Ok(if prefix.is_none() && idempotent {
            self.helper_reads_own(x, r)
        } else {
            r
        })
    }

    /// `WaveActiveSum` of 64-bit floats (`f64(lo, hi)` in active lanes, `+0.0` elsewhere),
    /// returning the low (`!high`) or high (`high`) 32-bit word.
    fn active_f64_sum(&mut self, lo: Value, hi: Value, mask: Value, high: bool) -> Result<V, Why> {
        if self.mask_data == MaskData::None {
            return Err("a wave reduction in a mesh shader");
        }
        let c = self.cur;
        let &m = self
            .x
            .st
            .masks
            .get(&mask)
            .ok_or("a wave reduction's untracked mask")?;
        let on = self.boolean(m, c)?;
        let lo = self.i32_of(lo)?;
        let hi = self.i32_of(hi)?;
        let z = self.s.m.i32(0);
        let lo = self.s.m.select(c, on, lo, z);
        let hi = self.s.m.select(c, on, hi, z);
        self.s.flags |= flags::WAVE_OPS | flags::DOUBLES;
        let f64t = self.s.m.double();
        let i32t = self.s.t.i32;
        let split_ty = self
            .s
            .m
            .named_struct("dx.types.splitdouble", vec![i32t, i32t]);
        let arg = self
            .s
            .op(c, "makeDouble.f64", Attr::ReadNone, f64t, 101, &[lo, hi]);
        let (k0, k0b) = (self.s.m.i8(0), self.s.m.i8(0));
        let sum = self.s.op(
            c,
            "waveActiveOp.f64",
            Attr::NoUnwind,
            f64t,
            119,
            &[arg, k0, k0b],
        );
        let split = self
            .s
            .op(c, "splitDouble.f64", Attr::ReadNone, split_ty, 102, &[sum]);
        let mut r_lo = self.s.m.extract(c, split, 0);
        let mut r_hi = self.s.m.extract(c, split, 1);
        if self.exchange.is_some() {
            if !self.all_lanes(self.cur_ir) {
                need(self.cur_ir);
                return Err("a wave reduction where not every lane runs");
            }
            let (lo0, lo1) = self.exchange_halves(self.cur, r_lo);
            let (hi0, hi1) = self.exchange_halves(self.cur, r_hi);
            let c = self.cur;
            let d0 = self
                .s
                .op(c, "makeDouble.f64", Attr::ReadNone, f64t, 101, &[lo0, hi0]);
            let d1 = self
                .s
                .op(c, "makeDouble.f64", Attr::ReadNone, f64t, 101, &[lo1, hi1]);
            let total = self.s.m.bin(c, Bin::Add, d0, d1);
            let split = self.s.op(
                c,
                "splitDouble.f64",
                Attr::ReadNone,
                split_ty,
                102,
                &[total],
            );
            r_lo = self.s.m.extract(c, split, 0);
            r_hi = self.s.m.extract(c, split, 1);
        }
        Ok(if high { r_hi } else { r_lo })
    }

    /// The sum of two 16-bit floats (the low halves of `a` and `b`) as the console's
    /// `v_add_f16` gives it: added in f32 and rounded to 16 bits as MODE says there
    /// ([`Self::f16_narrow`]).
    fn add_halves(&mut self, a: V, b: V) -> V {
        let c = self.cur;
        let f32t = self.s.t.f32;
        let low = self.s.m.i32(0xFFFF);
        let wide = |l: &mut Self, x: V| {
            let h = l.s.m.bin(c, Bin::And, x, low);
            l.s.op(c, "legacyF16ToF32", Attr::ReadNone, f32t, 131, &[h])
        };
        let (fa, fb) = (wide(self, a), wide(self, b));
        let f = self.s.m.bin(c, Bin::Add, fa, fb);
        self.f16_narrow(f)
    }

    /// `WaveActiveSum` of 16-bit floats (`x`: each lane's term in its low half, +0 in the
    /// lanes outside the mask), bit for bit as the console adds it: every addition rounds to
    /// 16 bits, so the order counts, and the compiler's is the balanced tree over the lanes
    /// in their order (lanes 2k and 2k+1, then pairs, ... then the wave's two halves;
    /// [`super::wave::buddies`]). Each lane adds its partner's partial sum, read from the
    /// lane whose number differs in one bit, step by step; two host waves of 32 then exchange
    /// their halves' sums for the last addition. The high half of the result is lane 0's,
    /// which no `v_add_f16` writes.
    /// That needs every lane of a full wave there to be read: refused where not every lane
    /// runs, in a thread group that does not fill its waves, and for each half-wave on its
    /// own (half a sum is no sum).
    fn half_sum(&mut self, x: V) -> Result<V, Why> {
        const WHERE: Why = "a wave sum of 16-bit floats where not every lane runs";
        let threads = self
            .s
            .threads
            .ok_or("a wave sum of 16-bit floats outside compute")?;
        if threads.iter().product::<u32>() % 64 != 0 {
            return Err("a wave sum of 16-bit floats in a wave that is not full");
        }
        if self.local {
            return Err("a wave sum of 16-bit floats in a half-wave");
        }
        // two host waves of 32 that exchange, or one host wave of 64 lanes
        let halves = match (&self.exchange, self.s.wave_size) {
            (Some((_, false, _)), _) => true,
            (None, Some(64)) if self.x.p.wave64 => false,
            _ => return Err("a wave sum of 16-bit floats on these waves"),
        };
        let every = if halves {
            self.all_lanes(self.cur_ir)
        } else {
            all_lane_blocks(self.x.st)
                .is_some_and(|all| all.get(self.cur_ir).copied().unwrap_or(false))
        };
        if !every {
            if halves {
                need(self.cur_ir);
            }
            return Err(WHERE);
        }
        let c = self.cur;
        let i32t = self.s.t.i32;
        let lane = self
            .s
            .op(c, "waveGetLaneIndex", Attr::ReadOnly, i32t, 111, &[]);
        let mut sum = x;
        for step in 0..if halves { 5 } else { 6 } {
            let bit = self.s.m.i32(1 << step);
            let partner = self.s.m.bin(c, Bin::Xor, lane, bit);
            let theirs = self.read_lane(sum, partner);
            sum = self.add_halves(sum, theirs);
        }
        let (high, low, zero) = (
            self.s.m.i32(0xFFFF_0000),
            self.s.m.i32(0xFFFF),
            self.s.m.i32(0),
        );
        let first = self.read_lane(x, zero);
        let first = self.s.m.bin(c, Bin::And, first, high);
        let sum = self.s.m.bin(c, Bin::And, sum, low);
        let mine = self.s.m.bin(c, Bin::Or, first, sum);
        if !halves {
            return Ok(mine);
        }
        let (lo, hi) = self.exchange_halves(c, mine);
        let c = self.cur;
        let total = self.add_halves(lo, hi);
        let total = self.s.m.bin(c, Bin::And, total, low);
        let first = self.s.m.bin(c, Bin::And, lo, high);
        Ok(self.s.m.bin(c, Bin::Or, first, total))
    }

    fn run(mut self) -> Result<Lowered, Stop> {
        let p = self.x.p;
        self.halves_only = self.places_read_as_halves();
        (self.promoted, self.promoted_images, self.promoted_uavs) = self.plan_promoted();
        let order = crate::ir::reverse_postorder(&p.blocks);
        for (n, &b) in order.iter().enumerate() {
            self.rpo[b] = n;
        }
        for (n, &b) in order.iter().enumerate() {
            self.block[b] = Some(if n == 0 {
                self.s.entry
            } else {
                self.s.m.new_block()
            });
        }
        // Loop headers count iterations (`LOOP_LIMIT`), but those of loops
        // that count to a literal, or that no lane stays in past a count
        // (`super::counted`): they end by what the code states.
        let mut counted = None;
        for &b in &order {
            let back = |q: usize| self.block[q].is_some() && self.rpo[b] <= self.rpo[q];
            let header = p.blocks[b].preds.iter().any(|&q| back(q)) && {
                let c = counted.get_or_insert_with(|| super::counted::Counted::new(p));
                c.passes(b, back).is_none() && c.bounded(self.x.st, b, back).is_none()
            };
            if header {
                let blk = self.block[b].expect("reachable");
                let phi = self.s.m.phi(blk, self.s.t.i32);
                self.counters.insert(b, (phi, Vec::new()));
                self.limited.push(p.blocks[b].offset);
            }
        }
        if !self.left.is_empty() {
            // the innermost region around each block is that of the branch lowered last
            // (every region lies behind its branch, `ir::unfit`)
            for (k, site) in self.left.iter().enumerate() {
                for b in (0..p.blocks.len()).filter(|&b| site.region[b]) {
                    let later = |o: usize| self.rpo[self.left[o].block] < self.rpo[site.block];
                    if self.rpo[site.block] != usize::MAX && self.inner[b].is_none_or(later) {
                        self.inner[b] = Some(k);
                    }
                }
            }
            self.ways = crate::ir::ways(p);
        }
        self.cur = self.s.entry;
        self.find_sections();
        self.inputs()?;
        if self.s.pixel && QUAD_MASK.get() {
            let position = self
                .s
                .inputs
                .iter()
                .position(|e| e.kind == 3)
                .expect("declared in `Lower::new`");
            let mask = self.host_word(RootType::Other(super::shader::USER_QUAD_MASK), 0, 0);
            let entry = self.s.entry;
            self.s.kill_by_quad_mask(entry, position, mask);
        }
        if let Some(mesh) = self.s.mesh {
            self.mesh_prologue(mesh).map_err(|w| unsupported(0, w))?;
            self.block[order[0]] = Some(self.cur);
        }
        for &b in &order {
            self.cur = self.block[b].expect("reachable");
            self.cur_ir = b;
            let preds: Vec<usize> = p.blocks[b]
                .preds
                .iter()
                .copied()
                .filter(|&q| self.block[q].is_some())
                .collect();
            self.exported[b] = !preds.is_empty() && preds.iter().all(|&q| self.exported_out(q));
            for (i, phi) in p.blocks[b].phis.iter().enumerate() {
                let val = match phi.reg {
                    Reg::S(c) if c == EXEC || c == EXEC + 1 => Val::Missing("a lane mask"),
                    _ if self.bad.contains_key(&phi.value) => Val::Missing(self.bad[&phi.value]),
                    Reg::Scc => {
                        let v = self.s.m.phi(self.cur, self.s.t.i1);
                        self.data_phis.push((v, b, i));
                        Val::Bit(v)
                    }
                    _ => {
                        let v = self.s.m.phi(self.cur, self.s.t.i32);
                        self.data_phis.push((v, b, i));
                        Val::I32(v)
                    }
                };
                if self.made_of.makes.contains(&phi.value) {
                    // a join of values made of scalars: the join of their numbers
                    let m = self.s.m.phi(self.cur, self.s.t.i32);
                    self.made_phis.push((m, b, i));
                    self.made.insert(phi.value, m);
                }
                self.vals.insert(phi.value, val);
                // a join of values made of scalars: what the scalars made, joined alike
                if self.scalars.needed.contains(&phi.value) && !self.bad.contains_key(&phi.value) {
                    let v = self.s.m.phi(self.cur, self.s.t.i32);
                    self.free_phis.push((v, b, i));
                    self.free.insert(phi.value, v);
                }
            }
            if self
                .lds_meet
                .as_ref()
                .is_some_and(|(_, meet)| meet[b].start)
            {
                let left = self.lds_left.start.get(b).copied().unwrap_or(false);
                self.lds_counts[usize::from(left)] += 1;
                if !left {
                    self.lds_meeting();
                }
            }
            let mut i = 0;
            self.mode16 = self.round16[b];
            while i < p.blocks[b].insts.len() {
                self.inst(b, i)?;
                self.mode16 = round16_after(&p.blocks[b].insts[i], self.mode16);
                if let Some(end) = self.sections.get(&b).and_then(|s| s.get(&i)).map(|s| s.end) {
                    self.close_span();
                    for j in i + 1..end {
                        self.section_inst(b, j, i);
                        self.mode16 = round16_after(&p.blocks[b].insts[j], self.mode16);
                    }
                    i = end;
                    continue;
                }
                i += 1;
            }
            self.close_span();
            self.mask_ok = self.mask_data == MaskData::Console;
            if self.lds_meet.as_ref().is_some_and(|(_, meet)| meet[b].exit) {
                let left = self.lds_left.exit.get(b).copied().unwrap_or(false);
                self.lds_counts[usize::from(left)] += 1;
                if !left {
                    self.lds_meeting();
                }
            }
            self.tail[b] = Some(self.cur);
            self.exit(b)?;
        }
        self.fill_phis()?;
        self.settle_left()?;
        // A join made after the joins were filled would go out with no edge, which the host's
        // converter faults on: the program is refused instead.
        if !(self.pending_masks.is_empty()
            && self.made_phis.is_empty()
            && self.data_phis.is_empty()
            && self.free_phis.is_empty())
        {
            return Err(unsupported(0, "a join made after the joins were filled"));
        }
        if LANE_PAIRS.get() {
            self.s
                .pair_lanes(MEETING_MODE)
                .map_err(|w| unsupported(0, w))?;
        }
        let user_data = self.user_reads.values().copied().collect();
        self.s.samplers = self.samplers.len() as u32;
        let root_cbvs: Vec<u8> = self.s.root_cbvs.iter().map(|r| r.0).collect();
        // (those whose register the code reads: a view planned but left in
        // code that is not lowered has no root parameter)
        let promoted_cbvs = self
            .promoted
            .iter()
            .filter(|&(_, &(register, _))| root_cbvs.contains(&register))
            .map(|(&(slot, entry), &(register, reach))| super::PromotedCbv {
                register,
                slot,
                entry,
                reach,
                early: self.promote_early,
            })
            .collect();
        // (those whose register the code reads, as above)
        let in_heap = |register: u8, kind: u16| {
            let register = u16::from(register) + kind;
            self.s.promoted_in_heap.iter().any(|r| r.0 == register)
        };
        let promoted_images = self
            .promoted_images
            .iter()
            .filter(|&(_, register)| {
                self.s.promoted_images.iter().any(|r| r.0 == *register) || in_heap(*register, 0)
            })
            .map(|(&(slot, entry), &register)| super::PromotedImage {
                register,
                slot,
                entry,
            })
            .collect();
        let root_srvs = self
            .s
            .root_srvs
            .iter()
            .map(|r| r.0)
            .chain(self.s.promoted_images.iter().map(|r| r.0))
            .collect();
        let promoted_uavs = self
            .promoted_uavs
            .iter()
            .filter(|&(_, (register, _))| {
                self.s.promoted_uavs.iter().any(|r| r.0 == *register)
                    || in_heap(*register, PROMOTED_IN_HEAP_UAV)
            })
            .map(|(&(slot, entry), &(register, _))| super::PromotedImage {
                register,
                slot,
                entry,
            })
            .collect();
        let root_uavs = self
            .s
            .root_uavs
            .iter()
            .map(|r| r.0)
            .chain(self.s.promoted_uavs.iter().map(|r| r.0))
            .chain(self.s.structure.map(|_| super::sites::SLOT_STRUCTURE))
            .collect();
        let cmp_samplers = self.s.cmp_samplers;
        let wave_size = self.s.wave_size;
        let layout = self.layout();
        #[cfg(all(test, windows))]
        let typed_buffer_accesses = self
            .s
            .m
            .typed_buffer_accesses()
            .map(|(name, props, mask)| (name.to_owned(), props, mask))
            .collect();
        #[cfg(all(test, windows))]
        let raw_load_masks = self.s.m.raw_load_masks();
        #[cfg(test)]
        let user_rows = self
            .user_data
            .map_or_else(Vec::new, |h| self.s.m.cbuffer_rows(h));
        let dxil = {
            let _zone = tempo_tracy::zone!("shader: write DXIL");
            self.s.finish()
        };
        Ok(Lowered {
            #[cfg(all(test, windows))]
            typed_buffer_accesses,
            #[cfg(all(test, windows))]
            raw_load_masks,
            #[cfg(test)]
            user_rows,
            wave_size,
            cmp_samplers,
            root_cbvs,
            root_srvs,
            root_uavs,
            half_views: std::mem::take(&mut self.half_views).into_iter().collect(),
            half_accesses: self.half_accesses,
            lds_meetings: self.lds_counts,
            #[cfg(test)]
            lds_fences: self.lds_fences,
            layout,
            per_host_wave: std::mem::take(&mut self.per_host_wave),
            limited: std::mem::take(&mut self.limited),
            // (only where a console wave is cut into host waves: elsewhere nothing changes)
            first_thread: if self.halves.is_some() {
                std::mem::take(&mut self.first_entries)
            } else {
                Vec::new()
            },
            constant_reads: self
                .constant_reads
                .iter()
                .map(|(&(slot, dword), &(end, computed))| (slot, dword, end, computed))
                .collect(),
            slot_views: std::mem::take(&mut self.slot_entries).into_iter().collect(),
            promoted_cbvs,
            promoted_images,
            promoted_uavs,
            dxil,
            user_data,
            samplers: self.samplers,
        })
    }

    // ---- instructions ----
    // ---- instructions ----

    fn inst(&mut self, b: usize, i: usize) -> Result<(), Stop> {
        let inst: &'a Inst = &self.x.p.blocks[b].insts[i];
        let offset = inst.machine.offset;
        self.cur_inst = i;
        let name = inst.name();
        self.cur_site = (b, i);
        self.local_ok = name.starts_with("s_bcnt1_i32_")
            || name.starts_with("s_ff1_i32_")
            || name.starts_with("v_mbcnt_");
        self.mask_ok = match self.mask_data {
            MaskData::Console => true,
            MaskData::Host => {
                name.starts_with("s_bcnt1_i32_")
                    || name.starts_with("s_ff1_i32_")
                    || name.starts_with("v_mbcnt_")
                    || matches!(
                        name,
                        "s_cmp_eq_u32" | "s_cmp_lg_u32" | "s_cmp_eq_u64" | "s_cmp_lg_u64"
                    )
            }
            // Mesh: only "do all lanes hold the first lane's value?" (`uniform_test`), which
            // each host wave answers for itself.
            MaskData::None => self.uniform_test(inst),
        };
        let effect = matches!(inst.fields, Fields::Exp { .. })
            || matches!(inst.fields, Fields::Flat { .. }) && !name.starts_with("global_load_")
            || name.contains("store")
            || name.contains("atomic")
            || name == "s_barrier"
            || matches!(inst.fields, Fields::Ds { .. })
                && !(name.starts_with("ds_read")
                    || name.starts_with("ds_swizzle")
                    || name.contains("permute"));
        // Memory loads behind a branch a stripped form left out: skipped by a wave with no
        // lane left (`gone`), runs of them together. Stores and atomics are held off by
        // their guard; lane shuffles through the LDS instructions touch no memory.
        let load = !self.left.is_empty()
            && !effect
            && match &inst.fields {
                Fields::Smem { .. } | Fields::Buffer { .. } | Fields::Image { .. } => true,
                Fields::Flat { .. } => name.starts_with("global_load_"),
                Fields::Ds { .. } => name.starts_with("ds_read"),
                _ => false,
            };
        let live = if load {
            self.gone(b)
                .map_err(|why| unsupported(offset, why))?
                .filter(|g| !g.ended)
                .map(|g| g.live)
        } else {
            None
        };
        let mut lds_barrier = self.split_lds
            && matches!(inst.fields, Fields::Ds { .. })
            && !(name.starts_with("ds_swizzle") || name.contains("permute"))
            && self.lds_meet.as_ref().is_none_or(|(all, _)| all[b]);
        if lds_barrier {
            // (not before a read where no write lies since they met, `lds_left_out`)
            let left = self.lds_left.reads.contains(&(b, i));
            self.lds_counts[usize::from(left)] += 1;
            lds_barrier = !left;
        }
        // (`TEMPO_LDS_WAVE_FENCE`, from larp-frontier 7595a87) a console wave that runs as one
        // host wave: the order it keeps between its lanes' LDS accesses
        let lds_wave_fence = !self.split_lds
            && self.x.native.stage == HwStage::Cs
            && self.s.threads.is_some()
            && self.s.lds_dwords > 0
            && matches!(inst.fields, Fields::Ds { .. })
            && !(name.starts_with("ds_swizzle") || name.contains("permute"))
            && levers::lds_wave_fence_on();
        if live.is_none() || lds_barrier || lds_wave_fence {
            self.close_span();
        }
        if lds_barrier {
            // the two host waves of a console wave meet before each LDS access: what the other
            // half wrote is visible, and what it still reads is not overwritten
            self.meets.push(b);
            let mode = self.s.m.i32(MEETING_MODE);
            let void = self.s.t.void;
            self.s
                .op(self.cur, "barrier", Attr::NoDuplicate, void, 80, &[mode]);
        } else if lds_wave_fence {
            let (fence, void) = (self.s.m.i32(LDS_FENCE_MODE), self.s.t.void);
            self.s
                .op(self.cur, "barrier", Attr::NoDuplicate, void, 80, &[fence]);
            #[cfg(test)]
            {
                self.lds_fences += 1;
            }
        }
        if let Some(live) = live {
            let r = match &inst.fields {
                Fields::Image { .. } if name.starts_with("image_bvh") => {
                    self.spanned(inst, live, |l| l.bvh(inst, b, i))
                        .map_err(|why| unsupported(offset, why))?;
                    return Ok(());
                }
                Fields::Smem { .. } => self.spanned(inst, live, |l| l.smem(inst, (b, i))),
                Fields::Image { .. } => self.spanned(inst, live, |l| l.image(inst, b, i)),
                Fields::Buffer { .. } => self.spanned(inst, live, |l| l.buffer(inst, b, i)),
                Fields::Ds { .. } => self.spanned(inst, live, |l| l.ds(inst, b, i)),
                _ => self.spanned(inst, live, |l| l.flat(inst, b, i)),
            };
            if let Err(why) = r {
                for &(_, v) in &inst.writes {
                    self.vals.insert(v, Val::Missing(why));
                    self.floats.remove(&v);
                }
            }
            return Ok(());
        }
        if (name.starts_with("buffer_atomic") || name.starts_with("global_atomic"))
            && super::bvh_fences()
            && crate::spill::is_spilled(self.x.native)
        {
            // a device memory fence first (`super::bvh_fences`, AMD)
            let mode = self.s.m.i32(2);
            let void = self.s.t.void;
            self.s
                .op(self.cur, "barrier", Attr::NoDuplicate, void, 80, &[mode]);
        }
        if let Some(s) = super::sites::Synthetic::of(&inst.machine) {
            return self
                .synthetic(inst, b, i, s)
                .map_err(|why| unsupported(offset, why));
        }
        let r = match &inst.fields {
            _ if self.made_of.evals.contains(&(b, i)) => self.make(inst, b, i),
            Fields::Sop { .. } => self.sop(inst),
            Fields::Sopp { .. } if name == "s_barrier" && self.no_barrier.contains(&b) => Ok(()),
            Fields::Sopp { .. } if name == "s_barrier" => {
                // Thread-group sync with a shared-memory fence, and a UAV
                // fence when the program writes UAVs (the waits before an
                // s_barrier make those writes visible on the console).
                // Every one waits for the group (bit 0). A wait that some
                // thread of the group never reaches is undefined on the
                // host, and NVIDIA's waits for every thread; the console's
                // barrier is the wave's, and a wave that ended is not
                // waited for.
                let fence = self.writes_uavs
                    && self.uav_fences.as_ref().is_none_or(|f| f.contains(&(b, i)));
                let mode = if fence { 1 | 2 | 8 } else { 1 | 8 };
                self.meets.push(b);
                let mode = self.s.m.i32(mode);
                let void = self.s.t.void;
                self.s
                    .op(self.cur, "barrier", Attr::NoDuplicate, void, 80, &[mode]);
                Ok(())
            }
            Fields::Sopp { .. } => Ok(()),
            Fields::Smem { .. } => self.smem(inst, (b, i)),
            Fields::Valu(_) if name.starts_with("v_interp_") => self.interp(inst, (b, i)),
            Fields::Valu(_) => self.valu(inst, b, i),
            Fields::Vintrp { .. } => self.interp(inst, (b, i)),
            // The ray and node test. A failure is a refusal at once: an
            // instruction without a side effect otherwise only stops the
            // program where its results are needed, and two trace programs
            // came out without their test that way.
            Fields::Image { .. } if name.starts_with("image_bvh") => {
                return self.bvh(inst, b, i).map_err(|why| unsupported(offset, why));
            }
            Fields::Image { .. } => self.image(inst, b, i),
            Fields::Buffer { .. } => self.buffer(inst, b, i),
            Fields::Exp { .. } => self.export(b, i),
            Fields::Ds { .. } => self.ds(inst, b, i),
            Fields::Flat { .. } if name.starts_with("global_") => self.flat(inst, b, i),
            Fields::Flat { .. } => Err("flat memory"),
        };
        match r {
            Ok(()) => Ok(()),
            Err(why) if effect => Err(unsupported(offset, why)),
            Err(why) => {
                for &(_, v) in &inst.writes {
                    self.vals.insert(v, Val::Missing(why));
                    self.floats.remove(&v);
                }
                Ok(())
            }
        }
    }

    /// An instruction that makes a value of scalars ([`scalar_made`]): evaluated in every
    /// lane, whatever EXEC, on the numbers its VGPR operands were made as. The result is the
    /// same in every lane of the console wave (`made`); the register takes it in the lanes in
    /// EXEC, which hold exactly those operands, and keeps its value in the others.
    fn make(&mut self, inst: &'a Inst, b: usize, i: usize) -> Result<(), Why> {
        let guard = self.guard(b, i)?;
        let operands: Vec<u8> = match &inst.fields {
            Fields::Valu(v) => v
                .src
                .iter()
                .filter_map(|op| match *op {
                    Operand::Vector { reg, .. } => Some(reg),
                    _ => None,
                })
                .collect(),
            Fields::Buffer {
                addr: Operand::Vector { reg, dwords },
                offen,
                idxen,
                ..
            } if *offen || *idxen => (*reg..*reg + *dwords).collect(),
            Fields::Image { addr, .. } => addr
                .iter()
                .flat_map(|op| match *op {
                    Operand::Vector { reg, dwords } => reg..reg + dwords,
                    _ => 0..0,
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut own = Vec::new();
        for reg in operands {
            if let Some(y) = inst.read(Reg::V(reg))
                && let Some(&m) = self.made.get(&y)
                && !own
                    .iter()
                    .any(|o: &(Value, Option<Val>, Option<V>)| o.0 == y)
            {
                own.push((y, self.vals.insert(y, Val::I32(m)), self.floats.remove(&y)));
            }
        }
        self.unguarded = true;
        let r = match &inst.fields {
            Fields::Valu(_) => self.valu(inst, b, i),
            Fields::Image { .. } => self.image(inst, b, i),
            _ => self.buffer(inst, b, i),
        };
        self.unguarded = false;
        for (y, val, float) in own {
            match val {
                Some(val) => self.vals.insert(y, val),
                None => self.vals.remove(&y),
            };
            match float {
                Some(float) => self.floats.insert(y, float),
                None => self.floats.remove(&y),
            };
        }
        r?;
        for &(reg, w) in &inst.writes {
            let Some(&Val::I32(x)) = self.vals.get(&w) else {
                return Err("a value made of scalars without a number");
            };
            self.made.insert(w, x);
            if let Some(g) = guard {
                let o = inst.read(reg);
                let read = o.is_some_and(|o| self.read_phis.contains(&o));
                let old = match o.map(|o| self.i32_of(o)) {
                    Some(Ok(o)) => o,
                    _ => self.s.m.i32(0),
                };
                // (keeping a join does not make it read, as in `write_placed`)
                if let Some(o) = o.filter(|_| !read) {
                    self.read_phis.remove(&o);
                }
                let v = self.s.m.select(self.cur, g, x, old);
                self.vals.insert(w, Val::I32(v));
                self.floats.remove(&w);
            }
        }
        Ok(())
    }

    /// The two host waves of a console wave meet (a group barrier with a shared-memory
    /// fence): LDS writes before are seen by reads after.
    fn lds_meeting(&mut self) {
        self.meets.push(self.cur_ir);
        let mode = self.s.m.i32(MEETING_MODE);
        let void = self.s.t.void;
        self.s
            .op(self.cur, "barrier", Attr::NoDuplicate, void, 80, &[mode]);
    }

    /// Whether `v` is a register no program reads as a number: a descriptor dword without
    /// a host value ([`Self::stale`]), a lane mask's dword (outside compute, where a ballot
    /// gives the mask as data), or a join of only such values. Compiled code joins numbers
    /// with numbers: where one of these meets numbers at a join, the register is dead on
    /// that path (a variable set in one arm of a branch, its use behind a flag kept in a
    /// VGPR).
    fn dead(&self, v: Value, seen: &mut Vec<Value>) -> bool {
        if self.stale.contains(&v) {
            return true;
        }
        let st = self.x.st;
        if self.mask_data != MaskData::Console
            && (st.masks.contains_key(&v) || st.highs.contains_key(&v))
        {
            return true;
        }
        let Some(&(b, i)) = self.phi_at.get(&v) else {
            return false;
        };
        if seen.contains(&v) {
            return true;
        }
        seen.push(v);
        self.x.p.blocks[b].phis[i]
            .args
            .iter()
            .all(|&a| self.dead(a, seen))
    }

    /// `s_bcnt1_i32_b*` of the lanes that differ from the first lane's value:
    /// `v_readfirstlane_b32 s, v`, `v_cmp_eq_u32 m, s, v`, `s_xor_b* d, m, exec`. The
    /// compiler tests a value for being the same in the whole wave this way, to take a
    /// scalar path; both paths give each lane the same result, so the lanes of a host
    /// wave may ask it of their own first lane, whatever the wave's size.
    fn uniform_test(&self, inst: &Inst) -> bool {
        let p = self.x.p;
        let writer = |v: Value| -> Option<&'a Inst> {
            let b = *self.def_block.get(&v)?;
            p.blocks[b]
                .insts
                .iter()
                .find(|i| i.writes.iter().any(|w| w.1 == v))
        };
        let scalar = |i: &Inst, op: &Operand| match *op {
            Operand::Scalar { code, .. } if code != NULL && code != EXEC => i.read(Reg::S(code)),
            _ => None,
        };
        if !inst.name().starts_with("s_bcnt1_i32_") {
            return false;
        }
        let Fields::Sop { src, .. } = &inst.fields else {
            return false;
        };
        let Some(xor) = src.first().and_then(|o| scalar(inst, o)).and_then(writer) else {
            return false;
        };
        let Fields::Sop { src, .. } = &xor.fields else {
            return false;
        };
        if !matches!(xor.name(), "s_xor_b64" | "s_xor_b32")
            || !src
                .iter()
                .any(|o| matches!(o, Operand::Scalar { code: EXEC, .. }))
        {
            return false;
        }
        let Some(cmp) = src.iter().find_map(|o| scalar(xor, o)).and_then(writer) else {
            return false;
        };
        let Fields::Valu(f) = &cmp.fields else {
            return false;
        };
        if !matches!(cmp.name(), "v_cmp_eq_u32" | "v_cmp_eq_i32")
            || f.sdwa.is_some()
            || f.dpp.is_some()
        {
            return false;
        }
        let lanes = f.src.iter().find_map(|o| match *o {
            Operand::Vector { reg, .. } => cmp.read(Reg::V(reg)),
            _ => None,
        });
        let first = f.src.iter().find_map(|o| scalar(cmp, o)).and_then(writer);
        lanes.is_some()
            && first.is_some_and(|fl| {
                fl.name() == "v_readfirstlane_b32"
                    && matches!(&fl.fields, Fields::Valu(g)
                        if matches!(g.src.first(), Some(&Operand::Vector { reg, .. })
                            if fl.read(Reg::V(reg)) == lanes))
            })
    }

    fn is_mask(&self, v: Option<Value>) -> bool {
        v.is_some_and(|v| self.x.st.masks.contains_key(&v))
    }
}

/// The DXIL interpolation mode of a kind of barycentrics (none for the
/// pull model).
fn interp_mode(kind: Barycentric) -> Option<u8> {
    Some(match kind {
        Barycentric::PerspectiveCenter => 2,
        Barycentric::PerspectiveCentroid => 3,
        Barycentric::PerspectiveSample => 6,
        Barycentric::LinearCenter => 4,
        Barycentric::LinearCentroid => 5,
        Barycentric::LinearSample => 7,
        Barycentric::PerspectivePullModel => return None,
    })
}

/// The barycentrics whose [`interp_mode`] is `mode`.
fn barycentric_of(mode: u8) -> Option<Barycentric> {
    [
        Barycentric::PerspectiveCenter,
        Barycentric::PerspectiveCentroid,
        Barycentric::PerspectiveSample,
        Barycentric::LinearCenter,
        Barycentric::LinearCentroid,
        Barycentric::LinearSample,
    ]
    .into_iter()
    .find(|&kind| interp_mode(kind) == Some(mode))
}

fn operand_has_reg(op: Operand, r: Reg) -> bool {
    match (op, r) {
        (Operand::Vector { reg, dwords }, Reg::V(v)) => v >= reg && v < reg.saturating_add(dwords),
        (Operand::Scalar { code, dwords }, Reg::S(s)) => {
            s >= code && s < code.saturating_add(dwords)
        }
        _ => false,
    }
}

/// Whether `u` copies, selects, or applies type-neutral bitwise/lane-shuffle
/// ops to `regs` without implying either float or integer interpretation on its
/// own.
fn is_type_neutral_passthrough(u: &Inst, regs: &[Reg]) -> bool {
    let name = u.name();
    match &u.fields {
        Fields::Valu(v) => {
            if v.abs != 0 || v.neg != 0 || v.neg_hi != 0 || v.clamp || v.omod != 0 {
                return false;
            }
            if matches!(
                name,
                "v_readlane_b32" | "v_permlane16_b32" | "v_permlanex16_b32"
            ) {
                return v
                    .src
                    .first()
                    .is_some_and(|&s0| regs.iter().all(|&r| operand_has_reg(s0, r)))
                    && !v
                        .src
                        .iter()
                        .skip(1)
                        .any(|&s| regs.iter().any(|&r| operand_has_reg(s, r)));
            }
            matches!(
                name,
                "v_mov_b32"
                    | "v_cndmask_b32"
                    | "v_readfirstlane_b32"
                    | "v_and_b32"
                    | "v_or_b32"
                    | "v_xor_b32"
                    | "v_not_b32"
                    | "v_or3_b32"
                    | "v_xor3_b32"
                    | "v_and_or_b32"
                    | "v_bfi_b32"
            )
        }
        Fields::Sop { .. } => matches!(
            name,
            "s_mov_b32"
                | "s_cmov_b32"
                | "s_cselect_b32"
                | "s_and_b32"
                | "s_andn2_b32"
                | "s_or_b32"
                | "s_orn2_b32"
                | "s_xor_b32"
                | "s_xnor_b32"
                | "s_nand_b32"
                | "s_nor_b32"
                | "s_not_b32"
        ),
        Fields::Ds { addr, data, .. } => {
            matches!(name, "ds_swizzle_b32" | "ds_bpermute_b32")
                && regs.iter().all(|&r| {
                    data.iter().any(|&d| operand_has_reg(d, r))
                        && !addr.is_some_and(|a| operand_has_reg(a, r))
                })
        }
        _ => false,
    }
}

/// Whether `u` consumes `regs` unambiguously as integer data (integer ALU,
/// integer compare/convert, bit shift/extract, or memory address/coordinate).
fn is_int_only_consumer(u: &Inst, regs: &[Reg]) -> bool {
    let name = u.name();
    match &u.fields {
        Fields::Valu(v) => {
            if v.abs != 0 || v.neg != 0 || v.neg_hi != 0 || v.clamp || v.omod != 0 {
                return false;
            }
            if matches!(
                name,
                "v_readlane_b32" | "v_permlane16_b32" | "v_permlanex16_b32"
            ) {
                return v
                    .src
                    .iter()
                    .skip(1)
                    .any(|&s| regs.iter().all(|&r| operand_has_reg(s, r)))
                    && !v
                        .src
                        .first()
                        .is_some_and(|&s0| regs.iter().any(|&r| operand_has_reg(s0, r)));
            }
            const INT_SUFFIXES: &[&str] = &[
                "_u32", "_i32", "_u16", "_i16", "_u24", "_i24", "_u8", "_i8", "_u64", "_i64",
                "_ubyte0", "_ubyte1", "_ubyte2", "_ubyte3",
            ];
            if INT_SUFFIXES.iter().any(|s| name.ends_with(s)) {
                return true;
            }
            matches!(
                name,
                "v_lshlrev_b32"
                    | "v_lshlrev_b16"
                    | "v_lshlrev_b64"
                    | "v_lshrrev_b32"
                    | "v_lshrrev_b16"
                    | "v_lshrrev_b64"
                    | "v_lshl_or_b32"
                    | "v_bfm_b32"
                    | "v_bfrev_b32"
                    | "v_ffbl_b32"
                    | "v_bcnt_u32_b32"
                    | "v_alignbit_b32"
                    | "v_alignbyte_b32"
                    | "v_perm_b32"
            )
        }
        Fields::Sop { .. } => {
            const SOP_INT_SUFFIXES: &[&str] = &["_u32", "_i32", "_u64", "_i64"];
            if SOP_INT_SUFFIXES.iter().any(|s| name.ends_with(s)) {
                return true;
            }
            matches!(
                name,
                "s_lshl_b32"
                    | "s_lshr_b32"
                    | "s_lshl_b64"
                    | "s_lshr_b64"
                    | "s_bitcmp0_b32"
                    | "s_bitcmp1_b32"
                    | "s_bitset0_b32"
                    | "s_bitset1_b32"
                    | "s_ff0_i32_b32"
                    | "s_ff1_i32_b32"
                    | "s_bcnt0_i32_b32"
                    | "s_bcnt1_i32_b32"
                    | "s_flbit_i32_b32"
            )
        }
        Fields::Image {
            addr,
            data,
            rsrc,
            sampler,
            ..
        } => {
            (matches!(name, "image_load" | "image_load_mip" | "image_store")
                || name.starts_with("image_atomic_"))
                && regs.iter().all(|&r| {
                    addr.iter().any(|&a| operand_has_reg(a, r))
                        && !operand_has_reg(*data, r)
                        && !operand_has_reg(*rsrc, r)
                        && !sampler.is_some_and(|s| operand_has_reg(s, r))
                })
        }
        Fields::Buffer {
            addr,
            soffset,
            data,
            rsrc,
            ..
        } => regs.iter().all(|&r| {
            (operand_has_reg(*addr, r) || operand_has_reg(*soffset, r))
                && !data.is_some_and(|d| operand_has_reg(d, r))
                && !operand_has_reg(*rsrc, r)
        }),
        Fields::Ds { addr, data, .. } => regs.iter().all(|&r| {
            addr.is_some_and(|a| operand_has_reg(a, r))
                && !data.iter().any(|&d| operand_has_reg(d, r))
        }),
        Fields::Smem {
            soffset,
            base,
            data,
            ..
        } => regs.iter().all(|&r| {
            operand_has_reg(*soffset, r)
                && !operand_has_reg(*base, r)
                && !data.is_some_and(|d| operand_has_reg(d, r))
        }),
        Fields::Flat {
            addr, saddr, data, ..
        } => regs.iter().all(|&r| {
            (addr.is_some_and(|a| operand_has_reg(a, r))
                || saddr.is_some_and(|s| operand_has_reg(s, r)))
                && !data.is_some_and(|d| operand_has_reg(d, r))
        }),
        _ => false,
    }
}

/// The largest exponent field [`Lower::rcp_rounded`] corrects: above it the reciprocal is
/// near or below the smallest normal, where a host that flushes denormals may return zero.
const RCP_EXP_MAX: u32 = 251;

/// Roundings to a whole number: a reciprocal they read soon after is corrected
/// ([`Lower::rcp_quantized`]).
const RCP_QUANTIZERS: &[&str] = &[
    "v_ceil_f32",
    "v_floor_f32",
    "v_trunc_f32",
    "v_rndne_f32",
    "v_fract_f32",
    "v_cvt_u32_f32",
    "v_cvt_i32_f32",
    "v_cvt_flr_i32_f32",
    "v_cvt_rpi_i32_f32",
];

/// The most [`RCP_CARRIERS`] a reciprocal may pass through to a rounding and be corrected.
const RCP_QUANT_DEPTH: u32 = 1;

/// Float operations a reciprocal's error carries through on its way to a rounding.
const RCP_CARRIERS: &[&str] = &[
    "v_mul_f32",
    "v_mul_legacy_f32",
    "v_mac_f32",
    "v_mac_legacy_f32",
    "v_fmac_f32",
    "v_fmac_legacy_f32",
    "v_mad_f32",
    "v_madak_f32",
    "v_madmk_f32",
    "v_mad_legacy_f32",
    "v_fma_f32",
    "v_fmaak_f32",
    "v_fmamk_f32",
    "v_fma_legacy_f32",
    "v_add_f32",
    "v_sub_f32",
    "v_subrev_f32",
    "v_min_f32",
    "v_max_f32",
];

/// Whether the console's immediate sampler with words 0 and 2 (`SQ_IMG_SAMP_WORD0-3`) takes a
/// point sample by rounding its scaled coordinate, from one level: its truncation bit (word 0,
/// bit 27) clear, point magnification and minification (word 2, bits 20-23), and a point mip
/// filter or none (word 2, bits 26-27): a linear one blends two levels, and the move is sized
/// for one.
fn point_rounds(word0: u32, word2: u32) -> bool {
    word0 & (1 << 27) == 0 && word2 >> 20 & 0xF == 0 && word2 >> 26 & 3 <= 1
}

/// [`Lower::rcp_rounded`] on bits: `r` (near `1 / a`) moved to the rounded reciprocal.
#[cfg(test)]
fn rcp_rounded_bits(a: u32, r: u32) -> u32 {
    let e = a >> 23 & 0xFF;
    if !(1..=RCP_EXP_MAX).contains(&e) {
        return r;
    }
    let ma = a & 0x7F_FFFF | 0x80_0000;
    let d = ma.wrapping_mul(r & 0x7F_FFFF | 0x80_0000) as i32;
    let inv = f32::from_bits(r & 0x7FFF_FFFF)
        * f32::from_bits(a & 0x7F80_0000)
        * f32::from_bits(0x3400_0000);
    let off = (d as f32 * inv).round_ties_even() as i32;
    let rb = r.wrapping_sub(off as u32);
    let d2 = (ma.wrapping_mul(rb & 0x7F_FFFF | 0x80_0000) << 1) as i32;
    let t = ma as i32;
    rb.wrapping_sub(u32::from(d2 > t))
        .wrapping_add(u32::from(d2 < -t))
}

#[cfg(test)]
mod rcp_tests {
    use super::rcp_rounded_bits;

    /// The rounded reciprocal, through f64: rounding twice is exact here (53 bits are more
    /// than twice 24 and two).
    fn rounded(a: f32) -> u32 {
        ((1.0 / f64::from(a)) as f32).to_bits()
    }

    #[test]
    fn a_quotient_a_few_ulps_off_is_moved_to_the_rounded_reciprocal() {
        // The widths that went wrong (984: a 1968 wide render) and their neighbours, powers
        // of two and their neighbours (where the reciprocal's ULP changes), the ends of the
        // range, and a spread of others.
        let mut values = vec![984.0f32, 992.0, 1000.0, 1.0, 2.0, 0.5, 3.0, 0.1, -7.3];
        values.extend([1.0f32.next_up(), 2.0f32.next_down(), 2.0f32.next_up()]);
        values.extend([
            f32::MIN_POSITIVE,
            f32::MIN_POSITIVE * 1.5,
            2.0f32.powi(124) * 1.7,
        ]);
        let mut x = 0x1234_5678u32;
        for _ in 0..20_000 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let e = 1 + x % 251;
            values.push(f32::from_bits(x & 0x807F_FFFF | e << 23));
        }
        for a in values {
            let want = rounded(a);
            // Every normal quotient within 2.5 ULP of `1 / a`, the ULP taken at `1 / a`
            // (below a power of two that is half the one above, so up to 5 bit steps).
            let exact = 1.0 / f64::from(a);
            let ulp = f64::from_bits(exact.abs().to_bits() >> 52 << 52) / f64::from(1 << 23);
            for off in -6i32..=6 {
                let r = want.wrapping_add_signed(off);
                let err = (f64::from(f32::from_bits(r)) - exact).abs();
                if r & 0x7F80_0000 != 0 && err <= 2.5 * ulp {
                    assert_eq!(rcp_rounded_bits(a.to_bits(), r), want, "1/{a:e}, {off} off");
                }
            }
        }
        assert_eq!(
            rcp_rounded_bits(984.0f32.to_bits(), 0x3A85_3409),
            0x3A85_3408
        );
        assert_eq!(rcp_rounded_bits(2.0f32.to_bits(), 0x3EFF_FFFB), 0x3F00_0000);
    }

    #[test]
    fn zero_denormals_infinities_and_nans_keep_the_quotient() {
        for a in [
            0.0f32,
            -0.0,
            1e-40,
            f32::INFINITY,
            f32::NAN,
            2.0f32.powi(125),
            f32::MAX,
        ] {
            let r = (1.0 / a).to_bits();
            assert_eq!(rcp_rounded_bits(a.to_bits(), r), r, "1/{a:e}");
        }
        // Just past the gate a quotient a step off stays off (its reciprocal is inexact).
        let a = 1.5 * 2.0f32.powi(125);
        let r = rounded(a) + 1;
        assert_eq!(rcp_rounded_bits(a.to_bits(), r), r, "1/{a:e}, one off");
    }
}

#[cfg(test)]
mod color_output_tests {
    use super::*;

    fn routes(rows: &[u32], cb_shader_mask: u32, slots: &[u8]) -> [Option<usize>; 8] {
        let stage = StageIo::Ps {
            inputs: vec![],
            input_addr: 0,
            db_shader_control: 0,
            cb_shader_mask,
            patches: vec![],
        };
        // Put a non-color element first so an element ID cannot be mistaken for a row.
        let output = |kind, row: Option<u32>| SigElement {
            name: String::new(),
            index: row.unwrap_or(0),
            kind,
            comp: 9,
            interp: 0,
            row,
            col: 0,
            cols: 4,
            usage: 0,
            half: false,
        };
        let outputs: Vec<_> = std::iter::once(output(17, None))
            .chain(rows.iter().map(|&row| output(16, Some(row))))
            .collect();
        let exports: Vec<_> = slots
            .iter()
            .copied()
            .map(Target::Color)
            .chain([Target::Depth, Target::Null])
            .map(|target| Export {
                site: (0, 0),
                target,
                values: [None; 4],
                compressed: false,
                done: false,
            })
            .collect();
        color_outputs(&stage, &outputs, &exports)
    }

    #[test]
    fn compact_and_direct_exports_for_every_target_mask() {
        for mask in 0u16..256 {
            // Deliberately reverse the signature and instruction order. Only the
            // hardware slot number and the logical target's row determine routing.
            let rows: Vec<u32> = (0..8).rev().filter(|r| mask & (1 << r) != 0).collect();
            let channels = rows.iter().fold(0, |m, r| m | (0x5 << (4 * r)));
            let count = rows.len();
            let dense: Vec<_> = (0..count as u8).rev().collect();
            let direct: Vec<_> = rows.iter().map(|&row| row as u8).collect();
            let compact_routes = routes(&rows, channels, &dense);
            let direct_routes = routes(&rows, channels, &direct);
            for (n, &row) in rows.iter().rev().enumerate() {
                assert_eq!(compact_routes[n], Some(count - n), "compact {mask:#x}");
                assert_eq!(
                    direct_routes[row as usize],
                    Some(count - n),
                    "direct {mask:#x}"
                );
            }
        }
    }

    #[test]
    fn ambiguous_exports_keep_direct_rows() {
        let rows = [0, 2, 4];
        for (mask, slots) in [(0xf0f0f, &[0, 2][..]), (0xf000f0f, &[0, 1, 2])] {
            let map = routes(&rows, mask, slots);
            assert_eq!(
                map,
                [Some(1), None, Some(2), None, Some(3), None, None, None]
            );
        }
        // A dual-source PS exposes two output semantics for one blended attachment.
        assert_eq!(&routes(&[0, 1], 0xf, &[0, 1])[..2], &[Some(1), Some(2)]);
    }

    #[test]
    fn repeated_exports_and_declared_but_disabled_rows() {
        let map = routes(&[0, 1, 2, 3, 4], 0xf0f0f, &[2, 0, 1, 2]);
        assert_eq!(&map[..3], &[Some(1), Some(3), Some(5)]);
    }
}

#[cfg(test)]
mod int_image_load_tests {
    use crate::native::{
        ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
    };
    use crate::{io, ir, resource, structure};

    const S_ENDPGM: u32 = 0xBF81_0000;

    const fn s_mov_b32(sdst: u8, src0: u8) -> u32 {
        0xBE80_0000 | (sdst as u32) << 16 | 0x03 << 8 | src0 as u32
    }

    const fn s_load_dwordx4(dst: u8, base: u8) -> [u32; 2] {
        [
            0x3D << 26 | 0x02 << 18 | (dst as u32) << 6 | (base as u32 >> 1),
            125 << 25,
        ]
    }

    const fn s_load_dwordx8(dst: u8, base: u8) -> [u32; 2] {
        [
            0x3D << 26 | 0x03 << 18 | (dst as u32) << 6 | (base as u32 >> 1),
            125 << 25,
        ]
    }

    const fn vop1(op: u16, vdst: u8, src0: u16) -> u32 {
        0x7E00_0000 | (vdst as u32) << 17 | (op as u32) << 9 | (src0 as u32 & 0x1FF)
    }

    const fn vop2(op: u8, vdst: u8, vsrc1: u8, src0: u16) -> u32 {
        (op as u32) << 25 | (vdst as u32) << 17 | (vsrc1 as u32) << 9 | (src0 as u32 & 0x1FF)
    }

    const fn vop3(op: u16, vdst: u8, src0: u16, src1: u16, src2: u16) -> [u32; 2] {
        [
            0x35 << 26 | (op as u32 & 0x3FF) << 16 | vdst as u32,
            (src2 as u32 & 0x1FF) << 18 | (src1 as u32 & 0x1FF) << 9 | (src0 as u32 & 0x1FF),
        ]
    }

    const fn s_cmp_eq_u32(src0: u8, src1: u8) -> u32 {
        0xBF00_0000 | 0x06 << 16 | (src1 as u32) << 8 | src0 as u32
    }

    const fn s_cbranch_scc0(rel_dwords: i16) -> u32 {
        0xBF80_0000 | 0x04 << 16 | (rel_dwords as u16) as u32
    }

    const fn image_load_2d(vdata: u8, vaddr: u8, srsrc: u8, dmask: u8) -> [u32; 2] {
        [
            0x3C << 26 | (dmask as u32 & 0xF) << 8 | 1 << 3,
            ((srsrc as u32 >> 2) & 0x1F) << 16 | (vdata as u32) << 8 | vaddr as u32,
        ]
    }

    const fn image_load_mip_2d(vdata: u8, vaddr: u8, srsrc: u8, dmask: u8) -> [u32; 2] {
        [
            0x3C << 26 | 1 << 18 | (dmask as u32 & 0xF) << 8 | 1 << 3,
            ((srsrc as u32 >> 2) & 0x1F) << 16 | (vdata as u32) << 8 | vaddr as u32,
        ]
    }

    const fn buffer_store_dword(vdata: u8, srsrc: u8, byte_off: u16) -> [u32; 2] {
        [
            0x38 << 26 | 0x1C << 18 | (byte_off as u32 & 0xFFF),
            0x80 << 24 | ((srsrc as u32 >> 2) & 0x1F) << 16 | (vdata as u32) << 8,
        ]
    }

    fn emit_image_load_cs_with(load: [u32; 2], body: &[u32]) -> Vec<u8> {
        lower_image_load_cs_with(load, body).dxil
    }

    fn lower_image_load_cs_with(load: [u32; 2], body: &[u32]) -> super::Lowered {
        lower_image_cs_with(&[], load, body)
    }

    fn lower_image_cs_with(prelude: &[u32], image: [u32; 2], body: &[u32]) -> super::Lowered {
        let body = [prelude, &image[..], body].concat();
        lower_program(&image_program(&body))
    }

    /// The fixture's program around `body`: a compute program of one thread.
    fn image_program(body: &[u32]) -> NativeProgram {
        // s0..s3: root constants -> v1..v4 (v1,v2 = 2D coords, v3 = mip/aux, v4 = aux2)
        // s4: UAV output table -> s[8:11]
        // s6: SRV image table  -> s[16:23]
        let mut words = vec![s_mov_b32(5, 0x80), s_mov_b32(7, 0x80)];
        words.extend_from_slice(&s_load_dwordx4(8, 4));
        words.extend_from_slice(&s_load_dwordx8(16, 6));
        for i in 0..4u8 {
            words.push(vop1(0x001, i + 1, i as u16));
        }
        words.extend_from_slice(body);
        words.extend_from_slice(&buffer_store_dword(0, 8, 0));
        words.push(S_ENDPGM);

        NativeProgram {
            stage: HwStage::Cs,
            wave64: false,
            vgprs: 8,
            layout: vec![
                RootParam {
                    root: RootType::Constants,
                    table_offset_dwords: 0,
                    sgprs: 4,
                    base_register: 0,
                    user_data: 0,
                    slot: 0,
                },
                RootParam {
                    root: RootType::Table,
                    table_offset_dwords: 0,
                    sgprs: 1,
                    base_register: 0,
                    user_data: 4,
                    slot: 1,
                },
                RootParam {
                    root: RootType::Table,
                    table_offset_dwords: 0,
                    sgprs: 1,
                    base_register: 0,
                    user_data: 6,
                    slot: 2,
                },
            ],
            used: vec![
                UsedResource {
                    kind: ResourceType::Uav,
                    root: RootType::Table,
                    table_offset_dwords: 0,
                    lower_bound: 0,
                    stride: 0,
                    dwords: 4,
                    user_data: 4,
                    slot: 1,
                },
                UsedResource {
                    kind: ResourceType::Srv,
                    root: RootType::Table,
                    table_offset_dwords: 0,
                    lower_bound: 0,
                    stride: 0,
                    dwords: 8,
                    user_data: 6,
                    slot: 2,
                },
            ],
            io: StageIo::Cs(ComputeIo {
                rsrc2: 7 << 1,
                threads: [1, 1, 1],
            }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
            postfx: Vec::new(),
        }
    }

    fn lower_program(native: &NativeProgram) -> super::Lowered {
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res =
            resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let stage_io = io::raise(&p, native).expect("io::raise");
        super::lower(&super::Parts {
            native,
            p: &p,
            st: &st,
            io: &stage_io,
            res: &res,
            inputs: Vec::new(),
            outputs: Vec::new(),
            prims: Vec::new(),
            mesh_stride: 0,
        })
        .expect("lower")
    }

    /// From funk-larp (finn, funk-larp d996b82,
    /// `crates/larp-shader/src/emit/lower/translation_tests.rs`; GPL-3.0).
    /// The compiler's "next distinct value" waterfall over a wave minimum, as in a clustered
    /// light walk: each lane has `v1` items; a lane with items left offers its next index
    /// (`v6`), one that is done offers the identity; the whole-wave section takes the minimum
    /// over the live lanes (`s[44:45]`, EXEC before whole-quad mode), the loop leaves once that
    /// is the identity, and the lanes whose index it is advance. On the host a helper lane is
    /// left out of the wave operation and has no defined result: alone in the loop it never
    /// matches and never sees the identity. So in a pixel program a helper lane's result is its
    /// own operand (a reduction over itself), with which it advances and leaves; in other
    /// stages the reduction is left as it was. (A console wave64 program.)
    fn waterfall_min() -> Vec<u32> {
        let mut words = vec![
            0xBEAC_047E,          // s_mov_b64 s[44:45], exec  (the live lanes)
            0xBEFE_0A7E,          // s_wqm_b64 exec, exec      (helpers join)
            vop1(0x001, 6, 128),  // v_mov_b32 v6, 0           (this lane's next item)
            vop1(0x001, 10, 129), // v_mov_b32 v10, 1
        ];
        let head = words.len();
        words.extend([
            0x7C00_0000 | 0xC4 << 17 | 6 << 9 | 257, // v_cmp_gt_u32 vcc, v1, v6: items left
            vop2(0x01, 7, 6, 0xC1),                  // v_cndmask_b32 v7, -1, v6, vcc
            0xBE80_25C1,                             // s_or_saveexec_b64 s[0:1], -1
            0x8782_002C,                             // s_and_b64 s[2:3], s[44:45], s[0:1]
        ]);
        words.extend(vop3(0x101, 5, 0xC1, 256 + 7, 2)); // v_cndmask_b32 v5, -1, v7, s[2:3]
        // v_min_u32 v5, v5, v5 dpp8:[1,0,3,2,5,4,7,6] / [2,2,0,0,6,6,4,4] / [4,4,4,4,0,0,0,0]
        for sel in [
            [1, 0, 3, 2, 5, 4, 7, 6],
            [2, 2, 0, 0, 6, 6, 4, 4],
            [4, 4, 4, 4, 0, 0, 0, 0],
        ] {
            let sel = sel
                .iter()
                .enumerate()
                .fold(0u32, |a, (i, &l)| a | l << (3 * i));
            words.extend([vop2(0x13, 5, 5, 0xE9), sel << 8 | 5]);
        }
        // v_min_u32 v5, v5, v5 row_mirror bound_ctrl:1
        words.extend([
            vop2(0x13, 5, 5, 0xFA),
            0xF << 28 | 0xF << 24 | 1 << 19 | 0x140 << 8 | 5,
        ]);
        words.extend(vop3(0x378, 8, 256 + 5, 128, 128)); // v_permlanex16_b32 v8, v5, 0, 0
        words.push(vop2(0x13, 5, 5, 256 + 8)); // v_min_u32 v5, v8, v5
        words.extend(vop3(0x360, 2, 256 + 5, 128 + 32, 0)); // v_readlane_b32 s2, v5, 32
        words.push(vop2(0x13, 5, 5, 2)); // v_min_u32 v5, s2, v5
        words.extend(vop3(0x360, 2, 256 + 5, 128, 0)); // v_readlane_b32 s2, v5, 0
        words.extend([
            0xBEFE_0400,                              // s_mov_b64 exec, s[0:1]
            0xBF00_0000 | 0x06 << 16 | 0xC1 << 8 | 2, // s_cmp_eq_u32 s2, -1
        ]);
        let exit_branch = words.len();
        words.extend([
            0xBF85_0000,                           // s_cbranch_scc1 out (patched below)
            0x7C00_0000 | 0xC2 << 17 | 7 << 9 | 2, // v_cmp_eq_u32 vcc, s2, v7: this lane's item
            vop2(0x01, 9, 10, 128),                // v_cndmask_b32 v9, 0, v10, vcc
            vop2(0x25, 6, 9, 256 + 6),             // v_add_nc_u32 v6, v6, v9
        ]);
        let back = head as i32 - (words.len() as i32 + 1);
        words.push(0xBF82_0000 | (back as u16) as u32); // s_branch head
        words[exit_branch] |= (words.len() - exit_branch - 1) as u32;
        words.push(vop1(0x001, 0, 256 + 6)); // v_mov_b32 v0, v6 (stored)
        words
    }

    fn waterfall_dxil(stage: HwStage) -> Vec<String> {
        let mut native = image_program(&waterfall_min());
        native.vgprs = 16;
        native.wave64 = true;
        native.stage = stage;
        if stage == HwStage::Ps {
            native.io = StageIo::Ps {
                inputs: vec![],
                input_addr: 0,
                db_shader_control: 0,
                cb_shader_mask: 0,
                patches: vec![],
            };
        }
        let p = ir::build(&native.code, true, native.vgprs).unwrap();
        for name in [
            "s_or_saveexec_b64",
            "v_permlanex16_b32",
            "v_readlane_b32",
            "s_branch",
        ] {
            assert!(
                p.blocks
                    .iter()
                    .flat_map(|b| &b.insts)
                    .any(|i| i.name() == name),
                "{name}"
            );
        }
        let mut dxil = lower_program(&native).dxil;
        use crate::emit::validator::Validator;
        if let Ok(mut v) = Validator::load(Validator::default_path().as_deref()) {
            v.validate(&mut dxil).expect("waterfall DXIL");
        }
        dxil_names(&dxil)
    }

    #[test]
    fn a_pixel_helper_lane_leaves_a_wave_minimum_waterfall() {
        let names = waterfall_dxil(HwStage::Ps);
        assert!(
            names.iter().any(|n| n == "dx.op.waveActiveOp.i32"),
            "{names:?}"
        );
        assert!(
            names.iter().any(|n| n == "dx.op.isHelperLane.i1"),
            "a helper lane's minimum is its own operand: {names:?}"
        );
        // a compute program has no helper lanes: its reduction stays as it was (here, a group
        // of one thread, the clean-up folds it to the lane's own value)
        let names = waterfall_dxil(HwStage::Cs);
        assert!(
            !names.iter().any(|n| n == "dx.op.isHelperLane.i1"),
            "{names:?}"
        );
    }

    /// An `image_sample_lz` (2D) through an immediate sampler is lowered with one division per
    /// spatial coordinate (the move toward the texel after an edge) only in a program
    /// `by_hash::ROUNDED_POINT_SAMPLES` names and only when the sampler rounds its point samples,
    /// so on any host, without a GPU.
    #[test]
    fn only_rounding_point_samplers_move_both_coordinates() {
        use super::super::by_hash::{Lowering, enter_lowering};

        let divisions = |listed: bool, word0, word2| {
            let lowering = Lowering {
                rounded_points: listed,
                ..Lowering::default()
            };
            let _lowering = enter_lowering(lowering);
            let mut sampler = Vec::new();
            for (reg, word) in [(24, word0), (25, 0), (26, word2), (27, 0)] {
                sampler.extend([s_mov_b32(reg, 0xFF), word]);
            }
            // image_sample_lz v5, v[1:2], s[16:23], s[24:27] dmask:0x1
            let sample = [
                0x3C << 26 | 0x27 << 18 | 1 << 8 | 1 << 3,
                6 << 21 | 4 << 16 | 5 << 8 | 1,
            ];
            let lowered = lower_image_cs_with(&sampler, sample, &[vop1(0x001, 0, 256 + 5)]);
            let mut count = 0;
            dxil_records(&lowered.dxil, |block, code, operands| {
                // LLVM function block, BINOP record, fdiv of a spatial coordinate.
                if block == Some(12) && code == 2 && operands.get(2) == Some(&4) {
                    count += 1;
                }
            });
            count
        };
        let clamp = 2 | 2 << 3 | 2 << 6;
        assert_eq!(divisions(true, clamp, 0), 2);
        assert_eq!(divisions(false, clamp, 0), 0, "program not listed");
        assert_eq!(divisions(true, clamp | 1 << 27, 0), 0, "truncating sampler");
        assert_eq!(divisions(true, clamp, 1 << 20), 0, "linear magnification");
        assert_eq!(divisions(true, clamp, 1 << 22), 0, "linear minification");
        assert_eq!(divisions(true, clamp, 2 << 26), 0, "linear mip filter");
    }

    /// The program's user data and DXIL, lowered with user-data rows adding the host's zero
    /// (`wanted`) or not.
    fn lower_with_user_zero(wanted: bool) -> (Vec<super::UserData>, Vec<u8>) {
        super::TEST_USER_ZERO.set(Some(wanted));
        let lowered =
            lower_image_load_cs_with(image_load_2d(5, 1, 16, 1), &[vop1(0x006, 0, 256 + 5)]);
        super::TEST_USER_ZERO.set(None);
        (lowered.user_data, lowered.dxil)
    }

    #[test]
    fn user_data_rows_add_the_host_zero() {
        // When wanted, every user-data read adds the host's zero dword to its row (`USER_ZERO`,
        // #433): the program reads several user-data dwords and asks for the zero once.
        let zero = RootType::Other(crate::emit::USER_ZERO);
        let (user_data, _) = lower_with_user_zero(true);
        assert_eq!(
            user_data.iter().filter(|u| u.root == zero).count(),
            1,
            "{user_data:?}"
        );
        assert!(user_data.iter().any(|u| u.root != zero), "{user_data:?}");
        // Otherwise the translation is the one without it: no zero dword, the same DXIL as
        // with the host's own choice for a compute program (never wanted).
        let (user_data, dxil) = lower_with_user_zero(false);
        assert!(user_data.iter().all(|u| u.root != zero), "{user_data:?}");
        assert_eq!(
            dxil,
            emit_image_load_cs_with(image_load_2d(5, 1, 16, 1), &[vop1(0x006, 0, 256 + 5)])
        );
    }

    /// A pixel program that reads its four root constants (user data 0 to 3, `s0..s3`) and
    /// writes them to its target, lowered on a host that is NVIDIA's (`nvidia`) or not: the
    /// stage and vendor go through [`super::user_zero_wanted`] as on a real host.
    fn lower_user_data_ps(nvidia: bool) -> super::Lowered {
        // v_mov_b32 v4..v7, s0..s3; exp mrt0 v4, v5, v6, v7 done vm
        let mut words: Vec<u32> = (0..4u8).map(|i| vop1(0x001, 4 + i, i as u16)).collect();
        words.extend_from_slice(&[0xF800_180F, 0x0706_0504, S_ENDPGM]);
        let native = NativeProgram {
            stage: HwStage::Ps,
            wave64: false,
            vgprs: 8,
            layout: vec![RootParam {
                root: RootType::Constants,
                table_offset_dwords: 0,
                sgprs: 4,
                base_register: 0,
                user_data: 0,
                slot: 0,
            }],
            used: Vec::new(),
            io: StageIo::Ps {
                inputs: Vec::new(),
                input_addr: 0,
                db_shader_control: 0,
                cb_shader_mask: 0,
                patches: Vec::new(),
            },
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
            postfx: Vec::new(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res =
            resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let stage_io = io::raise(&p, &native).expect("io::raise");
        let target = super::SigElement {
            name: "SV_Target".into(),
            index: 0,
            kind: 16,
            comp: 9,
            interp: 0,
            row: Some(0),
            col: 0,
            cols: 4,
            usage: 15,
            half: false,
        };
        super::TEST_HOST_NVIDIA.set(Some(nvidia));
        let lowered = super::lower(&super::Parts {
            native: &native,
            p: &p,
            st: &st,
            io: &stage_io,
            res: &res,
            inputs: Vec::new(),
            outputs: vec![target],
            prims: Vec::new(),
            mesh_stride: 0,
        });
        super::TEST_HOST_NVIDIA.set(None);
        lowered.expect("lower")
    }

    /// The user-data reads of `l` (its loads but the zero's own), as (row, whether the row is
    /// `row + USER_ZERO`), checking that every added value is the same one (the zero, loaded
    /// once, at a constant row).
    fn user_reads(l: &super::Lowered) -> Vec<(i64, bool)> {
        let added: std::collections::BTreeSet<_> =
            l.user_rows.iter().filter_map(|&(_, z)| z).collect();
        assert!(
            added.len() <= 1,
            "one zero, added to each row: {:?}",
            l.user_rows
        );
        let zero_loads = l.user_rows.iter().filter(|&&(_, z)| z.is_none()).count();
        let mut reads: Vec<_> = l
            .user_rows
            .iter()
            .map(|&(row, z)| (row, z.is_some()))
            .collect();
        if !added.is_empty() {
            assert!(zero_loads >= 1, "{:?}", l.user_rows);
            // The zero's own load is the one at a constant row (and only that one).
            assert_eq!(
                zero_loads, 1,
                "a read left at its constant row: {:?}",
                l.user_rows
            );
            reads.retain(|&(_, adds)| adds);
        }
        reads
    }

    #[test]
    fn each_user_data_row_adds_the_host_zero() {
        // The rows themselves, not only the zero dword being asked for: with the zero wanted,
        // every user-data read of the lowered IR loads at `row + USER_ZERO`, and none does
        // without it. Without the `add` the reads would stay at the constant rows the driver
        // can see (#433). (The IR is checked before its clean-up, which folds `0 + zero` and
        // merges equal loads, so the emitted DXIL no longer shows one `add` per read.)
        let load = |wanted| {
            super::TEST_USER_ZERO.set(Some(wanted));
            let lowered =
                lower_image_load_cs_with(image_load_2d(5, 1, 16, 1), &[vop1(0x006, 0, 256 + 5)]);
            super::TEST_USER_ZERO.set(None);
            lowered
        };
        // What the reads load, by the dwords the program asks for but the zero: the row each
        // lies in, and what it holds. The zero takes a dword of its own, so the ones the host
        // computes after it (a promoted image's heap slot) may lie a row further than without.
        let zero = RootType::Other(crate::emit::USER_ZERO);
        let asked = |l: &super::Lowered| {
            let mut asked: Vec<_> = l.user_data.iter().filter(|u| u.root != zero).collect();
            asked.sort_unstable_by_key(|u| (u.slot, u.dword, format!("{:?}", u.root)));
            let mut rows: Vec<_> = asked.iter().map(|u| i64::from(u.index / 4)).collect();
            rows.sort_unstable();
            let holds: Vec<_> = asked.iter().map(|u| (u.root, u.slot, u.dword)).collect();
            (rows, holds)
        };
        let rows = |r: &[(i64, bool)]| {
            let mut rows: Vec<_> = r.iter().map(|&(row, _)| row).collect();
            rows.sort_unstable();
            rows
        };
        let (on, off) = (load(true), load(false));
        let ((on_rows, on_holds), (off_rows, off_holds)) = (asked(&on), asked(&off));
        let (on, off) = (user_reads(&on), user_reads(&off));
        assert!(
            rows(&on)
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                >= 2,
            "reads on more than one row: {on:?}"
        );
        assert!(on.iter().all(|&(_, adds)| adds), "{on:?}");
        assert_eq!(
            on_holds, off_holds,
            "the same dwords, with the zero or without"
        );
        assert_eq!(rows(&on), on_rows, "each dword loaded once, at its own row");
        assert_eq!(
            rows(&off),
            off_rows,
            "each dword loaded once, at its own row"
        );
        assert!(off.iter().all(|&(_, adds)| !adds), "{off:?}");
    }

    #[test]
    fn an_nvidia_pixel_program_adds_the_host_zero_to_each_row() {
        // A graphics stage through the real predicate: on an NVIDIA host the pixel program
        // asks for the zero once and loads each of its four root constants at `row + zero`;
        // on another host it is translated as before, with no zero and no `add`.
        let zero = RootType::Other(crate::emit::USER_ZERO);
        let (nv, other) = (lower_user_data_ps(true), lower_user_data_ps(false));
        assert_eq!(
            nv.user_data.iter().filter(|u| u.root == zero).count(),
            1,
            "{:?}",
            nv.user_data
        );
        assert_eq!(user_reads(&nv), [(0, true); 4], "{:?}", nv.user_rows);
        assert!(
            other.user_data.iter().all(|u| u.root != zero),
            "{:?}",
            other.user_data
        );
        assert_eq!(user_reads(&other), [(0, false); 4], "{:?}", other.user_rows);
        // The vendor alone does not turn it on for compute: the same NVIDIA predicate leaves
        // a compute program as it was.
        super::TEST_HOST_NVIDIA.set(Some(true));
        let cs = lower_image_load_cs_with(image_load_2d(5, 1, 16, 1), &[vop1(0x006, 0, 256 + 5)]);
        super::TEST_HOST_NVIDIA.set(None);
        assert!(
            cs.user_data.iter().all(|u| u.root != zero),
            "{:?}",
            cs.user_data
        );
        assert!(
            cs.user_rows.iter().all(|&(_, z)| z.is_none()),
            "{:?}",
            cs.user_rows
        );
    }

    #[test]
    fn user_zero_is_for_nvidia_graphics_stages_only() {
        for (nvidia, stage, wanted) in [
            (true, HwStage::Ps, true),
            (true, HwStage::Ms, true),
            (true, HwStage::Vs, true),
            (true, HwStage::Cs, false),
            (false, HwStage::Ps, false),
            (false, HwStage::Ms, false),
            (false, HwStage::Cs, false),
        ] {
            assert_eq!(
                super::user_zero_for(nvidia, stage),
                wanted,
                "nvidia {nvidia}, {stage:?}"
            );
        }
    }

    fn emit_image_load_cs(body: &[u32]) -> Vec<u8> {
        emit_image_load_cs_with(image_load_2d(5, 1, 16, 1), body)
    }

    /// (From LarpCity 1cf220e, larpcity/larp, GPL-3.0-or-later.)
    /// Calls `record` with the enclosing block's id, the code and the operands of
    /// every record of a DXIL bitcode stream produced by `emit::bitcode::Module`
    /// (unabbreviated LLVM 3.7 records).
    fn dxil_records(dxil: &[u8], mut record: impl FnMut(Option<u64>, u64, &[u64])) {
        // Bitcode begins at the `BC\xc0\xde` magic inside the DXIL part.
        let start = dxil
            .windows(4)
            .position(|w| w == b"BC\xc0\xde")
            .expect("BC magic in DXIL");
        let bc = &dxil[start + 4..];
        struct Bits<'a> {
            data: &'a [u8],
            pos: usize,
        }
        impl Bits<'_> {
            fn read(&mut self, n: usize) -> u64 {
                let mut v = 0u64;
                for i in 0..n {
                    let byte = self.data[self.pos / 8];
                    let bit = (byte >> (self.pos % 8)) & 1;
                    v |= u64::from(bit) << i;
                    self.pos += 1;
                }
                v
            }
            fn vbr(&mut self, width: usize) -> u64 {
                let mask = (1u64 << (width - 1)) - 1;
                let mut v = 0u64;
                let mut shift = 0;
                loop {
                    let chunk = self.read(width);
                    v |= (chunk & mask) << shift;
                    if chunk >> (width - 1) == 0 {
                        return v;
                    }
                    shift += width - 1;
                }
            }
            fn align32(&mut self) {
                let rem = self.pos % 32;
                if rem != 0 {
                    self.pos += 32 - rem;
                }
            }
        }
        let mut b = Bits { data: bc, pos: 0 };
        let mut stack: Vec<(u64, usize)> = Vec::new();
        while b.pos + 2 <= bc.len() * 8 {
            let width = stack.last().map_or(2, |s| s.1);
            let abbrev = b.read(width);
            match abbrev {
                0 => {
                    b.align32();
                    if stack.pop().is_none() {
                        break;
                    }
                }
                1 => {
                    let id = b.vbr(8);
                    let new_width = b.vbr(4) as usize;
                    b.align32();
                    let _len_words = b.read(32);
                    stack.push((id, new_width));
                }
                3 => {
                    let code = b.vbr(6);
                    let n = b.vbr(6) as usize;
                    let mut ops = Vec::with_capacity(n);
                    for _ in 0..n {
                        ops.push(b.vbr(6));
                    }
                    record(stack.last().map(|s| s.0), code, &ops);
                }
                _ => break,
            }
        }
    }

    /// Binary operations in the emitted function (FUNCTION_BLOCK `INST_BINOP` records): the
    /// reciprocal correction ([`super::Lower::rcp_rounded`]) adds about twenty (its compares,
    /// casts and selects are other records).
    fn binops(dxil: &[u8]) -> usize {
        let mut n = 0;
        dxil_records(dxil, |blk, code, _| {
            n += usize::from(blk == Some(12) && code == 2)
        });
        n
    }

    /// Fast float math (`bitcode::opt::FAST`) writes a float product of plain
    /// operands with LLVM's `fast` flags, a fourth operand of its record; the
    /// exact translation writes none.
    #[test]
    fn a_float_product_carries_the_fast_flags_only_with_fast_math() {
        const V: u16 = 256;
        let mul = vop2(0x08, 6, 2, V + 1); // v6 = v1 * v2
        let mov = vop1(0x01, 0, V + 6); // v0 = v6
        let flagged = |dxil: &[u8]| {
            let mut n = 0;
            dxil_records(dxil, |blk, code, ops| {
                n += usize::from(blk == Some(12) && code == 2 && ops.len() == 4 && ops[3] == 0x1f)
            });
            n
        };
        assert_eq!(flagged(&emit_image_load_cs(&[mul, mov])), 0);
        let fast = crate::emit::with_fast(|| emit_image_load_cs(&[mul, mov]));
        assert_eq!(flagged(&fast), 1);
    }

    #[test]
    fn a_reciprocal_is_corrected_only_where_a_rounding_reads_it_soon() {
        const V: u16 = 256;
        let rcp = |op| vop1(op, 6, V + 1); // v6 = rcp(v1)
        let mul = vop2(0x08, 6, 2, V + 6); // v6 = v6 * v2
        let ceil = vop1(0x22, 0, V + 6); // v0 = ceil(v6)
        let mov = vop1(0x01, 0, V + 6); // v0 = v6
        let ceiled = binops(&emit_image_load_cs(&[rcp(0x2A), mul, ceil]));
        let plain = binops(&emit_image_load_cs(&[rcp(0x2A), mul, mov]));
        let far = binops(&emit_image_load_cs(&[rcp(0x2A), mul, mul, ceil]));
        let iflag = binops(&emit_image_load_cs(&[rcp(0x2B), mul, ceil]));
        // v6 = v6 * v2 + 0.5 (the literal follows the instruction)
        let mk = vop2(0x21, 6, 2, V + 6);
        let madak = binops(&emit_image_load_cs(&[rcp(0x2A), mk, 0x3F00_0000, ceil]));
        let madak_plain = binops(&emit_image_load_cs(&[rcp(0x2A), mk, 0x3F00_0000, mov]));
        // vcc = v1 > v2; v6 = vcc ? v7 : v6 around the multiply: the shape at the bug site
        let cmp = 0x7C00_0000 | 0x04 << 17 | 2 << 9 | (V + 1) as u32;
        let sel = vop2(0x01, 6, 7, V + 6);
        let selected = binops(&emit_image_load_cs(&[cmp, rcp(0x2A), sel, mul, sel, ceil]));
        let sel_plain = binops(&emit_image_load_cs(&[cmp, rcp(0x2A), sel, mul, sel, mov]));
        // The correction's own binary operations: the estimate and the check (21 as
        // lowered; the clean-up makes its exponent field one operation and folds a
        // step or two with what is around it).
        const CORRECTION: std::ops::RangeInclusive<usize> = 18..=22;
        assert!(
            CORRECTION.contains(&(ceiled - plain)),
            "ceil(x * rcp(y)): {ceiled} vs {plain} binops"
        );
        assert!(
            CORRECTION.contains(&(selected - sel_plain)),
            "rcp, select, mul, select, ceil: {selected} vs {sel_plain}"
        );
        assert!(
            far <= plain + 2,
            "two multiplies before the ceil: {far} vs {plain}"
        );
        assert!(iflag <= plain + 2, "v_rcp_iflag_f32: {iflag} vs {plain}");
        assert!(
            CORRECTION.contains(&(madak - madak_plain)),
            "ceil(x * rcp(y) + k): {madak} vs {madak_plain}"
        );
    }

    /// Extract symbol and named-struct strings from a DXIL bitcode stream
    /// produced by `emit::bitcode::Module` (unabbreviated LLVM 3.7 records).
    fn dxil_names(dxil: &[u8]) -> Vec<String> {
        // Bitcode begins at the `BC\xc0\xde` magic inside the DXIL part.
        let start = dxil
            .windows(4)
            .position(|w| w == b"BC\xc0\xde")
            .expect("BC magic in DXIL");
        let bc = &dxil[start + 4..];
        struct Bits<'a> {
            data: &'a [u8],
            pos: usize,
        }
        impl Bits<'_> {
            fn read(&mut self, n: usize) -> u64 {
                let mut v = 0u64;
                for i in 0..n {
                    let byte = self.data[self.pos / 8];
                    let bit = (byte >> (self.pos % 8)) & 1;
                    v |= u64::from(bit) << i;
                    self.pos += 1;
                }
                v
            }
            fn vbr(&mut self, width: usize) -> u64 {
                let mask = (1u64 << (width - 1)) - 1;
                let mut v = 0u64;
                let mut shift = 0;
                loop {
                    let chunk = self.read(width);
                    v |= (chunk & mask) << shift;
                    if chunk >> (width - 1) == 0 {
                        return v;
                    }
                    shift += width - 1;
                }
            }
            fn align32(&mut self) {
                let rem = self.pos % 32;
                if rem != 0 {
                    self.pos += 32 - rem;
                }
            }
        }
        let mut b = Bits { data: bc, pos: 0 };
        let mut stack: Vec<(u64, usize)> = Vec::new();
        let mut names = Vec::new();
        while b.pos + 2 <= bc.len() * 8 {
            let width = stack.last().map_or(2, |s| s.1);
            let abbrev = b.read(width);
            match abbrev {
                0 => {
                    b.align32();
                    if stack.pop().is_none() {
                        break;
                    }
                }
                1 => {
                    let id = b.vbr(8);
                    let new_width = b.vbr(4) as usize;
                    b.align32();
                    let _len_words = b.read(32);
                    stack.push((id, new_width));
                }
                3 => {
                    let code = b.vbr(6);
                    let n = b.vbr(6) as usize;
                    let mut ops = Vec::with_capacity(n);
                    for _ in 0..n {
                        ops.push(b.vbr(6));
                    }
                    let blk = stack.last().map(|s| s.0);
                    if blk == Some(14) && code == 1 && ops.len() > 1 {
                        // VALUE_SYMTAB_BLOCK: [val_id, chars...]
                        let s: String = ops[1..].iter().map(|&c| c as u8 as char).collect();
                        names.push(s);
                    } else if blk == Some(17) && code == 19 && !ops.is_empty() {
                        // TYPE_BLOCK STRUCT_NAME: [chars...]
                        let s: String = ops.iter().map(|&c| c as u8 as char).collect();
                        names.push(s);
                    }
                }
                _ => break,
            }
        }
        names
    }

    /// A pixel program that interpolates a 16-bit input (attribute 0's x, at the
    /// perspective center: i and j in v0 and v1) into a half of v3, whose old value is
    /// v1, and writes v3 to its target. `opsel`, `clamp` and `omod` are the
    /// `v_interp_p2_f16`'s VOP3 fields.
    fn emit_interp_f16_ps(opsel: u8, clamp: bool, omod: u8) -> Vec<u8> {
        // v_mov_b32 v3, v1
        // v_interp_p1ll_f16 v2, v0, attr0.x
        // v_interp_p2_f16 v3, v1, attr0.x, v2 (op_sel, clamp, omod)
        // exp mrt0 v3, v3, v3, v3 done vm
        let mut words = vec![vop1(0x001, 3, 256 + 1)];
        words.extend_from_slice(&vop3(0x342, 2, 0, 256, 0));
        let mut p2 = vop3(0x35a, 3, 0, 256 + 1, 256 + 2);
        p2[0] |= u32::from(clamp) << 15 | u32::from(opsel & 0xF) << 11;
        p2[1] |= u32::from(omod & 3) << 27;
        words.extend_from_slice(&p2);
        words.extend_from_slice(&[0xF800_180F, 0x0303_0303, S_ENDPGM]);
        let native = NativeProgram {
            stage: HwStage::Ps,
            wave64: false,
            vgprs: 8,
            layout: Vec::new(),
            used: Vec::new(),
            io: StageIo::Ps {
                inputs: vec![crate::native::PsInput {
                    usage: crate::native::Usage::Generic,
                    row: 0,
                    mask: 1,
                    attr: 0,
                    flat: false,
                    fp16: true,
                    pack2: false,
                    row2: 0,
                }],
                // PERSP_CENTER_ENA: i and j in v0 and v1.
                input_addr: 1 << 1,
                db_shader_control: 0,
                cb_shader_mask: 0,
                patches: Vec::new(),
            },
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
            postfx: Vec::new(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res =
            resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let stage_io = io::raise(&p, &native).expect("io::raise");
        let element = |name: &str, kind, interp, usage| super::SigElement {
            name: name.into(),
            index: 0,
            kind,
            comp: 9,
            interp,
            row: Some(0),
            col: 0,
            cols: 4,
            usage,
            half: false,
        };
        let lowered = super::lower(&super::Parts {
            native: &native,
            p: &p,
            st: &st,
            io: &stage_io,
            res: &res,
            inputs: vec![element("TEXCOORD", 0, 2, 1)],
            outputs: vec![element("SV_Target", 16, 0, 15)],
            prims: Vec::new(),
            mesh_stride: 0,
        })
        .expect("lower");
        lowered.dxil
    }

    /// The integer constants of the emitted module (CONSTANTS_BLOCK `CST_CODE_INTEGER`
    /// records, signed VBR), as their low 32 bits.
    fn dxil_int_constants(dxil: &[u8]) -> Vec<u32> {
        let mut ks = Vec::new();
        dxil_records(dxil, |blk, code, ops| {
            if blk == Some(11) && code == 4 && !ops.is_empty() {
                let v = ops[0] >> 1;
                ks.push(if ops[0] & 1 != 0 { v.wrapping_neg() } else { v } as u32);
            }
        });
        ks
    }

    /// The binary operations of the emitted function with LLVM opcode `op` (7 `shl`).
    fn dxil_binops(dxil: &[u8], op: u64) -> usize {
        let mut n = 0;
        dxil_records(dxil, |blk, code, ops| {
            n += usize::from(blk == Some(12) && code == 2 && ops.get(2) == Some(&op))
        });
        n
    }

    /// The calls of the emitted function (FUNCTION_BLOCK `INST_CALL` records).
    fn dxil_calls(dxil: &[u8]) -> usize {
        let mut n = 0;
        dxil_records(dxil, |blk, code, _| {
            n += usize::from(blk == Some(12) && code == 34)
        });
        n
    }

    /// The guard of [`super::levers`], set for this thread until dropped.
    struct Guarded(Option<bool>);
    impl Guarded {
        fn set(on: bool) -> Self {
            Guarded(super::levers::TEST_COLOUR_GUARD.replace(Some(on)))
        }
    }
    impl Drop for Guarded {
        fn drop(&mut self) {
            super::levers::TEST_COLOUR_GUARD.set(self.0);
        }
    }

    /// The largest 10-bit float's bits, what the guard holds a colour to.
    const COLOUR_MOST: u32 = 0x477C_0000;

    /// From Clancy (ka1qux, clancy-larp a6bc3e5 by M-Jardim,
    /// `crates/clancy-shader/src/emit/lower.rs`; GPL-3.0-or-later).
    #[test]
    fn a_pixel_colour_export_is_guarded_only_with_the_guard_on() {
        assert_eq!(64512.0f32.to_bits(), COLOUR_MOST);
        let off = {
            let _guard = Guarded::set(false);
            emit_interp_f16_ps(0, false, 0)
        };
        let on = {
            let _guard = Guarded::set(true);
            emit_interp_f16_ps(0, false, 0)
        };
        assert!(on.len() > off.len(), "{} against {}", on.len(), off.len());
        assert!(!dxil_int_constants(&off).contains(&COLOUR_MOST));
        assert!(dxil_int_constants(&on).contains(&COLOUR_MOST));
    }

    /// A compute program that stores `v[5:8]`, made by `prelude` from the root constants in
    /// `v1` and `v2`, into the image of table 4 at `v[1:2]`.
    fn image_store_dxil(prelude: &[u32]) -> Vec<u8> {
        let mut words = vec![s_mov_b32(5, 0x80)];
        words.extend_from_slice(&s_load_dwordx8(8, 4));
        for i in 0..4u8 {
            words.push(vop1(0x001, i + 1, i as u16));
        }
        words.extend_from_slice(prelude);
        // image_store v[5:8], v[1:2], s[8:15] dmask:0xf dim:2d
        words.extend_from_slice(&[
            0x3C << 26 | 8 << 18 | 0xF << 8 | 1 << 3,
            (8u32 >> 2) << 16 | 5 << 8 | 1,
            S_ENDPGM,
        ]);
        let mut native = image_program(&[]);
        native.vgprs = 12;
        native.layout.truncate(2);
        native.used.truncate(1);
        native.used[0].dwords = 8;
        native.code = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        lower_program(&native).dxil
    }

    /// From Clancy (ka1qux, clancy-larp 8420329 by M-Jardim,
    /// `crates/clancy-shader/src/emit/lower.rs`; GPL-3.0-or-later).
    #[test]
    fn a_float_stored_whole_into_an_image_is_guarded_and_an_integer_is_not() {
        // v_add_f32 v{5..8}, v1, v2: floats of the program's own.
        let floats: [u32; 4] = std::array::from_fn(|i| vop2(0x03, 5 + i as u8, 2, 256 + 1));
        // v_and_b32 v{5..8}, v1, v2: bit masks.
        let masks: [u32; 4] = std::array::from_fn(|i| vop2(0x1b, 5 + i as u8, 2, 256 + 1));
        let off = {
            let _guard = Guarded::set(false);
            image_store_dxil(&floats)
        };
        let _guard = Guarded::set(true);
        let on = image_store_dxil(&floats);
        let mask = image_store_dxil(&masks);
        let (on_k, off_k, mask_k) = (
            dxil_int_constants(&on),
            dxil_int_constants(&off),
            dxil_int_constants(&mask),
        );
        for k in [0x7F80_0000u32, 0x7FFF_FFFF, 0x8000_0000, 0x7F7F_FFFF] {
            assert!(on_k.contains(&k), "no {k:#x} in {on_k:x?}");
            assert!(!off_k.contains(&k), "{k:#x} with the guard off");
            assert!(!mask_k.contains(&k), "{k:#x} on a store of bit masks");
        }
        assert!(
            !on_k.contains(&COLOUR_MOST),
            "a float stored whole keeps a 32-bit target's range"
        );
        assert!(on.len() > off.len(), "{} against {}", on.len(), off.len());
    }

    #[test]
    fn interp_p2_f16_op_sel_writes_the_high_half_and_keeps_the_low() {
        // op_sel[3] of `v_interp_p2_f16` puts the f16 result in the destination's high
        // half and keeps its low half, as every other 16-bit VOP3 result does
        // (`write_half`). It used to be ignored: the result always went to the low half
        // and the high half was kept, so both forms translated alike.
        let (low, high) = (
            emit_interp_f16_ps(0, false, 0),
            emit_interp_f16_ps(8, false, 0),
        );
        assert_ne!(low, high, "op_sel[3] changes nothing");
        let (kl, kh) = (dxil_int_constants(&low), dxil_int_constants(&high));
        // The low half written: the old value's high half kept (`& 0xFFFF0000`).
        assert!(kl.contains(&0xFFFF_0000), "low: {kl:x?}");
        // The high half written: the old value's low half kept (`& 0xFFFF`), the result
        // moved up 16 bits, and no mask that keeps the old high half.
        assert!(!kh.contains(&0xFFFF_0000), "high: {kh:x?}");
        assert!(kh.contains(&0xFFFF) && kh.contains(&16), "high: {kh:x?}");
        let shl = |d: &[u8]| dxil_binops(d, 7);
        assert_eq!(
            shl(&high),
            shl(&low) + 1,
            "`shl`s: high {}, low {}",
            shl(&high),
            shl(&low)
        );
    }

    #[test]
    fn interp_p2_f16_clamp_and_omod_apply_before_the_rounding() {
        // clamp saturates the f32 sum before it is rounded to 16 bits (one
        // `dx.op.unary.f32` saturate call); omod scales it first (one `fmul` more).
        let plain = emit_interp_f16_ps(0, false, 0);
        let clamped = emit_interp_f16_ps(0, true, 0);
        assert!(!dxil_names(&plain).iter().any(|n| n == "dx.op.unary.f32"));
        assert!(dxil_names(&clamped).iter().any(|n| n == "dx.op.unary.f32"));
        assert_eq!(dxil_calls(&clamped), dxil_calls(&plain) + 1);
        // FMul is LLVM binop 2 on floats (the same code as `mul`).
        let doubled = emit_interp_f16_ps(0, false, 1);
        assert_eq!(dxil_binops(&doubled, 2), dxil_binops(&plain, 2) + 1);
        // Clamp and the high half together.
        let both = emit_interp_f16_ps(8, true, 0);
        assert_eq!(dxil_calls(&both), dxil_calls(&plain) + 1);
        assert!(!dxil_int_constants(&both).contains(&0xFFFF_0000));
    }

    #[test]
    fn int_image_load_emits_texture_load_i32() {
        // v_cvt_f32_u32 v0, v5
        let names = dxil_names(&emit_image_load_cs(&[vop1(0x006, 0, 256 + 5)]));
        assert!(
            names.iter().any(|n| n == "dx.op.textureLoad.i32"),
            "{names:?}"
        );
        assert!(
            names.iter().any(|n| n == "dx.types.ResRet.i32"),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n == "dx.op.textureLoad.f32"),
            "{names:?}"
        );
    }

    #[test]
    fn int_image_load_signed_cvt_emits_texture_load_i32() {
        // v_cvt_f32_i32 v0, v5
        let names = dxil_names(&emit_image_load_cs(&[vop1(0x005, 0, 256 + 5)]));
        assert!(
            names.iter().any(|n| n == "dx.op.textureLoad.i32"),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n == "dx.op.textureLoad.f32"),
            "{names:?}"
        );
    }

    #[test]
    fn int_image_load_mip_emits_texture_load_i32() {
        // image_load_mip v5, v[1:3], s[16:23] dmask:0x1; v_cvt_f32_u32 v0, v5
        let names = dxil_names(&emit_image_load_cs_with(
            image_load_mip_2d(5, 1, 16, 1),
            &[vop1(0x006, 0, 256 + 5)],
        ));
        assert!(
            names.iter().any(|n| n == "dx.op.textureLoad.i32"),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n == "dx.op.textureLoad.f32"),
            "{names:?}"
        );
    }

    #[test]
    fn int_image_load_sparse_dmask_emits_texture_load_i32() {
        // image_load v[5:6], v[1:2], s[16:23] dmask:0xA (G, A); v_add_nc_u32 v0, v5, v6
        let names = dxil_names(&emit_image_load_cs_with(
            image_load_2d(5, 1, 16, 0xA),
            &[vop2(0x25, 0, 6, 256 + 5)],
        ));
        assert!(
            names.iter().any(|n| n == "dx.op.textureLoad.i32"),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n == "dx.op.textureLoad.f32"),
            "{names:?}"
        );
    }

    #[test]
    fn int_image_load_through_bitwise_mask_emits_texture_load_i32() {
        // v_and_b32 v6, 0xff, v5 (literal); v_cvt_f32_u32 v0, v6
        let names = dxil_names(&emit_image_load_cs(&[
            vop2(0x1b, 6, 5, 255),
            0xff,
            vop1(0x006, 0, 256 + 6),
        ]));
        assert!(
            names.iter().any(|n| n == "dx.op.textureLoad.i32"),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n == "dx.op.textureLoad.f32"),
            "{names:?}"
        );
    }

    #[test]
    fn int_image_load_through_permlanex16_wave_or_emits_texture_load_i32() {
        // Matches deferred PBR 3D light-grid bitmask reduction:
        // v_or_b32 v6, v5, v3; v_permlanex16_b32 v7, v6, 0, 0;
        // v_or_b32 v6, v7, v6; v_readlane_b32 s2, v6, 0;
        // s_cmp_eq_u32 s2, 0; v_cvt_f32_u32 v0, s2
        let mut body = vec![vop2(0x1c, 6, 3, 256 + 5)];
        body.extend_from_slice(&vop3(0x378, 7, 256 + 6, 128, 128));
        body.push(vop2(0x1c, 6, 6, 256 + 7));
        body.extend_from_slice(&vop3(0x360, 2, 256 + 6, 128, 0));
        body.push(s_cmp_eq_u32(2, 128));
        body.push(vop1(0x006, 0, 2));
        let names = dxil_names(&emit_image_load_cs(&body));
        assert!(
            names.iter().any(|n| n == "dx.op.textureLoad.i32"),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n == "dx.op.textureLoad.f32"),
            "{names:?}"
        );
    }

    #[test]
    fn int_image_load_through_branch_phi_emits_texture_load_i32() {
        // s_cmp_eq_u32 s0, 0; s_cbranch_scc0 +1; v_mov_b32 v5, v3;
        // (phi on v5) -> v_cvt_f32_u32 v0, v5
        let names = dxil_names(&emit_image_load_cs(&[
            s_cmp_eq_u32(0, 128),
            s_cbranch_scc0(1),
            vop1(0x001, 5, 256 + 3),
            vop1(0x006, 0, 256 + 5),
        ]));
        assert!(
            names.iter().any(|n| n == "dx.op.textureLoad.i32"),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n == "dx.op.textureLoad.f32"),
            "{names:?}"
        );
    }

    #[test]
    fn float_image_load_stays_texture_load_f32() {
        // v_add_f32 v0, v5, v3
        let names = dxil_names(&emit_image_load_cs(&[vop2(0x03, 0, 3, 256 + 5)]));
        assert!(
            names.iter().any(|n| n == "dx.op.textureLoad.f32"),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n == "dx.op.textureLoad.i32"),
            "{names:?}"
        );
    }

    #[test]
    fn float_abs_bit_hack_stays_texture_load_f32() {
        // v_and_b32 v6, 0x7fffffff, v5; v_add_f32 v0, v6, v3
        let names = dxil_names(&emit_image_load_cs(&[
            vop2(0x1b, 6, 5, 255),
            0x7fff_ffff,
            vop2(0x03, 0, 3, 256 + 6),
        ]));
        assert!(
            names.iter().any(|n| n == "dx.op.textureLoad.f32"),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n == "dx.op.textureLoad.i32"),
            "{names:?}"
        );
    }

    /// The integer constants of the image-load program with `body` before its store of v0.
    fn stored_constants(body: &[u32]) -> Vec<u32> {
        dxil_int_constants(&emit_image_load_cs(body))
    }

    #[test]
    fn a_64_bit_operand_reads_an_inline_float_as_a_double() {
        // An inline float constant of a 64-bit operand is a double (LLVM's
        // `getInlineImmVal64`): `s_mov_b64 s[12:13], 1.0` sets s13 to 0x3FF00000 and s12
        // to 0. It used to be read as the f32's bits, zero- or sign-extended: s12 was
        // 0x3F800000 and s13 0.
        const fn s_mov_b64(sdst: u8, src0: u8) -> u32 {
            0xBE80_0000 | (sdst as u32) << 16 | 0x04 << 8 | src0 as u32
        }
        const ONE: u8 = 242;
        let high = stored_constants(&[s_mov_b64(12, ONE), vop1(0x001, 0, 13)]);
        assert!(high.contains(&0x3FF0_0000), "s13 of 1.0: {high:x?}");
        assert!(!high.contains(&0x3F80_0000), "s13 of 1.0: {high:x?}");
        let low = stored_constants(&[s_mov_b64(12, ONE), vop1(0x001, 0, 12)]);
        assert!(!low.contains(&0x3F80_0000), "s12 of 1.0: {low:x?}");
        // The same through a vector 64-bit operand: v_lshlrev_b64 v[6:7], 0, 1.0.
        let [lo, hi] = vop3(0x2FF, 6, 128, u16::from(ONE), 0);
        let vector = stored_constants(&[lo, hi, vop1(0x001, 0, 256 + 7)]);
        assert!(vector.contains(&0x3FF0_0000), "v7 of 1.0: {vector:x?}");
        // Integers still sign-extend: -1 is all ones in both dwords.
        let minus = stored_constants(&[s_mov_b64(12, 193), vop1(0x001, 0, 13)]);
        assert!(minus.contains(&u32::MAX), "s13 of -1: {minus:x?}");
    }

    #[test]
    fn inline_doubles_are_the_hardware_bits() {
        let doubles = [0.5f64, -0.5, 1.0, -1.0, 2.0, -2.0, 4.0, -4.0];
        for (c, d) in (240u8..).zip(doubles) {
            assert_eq!(super::inline64(c), Some(d.to_bits()), "inline {c}");
        }
        // 1/(2 pi) cut short, not rounded (LLVM's `0x3fc45f306dc9c882`).
        assert_eq!(super::inline64(248), Some(0x3FC4_5F30_6DC9_C882));
        let nearest = (1.0 / std::f64::consts::TAU).to_bits();
        assert_eq!(super::inline64(248).map(|b| b + 1), Some(nearest));
        assert_eq!(super::inline64(128), Some(0));
        assert_eq!(super::inline64(192), Some(64));
        assert_eq!(super::inline64(208), Some(u64::MAX - 15));
        assert_eq!(super::inline64(255), None);
    }

    #[test]
    fn float_bfi_and_or_sign_ops_stay_texture_load_f32() {
        // copysign idiom: v_bfi_b32 v6, 0x7fffffff, v5, v3; v_add_f32 v0, v6, v4
        let mut bfi_body = Vec::new();
        bfi_body.extend_from_slice(&vop3(0x14a, 6, 255, 256 + 5, 256 + 3));
        bfi_body.push(0x7fff_ffff);
        bfi_body.push(vop2(0x03, 0, 4, 256 + 6));
        let names = dxil_names(&emit_image_load_cs(&bfi_body));
        assert!(
            names.iter().any(|n| n == "dx.op.textureLoad.f32"),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n == "dx.op.textureLoad.i32"),
            "{names:?}"
        );

        // sign-bit injection: v_and_or_b32 v6, v5, 0x7fffffff, v3; v_add_f32 v0, v6, v4
        let mut and_or_body = Vec::new();
        and_or_body.extend_from_slice(&vop3(0x371, 6, 256 + 5, 255, 256 + 3));
        and_or_body.push(0x7fff_ffff);
        and_or_body.push(vop2(0x03, 0, 4, 256 + 6));
        let names = dxil_names(&emit_image_load_cs(&and_or_body));
        assert!(
            names.iter().any(|n| n == "dx.op.textureLoad.f32"),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n == "dx.op.textureLoad.i32"),
            "{names:?}"
        );
    }

    #[test]
    fn a_16_bit_integer_operand_reads_an_inline_float_as_its_f32_bits() {
        // An inline float constant of a 16-bit integer instruction is the f32's bits, as
        // for packed integer instructions (LLVM's `getInlineEncodingV216`); only f16
        // instructions see the f16 value. `v_add_nc_u16 v0, 1.0, 0` adds 0x0000, the low
        // half of 0x3F800000, and with op_sel[0] the high half, 0x3F80. It used to add
        // the f16 1.0 (0x3C00), and 0 with op_sel.
        const V_ADD_NC_U16: u16 = 0x303;
        const ONE: u16 = 242;
        let low = dxil_int_constants(&emit_image_load_cs(&vop3(V_ADD_NC_U16, 0, ONE, 128, 0)));
        assert!(!low.contains(&0x3C00), "low half of 1.0: {low:x?}");
        let [lo, hi] = vop3(V_ADD_NC_U16, 0, ONE, 128, 0);
        let high = dxil_int_constants(&emit_image_load_cs(&[lo | 1 << 11, hi]));
        assert!(high.contains(&0x3F80), "high half of 1.0: {high:x?}");
    }

    #[test]
    fn mixed_shift_and_float_stays_texture_load_f32() {
        // v_lshrrev_b32 v6, 16, v5; v_add_f32 v0, v5, v6
        let names = dxil_names(&emit_image_load_cs(&[
            vop2(0x16, 6, 5, 128 + 16),
            vop2(0x03, 0, 6, 256 + 5),
        ]));
        assert!(
            names.iter().any(|n| n == "dx.op.textureLoad.f32"),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|n| n == "dx.op.textureLoad.i32"),
            "{names:?}"
        );
    }
}

/// From larp-frontier (cuddlyblanket's tree, 7595a87 by gamingwithhomie with MaxiMaster3557,
/// `crates/larp-shader/src/emit/lower.rs`; GPL-3.0-or-later), without its `Rule::NoLdsFence`.
#[cfg(test)]
mod lds_fence_tests {
    use super::levers::TEST_LDS_WAVE_FENCE;
    use super::{Parts, TEST_HOST_WAVE32, lower};
    use crate::native::{ComputeIo, HwStage, NativeProgram, RootParam, RootType, StageIo};
    use crate::{io, ir, resource, structure};

    const S_ENDPGM: u32 = 0xBF81_0000;

    /// A 32-lane program in a 4x8 group (one console wave, as
    /// `CS_GenerateShadowMasks_Checkerboard_NoHair`) that writes LDS and reads it back with no
    /// `s_barrier`: with the fence on, each access takes a group-memory fence (`dx.op.barrier`
    /// mode 8), so a read stays after the other lanes' writes; off, none.
    #[test]
    fn a_wave_that_is_not_cut_fences_its_lds_accesses() {
        let words = [
            0x7E02_0280,             // v_mov_b32 v1, 0
            0x36 << 26 | 0x0D << 18, // ds_write_b32 v1, v1
            1 << 8 | 1,
            0x36 << 26 | 0x36 << 18, // ds_read_b32 v2, v1
            2 << 24 | 1,
            S_ENDPGM,
        ];
        let native = NativeProgram {
            stage: HwStage::Cs,
            wave64: false,
            vgprs: 16,
            layout: vec![RootParam {
                root: RootType::Constants,
                table_offset_dwords: 0,
                sgprs: 2,
                base_register: 0,
                user_data: 0,
                slot: 0,
            }],
            used: vec![],
            io: StageIo::Cs(ComputeIo {
                rsrc2: 1 << 15 | 2 << 1,
                threads: [4, 8, 1],
            }),
            code: words.into_iter().flat_map(u32::to_le_bytes).collect(),
            postfx: Vec::new(),
        };
        let p = ir::build(&native.code, false, 16).unwrap();
        let st = structure::structure(&p).unwrap();
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).unwrap();
        let io = io::raise(&p, &native).unwrap();
        let fences = |on: bool| {
            let wave = TEST_HOST_WAVE32.replace(Some(true));
            let fence = TEST_LDS_WAVE_FENCE.replace(Some(on));
            let lowered = lower(&Parts {
                native: &native,
                p: &p,
                st: &st,
                io: &io,
                res: &res,
                inputs: vec![],
                outputs: vec![],
                prims: vec![],
                mesh_stride: 0,
            });
            TEST_LDS_WAVE_FENCE.set(fence);
            TEST_HOST_WAVE32.set(wave);
            lowered.expect("a 32-lane LDS program lowers").lds_fences
        };
        assert_eq!(fences(true), 2, "the write and the read each take a fence");
        assert_eq!(fences(false), 0, "no fence with the switch off");
    }
}

#[cfg(test)]
mod lane_pair_lds_tests {
    use super::{Parts, lower, with_lane_pairs};
    use crate::native::{ComputeIo, HwStage, NativeProgram, RootParam, RootType, StageIo};
    use crate::{io, ir, resource, structure};

    const S_ENDPGM: u32 = 0xBF81_0000;

    /// A 64-lane program that writes group memory and reads it back, in lane pairs, for a
    /// group of `threads`.
    fn paired(threads: [u32; 3]) -> Result<super::Lowered, crate::ShaderError> {
        let words = [
            0x7E02_0280,             // v_mov_b32 v1, 0
            0x36 << 26 | 0x0D << 18, // ds_write_b32 v1, v1
            1 << 8 | 1,
            0x36 << 26 | 0x36 << 18, // ds_read_b32 v2, v1
            2 << 24 | 1,
            S_ENDPGM,
        ];
        let native = NativeProgram {
            stage: HwStage::Cs,
            wave64: true,
            vgprs: 16,
            layout: vec![RootParam {
                root: RootType::Constants,
                table_offset_dwords: 0,
                sgprs: 2,
                base_register: 0,
                user_data: 0,
                slot: 0,
            }],
            used: vec![],
            io: StageIo::Cs(ComputeIo {
                rsrc2: 1 << 15 | 2 << 1,
                threads,
            }),
            code: words.into_iter().flat_map(u32::to_le_bytes).collect(),
            postfx: Vec::new(),
        };
        let p = ir::build(&native.code, true, 16).unwrap();
        let st = structure::structure_wide(&p, &Default::default()).unwrap();
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).unwrap();
        let io = io::raise(&p, &native).unwrap();
        with_lane_pairs(|| {
            lower(&Parts {
                native: &native,
                p: &p,
                st: &st,
                io: &io,
                res: &res,
                inputs: vec![],
                outputs: vec![],
                prims: vec![],
                mesh_stride: 0,
            })
        })
    }

    /// A thread group that is one console wave keeps its group memory in lane pairs: the
    /// memory is that wave's own, and the wave is one host wave. A group of two console waves
    /// shares it between host waves, which the form has no barrier for: refused.
    #[test]
    fn one_console_wave_keeps_its_group_memory_in_lane_pairs() {
        let one = paired([8, 8, 1]).expect("a group of one console wave pairs its lanes");
        assert_eq!(one.wave_size, Some(32));
        let two = paired([16, 8, 1]);
        assert!(
            matches!(&two, Err(crate::ShaderError::Unsupported { what, .. }) if what.contains("group memory")),
            "{:?}",
            two.err()
        );
    }
}
