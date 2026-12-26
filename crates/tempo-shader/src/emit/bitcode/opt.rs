//! Clean-up of a finished module before it is written: the lowering emits
//! one instruction after another as the console code names them, and
//! nothing stands between it and the driver's compiler. Every pass here is
//! exact: the module computes the same values and has the same effects for
//! every input.
//!
//! - [`DEAD`]: instructions without an effect whose result nothing reads
//!   are left out (the lowering computes every dword of every register a
//!   console instruction writes; a guarded write reads the register's old
//!   value whether anything reads the new one or not).
//! - [`FOLD`]: integer arithmetic on constants is done here, and identities
//!   (`x + 0`, `x & -1`, a select between a value and itself, a cast there
//!   and back, a join of one value) give their operand. Float arithmetic is
//!   left alone: `x + 0.0` and `x * 1.0` are not `x` for every `x`.
//! - [`REUSE`]: an instruction without an effect whose operands are those
//!   of an earlier one that every path to it has run gives that one's
//!   result (a descriptor handle made again in each block, an index clamped
//!   again, a register read as a float again).
//! - [`FACTS`]: in the blocks only one side of a branch leads to, the
//!   branch's condition is that side's constant, and so is what the
//!   condition was made of (both terms of an `and` that held, the opposite
//!   comparison). The lowering branches on a lane's condition and then
//!   guards each instruction behind the branch with the same condition.
//! - [`LOADS`]: within a block, a read of the same place as an earlier read
//!   gives that one's result while no store, atomic, barrier or other call
//!   with an effect stands between them (another thread's unsynchronised
//!   store may fall between any two reads or before both: the title's code
//!   cannot tell which).
//! - [`FIXED`]: a read of a buffer the program cannot change gives the
//!   result of the same read in a block above it (one every path to it has
//!   run), as a value without an effect does: in a program that stores to
//!   no buffer, every buffer read; in any program, the reads of the host's
//!   own tables (the lists of view slots, the views' shifts and strides).
//!   The handles and bounds made from a slot so read are then one value
//!   for [`REUSE`]. A read whose first place is inside a branch or a loop
//!   stays there. Not by the view's kind alone: a program can hold a
//!   writable view of memory its read-only views lie in (one of the whole
//!   graphics heap, where its constants are).
//! - [`INT_RANGE`]: an unsigned clamp (`UMin`) or a mask (`and`) the
//!   value's bounds already keep, a `UMax` of a sum that cannot wrap and one
//!   of its terms, and an unsigned test of whether such a sum wrapped give
//!   their operand or their constant; a chain of integer casts becomes one
//!   cast. The bounds follow constants, masks, shifts, sums and products
//!   that cannot wrap, clamps, bit-field extracts, the bytes a view's shift
//!   adds (12 at most, `SLOT_SHIFTS`) and an offset in the heap view
//!   ([`CONSTANTS_REACH`] at most). From vodka
//!   `crates/larp-shader/src/emit/bitcode/opt.rs` (`INT_RANGE`,
//!   `simplify_integer`, `unsigned_max`).
//! - [`WIDE`]: raw buffer reads of a few dwords next to each other, from
//!   one handle at offsets that differ by constants and cannot wrap, become
//!   one read of up to 4 dwords (a read-only view's within a stretch no
//!   buffer write breaks, holes of up to 8 bytes; any view's with nothing
//!   between them that writes); a read of a dword an earlier wide read of
//!   the block took gives that read's lane; a read loses the dwords nothing
//!   takes; constant buffer reads of one 16-byte row by offsets that differ
//!   inside it are one read, and the dword picked in the row a constant.
//!   The view's shift is applied as `UMax(off, off + shift)`, whose terms
//!   the pass can read. From vodka `crates/larp-shader/src/emit/bitcode/
//!   opt.rs` (`WIDE`, `widen_regions`, `coalesce_raw_reads`,
//!   `forward_raw_lanes`, `narrow_raw_loads`, `fuse_cbuffer_rows`,
//!   `reassociate_aligned_add_or`).
//! - [`HOIST`]: what a loop computes the same each time round without an
//!   effect leaves it for its preheader (a division, a heap handle by a
//!   computed slot and the reads of constants and of the host's tables only
//!   from the header, which runs whenever the preheader does); a uniform
//!   heap handle made alike on both sides of a branch is made once above
//!   it; and the heap handles and host table reads of the draw (made of
//!   constants, the user data and the host's tables at places they cannot
//!   miss) are made once, in the block above every place they are made,
//!   outside every loop. From vodka `crates/larp-shader/src/emit/bitcode/
//!   opt.rs` (`hoist_loop_invariant`, `hoist_heap_handles`,
//!   `place_descriptors`, `loop_preheaders`).
//! - [`REGISTERS`]: a pixel program reads each input where its uses
//!   meet, not at its start ([`Module::sink_stage_inputs`]); and where the
//!   program's profile asks, a value without an effect is made where its
//!   uses meet, a cheap one made again in each block that reads it across a
//!   stretch that holds many values, and one made early in a long block
//!   moved to its first use ([`Module::sink_and_rematerialize`]); in a
//!   long block that holds many values a cheap integer is made again for
//!   its last, far use, and a read starts before the arithmetic above it
//!   that it does not wait for ([`Module::relieve_pressure`]). From vodka
//!   (`LARP_GFX_REG_OPT`, `sink_stage_inputs`, `local_inputs`,
//!   `sink_and_rematerialize`, `relieve_pressure`); `opt/pressure.rs`.
//! - [`DOM_LOADS`]: a raw read of a read-only view gives the result of the
//!   same read in a block above it while no path between them writes
//!   anything ([`Module::memory_regions`]). From vodka (`DOM_LOADS`).
//! - [`PROFILES`]: how the passes above run on a program follows its
//!   profile (`by_hash::OptProfile`, `opt/pressure.rs`): one the table by
//!   hash names, or by how many values its threads hold at once: many, and
//!   handles, host table reads and constants are merged within a block
//!   only, less leaves a loop and fewer handles are made above their uses;
//!   few, and raw reads are joined over a view's shift guard as well. From
//!   vodka (`OptProfile`, `opt_config_for`), adapted there from
//!   @frizzynero's nerofrizzy/Whiskey v0.1.1.
//! - [`GUARDS`]: the lowering writes a register under its lane's condition
//!   as a select between the new value and the old. A select whose every
//!   use sits behind the same condition is one of its sides
//!   ([`Module::remove_guarded_selects`],
//!   [`Module::narrow_guarded_selects`]), trees of selects on one condition
//!   are one ([`Module::simplify_select_trees`]), two branches on one
//!   condition are one and a small one is selects
//!   ([`Module::fuse_same_cond_diamonds`],
//!   [`Module::fold_simple_diamonds`]), a block one branch alone leads to
//!   goes on in the block before it ([`Module::simplify_cfg`],
//!   [`Module::merge_linear_blocks`]), a vote of the wave asked again is
//!   the first answer ([`Module::fold_exec_masks`]), the integer rules of
//!   [`Module::simplify_further`] apply, and in a program that is not a
//!   pixel program the private work behind a group of selects runs only
//!   where a lane takes it ([`Module::guard_material_work`]). From vodka
//!   (`GUARDS` and what its `FOLD` runs of these); `opt/guards.rs`,
//!   `opt/folds.rs`, `opt/guarded.rs`.
//! - [`IDIOMS`]: a field of a dword taken by a mask and shifts is one
//!   bitfield extract, a lane count clamped by hand one minimum, a read of
//!   the lane a ballot names first a first-lane read, a read of a lane of
//!   the thread's quad a quad read and the difference of two a derivative,
//!   a ballot compared with zero a vote; a first-lane read of a value every
//!   lane computes alike is the value; a register that carries float bits
//!   from join to join is a float ([`Module::fold_idiom`],
//!   [`Module::retype_float_joins`], [`Module::fold_quad_derivatives`]).
//!   From vodka (`IDIOMS`); `opt/idioms.rs`.
//! - [`WAVES`]: what the lanes of a wave share
//!   ([`Module::wave_uniformity`]): a first-lane read or a vote of a value
//!   every lane has is the value, a handle every lane indexes alike is not
//!   marked as indexed apart ([`Module::fold_uniform_wave_reads`]), a loop
//!   that takes one lane's turn at a time over values no turn changes runs
//!   once ([`Module::collapse_invariant_wave_waterfalls`]), and a barrier
//!   next to one that covers it, or fencing writes no path makes, goes
//!   ([`Module::dedup_barriers`], [`Module::narrow_barrier_modes`]). From
//!   vodka (what its `FOLD` and `DEAD` run of these); `opt/waves.rs`.
//! - [`FLOATS`]: the float folds that hold for every operand: a maximum or
//!   minimum of constants, one taken again with an operand it already took,
//!   two with constants as one, a multiply-add of constants where rounding
//!   once and twice agree, and a clamp or absolute value taken twice
//!   ([`Module::simplify_float`]). From vodka (the float rules its `FOLD`
//!   runs without fast math); `opt/floats.rs`.
//! - [`HEAPS`]: the raw reads [`WIDE`] joins through a view the program
//!   takes from the heap are grouped by the terms of their address'
//!   wrapping sum, where each is a multiple of 16 or 8 bytes and the reads
//!   lie in one such stretch, and through a shift chosen between two views
//!   ([`Module::heap_address`]). From vodka (`LARP_BINDLESS_WIDE`; its
//!   `local_heap_values` is what [`INT_RANGE`] and [`REUSE`] do here, and
//!   a read of the host's tables taken as pure by every pass, as its
//!   `class` has it, changed one program of the census by nothing).
//! - [`PAIRS`]: more of what a branch taken says ([`FACTS`]): a select of
//!   bits with a constant side is read as the `and` or `or` it is, and an
//!   `or` that holds leaves a pair of which one at least holds, so an `or`
//!   of the pair is true and a select between a value and that value under
//!   the other of its condition's pair is the value
//!   ([`Module::fold_with_facts`]). From vodka (the select facts and
//!   `or_pairs` of its `FACTS`).
//!
//! Which passes run is `emit::shader_opt()` (`TEMPO_SHADER_OPT`), part of
//! the translation and so of the shader cache's key.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{
    Attr, Bin, Cast, Const, Func, Inst, MdDef, Module, Op, Term, Ty, TypeDef, V, for_each_operand,
    pred, successors,
};
use crate::emit::by_hash::OptProfile;
use crate::emit::shader::{
    CONSTANTS_REACH, ROOT_CBV_SPACE, SLOT_MEMORY, SLOT_SHIFTS, SLOT_STRIDES, SLOT_STRIDES_COUNT,
    SLOT_TABLES, USER_DATA_SPACE,
};

#[cfg(test)]
mod exact_tests;
mod fast;
mod finite;
mod floats;
mod folds;
mod guarded;
mod guards;
pub(crate) mod half_math;
mod idioms;
mod pressure;
#[cfg(test)]
mod random_tests;
mod rr_reflections;
mod view_id;
mod waves;
use pressure::{CseScope, DescMode, LicmMode, OptConfig, SinkRematMode};

/// Dead-code elimination.
pub const DEAD: u32 = 1;
/// Constants folded, identities removed.
pub const FOLD: u32 = 2;
/// One instruction for one value.
pub const REUSE: u32 = 4;
/// What a branch taken says about its condition.
pub const FACTS: u32 = 8;
/// One read for one place within a block, while nothing is stored.
pub const LOADS: u32 = 16;
/// One read for one place of a buffer the program cannot change, over the
/// blocks above it.
pub const FIXED: u32 = 64;
/// Not a pass over the module: the lowering of a first-lane read in a
/// wave64 program run as two host waves skips the exchange that asks which
/// half has a lane where every lane is in EXEC (`lower.rs`,
/// `v_readfirstlane_b32`).
pub const FIRST: u32 = 32;
/// Unsigned bounds of integers, and chains of integer casts.
pub const INT_RANGE: u32 = 128;
/// What a loop computes the same each time out of it, and the draw's heap
/// handles and host table reads made once, above every place they are made.
pub const HOIST: u32 = 256;
/// Raw buffer reads next to each other as one read, and constant buffer
/// reads of one row as one.
pub const WIDE: u32 = 4096;
/// A pixel program's inputs read where their uses meet, and values sunk and
/// made again where the program's profile asks (register pressure).
pub const REGISTERS: u32 = 512;
/// One raw read of a read-only view for one place over the blocks above it,
/// while no path between writes.
pub const DOM_LOADS: u32 = 8192;
/// The passes run as the program's profile says (`by_hash::OptProfile`).
pub const PROFILES: u32 = 32768;
/// Bitfield, lane-count, first-lane, quad and vote idioms as the host's
/// own instructions, and float bits kept floats from join to join.
pub const IDIOMS: u32 = 1024;
/// Selects, branches and blocks that guard what their uses already guard,
/// the exact integer folds, and private work gated by the lanes that take
/// it.
pub const GUARDS: u32 = 2048;
/// What the lanes of a wave share: reads of another lane's value, turns of
/// a loop and barriers it makes needless.
pub const WAVES: u32 = 16384;
/// Float maxima, minima and multiply-adds folded where the fold holds for
/// every operand.
pub const FLOATS: u32 = 65536;
/// What a branch taken says about a select of bits, and the pairs of which
/// one at least holds that an `or` taken leaves ([`FACTS`] is needed too).
pub const PAIRS: u32 = 131072;
/// Not a pass over the module: the lowering of a float class test with a
/// constant mask is the host's test of a special float, or a compare or two
/// of the bits, where one is that test (`lower/valu.rs`,
/// `emit_float_class`).
pub const CLASSES: u32 = 262144;
/// Reads through views taken from the heap joined by the terms of their
/// address ([`WIDE`] is needed too).
pub const HEAPS: u32 = 524288;
/// Not a pass over the module: the view-id state and the `PSV0` part of a
/// vertex or pixel program say which outputs each input reaches, not that
/// every output depends on every input (`opt/view_id.rs`).
pub const VIEW_ID: u32 = 1048576;
/// The passes over the module.
pub const MODULE: u32 = DEAD
    | FOLD
    | REUSE
    | FACTS
    | LOADS
    | FIXED
    | INT_RANGE
    | HOIST
    | REGISTERS
    | IDIOMS
    | GUARDS
    | WIDE
    | DOM_LOADS
    | WAVES
    | PROFILES
    | FLOATS
    | PAIRS
    | HEAPS;
/// Not a pass over the module: a legacy product (0 × anything = 0) is the
/// host's plain product where neither factor comes straight from an
/// operation that makes infinities or NaNs, and tests one factor alone
/// where one of them does (`lower/operands.rs`, `legacy_mul`;
/// [`Module::may_be_non_finite`]). A program that tests float classes keeps
/// the exact product wherever such a test, an ordered or unordered compare,
/// or its position, clip distances or depth is computed from it, and takes
/// the plain one elsewhere ([`Module::relax_class_products`], with
/// [`DEAD`]). Not exact: a factor that is an infinity or a NaN by another
/// way, beside a zero, gives a NaN where the console gives 0, and a zero
/// product may be -0.
pub const MUL: u32 = 2097152;
/// Fast float math, in the lowering, the clean-up and the writer
/// (`opt/fast.rs`; from vodka's `FAST_FP`). The lowering makes a maximum or
/// minimum without the test of two zeros, a median of two constants a clamp,
/// a narrowing to a half the host's own conversion, and a sine or cosine
/// without the selects for a zero and an exact quarter turn
/// (`lower/operands.rs`). The clean-up folds float identities
/// ([`Module::simplify_fast`], with [`FOLD`]), merges float sums and
/// products whichever way round (with [`REUSE`]), makes a product and a sum
/// one multiply-add, and takes the plain product for a legacy one whose
/// factors have a bound (with [`FOLD`], [`DEAD`] and [`MUL`]). The writer
/// flags float sums, differences, products and quotients `fast`. Outside all
/// but the folds stay the instructions a position, a depth or a clip or cull
/// distance is computed from, those a float class test reads, and those with
/// an operand that comes straight from an operation that makes infinities or
/// NaNs ([`Module::strict_fp_insts`]). Not exact: a zero's sign, the last
/// place of a result, and what an infinity or a NaN gives may differ from the
/// console's.
pub const FAST: u32 = 4194304;
/// Every pass.
pub const ALL: u32 = MODULE | FIRST | CLASSES | VIEW_ID | MUL | FAST;

thread_local! {
    /// [`take_int_range`].
    static INT_RANGE_DONE: std::cell::Cell<[u32; 2]> = const { std::cell::Cell::new([0; 2]) };
}

/// What [`INT_RANGE`] did on this thread since the last call: the
/// instructions whose value their operands' bounds gave (a clamp, mask,
/// maximum or test of wrapping they make needless), and those it gave one
/// cast or clamp for two.
pub(crate) fn take_int_range() -> [u32; 2] {
    INT_RANGE_DONE.take()
}

thread_local! {
    /// [`take_pressure`].
    static PRESSURE_SEEN: std::cell::Cell<[u32; 3]> = const { std::cell::Cell::new([0; 3]) };
}

/// [`measure_pressure`].
static PRESSURE_MEASURED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the clean-up also counts the values a thread holds at once when
/// it is done ([`take_pressure`]): a walk of the module more, for a census.
pub(crate) fn measure_pressure(on: bool) {
    PRESSURE_MEASURED.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Of the last module cleaned up on this thread since the last call: the
/// profile it ran as (0 none, 1 `Standard`, 2 `WideLoads`, 3 `Balanced`, 4
/// one the table or `TEMPO_SHADER_PROFILES` names), the most values a
/// thread held at once before the clean-up where the profile was chosen by
/// it, and after it where [`measure_pressure`] is on.
pub(crate) fn take_pressure() -> [u32; 3] {
    PRESSURE_SEEN.take()
}

/// What the instructions a module writes use, of the features a shader
/// declares by flag (the validator's "flags must match usage").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    /// A wave or quad operation.
    pub wave_ops: bool,
    /// A 64-bit integer, as a result or an operand.
    pub int64: bool,
    /// A typed load of several components from a UAV.
    pub typed_uav_loads: bool,
    /// A handle from the view heap.
    pub heap_views: bool,
    /// A handle from the sampler heap.
    pub heap_samplers: bool,
    /// A 64-bit atomic.
    pub atomic64: bool,
    /// A `dx.op.discard` call.
    pub discard: bool,
    /// A UAV store, atomic, or counter update.
    pub uav_writes: bool,
}

/// What makes two instructions without an effect the same value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Bin(u8, V, V),
    Cast(u8, Ty, V),
    Cmp(u8, V, V),
    Select(V, V, V),
    Extract(V, u32),
    Call(u32, Vec<V>),
    Gep(Ty, V, Vec<V>),
    Load(V),
    /// A raw read of a read-only view in a stretch of the program that
    /// writes nothing ([`Module::raw_srv_key`]).
    BufferRead(usize, u32, Vec<V>),
}

/// A raw buffer read of 1 to 3 dwords ([`Module::raw_read`]).
struct RawRead {
    inst: u32,
    func: u32,
    handle: V,
    align: V,
    /// The address's terms and constant ([`Module::split_byte_address`]).
    terms: Vec<V>,
    offset: u32,
    width: u32,
}

/// A raw read of a read-only view that [`Module::widen_regions`] may join.
#[derive(Clone)]
struct Candidate {
    pos: usize,
    inst: u32,
    handle: V,
    terms: Vec<V>,
    clamped: bool,
    shift_guard: Option<V>,
    align_block: Option<u32>,
    off: u32,
    width: u32,
    addr: V,
}

/// An expression [`Module::place_descriptors`] numbers: its first
/// instruction, the block that dominates every place it is made, and where
/// it moves, if it does.
struct DescriptorValue {
    inst: u32,
    common: usize,
    move_to: Option<usize>,
    across_blocks: bool,
}

/// The blocks reached from the entry, each after the blocks that dominate
/// it, and each block's children in the dominator tree.
struct Tree {
    order: Vec<usize>,
    children: Vec<Vec<usize>>,
    /// Per block: the reached blocks that branch to it, once per edge.
    preds: Vec<Vec<usize>>,
    /// Per reached block: its immediate dominator (the entry its own).
    idom: Vec<usize>,
    /// Per reached block: how many blocks dominate it strictly.
    depth: Vec<usize>,
}

impl Tree {
    /// The nearest block that dominates both `a` and `b`.
    fn common(&self, mut a: usize, mut b: usize) -> usize {
        while a != b {
            if self.depth[a] >= self.depth[b] {
                a = self.idom[a];
            } else {
                b = self.idom[b];
            }
        }
        a
    }

    /// Per block in a loop: the block that dominates its outermost loop
    /// from outside (the immediate dominator of that loop's header). After
    /// vodka `crates/larp-shader/src/emit/bitcode/opt.rs` (`loop_preheaders`).
    fn loop_preheaders(&self) -> Vec<Option<usize>> {
        let mut headers = vec![None::<usize>; self.preds.len()];
        let mut seen = vec![usize::MAX; self.preds.len()];
        for &header in &self.order[1..] {
            let mut stack: Vec<usize> = self.preds[header]
                .iter()
                .copied()
                .filter(|&tail| self.common(header, tail) == header)
                .collect();
            if stack.is_empty() {
                continue;
            }
            stack.push(header);
            while let Some(b) = stack.pop() {
                if seen[b] == header {
                    continue;
                }
                seen[b] = header;
                if headers[b].is_none_or(|old| self.depth[header] < self.depth[old]) {
                    headers[b] = Some(header);
                }
                if b != header {
                    stack.extend(&self.preds[b]);
                }
            }
        }
        headers
            .into_iter()
            .map(|h| h.map(|h| self.idom[h]))
            .collect()
    }
}

/// The comparison that holds exactly when `p` does not (floats 0-15,
/// integers 32-41).
fn opposite(p: u8) -> u8 {
    match p {
        0..=15 => 15 - p,
        pred::EQ => pred::NE,
        pred::NE => pred::EQ,
        pred::IUGT => pred::IULE,
        pred::IULE => pred::IUGT,
        pred::IUGE => pred::IULT,
        pred::IULT => pred::IUGE,
        pred::SGT => pred::SLE,
        pred::SLE => pred::SGT,
        pred::SGE => pred::SLT,
        _ => pred::SGE,
    }
}

/// What holds in the block being walked: values that are a known bit there,
/// comparisons (by their operands) with a known outcome, and pairs of
/// values of which one at least holds ([`PAIRS`], which `pairs` says is
/// on).
#[derive(Default)]
struct Facts {
    bits: HashMap<V, bool>,
    compares: HashMap<(u8, V, V), bool>,
    pairs: bool,
    or_pairs: HashSet<(V, V)>,
}

/// The facts a block added, to forget when its part of the tree is done.
#[derive(Default)]
struct Learned {
    bits: Vec<V>,
    compares: Vec<(u8, V, V)>,
    or_pairs: Vec<(V, V)>,
}

impl Facts {
    fn pair_key(a: V, b: V) -> (V, V) {
        if a <= b { (a, b) } else { (b, a) }
    }

    /// Notes that `a` or `b` holds.
    fn record_or_pair(&mut self, a: V, b: V, learned: &mut Learned) {
        if a == b {
            return;
        }
        let key = Self::pair_key(a, b);
        if self.or_pairs.insert(key) {
            learned.or_pairs.push(key);
        }
    }

    fn has_or_pair(&self, a: V, b: V) -> bool {
        self.or_pairs.contains(&Self::pair_key(a, b))
    }
}

fn mask(bits: u32) -> u64 {
    if bits >= 64 { !0 } else { (1 << bits) - 1 }
}

/// `x` of `bits` bits as a signed number.
fn signed(bits: u32, x: u64) -> i64 {
    if bits < 64 && x >> (bits - 1) & 1 != 0 {
        (x | !mask(bits)) as i64
    } else {
        x as i64
    }
}

/// What `v` stands for after the replacements so far.
fn resolve(repl: &[Option<V>], mut v: V) -> V {
    while let V::Inst(i) = v {
        match repl[i as usize] {
            Some(r) => v = r,
            None => break,
        }
    }
    v
}

/// Replaces every value `op` reads by `f` of it.
fn map_operands(op: &mut Op, mut f: impl FnMut(V) -> V) {
    match op {
        Op::Bin(_, a, b) | Op::Cmp(_, a, b) | Op::Store(a, b) | Op::AtomicRmw(_, a, b) => {
            *a = f(*a);
            *b = f(*b);
        }
        Op::Cast(_, v) | Op::Extract(v, _) | Op::Load(v) => *v = f(*v),
        Op::Select(a, b, c) | Op::CmpXchg(a, b, c) => {
            *a = f(*a);
            *b = f(*b);
            *c = f(*c);
        }
        Op::Call(_, args) => args.iter_mut().for_each(|a| *a = f(*a)),
        Op::Phi(inc) => inc.iter_mut().for_each(|x| x.0 = f(x.0)),
        Op::Gep(_, p, idx) => {
            *p = f(*p);
            idx.iter_mut().for_each(|i| *i = f(*i));
        }
    }
}

/// What a call does besides returning its result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
    /// Nothing, and the result depends on the arguments alone for the whole
    /// run of the shader (arithmetic, handles, inputs, constant buffers,
    /// resource sizes).
    Pure,
    /// Nothing, but the result depends on memory a store may change
    /// (buffer and texture reads).
    Reads,
    /// Nothing, but the result depends on which lanes run the instruction
    /// (wave and quad operations).
    Lanes,
    /// Stores, atomics, barriers, outputs, discards: always kept.
    Writes,
}

pub(super) fn effect(f: &Func) -> Effect {
    let name = f.name.strip_prefix("dx.op.").unwrap_or(&f.name);
    match f.attr {
        Some(Attr::ReadNone) => Effect::Pure,
        // A shader cannot write a constant buffer or resize a resource.
        Some(Attr::ReadOnly)
            if name.starts_with("cbufferLoadLegacy") || name.starts_with("getDimensions") =>
        {
            Effect::Pure
        }
        Some(Attr::ReadOnly) if name.starts_with("wave") => Effect::Lanes,
        Some(Attr::ReadOnly) => Effect::Reads,
        // Declared with the attribute of calls that have effects, and have
        // none: they read the other lanes' values.
        _ if name.starts_with("wave") || name.starts_with("quad") => Effect::Lanes,
        _ => Effect::Writes,
    }
}

