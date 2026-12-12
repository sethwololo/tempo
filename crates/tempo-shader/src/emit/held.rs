//! LDS accesses held to the program's allocation.
//!
//! The console checks an LDS address against the program's allocation: past it a read gives
//! 0 and a write is dropped (docs/notes/gfx10-isa.md, "An LDS address past the program's
//! allocation"). The lowering takes addresses as inside it, which holds for those made from
//! the thread's place in its group, but not always for those made from the group's id, which
//! grow with the dispatch: CS_SortRayTiles (a1bf269d5b19f025) builds its bins' addresses from
//! `256 g + t` (0x24, 0x40: bytes `1024 g + 4 t`), so from group 1 on some run past its 2560
//! bytes (0x54, 0x12c, 0x268), and on the host into the dwords the translation keeps after the
//! program's and past the array. Those accesses are held to the allocation (`Lower::ds`).
//!
//! Many programs index their LDS by the thread's place in the whole dispatch, `N g + t`, and
//! keep inside it only by which threads store; an address whose bound cannot be shown is held
//! too. The console checks every address, so holding one that stays inside changes nothing but
//! the cost of a compare and a select.

use std::collections::{HashMap, HashSet};

use super::lower::{LdsUse, lds_use};
use crate::gfx10::{Fields, Operand};
use crate::io::Input;
use crate::ir::{EXEC, Inst, Program, Reg, Value};
use crate::structure::Structured;

/// The addresses of LDS accesses to hold to the program's `lds_bytes`: those made from the
/// thread group's id (an [`Input::GroupId`]) that may run past them ([`Bounds`]; `threads` is
/// the group's size).
///
/// Made from the group's id by arithmetic: through the operands of scalar and vector ALU
/// instructions and through joins. Not through what memory holds, nor through conditions (SCC,
/// lane masks, EXEC: a select between constants on a test of such a value picks a constant),
/// nor the old value a guarded write keeps in the lanes outside EXEC (those lanes make no
/// access).
pub(super) fn group_made_lds(
    p: &Program,
    st: &Structured,
    inputs: &[(Value, Input)],
    threads: [u32; 3],
    lds_bytes: u32,
) -> HashSet<Value> {
    let condition = |r: Reg, v: Value| {
        matches!(r, Reg::Scc)
            || matches!(r, Reg::S(c) if c == EXEC || c == EXEC + 1)
            || st.masks.contains_key(&v)
            || st.highs.contains_key(&v)
    };
    let mut made: HashSet<Value> = inputs
        .iter()
        .filter(|(_, i)| matches!(i, Input::GroupId(_)))
        .map(|&(v, _)| v)
        .collect();
    if made.is_empty() {
        return made;
    }
    loop {
        let before = made.len();
        for block in &p.blocks {
            for phi in &block.phis {
                if phi.args.iter().any(|a| made.contains(a)) {
                    made.insert(phi.value);
                }
            }
            for inst in &block.insts {
                let alu = matches!(inst.fields, Fields::Sop { .. } | Fields::Valu(_));
                let from = alu
                    && super::made::operands(p, inst).into_iter().any(|r| {
                        inst.read(r)
                            .is_some_and(|v| !condition(r, v) && made.contains(&v))
                    });
                if from {
                    made.extend(inst.writes.iter().map(|&(_, w)| w));
                }
            }
        }
        if made.len() == before {
            break;
        }
    }
    let mut bounds = Bounds::new(p, inputs, threads);
    let mut held = HashSet::new();
    for inst in p.blocks.iter().flat_map(|b| &b.insts) {
        let (addr, offset0, offset1) = match &inst.fields {
            Fields::Ds {
                addr: Some(Operand::Vector { reg, .. }),
                offset0,
                offset1,
                ..
            } if lds_use(inst) != LdsUse::None => (Reg::V(*reg), *offset0, *offset1),
            _ => continue,
        };
        let Some(at) = inst.read(addr).filter(|a| made.contains(a)) else {
            continue;
        };
        let end = bounds
            .value(at, 0)
            .map(|a| a + reach(inst.name(), offset0, offset1));
        if end.is_none_or(|end| end > u64::from(lds_bytes)) {
            held.insert(at);
        }
    }
    held
}

/// How many bytes past its address an LDS access can reach: the offset of its last element
/// and that element's size (as `Lower::ds` places them).
fn reach(name: &str, offset0: u8, offset1: u8) -> u64 {
    let dwords = match name.rsplit('_').next() {
        Some(s) if s.ends_with("128") => 4,
        Some(s) if s.ends_with("96") => 3,
        Some(s) if s.ends_with("64") => 2,
        _ => 1,
    };
    let two = ["ds_read2", "ds_write2", "ds_wrxchg2"]
        .iter()
        .any(|p| name.starts_with(p));
    if two {
        let scale = 4 * dwords * if name.contains("st64") { 64 } else { 1 };
        u64::from(offset0.max(offset1)) * scale + 4 * dwords
    } else {
        u64::from(u32::from(offset0) | u32::from(offset1) << 8) + 4 * dwords
    }
}

/// Where a value is made.
#[derive(Clone, Copy)]
enum Def {
    /// Component `c` of the thread's place in its group.
    Thread(usize),
    /// The join `phis[i]` of block `b`.
    Phi(usize, usize),
    /// Written by `insts[i]` of block `b`, to `reg`.
    Inst(usize, usize, Reg),
}

/// Upper bounds of the values register dwords hold, in any lane, as unsigned numbers: made of
/// constants and the thread's place in its group by ALU instructions whose result is bounded
/// by their operands' (masks, shifts, sums, products, minima, medians, selects, bit fields),
/// and joins. Anything else (memory, the group's id, a value going round a loop) has none.
/// Shortcut: as the taint in [`group_made_lds`], the old value a write keeps in the lanes
/// outside EXEC is not followed.
struct Bounds<'a> {
    p: &'a Program,
    defs: HashMap<Value, Def>,
    threads: [u32; 3],
    /// Found bounds; a value being worked out is `None` meanwhile (met again, it goes round).
    found: HashMap<Value, Option<u64>>,
}

/// How deep [`Bounds::value`] follows operands before it says "none".
const DEPTH: u32 = 64;

impl<'a> Bounds<'a> {
    fn new(p: &'a Program, inputs: &[(Value, Input)], threads: [u32; 3]) -> Self {
        let mut defs = HashMap::new();
        for &(v, input) in inputs {
            if let Input::ThreadIdInGroup(c @ 0..=2) = input {
                defs.insert(v, Def::Thread(usize::from(c)));
            }
        }
        for (b, block) in p.blocks.iter().enumerate() {
            for (i, phi) in block.phis.iter().enumerate() {
                defs.insert(phi.value, Def::Phi(b, i));
            }
            for (i, inst) in block.insts.iter().enumerate() {
                for &(reg, w) in &inst.writes {
                    defs.insert(w, Def::Inst(b, i, reg));
                }
            }
        }
        Bounds {
            p,
            defs,
            threads,
            found: HashMap::new(),
        }
    }

    fn value(&mut self, v: Value, depth: u32) -> Option<u64> {
        if let Some(&b) = self.found.get(&v) {
            return b;
        }
        if depth > DEPTH {
            return None;
        }
        self.found.insert(v, None);
        let p = self.p;
        let b = match self.defs.get(&v).copied() {
            Some(Def::Thread(c)) => Some(u64::from(self.threads[c].saturating_sub(1))),
            Some(Def::Phi(b, i)) => p.blocks[b].phis[i]
                .args
                .iter()
                .try_fold(0, |m, &a| Some(m.max(self.value(a, depth + 1)?))),
            Some(Def::Inst(b, i, reg)) => self.inst(&p.blocks[b].insts[i], reg, depth),
            None => None,
        }
        .filter(|&b| b <= u64::from(u32::MAX));
        self.found.insert(v, b);
        b
    }

    /// The bound of operand `k` of `inst`.
    fn operand(&mut self, inst: &Inst, src: &[Operand], k: usize, depth: u32) -> Option<u64> {
        match *src.get(k)? {
            Operand::Const(c @ 128..=192) => Some(u64::from(c - 128)),
            Operand::Literal(x) => Some(u64::from(x)),
            Operand::Vector { reg, dwords: 1 } => self.value(inst.read(Reg::V(reg))?, depth + 1),
            Operand::Scalar { code, dwords: 1 } => self.value(inst.read(Reg::S(code))?, depth + 1),
            _ => None,
        }
    }