impl Module {
    /// Runs the clean-up passes named in `passes` ([`ALL`]: every one).
    pub(crate) fn optimise(&mut self, passes: u32) {
        // Without [`PROFILES`] every program runs as `Standard` does: the
        // passes as they were before there were profiles.
        let profile = if passes & PROFILES != 0 {
            crate::emit::by_hash::current_opt_profile()
        } else {
            OptProfile::Standard
        };
        self.optimise_with_profile(passes, profile);
        if passes & PROFILES == 0 {
            // (no profile ran)
            PRESSURE_SEEN.with(|c| c.set([0, 0, c.get()[2]]));
        }
    }

    /// [`Self::optimise`] with the program's profile given.
    pub(crate) fn optimise_with_profile(&mut self, passes: u32, profile: OptProfile) {
        self.gfx_reg = passes & REGISTERS != 0;
        self.heaps = passes & HEAPS != 0;
        if passes & DEAD != 0 {
            self.relax_class_products();
        }
        let cfg = self.opt_config_for(passes, profile);
        if passes
            & (FOLD
                | REUSE
                | FACTS
                | LOADS
                | FIXED
                | INT_RANGE
                | HOIST
                | DOM_LOADS
                | IDIOMS
                | GUARDS
                | WAVES)
            != 0
        {
            // Values merged in one round can make two joins the same in
            // the next (a loop's registers that only go round), and a
            // branch that goes one way leaves blocks with one way in.
            // (vodka goes round six times: so with what came from its rounds)
            let rounds = if passes & (GUARDS | IDIOMS | WAVES) != 0 {
                6
            } else {
                4
            };
            for _ in 0..rounds {
                let mut changed = self.merge(passes, cfg);
                if passes & WIDE != 0 {
                    changed |= self.fuse_cbuffer_rows(cfg.cse == CseScope::AllCrossBlock);
                }
                if passes & FOLD != 0 {
                    if passes & GUARDS != 0 {
                        changed |= self.simplify_select_trees();
                        changed |= self.narrow_guarded_selects();
                    }
                    changed |= self.prune();
                    if passes & GUARDS != 0 {
                        let reached = if passes & DEAD != 0 {
                            let effects = self.effects();
                            Some(self.drop_dead_insts(&effects))
                        } else {
                            None
                        };
                        changed |= self.simplify_cfg(reached);
                    }
                }
                if passes & WIDE != 0 {
                    if cfg.wide_shifted_loads {
                        changed |= self.reassociate_aligned_add_or();
                    }
                    changed |= self.widen_regions(cfg.wide_shifted_loads);
                }
                if passes & HOIST != 0 {
                    if cfg.licm != LicmMode::None {
                        changed |= self.hoist_loop_invariant(cfg.licm);
                    }
                    if cfg.hoist_heap_handles {
                        changed |= self.hoist_heap_handles();
                    }
                }
                if passes & (FOLD | WAVES) == (FOLD | WAVES) {
                    changed |= self.fold_uniform_wave_reads();
                    changed |= self.collapse_invariant_wave_waterfalls();
                }
                if !changed {
                    break;
                }
            }
        } else if passes & WIDE != 0 {
            if cfg.wide_shifted_loads {
                self.reassociate_aligned_add_or();
            }
            self.fuse_cbuffer_rows(cfg.cse == CseScope::AllCrossBlock);
            self.widen_regions(cfg.wide_shifted_loads);
        }
        let guards = passes & (GUARDS | FOLD | DEAD) == (GUARDS | FOLD | DEAD);
        if guards && !self.blocks.is_empty() {
            if !self.pixel_stage && self.fold_exec_masks() {
                self.prune();
                self.merge_linear_blocks();
            }
            if self.fuse_same_cond_diamonds() {
                self.merge_linear_blocks();
                self.merge(passes, cfg);
            }
        }
        if passes & (GUARDS | DEAD) == (GUARDS | DEAD) && !self.blocks.is_empty() {
            self.drop_dead();
            let mut guards_changed = false;
            for _ in 0..3 {
                if !self.remove_guarded_selects() {
                    break;
                }
                guards_changed = true;
            }
            if guards_changed {
                self.merge(passes, cfg);
            }
        }
        if passes & HOIST != 0 && cfg.descriptors != DescMode::None && !self.blocks.is_empty() {
            self.place_descriptors(cfg.descriptors);
        }
        if guards && passes & FIXED != 0 && !self.blocks.is_empty() {
            self.fold_simple_diamonds();
        }
        if passes & (IDIOMS | DEAD) == (IDIOMS | DEAD) {
            self.retype_float_joins();
            if !self.whole_quad.is_empty() {
                self.fold_quad_derivatives();
            }
        }
        if self.fast_fp && passes & (FOLD | DEAD) == (FOLD | DEAD) {
            // [`FAST`], as vodka orders it: products and sums as
            // multiply-adds, then the legacy products that the bounds of
            // their factors make plain, and the guards that leaves needless.
            self.contract_non_strict_fmad();
            if self.simplify_nextgen_idioms() {
                self.drop_dead();
            }
            let mut plain = false;
            for _ in 0..3 {
                if !self.simplify_legacy_muls() {
                    break;
                }
                plain = true;
                self.drop_dead();
            }
            if plain && passes & GUARDS != 0 && !self.blocks.is_empty() {
                let mut fewer = false;
                for _ in 0..2 {
                    if !self.remove_guarded_selects() {
                        break;
                    }
                    fewer = true;
                }
                if fewer {
                    self.simplify_select_trees();
                }
            }
        }
        if guards {
            self.fold_scaled_integer_guards();
            self.merge_linear_blocks();
        }
        if passes & WIDE != 0 {
            self.reassociate_aligned_add_or();
            self.widen_regions(cfg.wide_shifted_loads);
            self.coalesce_raw_reads();
            if passes & DEAD != 0 {
                if self.forward_raw_lanes() {
                    self.drop_dead();
                }
                self.narrow_raw_loads();
            }
        }
        if passes & GUARDS != 0 && passes & (REUSE | FIXED) != 0 {
            // Retyping and widening can expose matches after the first walk.
            self.merge(passes & (REUSE | FIXED), cfg);
        }
        if passes & DEAD != 0 {
            self.drop_dead();
            if passes & WAVES != 0 {
                self.dedup_barriers();
                self.narrow_barrier_modes();
            }
            if passes & (REUSE | REGISTERS) == (REUSE | REGISTERS)
                && cfg.sink_remat != SinkRematMode::None
                && !self.blocks.is_empty()
            {
                self.sink_and_rematerialize(cfg.sink_remat);
                self.drop_dead();
            }
            if passes & (REUSE | REGISTERS) == (REUSE | REGISTERS) && !self.blocks.is_empty() {
                self.relieve_pressure();
            }
            // Last, so that no pass after it finds a value moved from
            // where it merged or folded it.
            if passes & REUSE != 0 && self.gfx_reg() {
                self.sink_stage_inputs();
                self.local_inputs();
            }
            if PRESSURE_MEASURED.load(std::sync::atomic::Ordering::Relaxed) {
                let held = self.peak_live_scalars() as u32;
                PRESSURE_SEEN.with(|c| {
                    let [ran, before, _] = c.get();
                    c.set([ran, before, held]);
                });
            }
        } else if passes
            & (FOLD | LOADS | FIXED | INT_RANGE | WIDE | DOM_LOADS | IDIOMS | GUARDS | WAVES)
            != 0
        {
            // A call folded or merged away can be an intrinsic's last: its
            // declaration alone is invalid.
            self.drop_unused_functions();
        }
    }

    /// Per function: what a call of it does.
    pub(super) fn effects(&self) -> Vec<Effect> {
        self.funcs.iter().map(effect).collect()
    }

    /// The blocks reached from the entry.
    pub(super) fn reached(&self) -> Vec<bool> {
        let mut seen = vec![false; self.blocks.len()];
        if self.blocks.is_empty() {
            return seen;
        }
        let mut stack = vec![0usize];
        seen[0] = true;
        while let Some(b) = stack.pop() {
            for &s in successors(self.blocks[b].term).iter() {
                if !seen[s] {
                    seen[s] = true;
                    stack.push(s);
                }
            }
        }
        seen
    }

    fn dominator_tree(&self) -> Tree {
        let n = self.blocks.len();
        let succs = |b: usize| successors(self.blocks[b].term);
        // Reverse postorder, as `write` lays the blocks out.
        let mut seen = vec![false; n];
        let mut post = Vec::new();
        let mut stack = vec![(0usize, 0usize)];
        seen[0] = true;
        while let Some(top) = stack.last_mut() {
            let (b, k) = *top;
            top.1 += 1;
            match succs(b).get(k) {
                Some(&s) if !seen[s] => {
                    seen[s] = true;
                    stack.push((s, 0));
                }
                Some(_) => {}
                None => {
                    post.push(b);
                    stack.pop();
                }
            }
        }
        post.reverse();
        let order = post;
        let mut number = vec![usize::MAX; n];
        for (k, &b) in order.iter().enumerate() {
            number[b] = k;
        }
        let mut preds = vec![Vec::new(); n];
        for &b in &order {
            for &s in succs(b).iter() {
                preds[s].push(b);
            }
        }
        // Immediate dominators (Cooper, Harvey and Kennedy's iteration).
        let mut idom = vec![usize::MAX; n];
        idom[0] = 0;
        let mut changed = true;
        while changed {
            changed = false;
            for &b in &order[1..] {
                let mut new = usize::MAX;
                for &p in &preds[b] {
                    if idom[p] == usize::MAX {
                        continue;
                    }
                    if new == usize::MAX {
                        new = p;
                        continue;
                    }
                    let (mut x, mut y) = (p, new);
                    while x != y {
                        while number[x] > number[y] {
                            x = idom[x];
                        }
                        while number[y] > number[x] {
                            y = idom[y];
                        }
                    }
                    new = x;
                }
                if idom[b] != new {
                    idom[b] = new;
                    changed = true;
                }
            }
        }
        let mut children = vec![Vec::new(); n];
        let mut depth = vec![0; n];
        for &b in &order[1..] {
            children[idom[b]].push(b);
            depth[b] = depth[idom[b]] + 1;
        }
        Tree {
            order,
            children,
            preds,
            idom,
            depth,
        }
    }

    /// Notes that `v` (an i1) is `holds` in the block being walked, and what
    /// follows from it for the values `v` was made of.
    fn learn(&self, v: V, holds: bool, facts: &mut Facts, learned: &mut Learned, depth: u32) {
        let V::Inst(i) = v else { return };
        if facts.bits.contains_key(&v) {
            return;
        }
        facts.bits.insert(v, holds);
        learned.bits.push(v);
        if depth == 0 {
            return;
        }
        match self.insts[i as usize].op {
            // Both terms of an `and` that holds hold; neither of an `or`
            // that does not.
            Op::Bin(Bin::And, a, b) if holds => {
                self.learn(a, true, facts, learned, depth - 1);
                self.learn(b, true, facts, learned, depth - 1);
            }
            Op::Bin(Bin::Or, a, b) if !holds => {
                self.learn(a, false, facts, learned, depth - 1);
                self.learn(b, false, facts, learned, depth - 1);
            }
            Op::Bin(Bin::Or, a, b) if facts.pairs => facts.record_or_pair(a, b, learned),
            Op::Bin(Bin::Xor, a, b) => {
                let (x, k) = match (self.int_k(a), self.int_k(b)) {
                    (None, Some((1, k))) => (a, k),
                    (Some((1, k)), None) => (b, k),
                    _ => return,
                };
                self.learn(x, holds != (k != 0), facts, learned, depth - 1);
            }
            // A select of bits with a constant side is an `and` or an `or`
            // of its condition (or its opposite) and the other side.
            Op::Select(c, t, f)
                if facts.pairs && self.int_bits(self.insts[i as usize].ty) == Some(1) =>
            {
                let kt = self.int_k(t).map(|k| k.1);
                let kf = self.int_k(f).map(|k| k.1);
                if holds {
                    if kt == Some(0) {
                        self.learn(c, false, facts, learned, depth - 1);
                        self.learn(f, true, facts, learned, depth - 1);
                    } else if kf == Some(0) {
                        self.learn(c, true, facts, learned, depth - 1);
                        self.learn(t, true, facts, learned, depth - 1);
                    } else if kt == Some(1) {
                        facts.record_or_pair(c, f, learned);
                    }
                } else if kt == Some(1) {
                    self.learn(c, false, facts, learned, depth - 1);
                    self.learn(f, false, facts, learned, depth - 1);
                } else if kf == Some(1) {
                    self.learn(c, true, facts, learned, depth - 1);
                    self.learn(t, false, facts, learned, depth - 1);
                } else if kt == Some(0)
                    && let Some(nf) = self.bool_not(f)
                {
                    facts.record_or_pair(c, nf, learned);
                }
            }
            // The opposite comparison of the same operands.
            Op::Cmp(p, a, b) => {
                let key = (opposite(p), a, b);
                if let std::collections::hash_map::Entry::Vacant(e) = facts.compares.entry(key) {
                    e.insert(!holds);
                    learned.compares.push(key);
                }
            }
            _ => {}
        }
    }