    /// The bound of what `inst` writes to `reg`, its destination's first dword.
    fn inst(&mut self, inst: &Inst, reg: Reg, depth: u32) -> Option<u64> {
        let name = inst.name();
        let (dst, src) = match &inst.fields {
            Fields::Valu(v)
                if v.sdwa.is_none()
                    && v.dpp.is_none()
                    && v.neg | v.abs | v.opsel | v.omod == 0
                    && !v.clamp =>
            {
                (v.dst, v.src.as_slice())
            }
            Fields::Sop { dst, imm, .. } if name == "s_movk_i32" => {
                let first =
                    matches!(*dst, Some(Operand::Scalar { code, .. }) if reg == Reg::S(code));
                return imm.filter(|&k| first && k < 0x8000).map(u64::from);
            }
            Fields::Sop { dst, src, .. } => (*dst, src.as_slice()),
            _ => return None,
        };
        let first = match dst? {
            Operand::Vector { reg, .. } => Reg::V(reg),
            Operand::Scalar { code, .. } => Reg::S(code),
            _ => return None,
        };
        if first != reg {
            return None;
        }
        let mut at = |k: usize| self.operand(inst, src, k, depth);
        // Each step's bound past 32 bits says nothing: the machine drops the bits above them.
        let fit = |x: u64| (x <= u64::from(u32::MAX)).then_some(x);
        // (a shift's amount is taken from its low five bits: a bound past 31 says nothing)
        let shl = |x: Option<u64>, s: Option<u64>| fit(x? << s.filter(|&s| s < 32)?);
        let add = |x: Option<u64>, y: Option<u64>| fit(x? + y?);
        let mul = |x: Option<u64>, y: Option<u64>| fit(x? * y?);
        let u24 = |x: Option<u64>| Some(x?.min(0xFF_FFFF));
        // the bits up to a bound's highest
        let ones = |x: Option<u64>| {
            x.map(|x| {
                x.checked_next_power_of_two()
                    .map_or(u64::MAX, |n| if n == x { 2 * n - 1 } else { n - 1 })
            })
        };
        // bounds of signed operands, both short of the sign bit
        let signed =
            |x: Option<u64>, y: Option<u64>| Some((x?, y?)).filter(|&(x, y)| x.max(y) < 1 << 31);
        // a result no greater than any of its operands
        let least = |xs: [Option<u64>; 2]| xs.into_iter().flatten().min();
        match name {
            "v_mov_b32" | "s_mov_b32" | "v_readfirstlane_b32" | "v_readlane_b32" => at(0),
            "v_and_b32" | "s_and_b32" | "v_min_u32" | "s_min_u32" => least([at(0), at(1)]),
            "v_min_i32" | "s_min_i32" => signed(at(0), at(1)).map(|(x, y)| x.min(y)),
            "v_max_u32" | "s_max_u32" => Some(at(0)?.max(at(1)?)),
            "v_max_i32" | "s_max_i32" => signed(at(0), at(1)).map(|(x, y)| x.max(y)),
            "v_or_b32" | "s_or_b32" | "v_xor_b32" | "s_xor_b32" => ones(Some(at(0)?.max(at(1)?))),
            "v_or3_b32" => ones(Some(at(0)?.max(at(1)?).max(at(2)?))),
            "v_lshlrev_b32" => {
                let s = at(0);
                shl(at(1), s)
            }
            "s_lshl_b32" => {
                let x = at(0);
                shl(x, at(1))
            }
            "v_lshrrev_b32" => at(1),
            "s_lshr_b32" => at(0),
            "v_ashrrev_i32" => at(1).filter(|&x| x < 1 << 31),
            "s_lshl1_add_u32" | "s_lshl2_add_u32" | "s_lshl3_add_u32" | "s_lshl4_add_u32" => {
                let s = u64::from(name.as_bytes()[6] - b'0');
                let x = at(0);
                add(shl(x, Some(s)), at(1))
            }
            "v_lshl_add_u32" => {
                let (x, s) = (at(0), at(1));
                add(shl(x, s), at(2))
            }
            "v_lshl_or_b32" => {
                let (x, s) = (at(0), at(1));
                add(shl(x, s), at(2))
            }
            "v_add_lshl_u32" => {
                let (x, y) = (at(0), at(1));
                shl(add(x, y), at(2))
            }
            "v_and_or_b32" => {
                let m = least([at(0), at(1)]);
                add(m, at(2))
            }
            "v_add_nc_u32" | "v_add_co_u32" | "s_add_u32" | "s_add_i32" => {
                let x = at(0);
                add(x, at(1))
            }
            "v_add3_u32" => {
                let (x, y) = (at(0), at(1));
                add(add(x, y), at(2))
            }
            "v_mul_lo_u32" | "s_mul_i32" => {
                let x = at(0);
                mul(x, at(1))
            }
            "v_mul_u32_u24" => {
                let x = u24(at(0));
                mul(x, u24(at(1)))
            }
            "v_mad_u32_u24" => {
                let (x, y) = (u24(at(0)), u24(at(1)));
                add(mul(x, y), at(2))
            }
            "v_bfe_u32" => {
                let w = at(2).filter(|&w| w < 32).map(|w| (1 << w) - 1);
                least([at(0), w])
            }
            "s_bfe_u32" => {
                let w = match src.get(1) {
                    Some(&Operand::Literal(k)) => Some(k >> 16 & 0x7F),
                    Some(&Operand::Const(128..=192)) => Some(0),
                    _ => None,
                };
                let w = w.filter(|&w| w < 32).map(|w| (1u64 << w) - 1);
                least([at(0), w])
            }
            // the median lies between any two of its operands
            "v_med3_u32" | "v_med3_i32" => {
                let xs = [at(0), at(1), at(2)];
                let pair = |i: usize, j: usize| {
                    match name {
                        "v_med3_i32" => signed(xs[i], xs[j]),
                        _ => Some((xs[i]?, xs[j]?)),
                    }
                    .map(|(x, y)| x.max(y))
                };
                [pair(0, 1), pair(0, 2), pair(1, 2)]
                    .into_iter()
                    .flatten()
                    .min()
            }
            "v_cndmask_b32" | "s_cselect_b32" => Some(at(0)?.max(at(1)?)),
            // the lanes of the mask below the thread's, at most 32, and the operand
            "v_mbcnt_lo_u32_b32" | "v_mbcnt_hi_u32_b32" => add(Some(32), at(1)),
            _ => None,
        }
    }
}