    /// What the instruction `i` is where one of each pair of `facts` holds:
    /// an `or` of a pair is `yes`, and a select between `t` and a value
    /// that is `t` where the other of the condition's pair holds is `t`.
    fn fold_with_facts(&self, facts: &Facts, i: u32, yes: V) -> Option<V> {
        if facts.or_pairs.is_empty() {
            return None;
        }
        match self.insts[i as usize].op {
            Op::Bin(Bin::Or, a, b) if facts.has_or_pair(a, b) => Some(yes),
            Op::Select(c, t, f) => {
                let V::Inst(fi) = f else { return None };
                match self.insts[fi as usize].op {
                    Op::Bin(Bin::And, p, q)
                        if (p == t && facts.has_or_pair(c, q))
                            || (q == t && facts.has_or_pair(c, p)) =>
                    {
                        Some(t)
                    }
                    Op::Select(c2, t2, _) if t2 == t && facts.has_or_pair(c, c2) => Some(t),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn int_bits(&self, ty: Ty) -> Option<u32> {
        match self.types[ty.0 as usize] {
            TypeDef::Int(bits) => Some(bits),
            _ => None,
        }
    }

    /// An integer constant's width and value (the bits of that width).
    fn int_k(&self, v: V) -> Option<(u32, u64)> {
        let V::Const(i) = v else { return None };
        let (ty, Const::Int(x)) = &self.consts[i as usize] else {
            return None;
        };
        let bits = self.int_bits(*ty)?;
        Some((bits, *x as u64 & mask(bits)))
    }

    /// The value of a 32-bit float that is a constant, given as one or as a
    /// cast of an integer constant.
    pub(crate) fn float_k(&self, v: V) -> Option<f32> {
        let (v, cast) = match v {
            V::Inst(i) => match self.insts[i as usize].op {
                Op::Cast(Cast::Bitcast, x) => (x, true),
                _ => return None,
            },
            _ => (v, false),
        };
        let V::Const(i) = v else { return None };
        match &self.consts[i as usize].1 {
            Const::Float(bits) if !cast => Some(f32::from_bits(*bits)),
            Const::Int(_) if cast => {
                let (bits, x) = self.int_k(v)?;
                (bits == 32).then_some(f32::from_bits(x as u32))
            }
            _ => None,
        }
    }

    /// Whether `v` is taken as a number and no infinity (`TEMPO_LEGACY_FINITE`, from Darner's
    /// `assumed_finite`): a finite constant, a constant buffer, texture or buffer read, a sum,
    /// product or select of such values (an overflow to infinity taken not to happen), or
    /// another lane's copy of one; `depth` instructions deep at most. An assumption, not a
    /// proof: a float texture or buffer can hold an infinity or NaN.
    pub(crate) fn assumed_finite(&self, v: V, depth: u32) -> bool {
        if self.float_k(v).is_some_and(f32::is_finite) {
            return true;
        }
        let (Some(depth), V::Inst(i)) = (depth.checked_sub(1), v) else {
            return false;
        };
        let of = |x: V| self.assumed_finite(x, depth);
        let opcode = |args: &[V]| args.first().and_then(|a| self.int_k(*a)).map(|k| k.1);
        let inst = &self.insts[i as usize];
        // (integer arithmetic on a float's bits makes any bits)
        let float = self.int_bits(inst.ty).is_none();
        match &inst.op {
            Op::Cast(Cast::Bitcast, x) => of(*x),
            Op::Extract(V::Inst(j), _) => match &self.insts[*j as usize].op {
                // cbufferLoadLegacy; sample, load and gather; bufferLoad, rawBufferLoad
                Op::Call(_, args) => matches!(opcode(args), Some(59..=66 | 73 | 68 | 139)),
                _ => false,
            },
            Op::Bin(Bin::Mul | Bin::Add | Bin::Sub, a, b) if float => of(*a) && of(*b),
            Op::Select(_, a, b) => of(*a) && of(*b),
            // WaveReadLaneAt/First, QuadReadLaneAt, QuadOp: a lane read moves a value, it makes none.
            Op::Call(_, args)
                if args.len() >= 2 && matches!(opcode(args), Some(117 | 118 | 122 | 123)) =>
            {
                of(args[1])
            }
            _ => false,
        }
    }

    /// The constant `x` of the integer type `ty`, kept sign-extended as
    /// [`Module::i32`] and [`Module::bool`] keep theirs.
    fn k(&mut self, ty: Ty, bits: u32, x: u64) -> V {
        self.int_const(ty, signed(bits, x & mask(bits)))
    }

    /// The value instruction `i` is known to have without it, if any: a
    /// constant or an earlier value. May instead give `i` simpler operands
    /// (`changed` says so).
    fn simplify(&mut self, i: u32, changed: &mut bool) -> Option<V> {
        let ty = self.insts[i as usize].ty;
        match self.insts[i as usize].op {
            Op::Bin(op, a, b) => {
                // Floats: `x + 0.0`, `x * 1.0` and the like are not `x` for
                // every `x` (a negative zero, a signalling NaN).
                let bits = self.int_bits(ty)?;
                let (ka, kb) = (self.int_k(a).map(|k| k.1), self.int_k(b).map(|k| k.1));
                let all = mask(bits);
                if let (Some(x), Some(y)) = (ka, kb) {
                    // A shift by the width or more and a division by zero
                    // have no defined result: left as they are.
                    let amount = u32::try_from(y).ok().filter(|&y| y < bits);
                    let r = match op {
                        Bin::Add => x.wrapping_add(y),
                        Bin::Sub => x.wrapping_sub(y),
                        Bin::Mul => x.wrapping_mul(y),
                        Bin::And => x & y,
                        Bin::Or => x | y,
                        Bin::Xor => x ^ y,
                        Bin::Shl => x << amount?,
                        Bin::LShr => x >> amount?,
                        Bin::AShr => (signed(bits, x) >> amount?) as u64,
                        Bin::UDiv if y != 0 => x / y,
                        Bin::URem if y != 0 => x % y,
                        _ => return None,
                    };
                    return Some(self.k(ty, bits, r));
                }
                match (op, ka, kb) {
                    (
                        Bin::Add | Bin::Sub | Bin::Or | Bin::Xor | Bin::Shl | Bin::LShr | Bin::AShr,
                        _,
                        Some(0),
                    ) => Some(a),
                    (Bin::Add | Bin::Or | Bin::Xor, Some(0), _) => Some(b),
                    (Bin::Mul | Bin::UDiv, _, Some(1)) => Some(a),
                    (Bin::Mul, Some(1), _) => Some(b),
                    (Bin::Mul | Bin::And, _, Some(0)) => Some(b),
                    (Bin::Mul | Bin::And, Some(0), _) => Some(a),
                    (Bin::And, _, Some(m)) if m == all => Some(a),
                    (Bin::And, Some(m), _) if m == all => Some(b),
                    (Bin::Or, _, Some(m)) if m == all => Some(b),
                    (Bin::Or, Some(m), _) if m == all => Some(a),
                    (Bin::And | Bin::Or, _, _) if a == b => Some(a),
                    _ => None,
                }
            }
            Op::Cmp(p, a, b) if p <= pred::TRUE => {
                // Two float constants compare one way (`v_mul_legacy` asks
                // whether its constant factor is zero).
                let (V::Const(x), V::Const(y)) = (a, b) else {
                    return None;
                };
                let (Const::Float(x), Const::Float(y)) =
                    (&self.consts[x as usize].1, &self.consts[y as usize].1)
                else {
                    return None;
                };
                let (x, y) = (f32::from_bits(*x), f32::from_bits(*y));
                let unordered = x.is_nan() || y.is_nan();
                // Bits 0-2 of a predicate: equal, greater, less; bit 3:
                // or unordered.
                let holds = if unordered {
                    p & 8 != 0
                } else {
                    (p & 1 != 0 && x == y) || (p & 2 != 0 && x > y) || (p & 4 != 0 && x < y)
                };
                Some(self.bool(holds))
            }
            Op::Cmp(p, a, b) => {
                if !(pred::EQ..=pred::SLE).contains(&p) {
                    return None;
                }
                let holds = |x: u64, y: u64, bits: u32| {
                    let (sx, sy) = (signed(bits, x), signed(bits, y));
                    match p {
                        pred::EQ => x == y,
                        pred::NE => x != y,
                        pred::IUGT => x > y,
                        pred::IUGE => x >= y,
                        pred::IULT => x < y,
                        pred::IULE => x <= y,
                        pred::SGT => sx > sy,
                        pred::SGE => sx >= sy,
                        pred::SLT => sx < sy,
                        _ => sx <= sy,
                    }
                };
                if let (Some((bits, x)), Some((_, y))) = (self.int_k(a), self.int_k(b)) {
                    return Some(self.bool(holds(x, y, bits)));
                }
                if a == b {
                    return Some(self.bool(holds(0, 0, 32)));
                }
                // A bit widened and tested again is the bit.
                if p == pred::NE
                    && self.int_k(b).is_some_and(|k| k.1 == 0)
                    && let V::Inst(z) = a
                    && let Op::Cast(Cast::ZExt, x) = self.insts[z as usize].op
                    && self.type_of(x) == ty
                {
                    return Some(x);
                }
                None
            }
            Op::Select(c, mut t, mut f) => {
                if let Some((_, c)) = self.int_k(c) {
                    return Some(if c != 0 { t } else { f });
                }
                // Under the same condition an inner select is one of its
                // operands (two guarded writes of one register in a row).
                let mut inner = false;
                while let V::Inst(x) = t
                    && let Op::Select(c2, t2, _) = self.insts[x as usize].op
                    && c2 == c
                {
                    (t, inner) = (t2, true);
                }
                while let V::Inst(x) = f
                    && let Op::Select(c2, _, f2) = self.insts[x as usize].op
                    && c2 == c
                {
                    (f, inner) = (f2, true);
                }
                if t == f {
                    return Some(t);
                }
                if self.int_bits(ty) == Some(1)
                    && self.int_k(t).is_some_and(|k| k.1 == 1)
                    && self.int_k(f).is_some_and(|k| k.1 == 0)
                {
                    return Some(c);
                }
                if inner {
                    self.insts[i as usize].op = Op::Select(c, t, f);
                    *changed = true;
                }
                None
            }
            Op::Cast(op, x) => {
                let from = self.type_of(x);
                let through = match x {
                    V::Inst(y) => match self.insts[y as usize].op {
                        Op::Cast(op2, z) => Some((op2, z)),
                        _ => None,
                    },
                    _ => None,
                };
                match op {
                    Cast::Bitcast => {
                        if from == ty {
                            return Some(x);
                        }
                        // There and back: the bits are the same.
                        if let Some((Cast::Bitcast, z)) = through
                            && self.type_of(z) == ty
                        {
                            return Some(z);
                        }
                        let V::Const(c) = x else { return None };
                        let to_float = matches!(self.types[ty.0 as usize], TypeDef::Float);
                        match self.consts[c as usize].1 {
                            Const::Int(bits) if to_float && self.int_bits(from) == Some(32) => {
                                Some(self.f32(bits as u32))
                            }
                            Const::Float(bits) if self.int_bits(ty) == Some(32) => {
                                Some(self.int_const(ty, i64::from(bits as i32)))
                            }
                            _ => None,
                        }
                    }
                    Cast::ZExt | Cast::SExt | Cast::Trunc => {
                        let to = self.int_bits(ty)?;
                        if let Some((bits, k)) = self.int_k(x) {
                            let k = if op == Cast::SExt {
                                signed(bits, k) as u64
                            } else {
                                k
                            };
                            return Some(self.k(ty, to, k));
                        }
                        // Widened and narrowed again.
                        if op == Cast::Trunc
                            && let Some((Cast::ZExt | Cast::SExt, z)) = through
                            && self.type_of(z) == ty
                        {
                            return Some(z);
                        }
                        None
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// What kind of instruction `i` is for merging.
    fn class(&self, effects: &[Effect], i: u32) -> Effect {
        match &self.insts[i as usize].op {
            Op::Bin(..)
            | Op::Cast(..)
            | Op::Cmp(..)
            | Op::Select(..)
            | Op::Extract(..)
            | Op::Gep(..) => Effect::Pure,
            Op::Load(p) => {
                // A constant table reads the same whatever is stored.
                let base = match *p {
                    V::Inst(g) => match &self.insts[g as usize].op {
                        Op::Gep(_, base, _) => *base,
                        _ => *p,
                    },
                    _ => *p,
                };
                match base {
                    V::Global(g) if self.globals[g as usize].init.is_some() => Effect::Pure,
                    _ => Effect::Reads,
                }
            }
            Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => Effect::Writes,
            Op::Phi(_) => Effect::Lanes,
            // (a fold of this walk can have declared the function after the
            // table was made)
            Op::Call(f, _) => effects
                .get(*f as usize)
                .copied()
                .unwrap_or_else(|| effect(&self.funcs[*f as usize])),
        }
    }

    /// Whether the program holds a store to a buffer or an atomic (texture
    /// stores change no buffer).
    fn stores_to_buffers(&self) -> bool {
        self.blocks.iter().flat_map(|blk| &blk.body).any(|&i| {
            let Op::Call(f, _) = &self.insts[i as usize].op else {
                return false;
            };
            let name = self.funcs[*f as usize].name.as_str();
            let name = name.strip_prefix("dx.op.").unwrap_or(name);
            name.starts_with("bufferStore")
                || name.starts_with("rawBufferStore")
                || name.starts_with("atomic")
        })
    }

    /// [`FIXED`]: whether `i` reads a buffer the program cannot change:
    /// any buffer read where the program stores to none (`every`), else a
    /// read of one of the host's own tables, which no view of the title's
    /// lies in.
    fn fixed_read(&self, i: u32, every: bool) -> bool {
        let call = |v: V, name: &str| -> Option<&[V]> {
            let V::Inst(a) = v else { return None };
            let Op::Call(f, args) = &self.insts[a as usize].op else {
                return None;
            };
            (self.funcs[*f as usize].name == name).then_some(&args[..])
        };
        let Op::Call(f, args) = &self.insts[i as usize].op else {
            return false;
        };
        let name = self.funcs[*f as usize].name.as_str();
        let name = name.strip_prefix("dx.op.").unwrap_or(name);
        if !(name.starts_with("rawBufferLoad") || name.starts_with("bufferLoad")) {
            return false;
        }
        if every {
            return true;
        }
        // The handle's binding: (first, last, space, class), class 0 an SRV.
        let binding = || -> Option<bool> {
            let annotated = call(*args.get(1)?, "dx.op.annotateHandle")?;
            let made = call(*annotated.get(1)?, "dx.op.createHandleFromBinding")?;
            let V::Const(bind) = *made.get(1)? else {
                return None;
            };
            let Const::Aggregate(fields) = &self.consts[bind as usize].1 else {
                return None;
            };
            let field = |n: usize| match self.consts[*fields.get(n)? as usize].1 {
                Const::Int(x) => Some(x as u64 & 0xffff_ffff),
                _ => None,
            };
            let tables = [SLOT_TABLES, SLOT_SHIFTS, SLOT_STRIDES].map(u64::from);
            Some(
                tables.contains(&field(0)?)
                    && field(2)? == u64::from(ROOT_CBV_SPACE)
                    && field(3)? == 0,
            )
        };
        binding().unwrap_or(false)
    }

    fn key(&self, i: u32) -> Option<Key> {
        self.key_of(&self.insts[i as usize])
    }

    /// What makes `inst` the same value as another (`None`: nothing does).
    fn key_of(&self, inst: &Inst) -> Option<Key> {
        Some(match &inst.op {
            Op::Bin(op, a, b) => {
                // Integer sums, products and bit operations whichever way
                // round; float ones as written (which NaN an operation of
                // two NaNs gives is the hardware's choice by operand).
                // ([`FAST`]: float sums and products too.)
                let commutes = matches!(op, Bin::Add | Bin::Mul | Bin::And | Bin::Or | Bin::Xor)
                    && (self.int_bits(inst.ty).is_some()
                        || (self.fast_fp
                            && matches!(op, Bin::Add | Bin::Mul)
                            && matches!(self.types[inst.ty.0 as usize], TypeDef::Float)));
                let (a, b) = if commutes && b < a {
                    (*b, *a)
                } else {
                    (*a, *b)
                };
                Key::Bin(*op as u8, a, b)
            }
            Op::Cast(op, v) => Key::Cast(*op as u8, inst.ty, *v),
            Op::Cmp(p, a, b) => Key::Cmp(*p, *a, *b),
            Op::Select(c, t, f) => Key::Select(*c, *t, *f),
            Op::Extract(a, n) => Key::Extract(*a, *n),
            Op::Call(f, args) => {
                let mut args = args.clone();
                // [`FAST`]: a float maximum, minimum or multiply-add with its
                // first two operands whichever way round (vodka's `key_of`).
                if self.fast_fp && args.len() >= 3 && args[2] < args[1] {
                    let name = self.funcs[*f as usize].name.as_str();
                    let opcode = self.int_value(args[0]);
                    if matches!(
                        (name, args.len(), opcode),
                        ("dx.op.binary.f32", 3, Some(35 | 36))
                            | ("dx.op.tertiary.f32", 4, Some(46))
                    ) {
                        args.swap(1, 2);
                    }
                }
                Key::Call(*f, args)
            }
            Op::Gep(ty, p, idx) => Key::Gep(*ty, *p, idx.clone()),
            Op::Load(p) => Key::Load(*p),
            _ => return None,
        })
    }

    /// [`FOLD`], [`REUSE`], [`FACTS`], [`LOADS`] and [`FIXED`]: one walk over the
    /// dominator tree, over the blocks `cfg.cse` says, with [`DOM_LOADS`]
    /// where `cfg` has it. Returns whether anything changed.
    fn merge(&mut self, passes: u32, cfg: OptConfig) -> bool {
        if self.blocks.is_empty() {
            return false;
        }
        let effects = self.effects();
        let tree = self.dominator_tree();
        let immutable_reads = passes & (FIXED | IDIOMS) != 0 && !self.stores_to_buffers();
        let fixed = (passes & FIXED != 0).then_some(immutable_reads);
        // [`IDIOMS`]: by instruction, one value in every lane (the block's
        // instructions so far; a join is not followed).
        let mut uniform = (passes & IDIOMS != 0).then(|| vec![false; self.insts.len()]);
        let regions = (passes & DOM_LOADS != 0 && cfg.dom_loads)
            .then(|| self.memory_regions(&tree, &effects));
        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut changed = false;
        // Joins of one value: until none is left (one gone can leave
        // another with one value).
        if passes & FOLD != 0 {
            let mut again = true;
            while again {
                again = false;
                for &b in &tree.order {
                    for &p in &self.blocks[b].phis {
                        if repl[p as usize].is_some() {
                            continue;
                        }
                        let Op::Phi(incoming) = &self.insts[p as usize].op else {
                            continue;
                        };
                        let mut one = None;
                        let mut same = true;
                        for &(v, _) in incoming {
                            let v = resolve(&repl, v);
                            if v == V::Inst(p) {
                                continue;
                            }
                            match one {
                                None => one = Some(v),
                                Some(o) if o == v => {}
                                Some(_) => same = false,
                            }
                        }
                        if let (true, Some(v)) = (same, one) {
                            repl[p as usize] = Some(v);
                            again = true;
                            changed = true;
                        }
                    }
                }
            }
        }
        // The values every path to the block being walked has computed
        // (those of the blocks above it in the tree, and its own so far).
        let mut known: HashMap<Key, V> = HashMap::new();
        // Those of the block being walked that `cfg.cse` keeps to it.
        let mut local_known: HashMap<Key, V> = HashMap::new();
        // The raw reads of read-only views above, by their stretch.
        let mut known_dom_loads: HashMap<Key, V> = HashMap::new();
        // The reads of the block being walked since its last store.
        let mut read: HashMap<Key, V> = HashMap::new();
        let mut facts = Facts {
            pairs: passes & PAIRS != 0,
            ..Facts::default()
        };
        let (yes, no) = (self.bool(true), self.bool(false));
        enum Step {
            Enter(usize),
            Leave(Vec<Key>, Vec<Key>, Learned),
        }
        let mut steps = vec![Step::Enter(0)];
        while let Some(step) = steps.pop() {
            let b = match step {
                Step::Enter(b) => b,
                Step::Leave(keys, dom_keys, learned) => {
                    for k in keys {
                        known.remove(&k);
                    }
                    for k in dom_keys {
                        known_dom_loads.remove(&k);
                    }
                    for v in learned.bits {
                        facts.bits.remove(&v);
                    }
                    for k in learned.compares {
                        facts.compares.remove(&k);
                    }
                    for k in learned.or_pairs {
                        facts.or_pairs.remove(&k);
                    }
                    continue;
                }
            };
            let mut added = Vec::new();
            let mut dom_added = Vec::new();
            // Reached from one block alone, by one side of its branch: the
            // condition is that side's, here and in every block below.
            let mut learned = Learned::default();
            if passes & FACTS != 0
                && let [p] = tree.preds[b][..]
                && let Some(Term::CondBr(c, t, f)) = self.blocks[p].term
                && t != f
            {
                self.learn(resolve(&repl, c), b == t, &mut facts, &mut learned, 8);
            }
            let known_bit = |facts: &Facts, v: V| match facts.bits.get(&v) {
                Some(true) => yes,
                Some(false) => no,
                None => v,
            };
            let mut region = regions.as_ref().map_or(0, |r| r[b]);
            local_known.clear();
            read.clear();
            // Two joins of the same values from the same blocks are one.
            if passes & REUSE != 0 && self.blocks[b].phis.len() > 1 {
                let mut joins: HashMap<Vec<(usize, V)>, V> = HashMap::new();
                for &p in &self.blocks[b].phis {
                    if repl[p as usize].is_some() {
                        continue;
                    }
                    let ty = self.insts[p as usize].ty;
                    let Op::Phi(incoming) = &self.insts[p as usize].op else {
                        continue;
                    };
                    let mut key: Vec<(usize, V)> = incoming
                        .iter()
                        .map(|&(v, from)| (from, resolve(&repl, v)))
                        .collect();
                    key.sort();
                    // The type too: an undefined value of one type is not
                    // that of another.
                    key.push((ty.0 as usize, V::Global(u32::MAX)));
                    match joins.get(&key) {
                        Some(&first) => {
                            repl[p as usize] = Some(first);
                            changed = true;
                        }
                        None => {
                            joins.insert(key, V::Inst(p));
                        }
                    }
                }
            }
            let body = std::mem::take(&mut self.blocks[b].body);
            let mut kept = Vec::with_capacity(body.len());
            for i in body {
                map_operands(&mut self.insts[i as usize].op, |v| {
                    let v = resolve(&repl, v);
                    let bit = known_bit(&facts, v);
                    changed |= bit != v;
                    bit
                });
                if let Op::Cmp(p, x, y) = self.insts[i as usize].op
                    && let Some(&holds) = facts.compares.get(&(p, x, y))
                {
                    repl[i as usize] = Some(if holds { yes } else { no });
                    changed = true;
                    continue;
                }
                if passes & FOLD != 0
                    && self.fast_fp
                    && let Some(v) = self.simplify_fast(i, &mut changed)
                {
                    repl[i as usize] = Some(v);
                    changed = true;
                    continue;
                }
                if passes & FOLD != 0
                    && let Some(v) = if passes & GUARDS != 0 {
                        self.simplify_further(i, &mut changed)
                    } else {
                        self.simplify(i, &mut changed)
                    }
                {
                    repl[i as usize] = Some(v);
                    changed = true;
                    continue;
                }
                if let Some(v) = self.fold_with_facts(&facts, i, yes) {
                    repl[i as usize] = Some(v);
                    changed = true;
                    continue;
                }
                if passes & INT_RANGE != 0
                    && let Some(v) = self.simplify_integer(i, &mut changed)
                {
                    repl[i as usize] = Some(v);
                    changed = true;
                    continue;
                }
                if passes & FLOATS != 0
                    && let Some(v) = self.simplify_float(i, &mut changed)
                {
                    repl[i as usize] = Some(v);
                    changed = true;
                    continue;
                }
                if let Some(uniform) = &mut uniform {
                    if let Some(v) = self.fold_idiom(i, uniform, &mut changed) {
                        repl[i as usize] = Some(v);
                        changed = true;
                        continue;
                    }
                    uniform[i as usize] = self.uniform_inst(i, uniform, immutable_reads);
                }
                let class = self.class(&effects, i);
                let unchanging = match class {
                    Effect::Pure => passes & REUSE != 0,
                    Effect::Reads => fixed.is_some_and(|every| self.fixed_read(i, every)),
                    _ => false,
                };
                if unchanging {
                    let keep_local = match cfg.cse {
                        CseScope::AllCrossBlock => false,
                        CseScope::NoFixedCrossBlock => {
                            class == Effect::Reads || self.is_host_table_or_extract(i)
                        }
                        CseScope::LocalPressureOps => {
                            class == Effect::Reads || self.is_pressure_local_op(i)
                        }
                        CseScope::AllBlockLocal => true,
                    };
                    if let Some(key) = self.key(i) {
                        if keep_local {
                            if let Some(&first) = local_known.get(&key) {
                                repl[i as usize] = Some(first);
                                changed = true;
                                continue;
                            }
                            local_known.insert(key, V::Inst(i));
                        } else {
                            if let Some(&first) = known.get(&key) {
                                repl[i as usize] = Some(first);
                                changed = true;
                                continue;
                            }
                            known.insert(key.clone(), V::Inst(i));
                            added.push(key);
                        }
                    }
                } else if regions.is_some()
                    && class == Effect::Reads
                    && let Some(key) = self.raw_srv_key(i, region)
                {
                    if let Some(&first) = known_dom_loads.get(&key) {
                        repl[i as usize] = Some(first);
                        changed = true;
                        continue;
                    }
                    known_dom_loads.insert(key.clone(), V::Inst(i));
                    dom_added.push(key);
                }
                // Reads of memory, and wave operations (the same lanes run
                // the whole block): the block's own earlier one.
                if passes & LOADS != 0
                    && matches!(class, Effect::Reads | Effect::Lanes)
                    && let Some(key) = self.key(i)
                {
                    if let Some(&first) = read.get(&key) {
                        repl[i as usize] = Some(first);
                        changed = true;
                        continue;
                    }
                    read.insert(key, V::Inst(i));
                }
                if class == Effect::Writes {
                    region = self.blocks.len() + i as usize;
                    read.clear();
                }
                kept.push(i);
            }
            self.blocks[b].body = kept;
            if let Some(Term::CondBr(c, t, f)) = self.blocks[b].term {
                let c = known_bit(&facts, resolve(&repl, c));
                self.blocks[b].term = Some(Term::CondBr(c, t, f));
            }
            steps.push(Step::Leave(added, dom_added, learned));
            for &c in tree.children[b].iter().rev() {
                steps.push(Step::Enter(c));
            }
        }
        if !changed {
            return false;
        }
        // Everything that read a replaced value reads its replacement
        // (joins read values from blocks walked after them).
        for blk in &mut self.blocks {
            blk.phis.retain(|&p| repl[p as usize].is_none());
            if let Some(Term::CondBr(c, t, f)) = blk.term {
                blk.term = Some(Term::CondBr(resolve(&repl, c), t, f));
            }
        }
        let (blocks, insts) = (&self.blocks, &mut self.insts);
        for blk in blocks {
            for &i in blk.phis.iter().chain(&blk.body) {
                map_operands(&mut insts[i as usize].op, |v| resolve(&repl, v));
            }
        }
        true
    }

    /// [`FOLD`]: a branch on a constant goes one way. The side not taken
    /// loses the branching block's values at its joins, and so do the joins
    /// of blocks that nothing reaches any more. Returns whether a branch
    /// changed.
    fn prune(&mut self) -> bool {
        let mut changed = false;
        for b in 0..self.blocks.len() {
            let Some(Term::CondBr(c, t, f)) = self.blocks[b].term else {
                continue;
            };
            // Both sides one block: two edges into it, left as they are.
            if t == f {
                continue;
            }
            let Some((_, k)) = self.int_k(c) else {
                continue;
            };
            let (taken, not) = if k != 0 { (t, f) } else { (f, t) };
            self.blocks[b].term = Some(Term::Br(taken));
            changed = true;
            for n in 0..self.blocks[not].phis.len() {
                let p = self.blocks[not].phis[n];
                if let Op::Phi(incoming) = &mut self.insts[p as usize].op {
                    incoming.retain(|&(_, from)| from != b);
                }
            }
        }
        if !changed {
            return false;
        }
        let reached = self.reached();
        let (blocks, insts) = (&self.blocks, &mut self.insts);
        for (_, blk) in blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for &p in &blk.phis {
                if let Op::Phi(incoming) = &mut insts[p as usize].op {
                    incoming.retain(|&(_, from)| reached[from]);
                }
            }
        }
        true
    }

    /// Whether instruction `i` must stay whatever reads it.
    fn has_effect(&self, effects: &[Effect], i: u32) -> bool {
        match &self.insts[i as usize].op {
            Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => true,
            Op::Call(f, _) => effects[*f as usize] == Effect::Writes,
            _ => false,
        }
    }

    /// [`DEAD`]: keeps the instructions with an effect, the branch
    /// conditions, and what they read, transitively; the rest leave their
    /// blocks. Blocks no branch reaches are emptied (they are not written).
    fn drop_dead(&mut self) {
        let effects = self.effects();
        self.drop_dead_insts(&effects);
        self.drop_unused_functions();
        self.drop_unused_tables();
    }

    /// [`Self::drop_dead`]'s instructions; the blocks reached.
    fn drop_dead_insts(&mut self, effects: &[Effect]) -> Vec<bool> {
        let reached = self.reached();
        let mut live = vec![false; self.insts.len()];
        let mut work: Vec<u32> = Vec::new();
        let mark = |live: &mut [bool], work: &mut Vec<u32>, v: V| {
            if let V::Inst(i) = v
                && !live[i as usize]
            {
                live[i as usize] = true;
                work.push(i);
            }
        };
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            for &i in &blk.body {
                if self.has_effect(effects, i) {
                    mark(&mut live, &mut work, V::Inst(i));
                }
            }
            if let Some(Term::CondBr(c, ..)) = blk.term {
                mark(&mut live, &mut work, c);
            }
        }
        while let Some(i) = work.pop() {
            for_each_operand(&self.insts[i as usize].op, |v| {
                mark(&mut live, &mut work, v)
            });
        }
        for (b, blk) in self.blocks.iter_mut().enumerate() {
            if reached[b] {
                blk.body.retain(|&i| live[i as usize]);
                blk.phis.retain(|&i| live[i as usize]);
            } else {
                blk.body.clear();
                blk.phis.clear();
            }
        }
        reached
    }

    fn op_of(&self, v: V) -> Option<&Op> {
        let V::Inst(i) = v else { return None };
        Some(&self.insts[i as usize].op)
    }

    /// A bound on the unsigned value of the integer `v` of `bits` bits,
    /// looking `depth` instructions back: the full range where an operation
    /// could wrap at the width or a value is not known. From vodka
    /// `crates/larp-shader/src/emit/bitcode/opt.rs` `unsigned_max`.
    fn unsigned_max(&self, v: V, bits: u32, depth: u32) -> u64 {
        if let Some((_, k)) = self.int_k(v) {
            return k;
        }
        let full = mask(bits);
        let V::Inst(i) = v else { return full };
        if depth == 0 {
            return full;
        }
        let bound = |x| self.unsigned_max(x, bits, depth - 1);
        let constant = |x| self.int_k(x).map(|(_, k)| k);
        let op = &self.insts[i as usize].op;
        match *op {
            Op::Bin(Bin::And, a, b) => {
                let a = bound(a);
                if a == 0 { 0 } else { a.min(bound(b)) }
            }
            Op::Bin(Bin::Or | Bin::Xor, a, b) => {
                // The numeric maximum is not itself a mask of possible bits.
                let possible = |x| {
                    constant(x).unwrap_or_else(|| {
                        u64::MAX.checked_shr(bound(x).leading_zeros()).unwrap_or(0)
                    })
                };
                let a = possible(a);
                if a == full {
                    full
                } else {
                    (a | possible(b)).min(full)
                }
            }
            Op::Bin(Bin::Add, a, b) => bound(a).saturating_add(bound(b)).min(full),
            Op::Bin(Bin::Mul, a, b) => bound(a).saturating_mul(bound(b)).min(full),
            Op::Bin(Bin::LShr | Bin::Shl, a, b) => {
                let Some(n) = constant(b).filter(|&n| n < u64::from(bits)) else {
                    return full;
                };
                let max = bound(a);
                if matches!(op, Op::Bin(Bin::LShr, ..)) {
                    max >> n
                } else if max <= full >> n {
                    max << n
                } else {
                    full & (full << n)
                }
            }
            Op::Cast(Cast::ZExt, x) => match self.int_bits(self.type_of(x)) {
                Some(from) => self.unsigned_max(x, from, depth - 1),
                None => full,
            },
            Op::Select(c, a, b) => {
                // (an offset in the heap view lies below its reach)
                let a = if bits == 32 && self.is_heap_view_offset(c, a) {
                    CONSTANTS_REACH
                } else {
                    bound(a)
                };
                if a == full { full } else { a.max(bound(b)) }
            }
            Op::Phi(ref incoming) if !incoming.is_empty() => {
                // A cycle reaches the depth limit and gives the full range,
                // unless a mask or clamp on the back edge bounds it.
                let mut max = 0;
                for &(x, _) in incoming {
                    max = max.max(bound(x));
                    if max == full {
                        break;
                    }
                }
                max
            }
            // A view's shift: 0, 4, 8 or 12 bytes.
            Op::Extract(..) | Op::Cast(Cast::Bitcast, _)
                if self.int_bits(self.type_of(v)) == Some(32)
                    && self.host_table_dword(v) == Some(SLOT_SHIFTS) =>
            {
                12
            }
            Op::Call(f, ref args) => {
                let name = self.funcs[f as usize].name.as_str();
                let code = args.first().and_then(|&x| self.int_value(x));
                if name == "dx.op.legacyF32ToF16" && code == Some(130) {
                    0xFFFF
                } else if name == "dx.op.tertiary.i32"
                    && code == Some(52)
                    && let Some((_, w)) = args.get(1).and_then(|&w| self.int_k(w))
                {
                    // Ubfe: as many bits as its width.
                    (1u64 << ((w as u32) & 31)) - 1
                } else if name == "dx.op.tertiary.i32"
                    && code == Some(49)
                    && let &[_, a, b, c] = args.as_slice()
                {
                    // UMad
                    bound(a)
                        .saturating_mul(bound(b))
                        .saturating_add(bound(c))
                        .min(full)
                } else if let Some((a, b)) = self.binary_i32_operands(op, 40) {
                    bound(a).min(bound(b))
                } else if let Some((a, b)) = self.binary_i32_operands(op, 39) {
                    bound(a).max(bound(b))
                } else {
                    full
                }
            }
            _ => full,
        }
    }

    /// Whether `a + b` of `bits` bits cannot wrap.
    fn add_cannot_wrap(&self, a: V, b: V, bits: u32, depth: u32) -> bool {
        self.unsigned_max(a, bits, depth)
            .checked_add(self.unsigned_max(b, bits, depth))
            .is_some_and(|max| max <= mask(bits))
    }

    /// The operands of `dx.op.binary.i32` of DXIL opcode `opcode` (39
    /// UMax, 40 UMin).
    fn binary_i32_operands(&self, op: &Op, opcode: i64) -> Option<(V, V)> {
        let Op::Call(f, args) = op else { return None };
        let [code, a, b] = args[..] else {
            return None;
        };
        (self.int_value(code) == Some(opcode) && self.funcs[*f as usize].name == "dx.op.binary.i32")
            .then_some((a, b))
    }

    /// The input and limit of a `UMin` with a constant operand.
    fn umin_limit(&self, op: &Op) -> Option<(V, u64)> {
        let (a, b) = self.binary_i32_operands(op, 40)?;
        self.int_k(b)
            .map(|(_, limit)| (a, limit))
            .or_else(|| self.int_k(a).map(|(_, limit)| (b, limit)))
    }

    /// The arguments of `v`, a call of the function `name`.
    fn call_args(&self, v: V, name: &str) -> Option<&[V]> {
        let V::Inst(i) = v else { return None };
        let Op::Call(f, args) = &self.insts[i as usize].op else {
            return None;
        };
        (self.funcs[*f as usize].name == name).then_some(&args[..])
    }

    fn undef_value(&self, v: V) -> bool {
        matches!(v, V::Const(i) if self.consts[i as usize].1 == Const::Undef)
    }

    /// The register, space and class of an annotated handle made from a
    /// binding of one register, at that register.
    fn singleton_binding(&self, handle: V) -> Option<(u64, u64, u64)> {
        let [_, made, _] = self.call_args(handle, "dx.op.annotateHandle")? else {
            return None;
        };
        let [_, V::Const(bind), index, nonuniform] =
            self.call_args(*made, "dx.op.createHandleFromBinding")?
        else {
            return None;
        };
        let Const::Aggregate(fields) = &self.consts[*bind as usize].1 else {
            return None;
        };
        let field = |i: usize| self.int_k(V::Const(*fields.get(i)?)).map(|(_, k)| k);
        if fields.len() != 4
            || self.int_k(*nonuniform) != Some((1, 0))
            || field(0)? != field(1)?
            || self.int_k(*index)?.1 != field(0)?
        {
            return None;
        }
        Some((field(0)?, field(2)?, field(3)?))
    }

    /// Whether instruction `i` is a raw read of one of the host's own
    /// tables ([`Self::host_table_slot`]): no program writes them.
    fn is_host_table_read(&self, i: u32) -> bool {
        self.raw_srv_load(i)
            .is_some_and(|(_, args, _)| self.host_table_slot(args[1]).is_some())
    }

    /// Which of the host's own tables (`SLOT_TABLES`, `SLOT_SHIFTS`,
    /// `SLOT_MEMORY`, `SLOT_STRIDES`: SRVs in [`ROOT_CBV_SPACE`]) `handle`
    /// reads, if one.
    fn host_table_slot(&self, handle: V) -> Option<u8> {
        let (register, space, class) = self.singleton_binding(handle)?;
        let register = u8::try_from(register).ok()?;
        (matches!(
            register,
            SLOT_TABLES | SLOT_SHIFTS | SLOT_MEMORY | SLOT_STRIDES
        ) && space == u64::from(ROOT_CBV_SPACE)
            && class == 0)
            .then_some(register)
    }

    /// The host table a dword `v` is read from (as an integer, or as a
    /// float's bits), if it is one: a channel the load reads.
    fn host_table_dword(&self, mut v: V) -> Option<u8> {
        if let Some(&Op::Cast(Cast::Bitcast, bits)) = self.op_of(v) {
            v = bits;
        }
        let &Op::Extract(load, lane @ 0..=3) = self.op_of(v)? else {
            return None;
        };
        let [_, handle, _, unused, mask, _] = self
            .call_args(load, "dx.op.rawBufferLoad.f32")
            .or_else(|| self.call_args(load, "dx.op.rawBufferLoad.i32"))?
        else {
            return None;
        };
        if !self.undef_value(*unused) || self.int_k(*mask)?.1 & (1 << lane) == 0 {
            return None;
        }
        self.host_table_slot(*handle)
    }

    /// Whether `v` is a word of the stage's lists (`SLOT_TABLES`), or a
    /// constant one with its top bit clear, or a choice among those.
    fn is_table_entry(&self, v: V, depth: u32) -> bool {
        if self.host_table_dword(v) == Some(SLOT_TABLES)
            || self
                .int_k(v)
                .is_some_and(|(bits, value)| bits == 32 && value >> 31 == 0)
        {
            return true;
        }
        if depth == 0 {
            return false;
        }
        match self.op_of(v) {
            Some(&Op::Select(_, a, b)) => {
                self.is_table_entry(a, depth - 1) && self.is_table_entry(b, depth - 1)
            }
            Some(Op::Phi(incoming)) => {
                !incoming.is_empty()
                    && incoming
                        .iter()
                        .all(|&(x, _)| self.is_table_entry(x, depth - 1))
            }
            _ => false,
        }
    }

    /// Whether `offset`, taken where `condition` holds, is a list word's
    /// offset in the heap view (`lower` `in_heap`: the word times 16 where
    /// its top bit is set). The host sets that bit only for bytes inside
    /// the heap view, which [`CONSTANTS_REACH`] bounds.
    fn is_heap_view_offset(&self, condition: V, offset: V) -> bool {
        let word = match self.op_of(condition) {
            Some(&Op::Cmp(pred::SLT, word, zero)) if self.int_k(zero) == Some((32, 0)) => word,
            Some(&Op::Cmp(pred::NE, tag, zero)) if self.int_k(zero) == Some((32, 0)) => {
                let Some(&Op::Bin(Bin::LShr, word, top)) = self.op_of(tag) else {
                    return false;
                };
                if self.int_k(top) != Some((32, 31)) {
                    return false;
                }
                word
            }
            _ => return false,
        };
        let Some(&Op::Bin(Bin::Shl, entry, four)) = self.op_of(offset) else {
            return false;
        };
        word == entry && self.int_k(four) == Some((32, 4)) && self.is_table_entry(word, 4)
    }

    /// A `UMax` of a sum that cannot wrap and one of its terms: the sum.
    fn nonwrapping_max_sum(&self, op: &Op) -> Option<V> {
        let (a, b) = self.binary_i32_operands(op, 39)?;
        for (sum, term) in [(a, b), (b, a)] {
            if let Some(&Op::Bin(Bin::Add, x, y)) = self.op_of(sum)
                && (term == x || term == y)
                && self.add_cannot_wrap(x, y, 32, 8)
            {
                return Some(sum);
            }
        }
        None
    }

    /// [`INT_RANGE`]: the value instruction `i` is known to have by the
    /// bounds of its operands, if any; or `i` given a simpler form
    /// (`changed` says so). From vodka's `simplify_integer`.
    fn simplify_integer(&mut self, i: u32, changed: &mut bool) -> Option<V> {
        let mut simpler = false;
        let v = self.integer_bounds(i, &mut simpler);
        if v.is_some() || simpler {
            INT_RANGE_DONE.with(|c| {
                let mut n = c.get();
                n[usize::from(v.is_none())] += 1;
                c.set(n);
            });
        }
        *changed |= simpler;
        v
    }

    /// [`Self::simplify_integer`]'s cases.
    fn integer_bounds(&mut self, i: u32, changed: &mut bool) -> Option<V> {
        let inst = &self.insts[i as usize];
        match inst.op {
            // Whether a sum that cannot wrap wrapped.
            Op::Cmp(pred::IULT, sum, base) => {
                let &Op::Bin(Bin::Add, a, b) = self.op_of(sum)? else {
                    return None;
                };
                let bits = self.int_bits(self.type_of(sum))?;
                if (base == a || base == b) && self.add_cannot_wrap(a, b, bits, 8) {
                    return Some(self.bool(false));
                }
                None
            }
            Op::Call(..) => {
                if let Some(sum) = self.nonwrapping_max_sum(&inst.op) {
                    return Some(sum);
                }
                let (x, limit) = self.umin_limit(&inst.op)?;
                if self.unsigned_max(x, 32, 6) <= limit {
                    return Some(x);
                }
                if self.int_k(x).is_some() {
                    return Some(self.k(inst.ty, 32, limit));
                }
                // A clamp of a clamp: the outer one is the tighter (were the
                // inner, the bound above would have kept the clamp's input),
                // so it clamps the input itself.
                if let V::Inst(inner) = x
                    && let Some((input, _)) = self.umin_limit(&self.insts[inner as usize].op)
                    && let Op::Call(_, args) = &mut self.insts[i as usize].op
                {
                    for arg in &mut args[1..] {
                        if *arg == x {
                            *arg = input;
                        }
                    }
                    *changed = true;
                }
                None
            }
            // A mask that clears no bit the value can have.
            Op::Bin(Bin::And, a, b) => {
                let (x, bits, k) = self
                    .int_k(b)
                    .map(|(w, k)| (a, w, k))
                    .or_else(|| self.int_k(a).map(|(w, k)| (b, w, k)))?;
                let max = self.unsigned_max(x, bits, 6);
                let possible = u64::MAX.checked_shr(max.leading_zeros()).unwrap_or(0);
                let cleared = possible & !k;
                let count = u64::BITS - cleared.leading_zeros();
                self.low_bits_zero(x, count, 4).then_some(x)
            }
            // A cast of a widening: one cast.
            Op::Cast(outer @ (Cast::Trunc | Cast::ZExt | Cast::SExt), V::Inst(inner)) => {
                let Op::Cast(extension @ (Cast::ZExt | Cast::SExt), x) =
                    self.insts[inner as usize].op
                else {
                    return None;
                };
                let cast = match outer {
                    Cast::Trunc => {
                        let to = self.int_bits(inst.ty)?;
                        let from = self.int_bits(self.type_of(x))?;
                        match to.cmp(&from) {
                            std::cmp::Ordering::Less => Cast::Trunc,
                            std::cmp::Ordering::Equal => return Some(x),
                            std::cmp::Ordering::Greater => extension,
                        }
                    }
                    Cast::SExt => extension,
                    Cast::ZExt if extension == Cast::ZExt => Cast::ZExt,
                    _ => return None,
                };
                self.insts[i as usize].op = Op::Cast(cast, x);
                *changed = true;
                None
            }
            _ => None,
        }
    }

    /// Whether the low `count` bits of the integer `v` are zero, looking
    /// `depth` instructions back. From vodka's `low_bits_zero`.
    fn low_bits_zero(&self, v: V, count: u32, depth: u32) -> bool {
        if count == 0 {
            return true;
        }
        if let Some((_, k)) = self.int_k(v) {
            return k.trailing_zeros() >= count;
        }
        if depth == 0 {
            return false;
        }
        let aligned = |x| self.low_bits_zero(x, count, depth - 1);
        match self.op_of(v) {
            Some(&Op::Bin(Bin::Shl, x, s)) => self.int_k(s).is_some_and(|(bits, s)| {
                s < u64::from(bits)
                    && self.low_bits_zero(x, count.saturating_sub(s as u32), depth - 1)
            }),
            Some(&Op::Bin(Bin::Mul, a, b)) => {
                if let Some((_, k)) = self.int_k(a) {
                    k == 0
                        || self.low_bits_zero(
                            b,
                            count.saturating_sub(k.trailing_zeros()),
                            depth - 1,
                        )
                } else if let Some((_, k)) = self.int_k(b) {
                    k == 0
                        || self.low_bits_zero(
                            a,
                            count.saturating_sub(k.trailing_zeros()),
                            depth - 1,
                        )
                } else {
                    aligned(a) || aligned(b)
                }
            }
            Some(&Op::Bin(Bin::Add | Bin::Sub | Bin::Or | Bin::Xor, a, b))
            | Some(&Op::Select(_, a, b)) => aligned(a) && aligned(b),
            Some(&Op::Bin(Bin::And, a, b)) => aligned(a) || aligned(b),
            Some(Op::Phi(incoming)) if !incoming.is_empty() => {
                incoming.iter().all(|&(inc, _)| {
                    if inc == v {
                        return true;
                    }
                    // a step of an aligned amount on the back edge
                    if let Some(&Op::Bin(Bin::Add | Bin::Sub | Bin::Or | Bin::Xor, a, b)) =
                        self.op_of(inc)
                        && ((a == v && aligned(b)) || (b == v && aligned(a)))
                    {
                        return true;
                    }
                    aligned(inc)
                })
            }
            _ => false,
        }
    }

    /// The 32-bit byte address `v` as a base and a constant added to it (or
    /// or'ed into low bits the base has clear). From vodka's
    /// `aligned_const_offset`.
    fn aligned_const_offset(&self, v: V) -> Option<(V, u32)> {
        let &Op::Bin(op, a, b) = self.op_of(v)? else {
            return None;
        };
        if !matches!(op, Bin::Add | Bin::Or) {
            return None;
        }
        let (base, k) = if let Some((32, k)) = self.int_k(b) {
            (a, k as u32)
        } else if let Some((32, k)) = self.int_k(a) {
            (b, k as u32)
        } else {
            return None;
        };
        if op == Bin::Or {
            let m = u32::BITS - k.leading_zeros();
            if m >= 32 || !self.low_bits_zero(base, m, 6) {
                return None;
            }
        }
        Some((base, k))
    }

    /// Whether the `n` dwords (1 to 4) from the 32-bit byte offset `at`
    /// lie below 2^32: then one raw load of `n` components reads what `n`
    /// loads of one dword at `at + 4k`, each wrapping at 32 bits, read. By
    /// a bound on `at`, or by its alignment (16 bytes for 3 or 4 dwords, 8
    /// for 2), or by an aligned base with a constant that keeps the dwords
    /// inside one aligned block. From vodka's `raw_chunk_cannot_wrap`
    /// (after Arkenoz #1088).
    pub(crate) fn raw_chunk_cannot_wrap(&self, at: V, n: u32) -> bool {
        if n <= 1 {
            return true;
        }
        let span = 4 * (n - 1);
        if self.unsigned_max(at, 32, 8) <= u64::from(u32::MAX - span) {
            return true;
        }
        let min_bits = if n <= 2 { 3 } else { 4 };
        if self.low_bits_zero(at, min_bits, 8) {
            return true;
        }
        if let Some((base, off)) = self.aligned_const_offset(at) {
            for bits in min_bits..=12 {
                let align = 1u32 << bits;
                if (off & (align - 1)) + 4 * n <= align && self.low_bits_zero(base, bits, 8) {
                    return true;
                }
            }
        }
        false
    }

    /// Everything that reads a value `repl` replaces reads its replacement.
    fn rewrite_values(&mut self, repl: &[Option<V>]) {
        for blk in &mut self.blocks {
            blk.phis.retain(|&p| repl[p as usize].is_none());
            if let Some(Term::CondBr(c, t, f)) = blk.term {
                blk.term = Some(Term::CondBr(resolve(repl, c), t, f));
            }
        }
        let (blocks, insts) = (&self.blocks, &mut self.insts);
        for blk in blocks {
            for &i in blk.phis.iter().chain(&blk.body) {
                map_operands(&mut insts[i as usize].op, |v| resolve(repl, v));
            }
        }
    }

    /// The function, arguments and handle source of instruction `i` if it
    /// is a raw buffer read of a read-only view (a handle annotated as a
    /// raw buffer SRV, kind 11).
    fn raw_srv_load(&self, i: u32) -> Option<(u32, &[V], V)> {
        let Op::Call(f, args) = &self.insts[i as usize].op else {
            return None;
        };
        if !self.funcs[*f as usize]
            .name
            .starts_with("dx.op.rawBufferLoad.")
        {
            return None;
        }
        let V::Inst(handle) = *args.get(1)? else {
            return None;
        };
        let Op::Call(annotate, a) = &self.insts[handle as usize].op else {
            return None;
        };
        if self.funcs[*annotate as usize].name != "dx.op.annotateHandle" {
            return None;
        }
        let V::Const(props) = *a.get(2)? else {
            return None;
        };
        let Const::Aggregate(words) = &self.consts[props as usize].1 else {
            return None;
        };
        let src = *a.get(1)?;
        (self.int_k(V::Const(*words.first()?)) == Some((32, 11))).then_some((*f, &args[..], src))
    }

    /// Whether instruction `i`, which writes, may change a buffer's bytes:
    /// not a store to the program's own memory, nor a texture store, an
    /// output or a discard.
    fn may_change_buffers(&self, i: u32) -> bool {
        match &self.insts[i as usize].op {
            Op::Store(..) => false,
            Op::Call(f, _) => {
                let name = self.funcs[*f as usize].name.as_str();
                let name = name.strip_prefix("dx.op.").unwrap_or(name);
                let name = name.split('.').next().unwrap_or(name);
                !matches!(
                    name,
                    "textureStore"
                        | "textureStoreSample"
                        | "storeOutput"
                        | "storeVertexOutput"
                        | "storePrimitiveOutput"
                        | "emitIndices"
                        | "setMeshOutputCounts"
                        | "discard"
                )
            }
            _ => true,
        }
    }

    /// An address split into its terms and a constant: a sum only where it
    /// cannot wrap, an `or` only where its constant sets bits the rest
    /// leaves clear, through clamps the bounds make needless and the view
    /// shift's guards where the sum cannot wrap.
    fn split_byte_address(&self, at: V, depth: u32, terms: &mut Vec<V>, offset: &mut u32) {
        if let Some((32, k)) = self.int_k(at) {
            *offset = offset.wrapping_add(k as u32);
            return;
        }
        if depth != 0
            && let Some(op) = self.op_of(at)
        {
            let next = depth - 1;
            if let Some((x, limit)) = self.umin_limit(op)
                && self.unsigned_max(x, 32, 8) <= limit
            {
                return self.split_byte_address(x, next, terms, offset);
            }
            if let Some(sum) = self.nonwrapping_max_sum(op) {
                return self.split_byte_address(sum, next, terms, offset);
            }
            if let Op::Select(c, _, sum) = *op
                && let Some(&Op::Cmp(pred::IULT, checked_sum, base)) = self.op_of(c)
                && sum == checked_sum
                && let Some(&Op::Bin(Bin::Add, a, b)) = self.op_of(sum)
                && (base == a || base == b)
                && self.add_cannot_wrap(a, b, 32, 8)
            {
                return self.split_byte_address(sum, next, terms, offset);
            }
            if let Op::Bin(Bin::Add, a, b) = *op
                && self.add_cannot_wrap(a, b, 32, 8)
            {
                self.split_byte_address(a, next, terms, offset);
                return self.split_byte_address(b, next, terms, offset);
            }
            if let Op::Bin(Bin::Or, a, b) = *op {
                for (base, literal) in [(a, b), (b, a)] {
                    if let Some((32, k)) = self.int_k(literal)
                        && self.low_bits_zero(base, u64::BITS - k.leading_zeros(), 6)
                    {
                        *offset = offset.wrapping_add(k as u32);
                        return self.split_byte_address(base, next, terms, offset);
                    }
                }
            }
        }
        terms.push(at);
    }

    /// The function, arguments and dwords of a raw buffer read by byte
    /// address (not by record) of 1 to 4 dwords.
    fn raw_read_args(&self, v: V) -> Option<(u32, &[V], u32)> {
        let Op::Call(f, args) = self.op_of(v)? else {
            return None;
        };
        if !matches!(
            self.funcs[*f as usize].name.as_str(),
            "dx.op.rawBufferLoad.i32" | "dx.op.rawBufferLoad.f32"
        ) {
            return None;
        }
        let [_, _, at, element, mask, align] = args[..] else {
            return None;
        };
        if !self.undef_value(element)
            || self.undef_value(at)
            || !self
                .int_k(align)
                .is_some_and(|(bits, k)| bits == 32 && k >= 4)
        {
            return None;
        }
        let width = match self.int_k(mask) {
            Some((8, 1)) => 1,
            Some((8, 3)) => 2,
            Some((8, 7)) => 3,
            Some((8, 15)) => 4,
            _ => return None,
        };
        Some((*f, args, width))
    }

    /// Instruction `i` as a raw read [`Self::coalesce_raw_reads`] may join:
    /// fewer than 4 dwords.
    fn raw_read(&self, i: u32) -> Option<RawRead> {
        let (func, args, width) = self.raw_read_args(V::Inst(i))?;
        if width == 4 {
            return None;
        }
        let [_, handle, at, _, _, align] = args[..] else {
            return None;
        };
        let mut terms = Vec::new();
        let mut offset = 0;
        self.split_byte_address(at, 6, &mut terms, &mut offset);
        terms.sort_unstable();
        if terms.is_empty() && offset % 4 != 0 {
            return None;
        }
        Some(RawRead {
            inst: i,
            func,
            handle,
            align,
            terms,
            offset,
            width,
        })
    }

    /// [`WIDE`]: raw reads one after another in a block, of one handle, at
    /// offsets that follow each other, with nothing that writes between
    /// them, as one read; their lanes are taken where they were. A read
    /// whose status or whole value is used stays as it is.
    fn coalesce_raw_reads(&mut self) {
        let effects = self.effects();
        let mut unmergeable = vec![false; self.insts.len()];
        for blk in &self.blocks {
            for &i in blk.phis.iter().chain(&blk.body) {
                let op = &self.insts[i as usize].op;
                if let Op::Extract(v, lane @ 0..=3) = *op
                    && self
                        .raw_read_args(v)
                        .is_some_and(|(_, _, width)| lane < width)
                {
                    continue;
                }
                for_each_operand(op, |v| {
                    if let V::Inst(i) = v {
                        unmergeable[i as usize] = true;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(i), _, _)) = blk.term {
                unmergeable[i as usize] = true;
            }
        }
        let mut lanes = vec![None; self.insts.len()];
        let mut pending = Vec::<RawRead>::with_capacity(4);
        let mut width = 0;
        for b in 0..self.blocks.len() {
            for n in 0..self.blocks[b].body.len() {
                let i = self.blocks[b].body[n];
                if let Some(read) = self.raw_read(i) {
                    if pending.first().is_some_and(|first| {
                        first.func != read.func
                            || first.handle != read.handle
                            || first.align != read.align
                            || first.terms != read.terms
                            || first.offset.checked_add(4 * width) != Some(read.offset)
                            || read.width + width > 4
                    }) || unmergeable[i as usize]
                    {
                        self.widen_raw_reads(&mut pending, &mut lanes);
                        width = 0;
                    }
                    if !unmergeable[i as usize] {
                        width += read.width;
                        pending.push(read);
                        if width == 4 {
                            self.widen_raw_reads(&mut pending, &mut lanes);
                            width = 0;
                        }
                    }
                } else if self.class(&effects, i) == Effect::Writes {
                    // (a read-only view may show the bytes a writable one
                    // writes)
                    self.widen_raw_reads(&mut pending, &mut lanes);
                    width = 0;
                }
            }
            self.widen_raw_reads(&mut pending, &mut lanes);
            width = 0;
        }
        if lanes.iter().all(Option::is_none) {
            return;
        }
        for blk in &mut self.blocks {
            blk.body.retain(|&i| lanes[i as usize].is_none());
            for &i in &blk.body {
                if let Op::Extract(V::Inst(r), lane) = &mut self.insts[i as usize].op
                    && let Some((first, component)) = lanes[*r as usize]
                {
                    *r = first;
                    *lane += component;
                }
            }
        }
    }

    /// The first of `pending` made to read them all; the others' lanes in
    /// it noted in `lanes`.
    fn widen_raw_reads(&mut self, pending: &mut Vec<RawRead>, lanes: &mut [Option<(u32, u32)>]) {
        if let [first, later @ ..] = pending.as_slice()
            && !later.is_empty()
        {
            let mut width = first.width;
            for read in later {
                lanes[read.inst as usize] = Some((first.inst, width));
                width += read.width;
            }
            let mask = self.i8((1 << width) - 1);
            let Op::Call(_, args) = &mut self.insts[first.inst as usize].op else {
                unreachable!()
            };
            args[4] = mask;
        }
        pending.clear();
    }

    /// A raw read's address as [`Self::widen_regions`] groups it: its
    /// terms and constant, whether the lowering's clamp to 0x7fff_ffc0
    /// wraps it, the view shift its guard adds (`UMax(off, off + shift)`),
    /// and the block of 16 or 8 bytes a term's constant lies in.
    #[allow(clippy::type_complexity)]
    fn raw_load_terms_offset(&self, v: V) -> (Vec<V>, u32, bool, Option<V>, Option<u32>) {
        if let Some(op) = self.op_of(v)
            && let Some((inner, 0x7fff_ffc0)) = self.umin_limit(op)
        {
            let mut base = inner;
            let mut shift_guard = None;
            if let Some(inner_op) = self.op_of(inner)
                && let Some((x, y)) = self.binary_i32_operands(inner_op, 39)
            {
                for (orig, maybe_sum) in [(x, y), (y, x)] {
                    if let Some(&Op::Bin(Bin::Add, p, q)) = self.op_of(maybe_sum) {
                        let shift = if p == orig {
                            Some(q)
                        } else if q == orig {
                            Some(p)
                        } else {
                            None
                        };
                        if let Some(s) = shift
                            && self.unsigned_max(s, 32, 8) <= CONSTANTS_REACH
                        {
                            base = orig;
                            shift_guard = Some(s);
                            break;
                        }
                    }
                }
            }
            let mut terms = Vec::new();
            let mut offset = 0u32;
            self.split_byte_address(base, 6, &mut terms, &mut offset);
            let mut align_block = None;
            for t in &mut terms {
                if let Some(&Op::Bin(Bin::Add, p, q)) = self.op_of(*t) {
                    let pair = if let Some((32, k)) = self.int_k(q) {
                        Some((p, k as u32))
                    } else if let Some((32, k)) = self.int_k(p) {
                        Some((q, k as u32))
                    } else {
                        None
                    };
                    if let Some((root, k)) = pair
                        && k > 0
                        && k < 0x1000_0000
                        && k.is_multiple_of(4)
                    {
                        let a = if self.low_bits_zero(root, 4, 8) {
                            Some(16u32)
                        } else if self.low_bits_zero(root, 3, 8) {
                            Some(8u32)
                        } else {
                            None
                        };
                        if let Some(a) = a
                            && (offset == 0 || (k.is_multiple_of(a) && offset < a))
                            && let Some(new_off) = offset.checked_add(k)
                        {
                            *t = root;
                            offset = new_off;
                            align_block = Some(a);
                            break;
                        }
                    }
                }
            }
            terms.sort_unstable();
            return (terms, offset, true, shift_guard, align_block);
        }
        let mut terms = Vec::new();
        let mut offset = 0u32;
        self.split_byte_address(v, 6, &mut terms, &mut offset);
        terms.sort_unstable();
        (terms, offset, false, None, None)
    }

    /// Whether `v` is a view's shift chosen between two views: a select of
    /// a multiple of 16 bytes and a shift below the reach of a constant
    /// view. From vodka (`is_tagged_heap_shift`).
    fn is_tagged_heap_shift(&self, v: V) -> bool {
        let Some(&Op::Select(_, a, b)) = self.op_of(v) else {
            return false;
        };
        let check = |hi: V, lo: V| -> bool {
            self.low_bits_zero(hi, 4, 4) && self.unsigned_max(lo, 32, 8) <= CONSTANTS_REACH
        };
        check(a, b) || check(b, a)
    }

    /// [`HEAPS`]: [`Self::raw_load_terms_offset`] for the address `at` of a
    /// read through a view the program takes from the heap: the terms of
    /// its wrapping sum where each is a multiple of 16 bytes (or of 8),
    /// reads joined then only within one such stretch, which no sum of
    /// theirs leaves; else its terms as a byte address. Under the clamp to
    /// 2 GiB, a view's shift is taken off first (`UMax(x, x + shift)`), a
    /// shift chosen between two views ([`Self::is_tagged_heap_shift`]) only
    /// where the terms are multiples of 16 bytes. From vodka `crates/
    /// larp-shader/src/emit/bitcode/opt.rs` (`heap_address`,
    /// `LARP_BINDLESS_WIDE`).
    fn heap_address(&self, at: V) -> (Vec<V>, u32, bool, Option<V>, Option<u32>) {
        let clamp = self
            .op_of(at)
            .and_then(|op| self.umin_limit(op))
            .filter(|&(_, limit)| limit == 0x7fff_ffc0);
        let mut base = clamp.map_or(at, |(inner, _)| inner);
        let mut bias = None;
        let mut tagged_shift = false;
        if clamp.is_some()
            && let Some((x, y)) = self
                .op_of(base)
                .and_then(|op| self.binary_i32_operands(op, 39))
        {
            for (orig, sum) in [(x, y), (y, x)] {
                if let Some(&Op::Bin(Bin::Add, a, b)) = self.op_of(sum)
                    && (a == orig || b == orig)
                {
                    let shift = if a == orig { b } else { a };
                    if self.unsigned_max(shift, 32, 8) <= CONSTANTS_REACH {
                        bias = Some(shift);
                        base = orig;
                        break;
                    }
                    if self.is_tagged_heap_shift(shift) {
                        bias = Some(shift);
                        tagged_shift = true;
                        base = orig;
                        break;
                    }
                }
            }
        }
        let mut terms = Vec::new();
        let mut off = 0;
        self.split_wrapping_sum(base, 6, &mut terms, &mut off);
        let mut alignment = None;
        if !terms.is_empty() {
            let candidates: &[u32] = if tagged_shift { &[4] } else { &[4, 3] };
            alignment = candidates
                .iter()
                .copied()
                .find(|&bits| terms.iter().all(|&v| self.low_bits_zero(v, bits, 6)))
                .map(|bits| 1 << bits);
            if alignment.is_none() {
                if tagged_shift {
                    return (vec![at], 0, false, None, None);
                }
                terms.clear();
                off = 0;
                self.split_byte_address(base, 6, &mut terms, &mut off);
            }
        } else if tagged_shift {
            alignment = Some(16);
        }
        terms.sort_unstable();
        (terms, off, clamp.is_some(), bias, alignment)
    }

    /// [`WIDE`]: raw reads of a read-only view in one block, at offsets
    /// that differ by constants, within a stretch no buffer write breaks,
    /// as one read of up to 4 dwords put where the first of them was (holes
    /// of up to 8 bytes read and left; where the shift guards an offset or
    /// a block of 16 bytes bounds it, no hole, the reads at most 48
    /// instructions apart, and inside the block). The wide read's address
    /// is the first read's, its shift guard and clamp made again where it
    /// is not above. `aggressive_wide`: holes and any distance where the
    /// shift guards an offset or a block of 16 bytes bounds it, too.
    /// Returns whether a read changed.
    fn widen_regions(&mut self, aggressive_wide: bool) -> bool {
        const HOLE: u32 = 8;
        let mut repl_extract: HashMap<(u32, u32), (V, u32)> = HashMap::new();
        let mut only_extract_uses = vec![true; self.insts.len()];
        for blk in &self.blocks {
            for &p in &blk.phis {
                for_each_operand(&self.insts[p as usize].op, |v| {
                    if let V::Inst(id) = v {
                        only_extract_uses[id as usize] = false;
                    }
                });
            }
            for &id in &blk.body {
                if matches!(self.insts[id as usize].op, Op::Extract(V::Inst(_), 0..=3)) {
                    continue;
                }
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(src) = v {
                        only_extract_uses[src as usize] = false;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(id), _, _)) = blk.term {
                only_extract_uses[id as usize] = false;
            }
        }
        let effects = self.effects();
        let i32_ty = self.int(32);
        let mut def_block = vec![usize::MAX; self.insts.len()];
        let mut def_pos = vec![usize::MAX; self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate() {
            for &p in &blk.phis {
                def_block[p as usize] = b;
            }
            for (pos, &id) in blk.body.iter().enumerate() {
                def_block[id as usize] = b;
                def_pos[id as usize] = pos;
            }
        }
        // Whether `v` is made before position `pos` of block `b` (or in
        // another block, one that dominates `b` where `v` is read in it).
        let is_before = |v: V, b: usize, pos: usize| -> bool {
            let V::Inst(id) = v else {
                return true;
            };
            (id as usize) < def_block.len()
                && (def_block[id as usize] != b || def_pos[id as usize] < pos)
        };
        type Group = (usize, V, Vec<V>, bool, Option<u32>, u32, Option<V>);
        let mut any_changed = false;
        for b in 0..self.blocks.len() {
            let body_len = self.blocks[b].body.len();
            let mut region = 0usize;
            let mut by_key: BTreeMap<Group, Vec<Candidate>> = BTreeMap::new();
            for pos in 0..body_len {
                let id = self.blocks[b].body[pos];
                if self.class(&effects, id) == Effect::Writes {
                    if self.may_change_buffers(id) {
                        region += 1;
                    }
                    continue;
                }
                let Some((f, args, source)) = self.raw_srv_load(id) else {
                    continue;
                };
                if !only_extract_uses[id as usize] {
                    continue;
                }
                let &[_, handle, index, elem_off, mask_v, align_v] = args else {
                    continue;
                };
                if !self.undef_value(elem_off) || self.int_k(align_v) != Some((32, 4)) {
                    continue;
                }
                let width = match self.int_k(mask_v) {
                    Some((8, 1)) => 1,
                    Some((8, 3)) => 2,
                    Some((8, 7)) => 3,
                    _ => continue,
                };
                // ([`HEAPS`]) a view the program takes from the heap by its
                // address as [`Self::heap_address`] reads it, and apart from
                // the reads of another shift.
                let heap = self.heaps
                    && self
                        .call_args(source, "dx.op.createHandleFromHeap")
                        .is_some();
                let (terms, off, clamped, shift_guard, align_block) = if heap {
                    self.heap_address(index)
                } else {
                    self.raw_load_terms_offset(index)
                };
                if !terms.is_empty() && off >= 0x1000_0000 {
                    continue;
                }
                let mut group_terms = terms.clone();
                if let Some(shift) = shift_guard {
                    group_terms.push(shift);
                    group_terms.sort_unstable();
                }
                by_key
                    .entry((
                        region,
                        handle,
                        group_terms,
                        clamped,
                        align_block,
                        f,
                        if heap { shift_guard } else { None },
                    ))
                    .or_default()
                    .push(Candidate {
                        pos,
                        inst: id,
                        handle,
                        terms,
                        clamped,
                        shift_guard,
                        align_block,
                        off,
                        width,
                        addr: index,
                    });
            }
            if by_key.is_empty() {
                continue;
            }
            let mut removed = vec![false; body_len];
            let mut insertions: Vec<(usize, u32)> = Vec::new();
            for (_, mut cands) in by_key {
                if cands.len() < 2 {
                    continue;
                }
                cands.sort_by_key(|c| (c.off, c.pos));
                let mut used = vec![false; cands.len()];
                for i in 0..cands.len() {
                    if used[i] {
                        continue;
                    }
                    let run_start = cands[i].off;
                    let align_block = cands[i].align_block;
                    let tight = !aggressive_wide
                        && (cands[i].shift_guard.is_some() || align_block.is_some());
                    let hole = if tight { 0 } else { HOLE };
                    let max_span = if tight { 48 } else { usize::MAX };
                    let mut run_idx = vec![i];
                    let mut cur_end = run_start.saturating_add(4 * cands[i].width);
                    let mut run_min_pos = cands[i].pos;
                    let mut run_max_pos = cands[i].pos;
                    let mut j = i + 1;
                    while j < cands.len() && cur_end - run_start < 16 {
                        if used[j] || cands[j].off < cur_end {
                            j += 1;
                            continue;
                        }
                        if cands[j].off > cur_end.saturating_add(hole) {
                            break;
                        }
                        let new_min_pos = run_min_pos.min(cands[j].pos);
                        let new_max_pos = run_max_pos.max(cands[j].pos);
                        if let Some(new_end) = cands[j].off.checked_add(4 * cands[j].width)
                            && (cands[j].off - run_start).is_multiple_of(4)
                            && new_end - run_start <= 16
                            && new_max_pos - new_min_pos <= max_span
                            && align_block.is_none_or(|a| run_start / a == (new_end - 1) / a)
                        {
                            cur_end = new_end;
                            run_min_pos = new_min_pos;
                            run_max_pos = new_max_pos;
                            run_idx.push(j);
                        }
                        j += 1;
                    }
                    if run_idx.len() < 2 {
                        continue;
                    }
                    let total_dwords = (cur_end - run_start) / 4;
                    let run: Vec<Candidate> =
                        run_idx.iter().map(|&idx| cands[idx].clone()).collect();
                    let first_pos = run_min_pos;
                    let min_cand = &run[0];
                    if align_block.is_some() && !is_before(min_cand.addr, b, first_pos) {
                        continue;
                    }
                    if !is_before(min_cand.handle, b, first_pos)
                        || !min_cand.terms.iter().all(|&t| is_before(t, b, first_pos))
                    {
                        continue;
                    }
                    if let Some(shift) = min_cand.shift_guard
                        && !is_before(shift, b, first_pos)
                    {
                        continue;
                    }
                    let wide_mask = self.i8(((1u32 << total_dwords) - 1) as u8);
                    let wide_addr = if is_before(min_cand.addr, b, first_pos) {
                        min_cand.addr
                    } else if !min_cand.terms.is_empty()
                        || min_cand.shift_guard.is_some()
                        || min_cand.clamped
                    {
                        // The first read's address made again where the
                        // run begins: its terms, constant, guard and clamp.
                        let mut push = |m: &mut Module, op: Op| {
                            let id = m.insts.len() as u32;
                            m.insts.push(Inst { ty: i32_ty, op });
                            insertions.push((first_pos, id));
                            V::Inst(id)
                        };
                        let mut acc = if let Some((&first, rest)) = min_cand.terms.split_first() {
                            let mut acc = first;
                            for &t in rest {
                                acc = push(self, Op::Bin(Bin::Add, acc, t));
                            }
                            if min_cand.off != 0 {
                                let k = self.i32(min_cand.off);
                                acc = push(self, Op::Bin(Bin::Add, acc, k));
                            }
                            acc
                        } else {
                            self.i32(min_cand.off)
                        };
                        let sig = self.func_ty(i32_ty, vec![i32_ty; 3]);
                        self.ptr(sig);
                        let V::Func(binary) =
                            self.function("dx.op.binary.i32", sig, Some(Attr::ReadNone), false)
                        else {
                            unreachable!()
                        };
                        if let Some(shift) = min_cand.shift_guard {
                            let biased = push(self, Op::Bin(Bin::Add, acc, shift));
                            let umax = self.i32(39);
                            acc = push(self, Op::Call(binary, vec![umax, acc, biased]));
                        }
                        if min_cand.clamped {
                            let umin = self.i32(40);
                            let limit = self.i32(0x7fff_ffc0);
                            acc = push(self, Op::Call(binary, vec![umin, acc, limit]));
                        }
                        acc
                    } else {
                        continue;
                    };
                    if let Op::Call(_, args) = &mut self.insts[min_cand.inst as usize].op {
                        args[2] = wide_addr;
                        args[4] = wide_mask;
                    }
                    if min_cand.pos != first_pos {
                        removed[min_cand.pos] = true;
                        insertions.push((first_pos, min_cand.inst));
                    }
                    let wide_v = V::Inst(min_cand.inst);
                    for c in &run {
                        let lane_base = (c.off - run_start) / 4;
                        if c.inst != min_cand.inst {
                            removed[c.pos] = true;
                        }
                        for k in 0..c.width {
                            let dst_lane = lane_base + k;
                            if !(c.inst == min_cand.inst && dst_lane == k) {
                                repl_extract.insert((c.inst, k), (wide_v, dst_lane));
                            }
                        }
                    }
                    for &idx in &run_idx {
                        used[idx] = true;
                    }
                    any_changed = true;
                }
            }
            if !removed.iter().any(|&r| r) && insertions.is_empty() {
                continue;
            }
            insertions.sort_by_key(|&(pos, _)| pos);
            let old_body = std::mem::take(&mut self.blocks[b].body);
            let mut new_body = Vec::with_capacity(old_body.len() + insertions.len());
            let mut ins_it = insertions.into_iter().peekable();
            for (pos, id) in old_body.into_iter().enumerate() {
                while let Some(&(ins_pos, ins_id)) = ins_it.peek()
                    && ins_pos == pos
                {
                    new_body.push(ins_id);
                    ins_it.next();
                }
                if !removed[pos] {
                    new_body.push(id);
                }
            }
            new_body.extend(ins_it.map(|(_, id)| id));
            self.blocks[b].body = new_body;
        }
        if !repl_extract.is_empty() {
            for inst in &mut self.insts {
                if let Op::Extract(V::Inst(src), k) = inst.op
                    && let Some(&(new_v, new_k)) = repl_extract.get(&(src, k))
                {
                    inst.op = Op::Extract(new_v, new_k);
                }
            }
        }
        any_changed
    }

    /// [`WIDE`]: `x + (base | k)` or `x + (base + k)` where `x` and `base`
    /// leave the bits of `k` clear becomes `(x + base) | k`, one sum shared
    /// by every constant, so reads at `x + base` plus constants have the
    /// same terms. Returns whether one changed.
    fn reassociate_aligned_add_or(&mut self) -> bool {
        let mut any_changed = false;
        for b in 0..self.blocks.len() {
            if self.blocks[b].body.is_empty() {
                continue;
            }
            let old_body = std::mem::take(&mut self.blocks[b].body);
            let mut new_body = Vec::with_capacity(old_body.len());
            let mut existing_adds: HashMap<(V, V), V> = HashMap::new();
            for id in old_body {
                if let Op::Bin(Bin::Add, a, rhs) = self.insts[id as usize].op
                    && self.int_bits(self.insts[id as usize].ty) == Some(32)
                {
                    let mut matched = None;
                    for (other, cand) in [(a, rhs), (rhs, a)] {
                        if self.int_k(other).is_some() {
                            continue;
                        }
                        if let Some(&Op::Bin(Bin::Or | Bin::Add, x, y)) = self.op_of(cand) {
                            let inner = self
                                .int_k(y)
                                .filter(|&(w, k)| w == 32 && k != 0)
                                .map(|(_, k)| (x, y, k))
                                .or_else(|| {
                                    self.int_k(x)
                                        .filter(|&(w, k)| w == 32 && k != 0)
                                        .map(|(_, k)| (y, x, k))
                                });
                            if let Some((base, kv, k)) = inner
                                && self.int_k(base).is_none()
                            {
                                let m = u64::BITS - k.leading_zeros();
                                if m < 32
                                    && self.low_bits_zero(other, m, 6)
                                    && self.low_bits_zero(base, m, 6)
                                {
                                    matched = Some((other, base, kv));
                                    break;
                                }
                            }
                        }
                    }
                    if let Some((other, base, kv)) = matched {
                        let key = if other <= base {
                            (other, base)
                        } else {
                            (base, other)
                        };
                        let sum = if let Some(&existing) = existing_adds.get(&key) {
                            existing
                        } else {
                            let ty = self.insts[id as usize].ty;
                            let sum_id = self.insts.len() as u32;
                            self.insts.push(Inst {
                                ty,
                                op: Op::Bin(Bin::Add, key.0, key.1),
                            });
                            new_body.push(sum_id);
                            let v = V::Inst(sum_id);
                            existing_adds.insert(key, v);
                            v
                        };
                        self.insts[id as usize].op = Op::Bin(Bin::Or, sum, kv);
                        any_changed = true;
                        new_body.push(id);
                        continue;
                    }
                    let key = if a <= rhs { (a, rhs) } else { (rhs, a) };
                    existing_adds.entry(key).or_insert(V::Inst(id));
                }
                new_body.push(id);
            }
            self.blocks[b].body = new_body;
        }
        any_changed
    }

    /// An address as its terms and constant, with wrapping sums split too.
    fn split_wrapping_sum(&self, at: V, depth: u32, terms: &mut Vec<V>, offset: &mut u32) {
        if let Some((32, k)) = self.int_k(at) {
            *offset = offset.wrapping_add(k as u32);
            return;
        }
        if depth != 0 {
            match self.op_of(at) {
                Some(&Op::Bin(Bin::Add, a, b)) => {
                    self.split_wrapping_sum(a, depth - 1, terms, offset);
                    return self.split_wrapping_sum(b, depth - 1, terms, offset);
                }
                Some(&Op::Bin(Bin::Or, a, b)) => {
                    for (base, literal) in [(a, b), (b, a)] {
                        if let Some((32, k)) = self.int_k(literal)
                            && self.low_bits_zero(base, u64::BITS - k.leading_zeros(), 6)
                        {
                            *offset = offset.wrapping_add(k as u32);
                            return self.split_wrapping_sum(base, depth - 1, terms, offset);
                        }
                    }
                }
                _ => {}
            }
        }
        terms.push(at);
    }

    /// An address whose terms are all multiples of 16 bytes: its terms and
    /// constant (the row is the terms plus the constant's row).
    fn row_aligned_address(&self, at: V) -> Option<(Vec<V>, u32)> {
        let mut terms = Vec::new();
        let mut offset = 0u32;
        self.split_wrapping_sum(at, 6, &mut terms, &mut offset);
        if terms.is_empty() || !terms.iter().all(|&t| self.low_bits_zero(t, 4, 6)) {
            return None;
        }
        terms.sort_unstable();
        Some((terms, offset))
    }

    /// [`HOIST`]: whether instruction `i` may run where the draw has not
    /// asked for it once its operands are known for the whole draw, and if
    /// so whether it is worth moving on its own (a heap handle, its
    /// annotation, a read of a host table) and which raw read operand it
    /// leaves unused. Integer arithmetic without a division, shifts by
    /// constants, casts, comparisons, selects, clamps, the user-data rows,
    /// handles of the bindings and the uniform heap handles qualify; a read
    /// of a host table only at a place it cannot miss (a slot of the lists
    /// the user data says begin there, a dword of the shifts or strides
    /// below their end). From vodka `crates/larp-shader/src/emit/bitcode/
    /// opt.rs` (`descriptor_op`).
    fn descriptor_op(&self, i: u32) -> Option<(bool, Option<V>)> {
        let inst = &self.insts[i as usize];
        let helper = Some((false, None));
        let target = Some((true, None));
        match &inst.op {
            Op::Bin(Bin::Add | Bin::Sub | Bin::Mul | Bin::And | Bin::Or | Bin::Xor, ..)
                if self.int_bits(inst.ty).is_some() =>
            {
                helper
            }
            Op::Bin(Bin::Shl | Bin::LShr | Bin::AShr, _, amount)
                if self
                    .int_k(*amount)
                    .is_some_and(|(bits, k)| k < u64::from(bits)) =>
            {
                helper
            }
            Op::Cast(Cast::Bitcast | Cast::Trunc | Cast::ZExt | Cast::SExt, _)
            | Op::Cmp(..)
            | Op::Select(..)
            | Op::Extract(..) => helper,
            Op::Call(f, args) => match (self.funcs[*f as usize].name.as_str(), &args[..]) {
                (
                    "dx.op.rawBufferLoad.f32" | "dx.op.rawBufferLoad.i32",
                    [_, h, at, unused, load_mask, _],
                ) if self.undef_value(*unused) && at != unused => {
                    let slot = self.host_table_slot(*h)?;
                    let safe = if slot == SLOT_TABLES {
                        matches!(self.int_k(*load_mask), Some((8, 1 | 3 | 7 | 15)))
                            && self.fixed_table_offset(*at)
                    } else {
                        // The shifts and strides hold a dword per heap slot
                        // (the memory directory more), and the lowering
                        // clamps a slot to them.
                        let lanes = self.int_k(*load_mask)?.1.count_ones();
                        lanes > 0
                            && lanes <= 4
                            && self.unsigned_max(*at, 32, 8)
                                <= 4 * u64::from(SLOT_STRIDES_COUNT - lanes)
                    };
                    safe.then_some((true, Some(*unused)))
                }
                ("dx.op.cbufferLoadLegacy.i32", _) if self.userdata_row(V::Inst(i)) => helper,
                ("dx.op.createHandleFromBinding", [_, _, index, uniform])
                    if self.int_k(*index).is_some() && self.int_k(*uniform) == Some((1, 0)) =>
                {
                    helper
                }
                ("dx.op.binary.i32", [opcode, _, _])
                    if matches!(self.int_k(*opcode), Some((32, 37..=40))) =>
                {
                    helper
                }
                ("dx.op.createHandleFromHeap", [_, _, _, uniform])
                    if self.int_k(*uniform) == Some((1, 0)) =>
                {
                    target
                }
                ("dx.op.annotateHandle", [_, handle, _]) => Some((
                    self.call_args(*handle, "dx.op.createHandleFromHeap")
                        .is_some(),
                    None,
                )),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether `v` is a row of the user data (`b0` in `USER_DATA_SPACE`)
    /// at a constant place.
    fn userdata_row(&self, v: V) -> bool {
        matches!(self.call_args(v, "dx.op.cbufferLoadLegacy.i32"), Some([_, h, row])
            if self.singleton_binding(*h) == Some((0, u64::from(USER_DATA_SPACE), 2))
                && self.int_k(*row).is_some())
    }

    /// Whether `at` is the byte of a slot of the lists a user-data dword
    /// says begin there, plus a constant: `((dword >> 5) << 2) + k` or
    /// `((dword + k) >> 5) << 2`, as the lowering reads a table's slot
    /// (`Lower::heap_slot`). The host fills each slot the draw's lists
    /// hold, those read on one side of a branch too.
    fn fixed_table_offset(&self, mut at: V) -> bool {
        if let Some((input, limit)) = self.op_of(at).and_then(|op| self.umin_limit(op))
            && self.unsigned_max(input, 32, 6) <= limit
        {
            at = input;
        }
        if let Some(&Op::Bin(Bin::Add, a, b)) = self.op_of(at) {
            let small = |v: V| {
                self.int_k(v)
                    .is_some_and(|(bits, k)| bits == 32 && k % 4 == 0 && k < 0x10_0000)
            };
            at = if small(a) {
                b
            } else if small(b) {
                a
            } else {
                return false;
            };
        }
        let Some(&Op::Bin(Bin::Shl, index, two)) = self.op_of(at) else {
            return false;
        };
        let Some(&Op::Bin(Bin::LShr, mut byte, five)) = self.op_of(index) else {
            return false;
        };
        if self.int_k(two) != Some((32, 2)) || self.int_k(five) != Some((32, 5)) {
            return false;
        }
        if let Some(&Op::Bin(Bin::Add, a, b)) = self.op_of(byte) {
            byte = if self.int_k(a).is_some() {
                b
            } else if self.int_k(b).is_some() {
                a
            } else {
                return false;
            };
        }
        matches!(self.op_of(byte), Some(&Op::Extract(row, _)) if self.userdata_row(row))
    }

    /// [`HOIST`]: the expressions [`Module::descriptor_op`] takes, of
    /// constants and of each other, numbered as one value wherever they
    /// are made; a heap handle, its annotation or a host table read made
    /// in a loop or in more than one block moves, with what it is made of,
    /// to the block that dominates every place it is made, outside every
    /// loop around that block. A value that comes round a loop, a lane's
    /// read or a read of the title's buffers stops the motion of anything
    /// made of it. [`DescMode::LoopOnly`]: only what is made in a loop
    /// moves; [`DescMode::CappedLoop4_2`]: of those, 4 heap handles and 2
    /// reads of the shifts or strides at most (the ones made in most loop
    /// blocks), and no read of the lists. From vodka
    /// `crates/larp-shader/src/emit/bitcode/opt.rs` (`place_descriptors`).
    fn place_descriptors(&mut self, mode: DescMode) {
        if mode == DescMode::None {
            return;
        }
        let loop_only = mode != DescMode::Full;
        let high_pressure = mode == DescMode::CappedLoop4_2;
        let tree = self.dominator_tree();
        let preheader = tree.loop_preheaders();
        let outside_loops = |mut b: usize| {
            while let Some(p) = preheader[b] {
                b = p;
            }
            b
        };
        let mut keys = HashMap::new();
        let mut values = Vec::<DescriptorValue>::new();
        let mut in_loop_uses = Vec::<u32>::new();
        let mut numbers = vec![None::<usize>; self.insts.len()];
        for &b in &tree.order {
            for &i in &self.blocks[b].body {
                let Some((target, unused)) = self.descriptor_op(i) else {
                    continue;
                };
                let mut canonical = self.insts[i as usize].clone();
                let mut invariant = true;
                map_operands(&mut canonical.op, |v| {
                    let known = match v {
                        V::Const(_) if !self.undef_value(v) || Some(v) == unused => Some(v),
                        V::Inst(j) => numbers[j as usize].map(|n| V::Inst(values[n].inst)),
                        _ => None,
                    };
                    invariant &= known.is_some();
                    known.unwrap_or(v)
                });
                if !invariant {
                    continue;
                }
                let key = self
                    .key_of(&canonical)
                    .expect("a descriptor expression has a key");
                let n = *keys.entry(key).or_insert_with(|| {
                    values.push(DescriptorValue {
                        inst: i,
                        common: b,
                        move_to: None,
                        across_blocks: false,
                    });
                    in_loop_uses.push(0);
                    values.len() - 1
                });
                numbers[i as usize] = Some(n);
                let value = &mut values[n];
                value.across_blocks |= b != value.common;
                value.common = tree.common(b, value.common);
                if preheader[b].is_some() {
                    in_loop_uses[n] += 1;
                }
                if target && ((!loop_only && value.across_blocks) || preheader[b].is_some()) {
                    value.move_to = Some(value.common);
                }
            }
        }

        if high_pressure {
            const MAX_TOTAL_LOOP_HANDLES: usize = 4;
            const MAX_TOTAL_LOOP_SHIFTS: usize = 2;
            let mut heap_all: Vec<(u32, usize)> = Vec::new();
            let mut shift_all: Vec<(u32, usize)> = Vec::new();
            for (n, value) in values.iter_mut().enumerate() {
                if value.move_to.is_none() {
                    continue;
                }
                if let Op::Call(f, ref args) = self.insts[value.inst as usize].op {
                    let name = self.funcs[f as usize].name.as_str();
                    if name == "dx.op.createHandleFromHeap" {
                        heap_all.push((in_loop_uses[n], n));
                    } else if matches!(name, "dx.op.rawBufferLoad.i32" | "dx.op.rawBufferLoad.f32")
                        && let Some(slot) = args.get(1).and_then(|&h| self.host_table_slot(h))
                    {
                        if slot == SLOT_TABLES {
                            value.move_to = None;
                        } else {
                            shift_all.push((in_loop_uses[n], n));
                        }
                    }
                }
            }
            heap_all.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            for &(_, n) in heap_all.iter().skip(MAX_TOTAL_LOOP_HANDLES) {
                values[n].move_to = None;
            }
            shift_all.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            for &(_, n) in shift_all.iter().skip(MAX_TOTAL_LOOP_SHIFTS) {
                values[n].move_to = None;
            }
            for n in 0..values.len() {
                if values[n].move_to.is_none() {
                    continue;
                }
                if let Op::Call(f, ref args) = self.insts[values[n].inst as usize].op
                    && self.funcs[f as usize].name == "dx.op.annotateHandle"
                    && let Some(&V::Inst(h)) = args.get(1)
                    && let Some(hn) = numbers[h as usize]
                    && values[hn].move_to.is_none()
                {
                    values[n].move_to = None;
                }
            }
        }

        // Users before their operands: each operand must dominate its own
        // places and its user's new one.
        for n in (0..values.len()).rev() {
            if values[n].move_to.is_none() {
                continue;
            }
            let i = values[n].inst;
            let at = outside_loops(values[n].common);
            values[n].move_to = Some(at);
            for_each_operand(&self.insts[i as usize].op, |v| {
                if let V::Inst(j) = v {
                    let operand = &mut values[numbers[j as usize].expect("an invariant operand")];
                    operand.common = tree.common(operand.common, at);
                    operand.move_to = Some(operand.common);
                }
            });
        }
        if values.iter().all(|v| v.move_to.is_none()) {
            return;
        }
        // The moved expressions in the order they were numbered (operands
        // first), before the block's own body; every other place of one
        // reads the one moved.
        let mut prefix = vec![Vec::new(); self.blocks.len()];
        let mut repl = vec![None; self.insts.len()];
        for value in &values {
            if let Some(b) = value.move_to {
                prefix[b].push(value.inst);
            }
        }
        for &b in &tree.order {
            let mut body = std::mem::take(&mut prefix[b]);
            for i in self.blocks[b].body.drain(..) {
                if let Some(n) = numbers[i as usize]
                    && values[n].move_to.is_some()
                {
                    if values[n].inst != i {
                        repl[i as usize] = Some(V::Inst(values[n].inst));
                    }
                } else {
                    body.push(i);
                }
            }
            self.blocks[b].body = body;
        }
        self.rewrite_values(&repl);
    }

    /// Whether `i` may run in its loop's preheader: it has no effect, and
    /// running where the loop did not ask for it changes no fault and no
    /// other lane (`in_header`: `i` is in the header, which runs whenever
    /// the preheader does). A division, a heap handle by a computed slot,
    /// a read of a host table, a constant read and a read of a constant
    /// array move only from the header; a constant read through a bound
    /// view moves from anywhere. From vodka `crates/larp-shader/src/emit/
    /// bitcode/opt.rs` (`is_hoistable_pure`).
    fn is_hoistable_pure(&self, effects: &[Effect], i: u32, in_header: bool) -> bool {
        // The host's tables do not change while a draw runs.
        if self
            .raw_srv_load(i)
            .is_some_and(|(_, args, _)| self.host_table_slot(args[1]).is_some())
        {
            return in_header;
        }
        if self.class(effects, i) != Effect::Pure {
            return false;
        }
        match &self.insts[i as usize].op {
            Op::Bin(op, ..) => in_header || !matches!(op, Bin::SDiv | Bin::UDiv | Bin::URem),
            // A constant array read by an index a test in the loop keeps in
            // its bounds.
            Op::Load(..) => in_header,
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.as_str();
                let short = name.strip_prefix("dx.op.").unwrap_or(name);
                if short.starts_with("deriv") {
                    return false;
                }
                if short == "createHandleFromHeap" {
                    if args.get(3).is_some_and(|&v| self.int_k(v) == Some((1, 1))) {
                        return false;
                    }
                    return in_header || args.get(1).is_some_and(|&v| self.int_k(v).is_some());
                }
                // A constant read through a handle the program picks from
                // the view heap runs only where the slot holds a constant
                // view (the lowering reads the slot's stride first, and the
                // slot as raw bytes where it holds a buffer view): moved out
                // of that branch, the read takes a buffer view's descriptor
                // for a constant view's. A bound constant view's read may
                // move.
                if short.starts_with("cbufferLoadLegacy") {
                    return in_header
                        || args
                            .get(1)
                            .is_some_and(|&h| self.singleton_binding(h).is_some());
                }
                true
            }
            _ => true,
        }
    }

    /// [`HOIST`]: instructions of a loop that [`Module::is_hoistable_pure`]
    /// allows and whose operands are made outside the loop move to the end
    /// of its preheader (the header's immediate dominator, which branches
    /// to it alone, the only way into the loop), inner loops first and
    /// again while one moves. Returns whether one moved. From vodka
    /// `crates/larp-shader/src/emit/bitcode/opt.rs` (`hoist_loop_invariant`).
    /// [`LicmMode::CappedHeader12`]: only from the header, 12 a loop at
    /// most, and only divisions, unary calls and constant reads at computed
    /// rows.
    fn hoist_loop_invariant(&mut self, mode: LicmMode) -> bool {
        let n = self.blocks.len();
        if mode == LicmMode::None || n == 0 {
            return false;
        }
        let high_pressure = mode == LicmMode::CappedHeader12;
        let tree = self.dominator_tree();
        let effects = self.effects();
        let mut headers: HashMap<usize, Vec<usize>> = HashMap::new();
        for &h in &tree.order {
            for &p in &tree.preds[h] {
                if Self::dominates(&tree.idom, h, p) {
                    headers.entry(h).or_default().push(p);
                }
            }
        }
        if headers.is_empty() {
            return false;
        }
        let mut def_block = vec![usize::MAX; self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate() {
            for &i in blk.phis.iter().chain(&blk.body) {
                def_block[i as usize] = b;
            }
        }
        let mut any_changed = false;
        loop {
            let mut round_changed = false;
            for &h in tree.order.iter().rev() {
                let Some(tails) = headers.get(&h) else {
                    continue;
                };
                let preheader = tree.idom[h];
                if preheader == h
                    || preheader >= n
                    || !matches!(self.blocks[preheader].term, Some(Term::Br(t)) if t == h)
                {
                    continue;
                }
                let mut in_loop = vec![false; n];
                in_loop[h] = true;
                let mut work = Vec::new();
                for &t in tails {
                    if !in_loop[t] {
                        in_loop[t] = true;
                        work.push(t);
                    }
                }
                while let Some(b) = work.pop() {
                    for &p in &tree.preds[b] {
                        if !in_loop[p] {
                            in_loop[p] = true;
                            work.push(p);
                        }
                    }
                }
                if !tree.preds[h].iter().all(|&p| in_loop[p] || p == preheader) {
                    continue;
                }
                let loop_blocks: Vec<usize> =
                    tree.order.iter().copied().filter(|&b| in_loop[b]).collect();
                let mut hoisted = Vec::new();
                const MAX_HIGH_PRESSURE_HOIST: usize = 12;
                for &b in &loop_blocks {
                    let in_header = b == h;
                    let body = std::mem::take(&mut self.blocks[b].body);
                    let mut keep = Vec::with_capacity(body.len());
                    for i in body {
                        let allow = if high_pressure {
                            in_header
                                && hoisted.len() < MAX_HIGH_PRESSURE_HOIST
                                && self.class(&effects, i) == Effect::Pure
                                && match &self.insts[i as usize].op {
                                    Op::Bin(Bin::SDiv | Bin::UDiv | Bin::URem, ..) => true,
                                    Op::Call(f, _) => {
                                        let name = self.funcs[*f as usize].name.as_str();
                                        name.starts_with("dx.op.unary.")
                                            || (name.starts_with("dx.op.cbufferLoadLegacy.")
                                                && !self.is_const_cbuf_load(i))
                                    }
                                    _ => false,
                                }
                        } else {
                            self.is_hoistable_pure(&effects, i, in_header)
                        };
                        if allow && self.operands_outside_loop(&def_block, &in_loop, i) {
                            def_block[i as usize] = preheader;
                            hoisted.push(i);
                        } else {
                            keep.push(i);
                        }
                    }
                    self.blocks[b].body = keep;
                }
                if !hoisted.is_empty() {
                    round_changed = true;
                    self.blocks[preheader].body.extend(hoisted);
                }
            }
            if !round_changed {
                break;
            }
            any_changed = true;
        }
        any_changed
    }

    /// Whether every instruction `i` reads is made outside the loop
    /// `in_loop` marks.
    fn operands_outside_loop(&self, def_block: &[usize], in_loop: &[bool], i: u32) -> bool {
        let mut ok = true;
        for_each_operand(&self.insts[i as usize].op, |v| {
            if let V::Inst(d) = v {
                let b = def_block[d as usize];
                if b == usize::MAX || in_loop[b] {
                    ok = false;
                }
            }
        });
        ok
    }

    /// [`HOIST`]: a uniform heap handle (and its annotation, and what its
    /// slot is computed from without an effect) made alike in blocks that
    /// do not dominate each other is made once, at the end of the block
    /// that dominates them all, where what it reads is already made; the
    /// others read that one. Returns whether one moved. From vodka
    /// `crates/larp-shader/src/emit/bitcode/opt.rs` (`hoist_heap_handles`).
    fn hoist_heap_handles(&mut self) -> bool {
        let effects = self.effects();
        let uniform_heap_handle = |args: &[V]| {
            args.get(3)
                .is_some_and(|&nu| self.int_k(nu) == Some((1, 0)))
        };
        let is_pure_handle_op = |i: u32| -> bool {
            if self.class(&effects, i) != Effect::Pure {
                return false;
            }
            match &self.insts[i as usize].op {
                Op::Bin(..) | Op::Cmp(..) | Op::Select(..) | Op::Cast(..) => true,
                Op::Call(f, args) => {
                    let f = &self.funcs[*f as usize];
                    f.attr == Some(Attr::ReadNone)
                        && (f.name != "dx.op.createHandleFromHeap" || uniform_heap_handle(args))
                }
                _ => false,
            }
        };
        let mut needed = vec![false; self.insts.len()];
        let mut work = Vec::new();
        for blk in &self.blocks {
            for &i in &blk.body {
                if let Op::Call(f, args) = &self.insts[i as usize].op
                    && self.funcs[*f as usize].name == "dx.op.createHandleFromHeap"
                    && uniform_heap_handle(args)
                    && !needed[i as usize]
                {
                    needed[i as usize] = true;
                    work.push(i);
                }
            }
        }
        if work.is_empty() {
            return false;
        }
        while let Some(i) = work.pop() {
            for_each_operand(&self.insts[i as usize].op, |v| {
                if let V::Inst(u) = v
                    && !needed[u as usize]
                    && is_pure_handle_op(u)
                {
                    needed[u as usize] = true;
                    work.push(u);
                }
            });
        }
        for blk in &self.blocks {
            for &i in &blk.body {
                if let Op::Call(f, args) = &self.insts[i as usize].op
                    && self.funcs[*f as usize].name == "dx.op.annotateHandle"
                    && let Some(&V::Inst(h)) = args.get(1)
                    && needed[h as usize]
                {
                    needed[i as usize] = true;
                }
            }
        }
        let mut any_changed = false;
        for _ in 0..8 {
            let tree = self.dominator_tree();
            if tree.order.len() < 3 {
                break;
            }
            let n = self.blocks.len();
            let mut def_block = vec![usize::MAX; self.insts.len()];
            for &b in &tree.order {
                for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                    def_block[i as usize] = b;
                }
            }
            let mut index_by_key: HashMap<Key, usize> = HashMap::new();
            let mut groups: Vec<Vec<(usize, u32)>> = Vec::new();
            for &b in &tree.order[1..] {
                for &i in &self.blocks[b].body {
                    if !needed[i as usize] {
                        continue;
                    }
                    let Some(key) = self.key(i) else {
                        continue;
                    };
                    if let Some(&g) = index_by_key.get(&key) {
                        groups[g].push((b, i));
                    } else {
                        index_by_key.insert(key, groups.len());
                        groups.push(vec![(b, i)]);
                    }
                }
            }
            let mut move_out = vec![false; self.insts.len()];
            let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
            let mut hoist_to: Vec<Vec<u32>> = vec![Vec::new(); n];
            let mut round_changed = false;
            for places in groups {
                let first = places[0].0;
                if places.len() < 2 || places.iter().all(|&(b, _)| b == first) {
                    continue;
                }
                let lca = places[1..]
                    .iter()
                    .fold(first, |acc, &(b, _)| tree.common(acc, b));
                if places.iter().any(|&(b, _)| b == lca) {
                    continue;
                }
                let kept = places[0].1;
                let mut ready = true;
                for_each_operand(&self.insts[kept as usize].op, |v| {
                    if let V::Inst(op) = v {
                        let b = def_block[op as usize];
                        if b == usize::MAX || !Self::dominates(&tree.idom, b, lca) {
                            ready = false;
                        }
                    }
                });
                if !ready {
                    continue;
                }
                move_out[kept as usize] = true;
                hoist_to[lca].push(kept);
                for &(_, other) in &places[1..] {
                    repl[other as usize] = Some(V::Inst(kept));
                }
                round_changed = true;
            }
            if !round_changed {
                break;
            }
            any_changed = true;
            for &b in &tree.order {
                self.blocks[b]
                    .body
                    .retain(|&i| !move_out[i as usize] && repl[i as usize].is_none());
                self.blocks[b].body.append(&mut hoist_to[b]);
            }
            self.rewrite_values(&repl);
        }
        any_changed
    }

    /// Whether block `a` dominates block `b` (`idom`: each block's
    /// immediate dominator, the root its own).
    fn dominates(idom: &[usize], a: usize, mut b: usize) -> bool {
        loop {
            if b == a {
                return true;
            }
            let p = idom[b];
            if p == b || p == usize::MAX {
                return false;
            }
            b = p;
        }
    }

    /// [`WIDE`]: constant buffer reads by byte address (`cbuffer_dword`:
    /// the row `at >> 4`, the dword `(at >> 2) & 3`) of one row, from
    /// addresses whose terms are multiples of 16 and whose constants share
    /// the row, give the read of a block above or the same; the dword
    /// picked in the row is a constant (`cross_block`: of a block above;
    /// else only the same). Returns whether one changed.
    fn fuse_cbuffer_rows(&mut self, cross_block: bool) -> bool {
        if self.blocks.is_empty() {
            return false;
        }
        let is_row_read: Vec<bool> = self
            .funcs
            .iter()
            .map(|f| f.name.starts_with("dx.op.cbufferLoadLegacy."))
            .collect();
        if !is_row_read.iter().any(|&r| r) {
            return false;
        }
        let tree = self.dominator_tree();
        let idom = &tree.idom;
        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut seen: HashMap<(u32, V, Vec<V>, u32), Vec<(u32, usize)>> = HashMap::new();
        let mut dwords: Vec<(u32, u32)> = Vec::new();
        for &b in &tree.order {
            for &i in &self.blocks[b].body {
                match &self.insts[i as usize].op {
                    Op::Call(f, args) if self.funcs[*f as usize].name == "dx.op.tertiary.i32" => {
                        // Ubfe(2, 2, at)
                        if let &[opcode, width, by, at] = args.as_slice()
                            && self.int_k(opcode) == Some((32, 52))
                            && self.int_k(width) == Some((32, 2))
                            && self.int_k(by) == Some((32, 2))
                            && let Some((_, offset)) = self.row_aligned_address(at)
                        {
                            dwords.push((i, (offset >> 2) & 3));
                        }
                    }
                    Op::Call(f, args) if is_row_read[*f as usize] => {
                        let &[_, handle, row] = args.as_slice() else {
                            continue;
                        };
                        let at = match self.op_of(row) {
                            Some(&Op::Bin(Bin::LShr, at, by))
                                if self.int_k(by) == Some((32, 4)) =>
                            {
                                at
                            }
                            // Ubfe(28, 4, at)
                            Some(Op::Call(g, a))
                                if self.funcs[*g as usize].name == "dx.op.tertiary.i32"
                                    && a.len() == 4
                                    && self.int_k(a[0]) == Some((32, 52))
                                    && self.int_k(a[1]) == Some((32, 28))
                                    && self.int_k(a[2]) == Some((32, 4)) =>
                            {
                                a[3]
                            }
                            _ => continue,
                        };
                        let Some((terms, offset)) = self.row_aligned_address(at) else {
                            continue;
                        };
                        let reads = seen.entry((*f, handle, terms, offset >> 4)).or_default();
                        let earlier = reads.iter().find(|&&(_, at)| {
                            at == b || (cross_block && Self::dominates(idom, at, b))
                        });
                        match earlier {
                            Some(&(first, _)) => repl[i as usize] = Some(V::Inst(first)),
                            None => reads.push((i, b)),
                        }
                    }
                    &Op::Bin(Bin::And, x, y) => {
                        let (shifted, mask) = if self.int_k(y).is_some() {
                            (x, y)
                        } else {
                            (y, x)
                        };
                        if self.int_k(mask) != Some((32, 3)) {
                            continue;
                        }
                        let Some(&Op::Bin(Bin::LShr, at, by)) = self.op_of(shifted) else {
                            continue;
                        };
                        if self.int_k(by) != Some((32, 2)) {
                            continue;
                        }
                        if let Some((_, offset)) = self.row_aligned_address(at) {
                            dwords.push((i, (offset >> 2) & 3));
                        }
                    }
                    _ => {}
                }
            }
        }
        for (i, dword) in dwords {
            repl[i as usize] = Some(self.i32(dword));
        }
        if repl.iter().all(Option::is_none) {
            return false;
        }
        for blk in &mut self.blocks {
            blk.body.retain(|&i| repl[i as usize].is_none());
        }
        self.rewrite_values(&repl);
        true
    }

    /// [`WIDE`]: a raw read of more dwords than the lanes its extracts
    /// take, up to the last one, reads only those.
    fn narrow_raw_loads(&mut self) {
        let reached = self.reached();
        // The lanes extracted (0 to 3); 0xFF: a use of the whole value or
        // its status.
        let mut used_lanes = vec![0u8; self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            for &p in &blk.phis {
                for_each_operand(&self.insts[p as usize].op, |v| {
                    if let V::Inst(src) = v {
                        used_lanes[src as usize] = 0xFF;
                    }
                });
            }
            for &id in &blk.body {
                if let Op::Extract(V::Inst(src), lane) = self.insts[id as usize].op {
                    if lane <= 3 {
                        if used_lanes[src as usize] != 0xFF {
                            used_lanes[src as usize] |= 1u8 << lane;
                        }
                    } else {
                        used_lanes[src as usize] = 0xFF;
                    }
                    continue;
                }
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(src) = v {
                        used_lanes[src as usize] = 0xFF;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(src), _, _)) = blk.term {
                used_lanes[src as usize] = 0xFF;
            }
        }
        for b in 0..self.blocks.len() {
            if !reached[b] {
                continue;
            }
            for pos in 0..self.blocks[b].body.len() {
                let id = self.blocks[b].body[pos];
                let lanes = used_lanes[id as usize];
                if lanes == 0 || lanes == 0xFF {
                    continue;
                }
                let Some((_, _, width)) = self.raw_read_args(V::Inst(id)) else {
                    continue;
                };
                let max_lane = 31 - u32::from(lanes).leading_zeros();
                if max_lane + 1 < width {
                    let mask = self.i8(((1u32 << (max_lane + 1)) - 1) as u8);
                    if let Op::Call(_, args) = &mut self.insts[id as usize].op {
                        args[4] = mask;
                    }
                }
            }
        }
    }

    /// [`WIDE`]: a read of a read-only view's dword that a wide read of the
    /// block took at most 48 instructions before, with nothing that writes
    /// between them, gives that read's lane. Returns whether one did.
    fn forward_raw_lanes(&mut self) -> bool {
        let effects = self.effects();
        let mut lanes = HashMap::new();
        let mut forward = HashMap::new();
        for block in &self.blocks {
            lanes.clear();
            for (pos, &id) in block.body.iter().enumerate() {
                if self.class(&effects, id) == Effect::Writes {
                    lanes.clear();
                    continue;
                }
                let Some((f, args, width)) = self.raw_read_args(V::Inst(id)) else {
                    continue;
                };
                if self.raw_srv_load(id).is_none() || self.int_k(args[5]) != Some((32, 4)) {
                    continue;
                }
                let mut terms = Vec::new();
                let mut start = 0;
                self.split_byte_address(args[2], 6, &mut terms, &mut start);
                if start & 3 != 0 {
                    continue;
                }
                terms.sort_unstable();
                for lane in 0..width {
                    let Some(byte) = start.checked_add(4 * lane) else {
                        break;
                    };
                    let key = (f, args[1], terms.clone(), byte);
                    if let Some(&(prior, component, at)) = lanes.get(&key)
                        && pos - at <= 48
                    {
                        forward.insert((id, lane), (prior, component));
                    } else if width > 1 {
                        lanes.insert(key, (id, lane, pos));
                    }
                }
            }
        }
        if forward.is_empty() {
            return false;
        }
        let mut changed = false;
        for block in &self.blocks {
            for &id in &block.body {
                if let Op::Extract(V::Inst(src), component) = &mut self.insts[id as usize].op
                    && let Some(&(from, lane)) = forward.get(&(*src, *component))
                {
                    *src = from;
                    *component = lane;
                    changed = true;
                }
            }
        }
        changed
    }

    /// The instructions of the blocks reached from the entry, and the raw
    /// buffer loads among them (`dx.op.rawBufferLoad.*`): what a program's
    /// clean-up leaves, as the census counts it.
    pub(crate) fn size(&self) -> [u32; 2] {
        let reached = self.reached();
        let mut size = [0; 2];
        for (blk, _) in self.blocks.iter().zip(&reached).filter(|(_, r)| **r) {
            for &i in blk.phis.iter().chain(&blk.body) {
                size[0] += 1;
                if let Op::Call(f, _) = self.insts[i as usize].op
                    && self.funcs[f as usize]
                        .name
                        .starts_with("dx.op.rawBufferLoad")
                {
                    size[1] += 1;
                }
            }
        }
        size
    }

    /// See [`Usage`]: over the blocks reached from the entry.
    pub(crate) fn usage(&self) -> Usage {
        let mut u = Usage::default();
        let reached = self.reached();
        let wide = |ty: Ty| self.types[ty.0 as usize] == TypeDef::Int(64);
        // The first field of a handle's annotation: its kind, with the UAV
        // bit; the second: the component type and count.
        let annotation = |h: V| -> Option<(i64, i64)> {
            let V::Inst(a) = h else { return None };
            let Op::Call(f, args) = &self.insts[a as usize].op else {
                return None;
            };
            if self.funcs[*f as usize].name != "dx.op.annotateHandle" {
                return None;
            }
            let V::Const(props) = *args.get(2)? else {
                return None;
            };
            let Const::Aggregate(fields) = &self.consts[props as usize].1 else {
                return None;
            };
            match (
                &self.consts[fields[0] as usize].1,
                &self.consts[fields[1] as usize].1,
            ) {
                (Const::Int(kind), Const::Int(components)) => Some((*kind, *components)),
                _ => None,
            }
        };
        for (_, blk) in self.blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for &i in blk.phis.iter().chain(&blk.body) {
                let inst = &self.insts[i as usize];
                u.int64 |= wide(inst.ty);
                for_each_operand(&inst.op, |v| u.int64 |= wide(self.type_of(v)));
                let Op::Call(f, args) = &inst.op else {
                    continue;
                };
                let name = self.funcs[*f as usize].name.as_str();
                let name = name.strip_prefix("dx.op.").unwrap_or(name);
                if name.starts_with("wave") || name.starts_with("quad") {
                    u.wave_ops = true;
                } else if name == "createHandleFromHeap" {
                    match args.get(2).and_then(|&s| self.int_k(s)) {
                        Some((_, 0)) => u.heap_views = true,
                        _ => u.heap_samplers = true,
                    }
                } else if name == "discard" {
                    u.discard = true;
                } else if name.starts_with("atomic") && name.ends_with(".i64") {
                    u.atomic64 = true;
                    u.uav_writes = true;
                } else if name.starts_with("rawBufferStore")
                    || name.starts_with("bufferStore")
                    || name.starts_with("textureStore")
                    || name.starts_with("atomic")
                    || name == "bufferUpdateCounter"
                {
                    u.uav_writes = true;
                } else if name.starts_with("textureLoad") || name.starts_with("bufferLoad") {
                    u.typed_uav_loads |= args.get(1).and_then(|&h| annotation(h)).is_none_or(
                        |(kind, components)| kind & 0x1000 != 0 && components >> 8 & 0xff > 1,
                    );
                }
            }
        }
        u
    }

    /// A constant table no remaining load reads leaves the module (the
    /// validator refuses an internal declaration nothing uses). Shared
    /// memory stays declared whether it is read or not.
    fn drop_unused_tables(&mut self) {
        let mut used: Vec<bool> = self.globals.iter().map(|g| g.init.is_none()).collect();
        if used.iter().all(|&u| u) {
            return;
        }
        for blk in &self.blocks {
            for &i in blk.phis.iter().chain(&blk.body) {
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Global(g) = v {
                        used[g as usize] = true;
                    }
                });
            }
        }
        for md in &self.mds {
            if let MdDef::Value(_, V::Global(g)) = md {
                used[*g as usize] = true;
            }
        }
        if used.iter().all(|&u| u) {
            return;
        }
        let mut new = vec![u32::MAX; used.len()];
        for (next, (old, _)) in used.iter().enumerate().filter(|u| *u.1).enumerate() {
            new[old] = next as u32;
        }
        let mut old = 0;
        self.globals.retain(|_| {
            old += 1;
            used[old - 1]
        });
        let renumber = |v: V| match v {
            V::Global(g) if used[g as usize] => V::Global(new[g as usize]),
            v => v,
        };
        for inst in &mut self.insts {
            map_operands(&mut inst.op, renumber);
        }
        for md in &mut self.mds {
            if let MdDef::Value(_, v) = md {
                *v = renumber(*v);
            }
        }
    }

    /// Declarations no remaining call names leave the module (the validator
    /// refuses an external function nothing uses); the others keep their
    /// order, so `main` stays function 0.
    fn drop_unused_functions(&mut self) {
        let mut used: Vec<bool> = self.funcs.iter().map(|f| f.body).collect();
        for blk in &self.blocks {
            for &i in blk.phis.iter().chain(&blk.body) {
                if let Op::Call(f, _) = self.insts[i as usize].op {
                    used[f as usize] = true;
                }
            }
        }
        for md in &self.mds {
            if let MdDef::Value(_, V::Func(f)) = md {
                used[*f as usize] = true;
            }
        }
        if used.iter().all(|&u| u) {
            return;
        }
        let mut new = vec![u32::MAX; used.len()];
        for (next, (old, _)) in used.iter().enumerate().filter(|u| *u.1).enumerate() {
            new[old] = next as u32;
        }
        let mut old = 0;
        self.funcs.retain(|_| {
            old += 1;
            used[old - 1]
        });
        self.func_ids = self
            .funcs
            .iter()
            .enumerate()
            .map(|(i, f)| (f.name.clone(), i as u32))
            .collect();
        // Instructions that left their block keep a stale number: nothing
        // reads them again. (One left by an earlier call of this may name a
        // function past the ones there are now.)
        for inst in &mut self.insts {
            if let Op::Call(f, _) = &mut inst.op
                && used.get(*f as usize) == Some(&true)
            {
                *f = new[*f as usize];
            }
        }
        for md in &mut self.mds {
            if let MdDef::Value(_, V::Func(f)) = md {
                *f = new[*f as usize];
            }
        }
    }
}

// From vodka `crates/larp-shader/src/emit/bitcode/opt.rs` (its tests of
// `INT_RANGE`, `WIDE` and the hoisting, some of them adapted).
#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::shader::Shader;

    pub(super) fn instruction(m: &Module, v: V) -> &Op {
        let V::Inst(i) = v else {
            panic!("expected an instruction")
        };
        &m.insts[i as usize].op
    }

    fn stored(m: &Module, b: usize) -> Vec<V> {
        m.blocks[b]
            .body
            .iter()
            .filter_map(|&i| match m.insts[i as usize].op {
                Op::Store(_, v) => Some(v),
                _ => None,
            })
            .collect()
    }

    pub(super) fn calls(m: &Module, b: usize, name: &str) -> Vec<V> {
        m.blocks[b]
            .body
            .iter()
            .copied()
            .map(V::Inst)
            .filter(|&v| m.call_args(v, name).is_some())
            .collect()
    }

    /// A raw read of one dword at `address` (`float`: as `f32`).
    pub(super) fn raw(s: &mut Shader, b: usize, handle: V, address: V, float: bool) -> V {
        let unused = s.m.undef(s.t.i32);
        let one = s.m.i8(1);
        let four = s.m.i32(4);
        let (name, ret) = if float {
            ("rawBufferLoad.f32", s.t.res_ret)
        } else {
            let i32t = s.t.i32;
            let ret =
                s.m.named_struct("dx.types.ResRet.i32", vec![i32t, i32t, i32t, i32t, i32t]);
            ("rawBufferLoad.i32", ret)
        };
        s.op(
            b,
            name,
            Attr::ReadOnly,
            ret,
            139,
            &[handle, address, unused, one, four],
        )
    }

    fn mask_of(m: &Module, read: V, name: &str) -> Option<(u32, u64)> {
        m.int_k(m.call_args(read, name).unwrap()[4])
    }

    #[test]
    fn coalesces_two_three_and_four_raw_dwords_with_original_extracts() {
        for float in [false, true] {
            for width in 2..=4 {
                let mut s = Shader::new(false);
                let b = s.entry;
                let handle = s.root_srv_handle(3);
                let ptr = s.m.global("offset", s.t.i32, 3);
                let at = s.m.load(b, ptr);
                let bound = s.m.i32(0xfffc);
                let base = s.m.bin(b, Bin::And, at, bound);
                let mut reads = Vec::new();
                let mut extracts = Vec::new();
                for n in 0..width {
                    let delta = s.m.i32(4 * n);
                    let at = if n == 0 {
                        base
                    } else {
                        s.m.bin(b, Bin::Add, base, delta)
                    };
                    let read = raw(&mut s, b, handle, at, float);
                    reads.push(read);
                    extracts.push(s.m.extract(b, read, 0));
                }
                s.m.terminate(b, Term::Ret);

                s.m.optimise(WIDE);

                let name = if float {
                    "dx.op.rawBufferLoad.f32"
                } else {
                    "dx.op.rawBufferLoad.i32"
                };
                assert_eq!(calls(&s.m, b, name), [reads[0]]);
                assert_eq!(mask_of(&s.m, reads[0], name), Some((8, (1 << width) - 1)));
                for (n, v) in extracts.into_iter().enumerate() {
                    assert!(matches!(instruction(&s.m, v), Op::Extract(r, lane)
                        if *r == reads[0] && *lane == n as u32));
                }
            }
        }
    }

    #[test]
    fn raw_widening_accepts_or_offsets_only_when_they_cannot_overlap() {
        for aligned in [false, true] {
            let mut s = Shader::new(false);
            let b = s.entry;
            let handle = s.root_srv_handle(3);
            let ptr = s.m.global("offset", s.t.i32, 3);
            let at = s.m.load(b, ptr);
            let bound = s.m.i32(if aligned { 0xfff0 } else { 0xfff8 });
            let base = s.m.bin(b, Bin::And, at, bound);
            let four = s.m.i32(4);
            let eight = s.m.i32(8);
            let twelve = s.m.i32(12);
            let b4 = s.m.bin(b, Bin::Add, base, four);
            let b8 = s.m.bin(b, Bin::Or, eight, base);
            let b12 = s.m.bin(b, Bin::Or, base, twelve);
            let first = raw(&mut s, b, handle, base, false);
            let second = raw(&mut s, b, handle, b4, false);
            let third = raw(&mut s, b, handle, b8, false);
            let fourth = raw(&mut s, b, handle, b12, false);
            let value = s.m.extract(b, fourth, 0);
            s.m.terminate(b, Term::Ret);

            s.m.optimise(WIDE);

            let name = "dx.op.rawBufferLoad.i32";
            let (remaining, mask, read, lane) = if aligned {
                (vec![first], 15, first, 3)
            } else {
                (vec![first, third, fourth], 3, fourth, 0)
            };
            assert!(!remaining.contains(&second));
            assert_eq!(calls(&s.m, b, name), remaining);
            assert_eq!(mask_of(&s.m, first, name), Some((8, mask)));
            assert!(
                matches!(instruction(&s.m, value), Op::Extract(r, n) if (*r, *n) == (read, lane))
            );
        }
    }

    #[test]
    fn joins_adjacent_masked_reads_and_offsets_each_extract() {
        let mut s = Shader::new(false);
        let b = s.entry;
        let handle = s.root_srv_handle(3);
        let zero = s.m.i32(0);
        let eight = s.m.i32(8);
        let mask2 = s.m.i8(3);
        let reads = [
            raw(&mut s, b, handle, zero, false),
            raw(&mut s, b, handle, eight, false),
        ];
        let mut extracts = Vec::new();
        for read in reads {
            let V::Inst(i) = read else { unreachable!() };
            let Op::Call(_, args) = &mut s.m.insts[i as usize].op else {
                unreachable!()
            };
            args[4] = mask2;
            extracts.push(s.m.extract(b, read, 0));
            extracts.push(s.m.extract(b, read, 1));
        }
        s.m.terminate(b, Term::Ret);

        s.m.optimise(WIDE);

        let name = "dx.op.rawBufferLoad.i32";
        assert_eq!(calls(&s.m, b, name), [reads[0]]);
        assert_eq!(mask_of(&s.m, reads[0], name), Some((8, 15)));
        for (lane, v) in extracts.into_iter().enumerate() {
            assert!(matches!(instruction(&s.m, v), Op::Extract(r, n)
                if *r == reads[0] && *n == lane as u32));
        }
    }

    #[test]
    fn raw_coalescing_respects_stores_atomics_barriers_and_status() {
        for hazard in 0..5 {
            let mut s = Shader::new(false);
            let b = s.entry;
            let index = s.m.i32(0);
            let four = s.m.i32(4);
            // (a writable view: only `coalesce_raw_reads` takes it)
            let handle = s.heap_handle(b, index, false, false, (11 | 0x1000, 0));
            let first = raw(&mut s, b, handle, index, true);
            s.m.extract(b, first, 0);
            let ptr = s.m.global("may_alias", s.t.i32, 3);
            match hazard {
                0 => s.m.store(b, ptr, four),
                1 => {
                    s.m.atomic(b, super::super::Rmw::Add, ptr, four);
                }
                2 => {
                    s.op(b, "barrier", Attr::NoDuplicate, s.t.void, 80, &[four]);
                }
                3 => {
                    s.m.extract(b, first, 4);
                }
                _ => {
                    s.m.extract(b, first, 1);
                }
            }
            let second = raw(&mut s, b, handle, four, true);
            s.m.extract(b, second, 0);
            s.m.terminate(b, Term::Ret);

            s.m.optimise(WIDE);

            assert_eq!(calls(&s.m, b, "dx.op.rawBufferLoad.f32"), [first, second]);
        }
    }

    #[test]
    fn raw_coalescing_does_not_assume_wrapping_or_saturating_adds_are_affine() {
        for bound in [u32::MAX - 3, 0x7fff_fffc] {
            let mut s = Shader::new(false);
            let b = s.entry;
            let handle = s.root_srv_handle(3);
            let ptr = s.m.global("offset", s.t.i32, 3);
            let at = s.m.load(b, ptr);
            let bound = s.m.i32(bound);
            let base = s.m.bin(b, Bin::And, at, bound);
            let four = s.m.i32(4);
            let address = s.m.bin(b, Bin::Add, base, four);
            let a = raw(&mut s, b, handle, base, true);
            let c = raw(&mut s, b, handle, address, true);
            s.m.terminate(b, Term::Ret);

            s.m.coalesce_raw_reads();

            assert_eq!(calls(&s.m, b, "dx.op.rawBufferLoad.f32"), [a, c]);
        }
    }

    #[test]
    fn a_wide_read_keeps_the_clamp_its_first_read_had() {
        // `widen_regions` takes reads under the lowering's clamp as one group:
        // past 0x7fff_ffc0 every dword lies outside any view, clamped or not.
        let mut s = Shader::new(false);
        let b = s.entry;
        let handle = s.root_srv_handle(3);
        let ptr = s.m.global("offset", s.t.i32, 3);
        let at = s.m.load(b, ptr);
        let bound = s.m.i32(0x7fff_fffc);
        let base = s.m.bin(b, Bin::And, at, bound);
        let four = s.m.i32(4);
        let address = s.m.bin(b, Bin::Add, base, four);
        let a = raw(&mut s, b, handle, base, true);
        let c = raw(&mut s, b, handle, address, true);
        let x = s.m.extract(b, c, 0);
        s.m.terminate(b, Term::Ret);

        s.m.optimise(WIDE);

        let name = "dx.op.rawBufferLoad.f32";
        assert_eq!(calls(&s.m, b, name), [a]);
        let at = s.m.call_args(a, name).unwrap()[2];
        assert!(
            s.m.umin_limit(instruction(&s.m, at))
                .is_some_and(|(_, k)| k == 0x7fff_ffc0)
        );
        assert!(matches!(instruction(&s.m, x), Op::Extract(r, 1) if *r == a));
    }

    #[test]
    fn coalesces_guarded_offsets_from_tagged_heap_entries_and_view_shifts() {
        let mut s = Shader::new(false);
        let b = s.entry;
        let table = s.root_srv_handle(SLOT_TABLES);
        let shifts = s.root_srv_handle(SLOT_SHIFTS);
        let zero = s.m.i32(0);
        let two = s.m.i32(2);
        let four = s.m.i32(4);
        let top = s.m.i32(31);
        let last = s.m.i32(crate::emit::shader::SLOT_STRIDES_COUNT - 1);
        let read = raw(&mut s, b, table, zero, true);
        let word = s.m.extract(b, read, 0);
        let word = s.m.cast(b, Cast::Bitcast, word, s.t.i32);
        let tag = s.m.bin(b, Bin::LShr, word, top);
        let in_heap = s.m.cmp(b, pred::NE, tag, zero);
        let heap_offset = s.m.bin(b, Bin::Shl, word, four);
        let index = s.op(b, "binary.i32", Attr::ReadNone, s.t.i32, 40, &[word, last]);
        let address = s.m.bin(b, Bin::Shl, index, two);
        let shift = raw(&mut s, b, shifts, address, true);
        let bias = s.m.extract(b, shift, 0);
        let bias = s.m.cast(b, Cast::Bitcast, bias, s.t.i32);
        let base = s.m.select(b, in_heap, heap_offset, bias);
        let handle = s.heap_handle(b, word, false, false, (11, 0));
        let ptr = s.m.global("offset", s.t.i32, 3);
        let dynamic = s.m.load(b, ptr);
        let mask = s.m.i32(0x7ffc);
        let dynamic = s.m.bin(b, Bin::And, dynamic, mask);
        let mut loads = Vec::new();
        for k in [4, 8, 12, 16] {
            let delta = s.m.i32(k);
            let off = s.m.bin(b, Bin::Add, dynamic, delta);
            let sum = if k == 8 {
                s.m.bin(b, Bin::Add, off, base)
            } else {
                s.m.bin(b, Bin::Add, base, off)
            };
            let wrapped = s.m.cmp(b, pred::IULT, sum, base);
            let guarded = s.m.select(b, wrapped, off, sum);
            let load = raw(&mut s, b, handle, guarded, true);
            loads.push(load);
            s.m.extract(b, load, 0);
        }
        s.m.terminate(b, Term::Ret);

        s.m.optimise(WIDE);

        let name = "dx.op.rawBufferLoad.f32";
        assert_eq!(calls(&s.m, b, name), [read, shift, loads[0]]);
        assert_eq!(mask_of(&s.m, loads[0], name), Some((8, 15)));
    }

    #[test]
    fn reads_through_a_heap_view_join_over_a_shift_chosen_between_two_views() {
        // The address under the lowering's clamp: UMax(x, x + shift), the
        // shift one of two, x a multiple of 16 bytes plus a constant. Without
        // `HEAPS` the four addresses share no term.
        for heaps in [false, true] {
            let mut s = Shader::new(false);
            let b = s.entry;
            let ptr = s.m.global("offset", s.t.i32, 3);
            let index = s.m.load(b, ptr);
            let handle = s.heap_handle(b, index, false, false, (11, 0));
            let rows = s.m.i32(!15);
            let low = s.m.i32(12);
            let zero = s.m.i32(0);
            let x = s.m.load(b, ptr);
            let x = s.m.bin(b, Bin::And, x, rows);
            let far = s.m.load(b, ptr);
            let far = s.m.bin(b, Bin::And, far, rows);
            let near = s.m.load(b, ptr);
            let near = s.m.bin(b, Bin::And, near, low);
            let which = s.m.load(b, ptr);
            let which = s.m.cmp(b, pred::NE, which, zero);
            let shift = s.m.select(b, which, far, near);
            let mut loads = Vec::new();
            for k in [0, 4, 8, 12, 16] {
                let k = s.m.i32(k);
                let at = s.m.bin(b, Bin::Add, x, k);
                let biased = s.m.bin(b, Bin::Add, at, shift);
                let at = s.op(b, "binary.i32", Attr::ReadNone, s.t.i32, 39, &[at, biased]);
                let load = raw(&mut s, b, handle, at, true);
                loads.push(load);
                s.m.extract(b, load, 0);
            }
            s.m.terminate(b, Term::Ret);

            s.m.optimise(if heaps { WIDE | HEAPS } else { WIDE });

            let name = "dx.op.rawBufferLoad.f32";
            if heaps {
                // One read for the stretch of 16 bytes; the fifth lies in
                // the next.
                assert_eq!(calls(&s.m, b, name), [loads[0], loads[4]]);
                assert_eq!(mask_of(&s.m, loads[0], name), Some((8, 15)));
                assert_eq!(mask_of(&s.m, loads[4], name), Some((8, 1)));
            } else {
                assert_eq!(calls(&s.m, b, name), loads);
            }
        }
    }

    #[test]
    fn reads_guarded_by_the_view_shift_join_in_a_run_without_holes() {
        // `shifted` as the pass's lowering makes it: UMax(off, off + shift),
        // then the lowering's clamp. A gap ends the run.
        let mut s = Shader::new(false);
        let b = s.entry;
        let handle = s.root_srv_handle(3);
        let ptr = s.m.global("offset", s.t.i32, 3);
        let off = s.m.load(b, ptr);
        let bounded = s.m.i32(0x00ff_fffc);
        let off = s.m.bin(b, Bin::And, off, bounded);
        let q = s.m.global("shift", s.t.i32, 3);
        let shift = s.m.load(b, q);
        let twelve = s.m.i32(12);
        let shift = s.m.bin(b, Bin::And, shift, twelve);
        let mut loads = Vec::new();
        for k in [0, 4, 12] {
            let delta = s.m.i32(k);
            let at = s.m.bin(b, Bin::Add, off, delta);
            let biased = s.m.bin(b, Bin::Add, at, shift);
            let guarded = s.op(b, "binary.i32", Attr::ReadNone, s.t.i32, 39, &[at, biased]);
            let load = raw(&mut s, b, handle, guarded, false);
            s.m.extract(b, load, 0);
            loads.push(load);
        }
        s.m.terminate(b, Term::Ret);

        s.m.optimise(WIDE);

        let name = "dx.op.rawBufferLoad.i32";
        assert_eq!(calls(&s.m, b, name)[..], [loads[0], loads[2]]);
        assert_eq!(mask_of(&s.m, loads[0], name), Some((8, 3)));
    }

    #[test]
    fn reads_of_one_view_join_unless_a_buffer_write_lies_between() {
        let mut s = Shader::new(false);
        let b = s.entry;
        let handle = s.root_srv_handle(3);
        let ptr = s.m.global("offset", s.t.i32, 3);
        let bounded = s.m.i32(0x00ff_fff0);
        let x = s.m.load(b, ptr);
        let x = s.m.bin(b, Bin::And, x, bounded);
        let y = s.m.load(b, ptr);
        let y = s.m.bin(b, Bin::And, y, bounded);
        // x + 12, x, x + 8, x + 4: one read of 4 dwords, where x's was.
        let at = |s: &mut Shader, base: V, k: u32| {
            let k = s.m.i32(k);
            s.m.bin(b, Bin::Add, base, k)
        };
        let a12 = at(&mut s, x, 12);
        let l12 = raw(&mut s, b, handle, a12, true);
        let l0 = raw(&mut s, b, handle, x, true);
        let a8 = at(&mut s, x, 8);
        let l8 = raw(&mut s, b, handle, a8, true);
        let a4 = at(&mut s, x, 4);
        let l4 = raw(&mut s, b, handle, a4, true);
        let lanes = [l12, l0, l8, l4].map(|l| s.m.extract(b, l, 0));
        // 64 and 68 with a barrier between: two reads.
        let c0 = s.m.i32(64);
        let c4 = s.m.i32(68);
        let lc0 = raw(&mut s, b, handle, c0, true);
        let four = s.m.i32(4);
        s.op(b, "barrier", Attr::NoDuplicate, s.t.void, 80, &[four]);
        let lc4 = raw(&mut s, b, handle, c4, true);
        s.m.extract(b, lc0, 0);
        s.m.extract(b, lc4, 0);
        // y + 16 and y + 24: one read of 3 dwords, its lanes 0 and 2.
        let g16 = at(&mut s, y, 16);
        let lg16 = raw(&mut s, b, handle, g16, true);
        let g24 = at(&mut s, y, 24);
        let lg24 = raw(&mut s, b, handle, g24, true);
        let gaps = [lg16, lg24].map(|l| s.m.extract(b, l, 0));
        s.m.terminate(b, Term::Ret);

        s.m.optimise(WIDE);

        let name = "dx.op.rawBufferLoad.f32";
        let reads: Vec<_> = calls(&s.m, b, name)
            .into_iter()
            .map(|r| mask_of(&s.m, r, name).unwrap().1)
            .collect();
        assert_eq!(reads, [15, 1, 1, 7]);
        let wide = calls(&s.m, b, name)[0];
        for (v, lane) in lanes.into_iter().zip([3, 0, 2, 1]) {
            assert!(matches!(instruction(&s.m, v), Op::Extract(r, n) if (*r, *n) == (wide, lane)));
        }
        for (v, lane) in gaps.into_iter().zip([0, 2]) {
            assert!(matches!(instruction(&s.m, v), Op::Extract(_, n) if *n == lane));
        }
    }

    #[test]
    fn constant_reads_of_one_row_are_one_read() {
        let mut s = Shader::new(false);
        let b = s.entry;
        let h = s.root_cbv_handle(0);
        let k0 = s.m.i32(0);
        let k4 = s.m.i32(4);
        let k16 = s.m.i32(16);
        let k20 = s.m.i32(20);
        let tid = s.op(b, "threadIdInGroup.i32", Attr::ReadNone, s.t.i32, 95, &[k0]);
        // (tid << 4) + 16 and (tid << 4) + 20: one row.
        let base = s.m.bin(b, Bin::Shl, tid, k4);
        let at0 = s.m.bin(b, Bin::Add, base, k16);
        let at1 = s.m.bin(b, Bin::Add, base, k20);
        let row0 = s.m.bin(b, Bin::LShr, at0, k4);
        let row1 = s.m.bin(b, Bin::LShr, at1, k4);
        let c0 = s.op(
            b,
            "cbufferLoadLegacy.f32",
            Attr::ReadOnly,
            s.t.cbuf_ret,
            59,
            &[h, row0],
        );
        let c1 = s.op(
            b,
            "cbufferLoadLegacy.f32",
            Attr::ReadOnly,
            s.t.cbuf_ret,
            59,
            &[h, row1],
        );
        let x = s.m.extract(b, c0, 0);
        let y = s.m.extract(b, c1, 1);
        let sum = s.m.bin(b, Bin::Add, x, y);
        let ptr = s.m.global("out", s.t.f32, 3);
        s.m.store(b, ptr, sum);
        s.m.terminate(b, Term::Ret);

        s.m.optimise(DEAD | FOLD | WIDE);

        assert_eq!(calls(&s.m, b, "dx.op.cbufferLoadLegacy.f32").len(), 1);
    }

    #[test]
    fn proves_overflow_guards_with_bounded_phi_and_variable_arithmetic() {
        let mut m = Module::default();
        let entry = m.new_block();
        let left = m.new_block();
        let right = m.new_block();
        let join = m.new_block();
        let ty = m.int(32);
        let ptr = m.global("offsets", ty, 3);
        let x = m.load(entry, ptr);
        let y = m.load(entry, ptr);
        let limit = m.i32(15);
        let zero = m.i32(0);
        let flag = m.i32(32);
        let cond = m.cmp(entry, pred::NE, x, zero);
        m.terminate(entry, Term::CondBr(cond, left, right));
        let small = m.bin(left, Bin::And, x, limit);
        let bounded_or = m.bin(left, Bin::Or, small, flag);
        let other = m.bin(right, Bin::And, y, limit);
        m.terminate(left, Term::Br(join));
        m.terminate(right, Term::Br(join));
        let phi = m.phi(join, ty);
        m.set_phi(phi, vec![(bounded_or, left), (other, right)]);
        let ambiguous = m.phi(join, ty);
        m.set_phi(ambiguous, vec![(bounded_or, left), (y, right)]);
        let bound = m.bin(join, Bin::And, y, limit);
        let product = m.bin(join, Bin::Mul, phi, bound);
        let safe = m.bin(join, Bin::Add, product, phi);
        let unsafe_sum = m.bin(join, Bin::Add, ambiguous, bound);
        let high = m.i32(u32::MAX - 15);
        let at_limit = m.bin(join, Bin::Add, high, bound);
        let false_value = m.bool(false);
        for (sum, base, expected) in [
            (safe, phi, Some(false_value)),
            (safe, product, Some(false_value)),
            (safe, bound, None),
            (unsafe_sum, bound, None),
            (at_limit, bound, Some(false_value)),
        ] {
            let V::Inst(compare) = m.cmp(join, pred::IULT, sum, base) else {
                unreachable!()
            };
            assert_eq!(m.simplify_integer(compare, &mut false), expected);
        }
    }

    /// `main` with one block, a function without an effect and one that
    /// writes (after vodka's `Kit`).
    pub(super) struct Kit {
        pub(super) m: Module,
        pub(super) b: usize,
        pub(super) pure: V,
        pub(super) reads: V,
        pub(super) writes: V,
    }

    pub(super) fn kit() -> Kit {
        let mut m = Module::default();
        let i32t = m.int(32);
        let void = m.void();
        let fty = m.func_ty(i32t, vec![i32t, i32t]);
        m.ptr(fty);
        let pure = m.function("dx.op.binary.i32", fty, Some(Attr::ReadNone), false);
        let reads = m.function("dx.op.bufferLoad.i32", fty, Some(Attr::ReadOnly), false);
        let writes = m.function("dx.op.bufferStore.i32", fty, Some(Attr::NoUnwind), false);
        let main_ty = m.func_ty(void, vec![]);
        m.ptr(main_ty);
        m.function("main", main_ty, None, true);
        let b = m.new_block();
        Kit {
            m,
            b,
            pure,
            reads,
            writes,
        }
    }

    /// The names of the calls in block `b`.
    fn call_names(m: &Module, b: usize) -> Vec<&str> {
        m.blocks[b]
            .body
            .iter()
            .filter_map(|&i| match &m.insts[i as usize].op {
                Op::Call(f, _) => Some(m.funcs[*f as usize].name.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn hoists_shared_table_reads_and_uniform_heap_handles_out_of_a_loop() {
        let mut s = Shader::new(false);
        let entry = s.entry;
        let preheader = s.m.new_block();
        let header = s.m.new_block();
        let left = s.m.new_block();
        let right = s.m.new_block();
        let latch = s.m.new_block();
        let exit = s.m.new_block();
        let zero = s.m.i32(0);
        let one = s.m.i32(1);
        let two = s.m.i32(2);
        let five = s.m.i32(5);
        let offset = s.m.i32(64);
        let last = s.m.i32(crate::emit::shader::SLOT_STRIDES_COUNT - 1);
        let udata = s.user_data_handle();
        let table = s.root_srv_handle(SLOT_TABLES);
        let shifts = s.root_srv_handle(SLOT_SHIFTS);
        let i = s.m.phi(header, s.t.i32);
        let condition = s.m.cmp(header, pred::IULT, i, two);
        let next = s.m.bin(latch, Bin::Add, i, one);
        s.m.set_phi(i, vec![(zero, preheader), (next, latch)]);
        s.m.terminate(entry, Term::Br(preheader));
        s.m.terminate(preheader, Term::Br(header));
        s.m.terminate(header, Term::CondBr(condition, left, right));
        s.m.terminate(left, Term::Br(latch));
        s.m.terminate(right, Term::Br(latch));
        let repeat = s.m.cmp(latch, pred::IULT, next, five);
        s.m.terminate(latch, Term::CondBr(repeat, header, exit));
        s.m.terminate(exit, Term::Ret);

        let mut reads = Vec::new();
        for b in [left, right] {
            let row = s.op(
                b,
                "cbufferLoadLegacy.i32",
                Attr::ReadOnly,
                s.t.cbuf_ret,
                59,
                &[udata, zero],
            );
            let base = s.m.extract(b, row, 1);
            let at = s.m.bin(b, Bin::Add, base, offset);
            let slot = s.m.bin(b, Bin::LShr, at, five);
            let address = s.m.bin(b, Bin::Shl, slot, two);
            let slot = raw(&mut s, b, table, address, true);
            let word = s.m.extract(b, slot, 0);
            let index = s.m.cast(b, Cast::Bitcast, word, s.t.i32);
            let clamped = s.op(b, "binary.i32", Attr::ReadNone, s.t.i32, 40, &[index, last]);
            let shift_address = s.m.bin(b, Bin::Shl, clamped, two);
            let shift = raw(&mut s, b, shifts, shift_address, true);
            let shift = s.m.extract(b, shift, 0);
            let shift = s.m.cast(b, Cast::Bitcast, shift, s.t.i32);
            let handle = s.heap_handle(b, index, false, false, (11, 0));
            reads.push(raw(&mut s, b, handle, shift, true));
            // A table read the loop's counter moves, a handle by the
            // counter and a non-uniform handle stay in the loop.
            let varying = s.m.bin(b, Bin::Add, address, i);
            raw(&mut s, b, table, varying, true);
            s.heap_handle(b, i, false, false, (11, 0));
            s.heap_handle(b, index, false, true, (11, 0));
        }

        s.m.optimise(HOIST);

        let m = &s.m;
        assert_eq!(calls(m, preheader, "dx.op.cbufferLoadLegacy.i32").len(), 1);
        assert_eq!(calls(m, preheader, "dx.op.rawBufferLoad.f32").len(), 2);
        let heaps = calls(m, preheader, "dx.op.createHandleFromHeap");
        assert_eq!(heaps.len(), 1);
        let annotations: Vec<_> = calls(m, preheader, "dx.op.annotateHandle")
            .into_iter()
            .filter(|&a| m.call_args(a, "dx.op.annotateHandle").unwrap()[1] == heaps[0])
            .collect();
        assert_eq!(annotations.len(), 1);
        let first_read = m.call_args(reads[0], "dx.op.rawBufferLoad.f32").unwrap();
        let second_read = m.call_args(reads[1], "dx.op.rawBufferLoad.f32").unwrap();
        assert_eq!(first_read[1], annotations[0]);
        assert_eq!(second_read[1], annotations[0]);
        let shift_load = |args: &[V]| {
            let (address, _) = m.umin_limit(instruction(m, args[2])).unwrap();
            let Op::Cast(Cast::Bitcast, shift) = *instruction(m, address) else {
                panic!("expected a bitcast from the shift table");
            };
            let Op::Extract(load, 0) = *instruction(m, shift) else {
                panic!("expected the shift table's first component");
            };
            load
        };
        assert_eq!(shift_load(first_read), shift_load(second_read));
        for b in [left, right] {
            assert_eq!(calls(m, b, "dx.op.rawBufferLoad.f32").len(), 2);
            // The non-uniform handle stays.
            assert_eq!(calls(m, b, "dx.op.createHandleFromHeap").len(), 1);
        }
        // The handle by the counter, made alike on both sides, is made once
        // above them, in the loop.
        assert_eq!(calls(m, header, "dx.op.createHandleFromHeap").len(), 1);
    }

    /// A loop of one block with a host table read, handles of a binding
    /// and of the heap, and what reads them.
    #[test]
    fn loop_invariant_handles_and_host_table_reads_hoist_to_preheader() {
        let Kit {
            mut m,
            b: pre,
            writes,
            ..
        } = kit();
        let i1t = m.int(1);
        let i8t = m.int(8);
        let i32t = m.int(32);
        let bind_ty = m.named_struct("dx.types.ResBind", vec![i32t, i32t, i32t, i8t]);
        let props_ty = m.named_struct("dx.types.ResourceProperties", vec![i32t, i32t]);
        let create_ty = m.func_ty(i32t, vec![i32t, bind_ty, i32t, i1t]);
        let create = m.function(
            "dx.op.createHandleFromBinding",
            create_ty,
            Some(Attr::ReadNone),
            false,
        );
        let heap_ty = m.func_ty(i32t, vec![i32t, i32t, i1t, i1t]);
        let create_heap = m.function(
            "dx.op.createHandleFromHeap",
            heap_ty,
            Some(Attr::ReadNone),
            false,
        );
        let ann_ty = m.func_ty(i32t, vec![i32t, i32t, props_ty]);
        let annotate = m.function("dx.op.annotateHandle", ann_ty, Some(Attr::ReadNone), false);
        let load_ty = m.func_ty(i32t, vec![i32t, i32t, i32t]);
        let load = m.function(
            "dx.op.rawBufferLoad.i32",
            load_ty,
            Some(Attr::ReadOnly),
            false,
        );

        let slot = m.i32(u32::from(SLOT_MEMORY));
        let space = m.i32(ROOT_CBV_SPACE);
        let srv = m.i8(0);
        let bind = m.aggregate(bind_ty, &[slot, slot, space, srv]);
        let zero = m.i32(0);
        let one = m.i32(1);
        let limit = m.i32(4);
        let eleven = m.i32(11);
        let props = m.aggregate(props_ty, &[eleven, zero]);
        let op_create = m.i32(217);
        let op_heap = m.i32(218);
        let op_annotate = m.i32(216);
        let op_load = m.i32(139);
        let no = m.bool(false);
        let yes = m.bool(true);

        let header = m.new_block();
        let exit = m.new_block();
        let gid_ty = m.func_ty(i32t, vec![i32t]);
        let gid = m.function("dx.op.groupId.i32", gid_ty, Some(Attr::ReadNone), false);
        let index = m.call(pre, gid, vec![zero]);
        m.terminate(pre, Term::Br(header));

        let counter = m.phi(header, i32t);
        let made = m.call(header, create, vec![op_create, bind, slot, no]);
        let table = m.call(header, annotate, vec![op_annotate, made, props]);
        let fixed = m.call(header, load, vec![op_load, table, index]);
        let varying = m.call(header, load, vec![op_load, table, counter]);
        let made_heap = m.call(header, create_heap, vec![op_heap, fixed, no, no]);
        let heap = m.call(header, annotate, vec![op_annotate, made_heap, props]);
        m.call(header, writes, vec![heap, varying]);
        // A non-uniform heap handle stays in the loop.
        let non_uniform = m.call(header, create_heap, vec![op_heap, index, no, yes]);
        m.call(header, writes, vec![non_uniform, varying]);
        let next = m.bin(header, Bin::Add, counter, one);
        m.set_phi(counter, vec![(zero, pre), (next, header)]);
        let more = m.cmp(header, pred::IULT, next, limit);
        m.terminate(header, Term::CondBr(more, header, exit));
        m.terminate(exit, Term::Ret);

        m.optimise(HOIST);

        let moved = call_names(&m, pre);
        assert!(moved.contains(&"dx.op.createHandleFromBinding"));
        assert!(moved.contains(&"dx.op.rawBufferLoad.i32"));
        assert!(moved.contains(&"dx.op.createHandleFromHeap"));
        assert_eq!(
            moved
                .iter()
                .filter(|&&n| n == "dx.op.annotateHandle")
                .count(),
            2
        );
        let stayed = call_names(&m, header);
        assert_eq!(
            stayed
                .iter()
                .filter(|&&n| n == "dx.op.rawBufferLoad.i32")
                .count(),
            1
        );
        assert_eq!(
            stayed
                .iter()
                .filter(|&&n| n == "dx.op.createHandleFromHeap")
                .count(),
            1
        );
    }

    #[test]
    fn a_constant_read_from_a_heap_slot_stays_in_its_branch_of_a_loop() {
        let Kit {
            mut m,
            b: pre,
            writes,
            ..
        } = kit();
        let i1t = m.int(1);
        let i8t = m.int(8);
        let i32t = m.int(32);
        let bind_ty = m.named_struct("dx.types.ResBind", vec![i32t, i32t, i32t, i8t]);
        let props_ty = m.named_struct("dx.types.ResourceProperties", vec![i32t, i32t]);
        let create_ty = m.func_ty(i32t, vec![i32t, bind_ty, i32t, i1t]);
        let create = m.function(
            "dx.op.createHandleFromBinding",
            create_ty,
            Some(Attr::ReadNone),
            false,
        );
        let heap_ty = m.func_ty(i32t, vec![i32t, i32t, i1t, i1t]);
        let create_heap = m.function(
            "dx.op.createHandleFromHeap",
            heap_ty,
            Some(Attr::ReadNone),
            false,
        );
        let ann_ty = m.func_ty(i32t, vec![i32t, i32t, props_ty]);
        let annotate = m.function("dx.op.annotateHandle", ann_ty, Some(Attr::ReadNone), false);
        let cb_ty = m.func_ty(i32t, vec![i32t, i32t, i32t]);
        let cbuffer = m.function(
            "dx.op.cbufferLoadLegacy.i32",
            cb_ty,
            Some(Attr::ReadOnly),
            false,
        );
        let gid_ty = m.func_ty(i32t, vec![i32t]);
        let gid = m.function("dx.op.groupId.i32", gid_ty, Some(Attr::ReadNone), false);

        let zero = m.i32(0);
        let one = m.i32(1);
        let four = m.i32(4);
        let cbv = m.i8(2);
        let bind = m.aggregate(bind_ty, &[zero, zero, zero, cbv]);
        let thirteen = m.i32(13);
        let size = m.i32(0x1_0000);
        let props = m.aggregate(props_ty, &[thirteen, size]);
        let op_create = m.i32(217);
        let op_heap = m.i32(218);
        let op_annotate = m.i32(216);
        let op_cb = m.i32(59);
        let no = m.bool(false);

        let header = m.new_block();
        let arm = m.new_block();
        let latch = m.new_block();
        let exit = m.new_block();
        let slot = m.call(pre, gid, vec![zero]);
        let made_heap = m.call(pre, create_heap, vec![op_heap, slot, no, no]);
        let heap = m.call(pre, annotate, vec![op_annotate, made_heap, props]);
        let made = m.call(pre, create, vec![op_create, bind, zero, no]);
        let bound = m.call(pre, annotate, vec![op_annotate, made, props]);
        m.terminate(pre, Term::Br(header));

        let counter = m.phi(header, i32t);
        let constant_view = m.cmp(header, pred::EQ, slot, zero);
        m.terminate(header, Term::CondBr(constant_view, arm, latch));

        let from_heap = m.call(arm, cbuffer, vec![op_cb, heap, zero]);
        let from_bound = m.call(arm, cbuffer, vec![op_cb, bound, zero]);
        m.call(arm, writes, vec![from_heap, from_bound]);
        m.terminate(arm, Term::Br(latch));

        let next = m.bin(latch, Bin::Add, counter, one);
        m.set_phi(counter, vec![(zero, pre), (next, latch)]);
        let more = m.cmp(latch, pred::IULT, next, four);
        m.terminate(latch, Term::CondBr(more, header, exit));
        m.terminate(exit, Term::Ret);

        m.optimise(HOIST);

        let reads_in = |b: usize| -> Vec<V> {
            m.blocks[b]
                .body
                .iter()
                .filter(|&&i| {
                    matches!(m.insts[i as usize].op, Op::Call(f, _)
                        if m.funcs[f as usize].name == "dx.op.cbufferLoadLegacy.i32")
                })
                .map(|&i| V::Inst(i))
                .collect()
        };
        assert_eq!(reads_in(arm), [from_heap], "the heap slot's read stays");
        assert_eq!(reads_in(pre), [from_bound], "the bound view's read leaves");
    }

    #[test]
    fn heap_handles_made_alike_on_both_sides_of_a_branch_are_made_above_it() {
        let Kit {
            mut m,
            b: entry,
            pure,
            reads,
            writes,
        } = kit();
        let i1t = m.int(1);
        let i32t = m.int(32);
        let props_ty = m.named_struct("dx.types.ResourceProperties", vec![i32t, i32t]);
        let heap_ty = m.func_ty(i32t, vec![i32t, i32t, i1t, i1t]);
        let heap = m.function(
            "dx.op.createHandleFromHeap",
            heap_ty,
            Some(Attr::ReadNone),
            false,
        );
        let ann_ty = m.func_ty(i32t, vec![i32t, i32t, props_ty]);
        let annotate = m.function("dx.op.annotateHandle", ann_ty, Some(Attr::ReadNone), false);
        let [eleven, zero, k448, five, umin, limit, op_heap, op_annotate] =
            [11, 0, 448, 5, 40, 999_999, 218, 216].map(|k| m.i32(k));
        let (one, two) = (m.i32(1), m.i32(2));
        let no = m.bool(false);
        let props = m.aggregate(props_ty, &[eleven, zero]);
        let base = m.call(entry, reads, vec![one, one]);
        let y = m.call(entry, reads, vec![two, two]);
        let c = m.cmp(entry, pred::IULT, base, y);
        let (left, right, join) = (m.new_block(), m.new_block(), m.new_block());
        m.terminate(entry, Term::CondBr(c, left, right));
        m.terminate(left, Term::Br(join));
        m.terminate(right, Term::Br(join));
        m.terminate(join, Term::Ret);

        for b in [left, right] {
            let sum = m.bin(b, Bin::Add, base, k448);
            let index = m.bin(b, Bin::LShr, sum, five);
            let clamped = m.call(b, pure, vec![umin, index, limit]);
            let made = m.call(b, heap, vec![op_heap, clamped, no, no]);
            let handle = m.call(b, annotate, vec![op_annotate, made, props]);
            let which = m.i32(b as u32);
            m.call(b, writes, vec![handle, which]);
        }

        m.optimise(ALL);

        let count = |b: usize, name: &str| call_names(&m, b).iter().filter(|&&n| n == name).count();
        assert_eq!(count(entry, "dx.op.createHandleFromHeap"), 1);
        assert_eq!(count(entry, "dx.op.annotateHandle"), 1);
        assert_eq!(count(left, "dx.op.createHandleFromHeap"), 0);
        assert_eq!(count(right, "dx.op.createHandleFromHeap"), 0);
    }

    #[test]
    fn a_table_slot_read_on_both_sides_of_a_branch_is_read_once_above_it() {
        let mut s = Shader::new(false);
        let entry = s.entry;
        let left = s.m.new_block();
        let right = s.m.new_block();
        let join = s.m.new_block();
        let i32t = s.t.i32;
        let udata = s.user_data_handle();
        let [zero, two, four, five, twenty] = [0, 2, 4, 5, 20].map(|k| s.m.i32(k));
        let one = s.m.i8(1);
        let undef = s.m.undef(i32t);
        let row = s.op(
            entry,
            "cbufferLoadLegacy.i32",
            Attr::ReadOnly,
            s.t.cbuf_ret,
            59,
            &[udata, zero],
        );
        let lists = s.m.extract(entry, row, 0);
        let c = s.m.cmp(entry, pred::NE, lists, zero);
        let table = s.root_srv_handle(SLOT_TABLES);
        s.m.terminate(entry, Term::CondBr(c, left, right));

        let read = |s: &mut Shader, b: usize| -> V {
            let index = s.m.bin(b, Bin::LShr, lists, five);
            let byte = s.m.bin(b, Bin::Shl, index, two);
            let at = s.m.bin(b, Bin::Add, byte, twenty);
            let load = s.op(
                b,
                "rawBufferLoad.i32",
                Attr::ReadOnly,
                s.t.res_ret,
                139,
                &[table, at, undef, one, four],
            );
            s.m.extract(b, load, 0)
        };
        let from_left = read(&mut s, left);
        s.m.terminate(left, Term::Br(join));
        let from_right = read(&mut s, right);
        s.m.terminate(right, Term::Br(join));
        let joined = s.m.phi(join, i32t);
        s.m.set_phi(joined, vec![(from_left, left), (from_right, right)]);
        let ptr = s.m.global("out", i32t, 3);
        s.m.store(join, ptr, joined);
        s.m.terminate(join, Term::Ret);

        s.m.optimise(ALL);

        let loads: usize =
            s.m.blocks
                .iter()
                .enumerate()
                .map(|(b, _)| calls(&s.m, b, "dx.op.rawBufferLoad.i32").len())
                .sum();
        assert_eq!(loads, 1);
        assert_eq!(calls(&s.m, entry, "dx.op.rawBufferLoad.i32").len(), 1);
    }

    #[test]
    fn without_its_bit_nothing_leaves_a_loop() {
        let Kit {
            mut m,
            b: pre,
            writes,
            ..
        } = kit();
        let i32t = m.int(32);
        let gid_ty = m.func_ty(i32t, vec![i32t]);
        let gid = m.function("dx.op.groupId.i32", gid_ty, Some(Attr::ReadNone), false);
        let zero = m.i32(0);
        let one = m.i32(1);
        let four = m.i32(4);
        let header = m.new_block();
        let exit = m.new_block();
        let x = m.call(pre, gid, vec![zero]);
        m.terminate(pre, Term::Br(header));
        let counter = m.phi(header, i32t);
        let doubled = m.bin(header, Bin::Add, x, x);
        m.call(header, writes, vec![doubled, counter]);
        let next = m.bin(header, Bin::Add, counter, one);
        m.set_phi(counter, vec![(zero, pre), (next, header)]);
        let more = m.cmp(header, pred::IULT, next, four);
        m.terminate(header, Term::CondBr(more, header, exit));
        m.terminate(exit, Term::Ret);

        let V::Inst(doubled) = doubled else {
            unreachable!()
        };
        m.optimise(MODULE & !HOIST);
        assert!(m.blocks[header].body.contains(&doubled));
        m.optimise(HOIST);
        assert!(m.blocks[pre].body.contains(&doubled));
    }

    #[test]
    fn a_sum_that_cannot_wrap_keeps_no_test_of_wrapping() {
        let mut s = Shader::new(false);
        let b = s.entry;
        let ptr = s.m.global("offset", s.t.i32, 3);
        let x = s.m.load(b, ptr);
        let mask = s.m.i32(255);
        let clipped = s.m.bin(b, Bin::And, x, mask);
        let bias = s.m.i32(12);
        let checked = s.m.bin(b, Bin::Add, clipped, bias);
        let unchecked = s.m.bin(b, Bin::Add, x, bias);
        let safe = s.op(
            b,
            "binary.i32",
            Attr::ReadNone,
            s.t.i32,
            39,
            &[clipped, checked],
        );
        let unsafe_addr = s.op(
            b,
            "binary.i32",
            Attr::ReadNone,
            s.t.i32,
            39,
            &[x, unchecked],
        );
        s.m.store(b, ptr, safe);
        s.m.store(b, ptr, unsafe_addr);
        // `shifted`: the sum where it did not wrap.
        let wrapped = s.m.cmp(b, pred::IULT, checked, clipped);
        let chosen = s.m.select(b, wrapped, clipped, checked);
        s.m.store(b, ptr, chosen);
        s.m.terminate(b, Term::Ret);

        s.m.optimise(INT_RANGE | DEAD);

        assert_eq!(stored(&s.m, b), [checked, unsafe_addr, chosen]);
        assert!(
            matches!(instruction(&s.m, chosen), Op::Select(c, ..) if s.m.int_k(*c) == Some((1, 0)))
        );
    }

    #[test]
    fn removes_alignment_masks_only_from_aligned_offsets() {
        let mut m = Module::default();
        let b = m.new_block();
        let ty = m.int(32);
        let ptr = m.global("address", ty, 3);
        let x = m.load(b, ptr);
        let four = m.i32(4);
        let twelve = m.i32(12);
        let mask = m.i32(!3);
        let base = m.bin(b, Bin::Shl, x, four);
        let aligned = m.bin(b, Bin::Add, base, twelve);
        let unknown = m.bin(b, Bin::Add, x, twelve);
        let a = m.bin(b, Bin::And, aligned, mask);
        let u = m.bin(b, Bin::And, unknown, mask);
        m.store(b, ptr, a);
        m.store(b, ptr, u);
        m.terminate(b, Term::Ret);

        m.optimise(INT_RANGE | DEAD);

        assert_eq!(m.blocks[b].body.len(), 7);
        assert_eq!(stored(&m, b), [aligned, u]);
        assert!(matches!(instruction(&m, u), Op::Bin(Bin::And, v, _) if *v == unknown));
    }

    #[test]
    fn removes_clamps_and_masks_that_cannot_change_the_address() {
        let mut m = Module::default();
        let b = m.new_block();
        let t = m.int(32);
        let f_ty = m.func_ty(t, vec![t; 3]);
        let umin = m.function("dx.op.binary.i32", f_ty, Some(Attr::ReadNone), false);
        let ptr = m.global("address", t, 3);
        let x = m.load(b, ptr);
        let opcode = m.i32(40);
        let tight = m.i32(606_782);
        let loose = m.i32(999_999);
        let five = m.i32(5);
        let two = m.i32(2);
        let max_byte = m.i32(0x7fff_ffc0);
        let index = m.bin(b, Bin::LShr, x, five);
        let byte = m.bin(b, Bin::Shl, index, two);
        let redundant_byte_clamp = m.call(b, umin, vec![opcode, byte, max_byte]);
        let loose_clamp = m.call(b, umin, vec![opcode, index, loose]);
        let tight_clamp = m.call(b, umin, vec![opcode, tight, loose_clamp]);
        let redundant_slot_clamp = m.call(b, umin, vec![opcode, tight_clamp, loose]);
        let bounded = m.bin(b, Bin::Shl, redundant_slot_clamp, two);
        let all_possible_bits = m.i32(0x3f_ffff);
        let redundant_mask = m.bin(b, Bin::And, bounded, all_possible_bits);
        m.store(b, ptr, redundant_byte_clamp);
        m.store(b, ptr, redundant_mask);
        m.terminate(b, Term::Ret);

        m.optimise(INT_RANGE | DEAD);

        assert!(
            matches!(instruction(&m, tight_clamp), Op::Call(_, args) if args == &[opcode, tight, index])
        );
        assert!(matches!(instruction(&m, bounded), Op::Bin(Bin::Shl, v, _) if *v == tight_clamp));
        assert_eq!(stored(&m, b), [byte, bounded]);
        assert_eq!(m.blocks[b].body.len(), 7);
    }

    #[test]
    fn keeps_bounds_that_can_change_a_value_and_handles_wrapping_arithmetic() {
        let mut m = Module::default();
        let b = m.new_block();
        let t = m.int(32);
        let f_ty = m.func_ty(t, vec![t; 3]);
        let binary = m.function("dx.op.binary.i32", f_ty, Some(Attr::ReadNone), false);
        let ptr = m.global("address", t, 3);
        let x = m.load(b, ptr);
        let umin = m.i32(40);
        let umax = m.i32(39);
        let limit = m.i32(255);
        let mask_with_hole = m.i32(253);
        let upper = m.i32(1 << 31);
        let two = m.i32(2);
        let addend = m.i32(u32::MAX - 127);
        let clipped = m.bin(b, Bin::And, x, limit);
        let wrapping = m.bin(b, Bin::Add, clipped, addend);
        let clamp = m.call(b, binary, vec![umin, wrapping, limit]);
        let product = m.bin(b, Bin::Mul, clipped, upper);
        let product_clamp = m.call(b, binary, vec![umin, product, limit]);
        let unbounded = m.call(b, binary, vec![umax, clipped, upper]);
        let max_clamp = m.call(b, binary, vec![umin, unbounded, limit]);
        let mask = m.bin(b, Bin::And, clipped, mask_with_hole);
        let nonwrapping = m.bin(b, Bin::Mul, clipped, two);
        let exact_limit = m.i32(510);
        let redundant = m.call(b, binary, vec![umin, nonwrapping, exact_limit]);
        let constant_min = m.call(b, binary, vec![umin, exact_limit, limit]);

        for v in [clamp, product_clamp, max_clamp, mask] {
            let V::Inst(i) = v else { unreachable!() };
            let mut changed = false;
            assert_eq!(m.simplify_integer(i, &mut changed), None);
            assert!(!changed);
        }
        for (v, expected) in [(redundant, nonwrapping), (constant_min, limit)] {
            let V::Inst(i) = v else { unreachable!() };
            let mut changed = false;
            assert_eq!(m.simplify_integer(i, &mut changed), Some(expected));
            assert!(!changed);
        }
    }

    #[test]
    fn drops_an_unused_intrinsic_declaration_with_integer_bounds_alone() {
        let mut m = Module::default();
        let b = m.new_block();
        let t = m.int(32);
        let ty = m.func_ty(t, vec![t; 3]);
        let umin = m.function("dx.op.binary.i32", ty, Some(Attr::ReadNone), false);
        let opcode = m.i32(40);
        let zero = m.i32(0);
        let one = m.i32(1);
        m.call(b, umin, vec![opcode, one, zero]);
        m.terminate(b, Term::Ret);

        m.optimise(INT_RANGE);

        assert!(m.blocks[b].body.is_empty());
        assert!(m.funcs.is_empty());
    }

    #[test]
    fn composes_integer_casts_without_changing_sign_bits() {
        let mut m = Module::default();
        let b = m.new_block();
        let t8 = m.int(8);
        let t16 = m.int(16);
        let t32 = m.int(32);
        let t64 = m.int(64);
        let ptr = m.global("word", t16, 3);
        let x = m.load(b, ptr);
        let zext = m.cast(b, Cast::ZExt, x, t32);
        let sext = m.cast(b, Cast::SExt, x, t32);
        let tests = [
            (m.cast(b, Cast::SExt, zext, t64), Cast::ZExt, x),
            (m.cast(b, Cast::ZExt, zext, t64), Cast::ZExt, x),
            (m.cast(b, Cast::SExt, sext, t64), Cast::SExt, x),
            (m.cast(b, Cast::ZExt, sext, t64), Cast::ZExt, sext),
            (m.cast(b, Cast::Trunc, sext, t8), Cast::Trunc, x),
        ];
        let wide = m.cast(b, Cast::SExt, x, t64);
        let narrower = m.cast(b, Cast::Trunc, wide, t32);
        let original = m.cast(b, Cast::Trunc, wide, t16);
        m.store(b, ptr, original);
        m.terminate(b, Term::Ret);

        m.optimise(INT_RANGE);

        for (result, cast, operand) in tests.into_iter().chain([(narrower, Cast::SExt, x)]) {
            assert!(
                matches!(instruction(&m, result), Op::Cast(c, v) if *c == cast && *v == operand)
            );
        }
        let last = *m.blocks[b].body.last().unwrap();
        assert!(matches!(m.insts[last as usize].op, Op::Store(_, v) if v == x));
    }
}
